//! The agent loop: call the model, run the tools it asks for, repeat.
//!
//! This module exists to hold the one loop that every front end drives. An
//! [`Agent`] owns the conversation. [`Agent::run`] takes one user input and
//! works until the model stops asking for tools, a limit is reached, something
//! fails, or the user cancels.
//!
//! A *turn* is one model call plus the tools that reply asked for.

use std::collections::HashSet;
use std::path::PathBuf;

use serde_json::{Value, json};
use thiserror::Error;

use crate::cancel::CancelToken;
use crate::environment::environment_block;
use crate::event::{AgentEvent, Frontend, Outcome, ToolStatus};
use crate::hooks::{self, HookExit, HookInput, HookPoint};
use crate::message::{ContentBlock, Message, Role};
use crate::model::{ModelEvent, ModelRequest, ModelSettings, Provider, StopReason, Usage};
use crate::pipeline::ToolCall;
use crate::profile::Profile;
use crate::tool::{Tool, ToolContext, ToolOutput, ToolRegistry};
use crate::workspace::Workspace;

/// The system prompt used when a profile does not supply one.
pub const DEFAULT_SYSTEM_PROMPT: &str = "You are tack, a coding agent working in the user's \
terminal. Use the tools you are given to inspect and change the project, and keep going until \
the task is done. When a tool returns an error, read it and try a corrected call.";

/// Why an agent could not be set up.
#[derive(Debug, Error)]
pub enum AgentError {
    /// A file that goes into the system prompt could not be read.
    #[error("cannot read {what} {}: {source}", path.display())]
    PromptFile {
        /// Which file: the system prompt file, or `AGENTS.md`.
        what: &'static str,
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
}

/// A conversation with a model, and the means to continue it.
pub struct Agent {
    provider: Box<dyn Provider>,
    pub(crate) tools: ToolRegistry,
    /// The harness settings.
    pub(crate) profile: Profile,
    /// Identifier of this session, passed to hooks.
    session_id: String,
    /// The profile's system prompt: its file or the built-in one, plus `append`.
    system_prompt: String,
    /// The content of `AGENTS.md`, if the profile loads it and it exists.
    project_instructions: Option<String>,
    /// What `session_start` hooks printed.
    session_context: Vec<String>,
    /// False until the `session_start` hooks have run.
    session_started: bool,
    messages: Vec<Message>,
    /// What tools share: the workspace and their session state.
    pub(crate) context: ToolContext,
    /// Calls the user approved "for this session" (see
    /// [`crate::permission::session_key`]).
    pub(crate) session_grants: HashSet<String>,
}

/// What the `on_finish` hooks decided.
enum FinishDecision {
    Finish,
    /// Carry on, after telling the model this.
    SendBack(String),
    Cancelled,
}

impl Agent {
    /// An agent with an empty conversation, set up as `profile` says and
    /// working in `workspace`.
    pub fn new(
        provider: Box<dyn Provider>,
        profile: Profile,
        workspace: Workspace,
        session_id: String,
    ) -> Result<Self, AgentError> {
        let mut system_prompt = if profile.prompt.system_file.is_empty() {
            DEFAULT_SYSTEM_PROMPT.to_string()
        } else {
            let path = workspace.root().join(&profile.prompt.system_file);
            std::fs::read_to_string(&path).map_err(|source| AgentError::PromptFile {
                what: "the system prompt file",
                path,
                source,
            })?
        };
        if !profile.prompt.append.is_empty() {
            system_prompt.push_str("\n\n");
            system_prompt.push_str(&profile.prompt.append);
        }

        let agents_md = workspace.root().join("AGENTS.md");
        let project_instructions = if profile.prompt.load_agents_md {
            match std::fs::read_to_string(&agents_md) {
                Ok(text) => Some(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(source) => {
                    return Err(AgentError::PromptFile {
                        what: "the project instructions",
                        path: agents_md,
                        source,
                    });
                }
            }
        } else {
            None
        };

        let context = ToolContext::new(
            workspace,
            profile.tools.shell.clone(),
            profile.context.tool_output_max_bytes,
        );
        Ok(Self {
            provider,
            tools: crate::tools::from_profile(&profile.tools),
            profile,
            session_id,
            system_prompt,
            project_instructions,
            session_context: Vec::new(),
            session_started: false,
            messages: Vec::new(),
            context,
            session_grants: HashSet::new(),
        })
    }

    /// Adds a tool beyond those the profile defines. For tests and for
    /// programs that embed the agent.
    pub fn register_tool(&mut self, tool: Box<dyn Tool>) {
        self.tools.register(tool);
    }

    /// The profile the agent was set up with.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// What tools share: the workspace, the task list, and the files seen.
    pub fn context(&self) -> &ToolContext {
        &self.context
    }

    /// The conversation so far.
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// The input every hook gets, before the fields of a tool hook are set.
    pub(crate) fn hook_input(&self, event: HookPoint) -> HookInput<'_> {
        HookInput {
            event,
            session_id: &self.session_id,
            workspace: self.context.workspace.root(),
            profile: &self.profile.name,
            tool_name: None,
            tool_input: None,
            tool_result: None,
        }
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
        if !self.session_started {
            self.session_started = true;
            self.run_session_start_hooks(frontend, cancel).await;
        }
        self.messages.push(Message::user_text(input));
        let outcome = self.run_turns(frontend, cancel).await;
        frontend.on_event(&AgentEvent::RunFinished {
            outcome: outcome.clone(),
        });
        outcome
    }

    /// Runs the `session_start` hooks. What a hook prints on exit 0 becomes
    /// part of the system prompt. Any other exit is reported and ignored.
    async fn run_session_start_hooks(&mut self, frontend: &mut dyn Frontend, cancel: &CancelToken) {
        for hook in &self.profile.hooks.session_start {
            let input = self.hook_input(HookPoint::SessionStart);
            let Some(run) = hooks::run(hook, &input, cancel).await else {
                return;
            };
            frontend.on_event(&run.event(HookPoint::SessionStart, hook));
            if run.exit == HookExit::Passed && !run.stdout.trim().is_empty() {
                self.session_context.push(run.stdout.trim().to_string());
            }
        }
    }

    async fn run_turns(&mut self, frontend: &mut dyn Frontend, cancel: &CancelToken) -> Outcome {
        let limits = self.profile.loop_settings.clone();
        let mut turn = 0;
        let mut finish_retries = 0;
        loop {
            if cancel.is_cancelled() {
                return Outcome::Cancelled;
            }
            if turn == limits.max_turns {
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

            // Every tool request gets a result, even after a cancellation or
            // past the per-turn limit, so the conversation never holds a
            // request without its result.
            let mut results = Vec::new();
            for (index, call) in calls.iter().enumerate() {
                frontend.on_event(&AgentEvent::ToolStarted {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    input: call.input.clone(),
                });
                let (status, output) = if index < limits.max_tool_calls_per_turn as usize {
                    self.handle_tool_call(call, frontend, cancel).await
                } else {
                    let message = format!(
                        "This call was not run: one reply may ask for at most {} tool calls. \
                         Ask for it again in your next reply.",
                        limits.max_tool_calls_per_turn
                    );
                    (ToolStatus::Invalid, ToolOutput::error(message))
                };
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
            let model_stopped = results.is_empty();
            if !model_stopped {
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
            if !model_stopped {
                continue;
            }

            // The model stopped without asking for tools. `on_finish` hooks
            // may send it back to work, up to a limit.
            match self.run_finish_hooks(frontend, cancel).await {
                FinishDecision::Finish => return Outcome::Finished,
                FinishDecision::Cancelled => return Outcome::Cancelled,
                FinishDecision::SendBack(_) if finish_retries == limits.max_finish_retries => {
                    frontend.on_event(&AgentEvent::Warning {
                        message: format!(
                            "An on_finish hook still objects after sending the agent back {} \
                             times (max_finish_retries). Finishing anyway.",
                            limits.max_finish_retries
                        ),
                    });
                    return Outcome::Finished;
                }
                FinishDecision::SendBack(message) => {
                    finish_retries += 1;
                    self.messages.push(Message::user_text(message));
                }
            }
        }
    }

    /// Runs the `on_finish` hooks in order. The first one that exits with
    /// code 2 sends the agent back; a hook that fails is reported and
    /// otherwise ignored.
    async fn run_finish_hooks(
        &self,
        frontend: &mut dyn Frontend,
        cancel: &CancelToken,
    ) -> FinishDecision {
        for hook in &self.profile.hooks.on_finish {
            let input = self.hook_input(HookPoint::OnFinish);
            let Some(run) = hooks::run(hook, &input, cancel).await else {
                return FinishDecision::Cancelled;
            };
            frontend.on_event(&run.event(HookPoint::OnFinish, hook));
            if run.exit == HookExit::Refused {
                return FinishDecision::SendBack(format!(
                    "An on_finish hook says the work is not finished:\n{}",
                    run.stderr.trim()
                ));
            }
        }
        FinishDecision::Finish
    }

    /// The whole system prompt: the profile's prompt, the environment block,
    /// the project's instructions, and what `session_start` hooks printed.
    fn system_prompt(&self) -> String {
        let mut prompt = self.system_prompt.clone();
        prompt.push_str("\n\n");
        prompt.push_str(&environment_block(
            &self.context.workspace,
            self.context.shell_program,
        ));
        if let Some(instructions) = &self.project_instructions {
            prompt.push_str("\n\n# Project instructions (from AGENTS.md)\n");
            prompt.push_str(instructions.trim());
        }
        for context in &self.session_context {
            prompt.push_str("\n\n# Session context (from a session_start hook)\n");
            prompt.push_str(context);
        }
        prompt
    }

    /// Makes one model call and collects the reply, forwarding text to the
    /// front end as it arrives. `Err` holds the outcome that ends the run.
    async fn stream_reply(
        &self,
        frontend: &mut dyn Frontend,
        cancel: &CancelToken,
    ) -> Result<Reply, Outcome> {
        let mut stream = self.provider.stream(ModelRequest {
            system: self.system_prompt(),
            messages: self.messages.clone(),
            tools: self.tools.definitions(),
            settings: ModelSettings {
                model: self.profile.model.model.clone(),
                max_output_tokens: self.profile.model.max_output_tokens,
            },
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
    use crate::profile::Profile;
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

    /// An agent with the default profile, in a temporary workspace.
    fn agent(replies: Vec<Vec<ModelEvent>>) -> (Agent, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();
        let provider = Canned::new(replies);
        let agent = Agent::new(provider, Profile::default(), workspace, "test".into()).unwrap();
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

    #[tokio::test]
    async fn tool_calls_past_the_per_turn_limit_are_not_run() {
        let call = |id: &str| {
            vec![
                ModelEvent::ToolUseStart {
                    id: id.to_string(),
                    name: "no_such_tool".to_string(),
                },
                ModelEvent::ToolUseEnd { id: id.to_string() },
            ]
        };
        let mut first_reply = [call("a"), call("b"), call("c")].concat();
        first_reply.push(ModelEvent::Stop(StopReason::ToolUse));
        let (mut agent, _dir) = agent(vec![
            first_reply,
            vec![ModelEvent::Stop(StopReason::EndTurn)],
        ]);
        agent.profile.loop_settings.max_tool_calls_per_turn = 2;

        let mut frontend = Recorder::default();
        agent.run("go", &mut frontend, &CancelToken::new()).await;

        // All three requests have a result, and only the third was cut off.
        let results: Vec<&str> = agent.messages()[2]
            .content
            .iter()
            .map(|block| match block {
                ContentBlock::ToolResult { content, .. } => content.as_str(),
                other => panic!("expected a tool result, got {other:?}"),
            })
            .collect();
        assert_eq!(results.len(), 3);
        assert!(results[0].starts_with("There is no tool named"));
        assert!(results[1].starts_with("There is no tool named"));
        assert!(results[2].starts_with("This call was not run: one reply may ask for at most 2"));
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
