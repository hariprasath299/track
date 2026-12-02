//! The agent loop: call the model, run the tools it asks for, repeat.
//!
//! This module exists to hold the one loop that every front end drives. An
//! [`Agent`] owns the conversation. [`Agent::run`] takes one user input and
//! works until the model stops asking for tools, a limit is reached, something
//! fails, or the user cancels.
//!
//! A *turn* is one model call plus the tools that reply asked for.

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::cancel::CancelToken;
use crate::environment::environment_block;
use crate::event::{AgentEvent, Frontend, Outcome};
use crate::message::{ContentBlock, Message, Role};
use crate::model::{ModelEvent, ModelRequest, ModelSettings, Provider, StopReason, Usage};
use crate::permission::Permissions;
use crate::pipeline::ToolCall;
use crate::tool::{ToolContext, ToolRegistry};
use crate::tools::shell::ShellSettings;
use crate::workspace::Workspace;

/// The system prompt used when a profile does not supply one.
pub const DEFAULT_SYSTEM_PROMPT: &str = "You are tack, a coding agent working in the user's \
terminal. Use the tools you are given to inspect and change the project, and keep going until \
the task is done. When a tool returns an error, read it and try a corrected call.";

/// Settings for an agent.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentConfig {
    /// The system prompt.
    pub system_prompt: String,
    /// The most turns one run may take.
    pub max_turns: u32,
    /// Which model to call, and its limits.
    pub model: ModelSettings,
    /// Which tool calls may run, need approval, or are refused.
    pub permissions: Permissions,
    /// Settings of the shell tool.
    pub shell: ShellSettings,
    /// The size limit for one tool's output, in bytes.
    pub tool_output_max_bytes: usize,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            system_prompt: DEFAULT_SYSTEM_PROMPT.to_string(),
            max_turns: 50,
            model: ModelSettings::default(),
            permissions: Permissions::default(),
            shell: ShellSettings::default(),
            tool_output_max_bytes: 30_000,
        }
    }
}

/// A conversation with a model, and the means to continue it.
pub struct Agent {
    provider: Box<dyn Provider>,
    pub(crate) tools: ToolRegistry,
    pub(crate) config: AgentConfig,
    messages: Vec<Message>,
    /// What tools share: the workspace and their session state.
    pub(crate) context: ToolContext,
    /// Calls the user approved "for this session" (see
    /// [`crate::permission::session_key`]).
    pub(crate) session_grants: HashSet<String>,
}

impl Agent {
    /// An agent with an empty conversation, working in `workspace`.
    pub fn new(
        provider: Box<dyn Provider>,
        tools: ToolRegistry,
        config: AgentConfig,
        workspace: Workspace,
    ) -> Self {
        let context = ToolContext::new(
            workspace,
            config.shell.clone(),
            config.tool_output_max_bytes,
        );
        Self {
            provider,
            tools,
            config,
            messages: Vec::new(),
            context,
            session_grants: HashSet::new(),
        }
    }

    /// What tools share: the workspace, the task list, and the files seen.
    pub fn context(&self) -> &ToolContext {
        &self.context
    }

    /// The conversation so far.
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Adds `input` to the conversation as a user message and runs the loop.
    ///
    /// Every step is reported to `frontend`, ending with
    /// [`AgentEvent::RunFinished`]. The same outcome is returned.
    pub async fn run(
        &mut self,
        input: &str,
        frontend: &mut dyn Frontend,
        cancel: &CancelToken,
    ) -> Outcome {
        self.messages.push(Message::user_text(input));
        let outcome = self.run_turns(frontend, cancel).await;
        frontend.on_event(&AgentEvent::RunFinished {
            outcome: outcome.clone(),
        });
        outcome
    }

    async fn run_turns(&mut self, frontend: &mut dyn Frontend, cancel: &CancelToken) -> Outcome {
        let mut turn = 0;
        loop {
            if cancel.is_cancelled() {
                return Outcome::Cancelled;
            }
            if turn == self.config.max_turns {
                return Outcome::MaxTurns;
            }
            turn += 1;

            let reply = match self.stream_reply(frontend, cancel).await {
                Ok(reply) => reply,
                Err(outcome) => return outcome,
            };
            let (content, calls) = split_reply(reply.blocks);
            if !content.is_empty() {
                self.messages.push(Message {
                    role: Role::Assistant,
                    content,
                });
            }

            // Every tool request gets a result, even after a cancellation, so
            // the conversation never holds a request without its result.
            let mut results = Vec::new();
            for call in &calls {
                frontend.on_event(&AgentEvent::ToolStarted {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    input: call.input.clone(),
                });
                let (status, output) = self.handle_tool_call(call, frontend, cancel).await;
                frontend.on_event(&AgentEvent::ToolFinished {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    status,
                    content: output.content.clone(),
                    is_error: output.is_error,
                });
                results.push(ContentBlock::ToolResult {
                    tool_use_id: call.id.clone(),
                    content: output.content,
                    is_error: output.is_error,
                });
            }
            let finished = results.is_empty();
            if !finished {
                self.messages.push(Message {
                    role: Role::User,
                    content: results,
                });
            }

            frontend.on_event(&AgentEvent::TurnFinished {
                turn,
                stop_reason: reply.stop_reason,
                usage: reply.usage,
            });
            if finished {
                return Outcome::Finished;
            }
        }
    }

    /// Makes one model call and collects the reply, forwarding text to the
    /// front end as it arrives. `Err` holds the outcome that ends the run.
    async fn stream_reply(
        &self,
        frontend: &mut dyn Frontend,
        cancel: &CancelToken,
    ) -> Result<Reply, Outcome> {
        let environment = environment_block(&self.context.workspace, self.context.shell_program);
        let mut stream = self.provider.stream(ModelRequest {
            system: format!("{}\n\n{environment}", self.config.system_prompt),
            messages: self.messages.clone(),
            tools: self.tools.definitions(),
            settings: self.config.model.clone(),
        });

        let mut blocks: Vec<PartialBlock> = Vec::new();
        let mut usage = None;
        loop {
            let event = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(Outcome::Cancelled),
                event = stream.recv() => event,
            };
            match event {
                Some(ModelEvent::TextDelta(text)) => {
                    frontend.on_event(&AgentEvent::TextDelta { text: text.clone() });
                    match blocks.last_mut() {
                        Some(PartialBlock::Text(so_far)) => so_far.push_str(&text),
                        _ => blocks.push(PartialBlock::Text(text)),
                    }
                }
                Some(ModelEvent::ToolUseStart { id, name }) => {
                    blocks.push(PartialBlock::ToolUse {
                        id,
                        name,
                        json: String::new(),
                    });
                }
                Some(ModelEvent::ToolInputDelta { id, json }) => {
                    for block in &mut blocks {
                        if let PartialBlock::ToolUse {
                            id: block_id,
                            json: so_far,
                            ..
                        } = block
                            && *block_id == id
                        {
                            so_far.push_str(&json);
                        }
                    }
                }
                // Nothing to do: inputs are parsed once the whole reply is in.
                Some(ModelEvent::ToolUseEnd { .. }) => {}
                Some(ModelEvent::Usage(reported)) => usage = Some(reported),
                Some(ModelEvent::Stop(stop_reason)) => {
                    return Ok(Reply {
                        blocks,
                        stop_reason,
                        usage,
                    });
                }
                Some(ModelEvent::Error(message)) => return Err(Outcome::Error { message }),
                None => {
                    return Err(Outcome::Error {
                        message: "The model's reply ended before it was complete.".to_string(),
                    });
                }
            }
        }
    }
}

/// One block of a reply while it is still streaming.
enum PartialBlock {
    Text(String),
    ToolUse {
        id: String,
        name: String,
        /// The input as JSON text, concatenated from the deltas.
        json: String,
    },
}

/// A complete reply from the model.
struct Reply {
    blocks: Vec<PartialBlock>,
    stop_reason: StopReason,
    usage: Option<Usage>,
}

/// Splits a reply's blocks into the content of the assistant message and the
/// tool calls to run, both in the order the model wrote them.
fn split_reply(blocks: Vec<PartialBlock>) -> (Vec<ContentBlock>, Vec<ToolCall>) {
    let mut content = Vec::new();
    let mut calls = Vec::new();
    for block in blocks {
        match block {
            PartialBlock::Text(text) => content.push(ContentBlock::Text { text }),
            PartialBlock::ToolUse { id, name, json } => {
                let (input, input_error) = parse_tool_input(&json);
                content.push(ContentBlock::ToolUse {
                    id: id.clone(),
                    name: name.clone(),
                    input: input.clone(),
                });
                calls.push(ToolCall {
                    id,
                    name,
                    input,
                    input_error,
                });
            }
        }
    }
    (content, calls)
}

/// Parses a tool call's input. A model can produce invalid JSON, so failure is
/// an ordinary result here: the input becomes an empty object (providers
/// require an object when the conversation is sent back) and the parser's
/// message is returned for the model. No input at all means "no arguments".
fn parse_tool_input(json: &str) -> (Value, Option<String>) {
    if json.trim().is_empty() {
        return (json!({}), None);
    }
    match serde_json::from_str(json) {
        Ok(input) => (input, None),
        Err(error) => (json!({}), Some(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use tokio::sync::mpsc;

    use super::*;
    use crate::event::{PermissionReply, PermissionRequest};
    use crate::model::ModelStream;
    use crate::tool::BoxFuture;

    /// Replays fixed replies. When they run out, the next call never answers.
    struct Canned(Mutex<VecDeque<Vec<ModelEvent>>>);

    impl Canned {
        fn new(replies: Vec<Vec<ModelEvent>>) -> Box<Self> {
            Box::new(Self(Mutex::new(replies.into())))
        }
    }

    impl Provider for Canned {
        fn stream(&self, _request: ModelRequest) -> ModelStream {
            let (sender, receiver) = mpsc::channel(16);
            match self.0.lock().unwrap().pop_front() {
                Some(events) => {
                    for event in events {
                        sender.try_send(event).unwrap();
                    }
                }
                None => {
                    // Keep the sender alive so the stream stays open and silent.
                    tokio::spawn(async move {
                        let _sender = sender;
                        std::future::pending::<()>().await;
                    });
                }
            }
            receiver
        }
    }

    #[derive(Default)]
    struct Recorder(Vec<AgentEvent>);

    impl Frontend for Recorder {
        fn on_event(&mut self, event: &AgentEvent) {
            self.0.push(event.clone());
        }

        fn ask_permission<'a>(
            &'a mut self,
            _request: &'a PermissionRequest,
        ) -> BoxFuture<'a, PermissionReply> {
            Box::pin(async { PermissionReply::Deny })
        }
    }

    /// An agent with no tools, in a temporary workspace.
    fn agent(replies: Vec<Vec<ModelEvent>>) -> (Agent, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();
        let agent = Agent::new(
            Canned::new(replies),
            ToolRegistry::new(),
            AgentConfig::default(),
            workspace,
        );
        (agent, dir)
    }

    #[tokio::test]
    async fn cancelling_while_the_model_is_silent_ends_the_run() {
        let (mut agent, _dir) = agent(vec![]);
        let cancel = CancelToken::new();
        let canceller = cancel.clone();
        tokio::spawn(async move { canceller.cancel() });

        let mut frontend = Recorder::default();
        let outcome = agent.run("hello", &mut frontend, &cancel).await;

        assert_eq!(outcome, Outcome::Cancelled);
        assert_eq!(
            frontend.0,
            vec![AgentEvent::RunFinished {
                outcome: Outcome::Cancelled
            }]
        );
    }

    #[tokio::test]
    async fn tool_input_that_is_not_json_becomes_an_error_result() {
        let id = "call_1".to_string();
        let (mut agent, _dir) = agent(vec![
            vec![
                ModelEvent::ToolUseStart {
                    id: id.clone(),
                    name: "anything".to_string(),
                },
                ModelEvent::ToolInputDelta {
                    id: id.clone(),
                    json: "{\"text\": ".to_string(),
                },
                ModelEvent::ToolUseEnd { id: id.clone() },
                ModelEvent::Stop(StopReason::ToolUse),
            ],
            vec![
                ModelEvent::TextDelta("Sorry.".to_string()),
                ModelEvent::Stop(StopReason::EndTurn),
            ],
        ]);

        let mut frontend = Recorder::default();
        let outcome = agent.run("hello", &mut frontend, &CancelToken::new()).await;

        assert_eq!(outcome, Outcome::Finished);
        // user, assistant tool request, tool result, assistant text
        assert_eq!(agent.messages().len(), 4);
        assert_eq!(
            agent.messages()[1].content,
            vec![ContentBlock::ToolUse {
                id: id.clone(),
                name: "anything".to_string(),
                input: json!({}),
            }]
        );
        match &agent.messages()[2].content[..] {
            [
                ContentBlock::ToolResult {
                    tool_use_id,
                    is_error,
                    ..
                },
            ] => {
                assert_eq!(*tool_use_id, id);
                assert!(is_error);
            }
            other => panic!("expected one tool result, got {other:?}"),
        }
    }

    #[test]
    fn events_serialise_with_a_type_tag_and_a_flat_outcome() {
        let event = AgentEvent::RunFinished {
            outcome: Outcome::Error {
                message: "boom".to_string(),
            },
        };
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            json!({ "type": "run_finished", "outcome": "error", "message": "boom" })
        );
    }
}
