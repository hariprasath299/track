//! The agent loop: call the model, run the tools it asks for, repeat.
//!
//! This module exists to hold the one loop that every front end drives. An
//! [`Agent`] owns the conversation. [`Agent::run`] takes one user input and
//! works until the model stops asking for tools, a limit is reached, something
//! fails, or the user cancels.
//!
//! A *turn* is one model call plus the tools that reply asked for.
//!
//! The conversation is only ever added to, and the system prompt is fixed
//! once a session has started. Some providers tie parts of a reply to the
//! exact conversation that produced it and reject a replay in which earlier
//! text has changed, and an unchanged beginning is also what lets a provider
//! reuse its cache. The three places that do rewrite history (compaction,
//! switching profile, resuming a session) drop those tied parts first.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use thiserror::Error;

use crate::cancel::CancelToken;
use crate::context;
use crate::environment::environment_block;
use crate::event::{AgentEvent, Frontend, Outcome, PermissionReply, PermissionRequest, ToolStatus};
use crate::hooks::{self, HookExit, HookInput, HookPoint};
use crate::message::{ContentBlock, Message, Role};
use crate::metrics::RunMetrics;
use crate::model::{
    ModelEvent, ModelRequest, ModelSettings, Provider, ProviderError, StopReason, Usage,
};
use crate::pipeline::ToolCall;
use crate::profile::{Profile, trust};
use crate::secrets::Secrets;
use crate::session::{self, Entry, Restored};
use crate::tool::{BoxFuture, Tool, ToolContext, ToolOutput, ToolRegistry};
use crate::tools::todo::{self, TodoItem};
use crate::undo::{UndoReport, UndoStack};
use crate::workspace::Workspace;

/// The system prompt used when a profile does not supply one.
pub const DEFAULT_SYSTEM_PROMPT: &str = "You are tack, a coding agent working in the user's \
terminal. Use the tools you are given to inspect and change the project, and keep going until \
the task is done. When a tool returns an error, read it and try a corrected call.";

/// How many times a model call is tried again after a temporary failure.
const MAX_RETRIES: u32 = 4;
/// The wait before the first retry when the provider does not name one. Each
/// further retry waits twice as long.
const FIRST_RETRY_DELAY: Duration = Duration::from_secs(1);
/// The longest wait between retries, whatever the provider asks for.
const LONGEST_RETRY_DELAY: Duration = Duration::from_secs(60);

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
    /// SHA-256 of the profile, for the metrics.
    profile_hash: String,
    /// Identifier of this session, passed to hooks and written to metrics.
    session_id: String,
    /// The profile's system prompt: its file or the built-in one, plus `append`.
    system_prompt: String,
    /// The content of `AGENTS.md`, if the profile loads it and it exists.
    project_instructions: Option<String>,
    /// What `session_start` hooks printed.
    session_context: Vec<String>,
    /// False until the `session_start` hooks have run.
    session_started: bool,
    /// The whole system prompt as first sent in this session. It is built
    /// once and then reused, so that it never changes under the conversation.
    frozen_system: Option<String>,
    messages: Vec<Message>,
    /// What tools share: the workspace and their session state.
    pub(crate) context: ToolContext,
    /// Calls the user approved "for this session" (see
    /// [`crate::permission::session_key`]).
    pub(crate) session_grants: HashSet<String>,
    /// What files looked like before the agent changed them.
    pub(crate) undo: UndoStack,
    /// Where the conversation is saved as it happens, if anywhere.
    transcript: Option<session::Writer>,
    /// The task list as last written to the transcript.
    recorded_todos: Vec<TodoItem>,
    /// The provider's token counts for the latest reply, and how many
    /// messages the conversation held once that reply was added.
    last_usage: Option<(Usage, usize)>,
    /// Things to tell the user at the next opportunity.
    warnings: Vec<String>,
}

/// What the `on_finish` hooks decided.
enum FinishDecision {
    Finish,
    /// Carry on, after telling the model this.
    SendBack(String),
    Cancelled,
}

/// Why a model call produced no complete reply.
enum Failure {
    Cancelled,
    Provider {
        error: ProviderError,
        /// True if part of the reply had already arrived. Such a call is not
        /// retried: the user has seen that part.
        after_content: bool,
    },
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
        let (system_prompt, project_instructions) = prompt_parts(&profile, &workspace)?;
        let context = ToolContext::new(
            workspace,
            profile.tools.shell.clone(),
            profile.context.tool_output_max_bytes,
        );
        Ok(Self {
            provider,
            tools: crate::tools::from_profile(&profile),
            profile_hash: profile_hash(&profile),
            profile,
            session_id,
            system_prompt,
            project_instructions,
            session_context: Vec::new(),
            session_started: false,
            frozen_system: None,
            messages: Vec::new(),
            context,
            session_grants: HashSet::new(),
            undo: UndoStack::default(),
            transcript: None,
            recorded_todos: Vec::new(),
            last_usage: None,
            warnings: Vec::new(),
        })
    }

    /// Switches to another profile, keeping the conversation. This is how a
    /// user plans with the `plan` profile and then acts with `default`.
    /// Approvals given "for this session" are forgotten, because they were
    /// given under the old rules.
    pub fn set_profile(&mut self, profile: Profile) -> Result<(), AgentError> {
        let (system_prompt, project_instructions) =
            prompt_parts(&profile, &self.context.workspace)?;
        self.system_prompt = system_prompt;
        self.project_instructions = project_instructions;
        self.tools = crate::tools::from_profile(&profile);
        self.context.shell = profile.tools.shell.clone();
        self.context.shell_program = profile.tools.shell.shell.program();
        self.context.max_output_bytes = profile.context.tool_output_max_bytes;
        self.session_grants.clear();
        self.profile_hash = profile_hash(&profile);
        self.profile = profile;
        // A new system prompt and a new set of tools, and possibly another
        // model: what the old ones tied to the conversation no longer fits.
        self.frozen_system = None;
        strip_opaque_blocks(&mut self.messages);
        self.last_usage = None;
        Ok(())
    }

    /// Replaces the model provider. Used with [`set_profile`](Self::set_profile)
    /// when the new profile names another provider or model.
    pub fn set_provider(&mut self, provider: Box<dyn Provider>) {
        self.provider = provider;
    }

    /// Sets what must be kept out of everything tack writes or shows: the
    /// API keys named by the profile. See [`crate::secrets`].
    pub fn set_secrets(&mut self, secrets: Secrets) {
        self.context.secrets = secrets;
    }

    /// The identifier of this session.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// The estimated size of the context now, in tokens, and the size at
    /// which it will be compacted.
    pub fn context_usage(&self) -> (u64, u64) {
        (self.context_tokens(), self.compaction_threshold())
    }

    /// Adds a tool beyond those the profile defines. For tests and for
    /// programs that embed the agent.
    pub fn register_tool(&mut self, tool: Box<dyn Tool>) {
        self.tools.register(tool);
    }

    /// Saves the conversation to `transcript` from now on.
    pub fn record_to(&mut self, transcript: session::Writer) {
        self.transcript = Some(transcript);
    }

    /// Continues an earlier session: takes over its conversation and task
    /// list. Its warnings are shown at the start of the next run.
    pub fn restore(&mut self, restored: Restored) {
        self.messages = restored.messages;
        // The system prompt of the earlier process may have differed (the
        // date, AGENTS.md, the profile), so what was tied to it is dropped.
        strip_opaque_blocks(&mut self.messages);
        self.recorded_todos.clone_from(&restored.todos);
        self.context.todos = restored.todos;
        self.warnings.extend(restored.warnings);
        self.last_usage = None;
    }

    /// The profile the agent is set up with.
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

    /// Puts back every file the agent changed since the user's last input.
    /// Calling it again goes one input further back. Returns `None` when
    /// there is nothing to undo. The conversation is not changed, and
    /// neither is anything a shell command or custom tool did.
    pub fn undo(&mut self) -> Option<UndoReport> {
        self.undo.undo()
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
            secret_variables: &self.context.secrets.variables,
        }
    }

    /// Adds a message to the conversation and to the transcript.
    fn push_message(&mut self, message: Message) {
        self.record(&Entry::Message {
            message: message.clone(),
        });
        self.messages.push(message);
    }

    /// Writes an entry to the transcript, if there is one, with secrets
    /// removed. If writing fails, recording stops and the user is warned;
    /// the run itself carries on.
    fn record(&mut self, entry: &Entry) {
        if let Some(transcript) = &mut self.transcript
            && let Err(error) = transcript.append_redacted(entry, &self.context.secrets)
        {
            self.warnings
                .push(format!("This session is no longer being saved: {error}."));
            self.transcript = None;
        }
    }

    /// Shows the user any warnings that have built up.
    fn show_warnings(&mut self, frontend: &mut dyn Frontend) {
        for message in self.warnings.drain(..) {
            let message = self.context.secrets.redact(&message);
            frontend.on_event(&AgentEvent::Warning { message });
        }
    }

    /// Adds `input` to the conversation as a user message and runs the loop.
    ///
    /// Every step is reported to `frontend`, ending with
    /// [`AgentEvent::RunFinished`], which carries the run's metrics. The
    /// outcome is also returned.
    pub async fn run(
        &mut self,
        input: &str,
        frontend: &mut dyn Frontend,
        cancel: &CancelToken,
    ) -> Outcome {
        let started = Instant::now();
        // Everything the front end is told also passes through the metrics.
        let mut frontend = Counting {
            inner: frontend,
            metrics: RunMetrics {
                session_id: self.session_id.clone(),
                profile: self.profile.name.clone(),
                profile_hash: self.profile_hash.clone(),
                provider: self.profile.model.provider.name().to_string(),
                model: self.profile.model.model.clone(),
                ..RunMetrics::default()
            },
        };

        self.show_warnings(&mut frontend);
        if !self.session_started {
            self.session_started = true;
            self.run_session_start_hooks(&mut frontend, cancel).await;
        }
        self.undo.begin();
        self.push_message(Message::user_text(input));
        let outcome = match self.run_turns(&mut frontend, cancel).await {
            // An error message may quote what a provider or a server said.
            Outcome::Error { message } => Outcome::Error {
                message: self.context.secrets.redact(&message),
            },
            other => other,
        };
        self.show_warnings(&mut frontend);

        let Counting { inner, mut metrics } = frontend;
        metrics.wall_time_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        metrics.outcome = outcome.name().to_string();
        inner.on_event(&AgentEvent::RunFinished {
            outcome: outcome.clone(),
            metrics,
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
        // From here on the system prompt stays as it is.
        if self.frozen_system.is_none() {
            self.frozen_system = Some(self.build_system_prompt());
        }
        loop {
            self.show_warnings(frontend);
            if cancel.is_cancelled() {
                return Outcome::Cancelled;
            }
            if turn == limits.max_turns {
                return Outcome::MaxTurns;
            }
            turn += 1;

            // Make room first if the context is nearly full.
            if self.context_tokens() >= self.compaction_threshold()
                && let Err(outcome) = self.compact(frontend, cancel).await
            {
                return outcome;
            }

            let request = self.request();
            let reply = match self.reply(request, true, frontend, cancel).await {
                Ok(reply) => reply,
                Err(outcome) => return outcome,
            };
            let (content, calls) = split_reply(reply.blocks);
            if !content.is_empty() {
                self.push_message(Message {
                    role: Role::Assistant,
                    content,
                });
            }
            self.last_usage = reply.usage.map(|usage| (usage, self.messages.len()));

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
                self.push_message(Message {
                    role: Role::User,
                    content: results,
                });
            }
            if self.context.todos != self.recorded_todos {
                self.recorded_todos.clone_from(&self.context.todos);
                let todos = self.recorded_todos.clone();
                frontend.on_event(&AgentEvent::TodosChanged {
                    todos: todos.clone(),
                });
                self.record(&Entry::Todos { todos });
            }

            frontend.on_event(&AgentEvent::TurnFinished {
                turn,
                stop_reason: reply.stop_reason,
                usage: reply.usage,
                context_tokens: self.context_tokens(),
            });
            if reply.stop_reason == StopReason::Refusal {
                return Outcome::Error {
                    message: "The model declined to continue with this request. Rephrase it, \
                              or start a new session."
                        .to_string(),
                };
            }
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
                    self.push_message(Message::user_text(message));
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

    /// The system prompt of this session. Once the first request has been
    /// made it is fixed; before that it is what would be sent.
    fn system_prompt(&self) -> String {
        self.frozen_system
            .clone()
            .unwrap_or_else(|| self.build_system_prompt())
    }

    /// Puts the system prompt together: the profile's prompt, the
    /// environment block, the project's instructions, and what
    /// `session_start` hooks printed. None of it is part of the
    /// conversation, so compaction never drops it.
    fn build_system_prompt(&self) -> String {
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

    fn model_settings(&self) -> ModelSettings {
        ModelSettings {
            model: self.profile.model.model.clone(),
            max_output_tokens: self.profile.model.max_output_tokens,
        }
    }

    /// The request for the next turn.
    fn request(&self) -> ModelRequest {
        ModelRequest {
            system: self.system_prompt(),
            messages: self.messages.clone(),
            tools: self.tools.definitions(),
            settings: self.model_settings(),
        }
    }

    /// An estimate of how many tokens the next request will hold.
    ///
    /// Before the provider has reported anything, this is one token per four
    /// characters of the system prompt and the conversation. Once a reply
    /// has come with real counts, it is those counts (what the model read
    /// plus what it wrote) plus an estimate for the messages added since.
    fn context_tokens(&self) -> u64 {
        let chars = |messages: &[Message]| messages.iter().map(context::message_chars).sum();
        match self.last_usage {
            Some((usage, counted)) if counted <= self.messages.len() => {
                usage.input_tokens
                    + usage.output_tokens
                    + context::estimate_tokens(chars(&self.messages[counted..]))
            }
            _ => context::estimate_tokens(self.system_prompt().len() + chars(&self.messages)),
        }
    }

    /// The estimate at which the conversation is compacted.
    fn compaction_threshold(&self) -> u64 {
        let settings = &self.profile.context;
        // Token counts are far below the range where f64 loses whole numbers.
        (settings.window_tokens as f64 * settings.compact_at) as u64
    }

    /// Replaces all but the most recent turns with a summary written by the
    /// model. Returns `Ok(false)` if there was nothing old enough to
    /// summarise. `Err` holds the outcome that ends the run: the summary
    /// call failed, or the user cancelled.
    pub async fn compact(
        &mut self,
        frontend: &mut dyn Frontend,
        cancel: &CancelToken,
    ) -> Result<bool, Outcome> {
        let keep = self.profile.context.keep_recent_turns as usize;
        let cut = context::split_point(&self.messages, keep);
        if cut == 0 {
            return Ok(false);
        }
        let tokens_before = self.context_tokens();

        let request = ModelRequest {
            system: context::SUMMARY_SYSTEM_PROMPT.to_string(),
            messages: vec![Message::user_text(format!(
                "Summarise this conversation:\n\n{}",
                context::render(&self.messages[..cut])
            ))],
            tools: Vec::new(),
            settings: self.model_settings(),
        };
        let reply = self
            .reply(request, false, frontend, cancel)
            .await
            .map_err(|outcome| match outcome {
                Outcome::Error { message } => Outcome::Error {
                    message: format!("The conversation could not be summarised: {message}"),
                },
                other => other,
            })?;
        let mut summary: String = reply
            .blocks
            .iter()
            .filter_map(|block| match block {
                PartialBlock::Text(text) => Some(text.as_str()),
                PartialBlock::ToolUse { .. } | PartialBlock::Opaque { .. } => None,
            })
            .collect();
        // The task list goes with the summary, so it is never lost with the
        // turns that set it.
        if !self.context.todos.is_empty() {
            summary.push_str("\n\n");
            summary.push_str(&todo::render(&self.context.todos));
        }

        self.record(&Entry::Compaction {
            replaced: cut,
            summary: summary.clone(),
        });
        self.messages
            .splice(..cut, [session::summary_message(&summary)]);
        // The kept turns now follow different text than they were written
        // after, so whatever a provider tied to the old text is dropped.
        strip_opaque_blocks(&mut self.messages);
        // The provider's counts described the conversation as it was.
        self.last_usage = None;
        frontend.on_event(&AgentEvent::Compacted {
            messages_replaced: cut,
            tokens_before,
            tokens_after: self.context_tokens(),
        });
        Ok(true)
    }

    /// Gets one complete reply from the model, trying again after temporary
    /// failures. `Err` holds the outcome that ends the run.
    ///
    /// A call is retried only if it failed before any of the reply arrived.
    /// Each retry waits as long as the provider asked, or else twice as long
    /// as the retry before it.
    async fn reply(
        &self,
        request: ModelRequest,
        show_text: bool,
        frontend: &mut dyn Frontend,
        cancel: &CancelToken,
    ) -> Result<Reply, Outcome> {
        let mut delay = FIRST_RETRY_DELAY;
        for attempt in 1.. {
            let failure = match self
                .stream_reply(request.clone(), show_text, frontend, cancel)
                .await
            {
                Ok(reply) => return Ok(reply),
                Err(failure) => failure,
            };
            let error = match failure {
                Failure::Cancelled => return Err(Outcome::Cancelled),
                Failure::Provider {
                    error,
                    after_content,
                } if !error.transient || after_content || attempt > MAX_RETRIES => {
                    return Err(Outcome::Error {
                        message: error.message,
                    });
                }
                Failure::Provider { error, .. } => error,
            };

            let wait = error.retry_after.unwrap_or(delay).min(LONGEST_RETRY_DELAY);
            delay = (delay * 2).min(LONGEST_RETRY_DELAY);
            frontend.on_event(&AgentEvent::Warning {
                message: self.context.secrets.redact(&format!(
                    "{} Trying again in {} (retry {attempt} of {MAX_RETRIES}).",
                    error.message,
                    describe_wait(wait)
                )),
            });
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(Outcome::Cancelled),
                () = tokio::time::sleep(wait) => {}
            }
        }
        // The loop above only ends by returning.
        Err(Outcome::Cancelled)
    }

    /// Makes one model call and collects the reply. With `show_text`, text
    /// is forwarded to the front end as it arrives.
    async fn stream_reply(
        &self,
        request: ModelRequest,
        show_text: bool,
        frontend: &mut dyn Frontend,
        cancel: &CancelToken,
    ) -> Result<Reply, Failure> {
        let mut stream = self.provider.stream(request);
        let mut blocks: Vec<PartialBlock> = Vec::new();
        let mut usage = None;
        loop {
            let event = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(Failure::Cancelled),
                event = stream.recv() => event,
            };
            match event {
                Some(ModelEvent::TextDelta(text)) => {
                    if show_text {
                        frontend.on_event(&AgentEvent::TextDelta { text: text.clone() });
                    }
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
                Some(ModelEvent::Opaque { provider, data }) => {
                    blocks.push(PartialBlock::Opaque { provider, data });
                }
                Some(ModelEvent::Usage(reported)) => usage = Some(reported),
                Some(ModelEvent::Stop(stop_reason)) => {
                    return Ok(Reply {
                        blocks,
                        stop_reason,
                        usage,
                    });
                }
                Some(ModelEvent::Error(error)) => {
                    return Err(Failure::Provider {
                        error,
                        after_content: !blocks.is_empty(),
                    });
                }
                None => {
                    return Err(Failure::Provider {
                        error: ProviderError::transient(
                            "The model's reply ended before it was complete.",
                        ),
                        after_content: !blocks.is_empty(),
                    });
                }
            }
        }
    }
}

/// A wait in words, for a message to the user.
fn describe_wait(wait: Duration) -> String {
    match wait.as_millis() {
        millis if millis < 1000 => format!("{millis} milliseconds"),
        millis => format!("{} seconds", millis.div_ceil(1000)),
    }
}

/// Removes the blocks a provider wants replayed word for word (see
/// [`ContentBlock::Opaque`]), and any message that is empty without them.
fn strip_opaque_blocks(messages: &mut Vec<Message>) {
    for message in messages.iter_mut() {
        message
            .content
            .retain(|block| !matches!(block, ContentBlock::Opaque { .. }));
    }
    messages.retain(|message| !message.content.is_empty());
}

/// The parts of the system prompt a profile decides: its prompt (from a file
/// or built in, plus `append`), and the project's `AGENTS.md` if wanted.
fn prompt_parts(
    profile: &Profile,
    workspace: &Workspace,
) -> Result<(String, Option<String>), AgentError> {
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
    Ok((system_prompt, project_instructions))
}

/// A hash that identifies a profile's exact settings.
fn profile_hash(profile: &Profile) -> String {
    // A profile always serialises: it holds only strings, numbers, booleans,
    // and lists and tables of them.
    trust::hash(&toml::to_string(profile).unwrap_or_default())
}

/// Passes everything through to a front end, counting events on the way.
struct Counting<'a> {
    inner: &'a mut dyn Frontend,
    metrics: RunMetrics,
}

impl Frontend for Counting<'_> {
    fn on_event(&mut self, event: &AgentEvent) {
        self.metrics.observe(event);
        self.inner.on_event(event);
    }

    fn ask_permission<'a>(
        &'a mut self,
        request: &'a PermissionRequest,
    ) -> BoxFuture<'a, PermissionReply> {
        self.inner.ask_permission(request)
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
    /// A block to be sent back to the provider exactly as it came.
    Opaque {
        provider: String,
        data: Value,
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
            PartialBlock::Opaque { provider, data } => {
                content.push(ContentBlock::Opaque { provider, data });
            }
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
        match &frontend.0[..] {
            [AgentEvent::RunFinished { outcome, metrics }] => {
                assert_eq!(*outcome, Outcome::Cancelled);
                assert_eq!(metrics.outcome, "cancelled");
                assert_eq!(metrics.session_id, "test");
                assert_eq!(metrics.profile_hash.len(), 64);
            }
            other => panic!("expected only run_finished, got {other:?}"),
        }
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

    fn text_reply(text: &str, usage: Option<Usage>) -> Vec<ModelEvent> {
        let mut events = vec![ModelEvent::TextDelta(text.to_string())];
        events.extend(usage.map(ModelEvent::Usage));
        events.push(ModelEvent::Stop(StopReason::EndTurn));
        events
    }

    #[tokio::test]
    async fn the_context_estimate_prefers_reported_usage() {
        let usage = Usage {
            input_tokens: 5000,
            output_tokens: 20,
        };
        let (mut agent, _dir) = agent(vec![text_reply("hello", Some(usage))]);

        // Nothing reported yet: characters divided by four.
        agent.messages.push(Message::user_text("x".repeat(400)));
        let system = agent.system_prompt().len();
        assert_eq!(agent.context_tokens(), ((system + 400) / 4) as u64);
        agent.messages.clear();

        let mut frontend = Recorder::default();
        agent.run("hi", &mut frontend, &CancelToken::new()).await;
        // Reported: what the model read plus what it wrote.
        assert_eq!(agent.context_tokens(), 5020);
        // Plus an estimate for what has been added since.
        agent.messages.push(Message::user_text("y".repeat(400)));
        assert_eq!(agent.context_tokens(), 5120);
    }

    #[tokio::test]
    async fn manual_compaction_replaces_older_turns_and_reports_it() {
        let (mut agent, _dir) = agent(vec![
            text_reply("one", None),
            text_reply("two", None),
            text_reply("SUMMARY", None),
        ]);
        agent.profile.context.keep_recent_turns = 1;
        let mut frontend = Recorder::default();
        let cancel = CancelToken::new();
        agent.run("first", &mut frontend, &cancel).await;
        agent.run("second", &mut frontend, &cancel).await;
        assert_eq!(agent.messages().len(), 4);

        frontend.0.clear();
        assert_eq!(agent.compact(&mut frontend, &cancel).await, Ok(true));
        // user "first", reply "one", user "second" became the summary; the
        // last reply was kept.
        assert_eq!(agent.messages().len(), 2);
        assert_eq!(agent.messages()[0], session::summary_message("SUMMARY"));
        assert!(matches!(
            &frontend.0[..],
            [AgentEvent::Compacted {
                messages_replaced: 3,
                ..
            }]
        ));
        // Nothing older than the one kept turn is left to summarise.
        assert_eq!(agent.compact(&mut frontend, &cancel).await, Ok(false));
    }

    #[tokio::test]
    async fn switching_profile_changes_the_tools_and_keeps_the_conversation() {
        let (mut agent, _dir) = agent(vec![text_reply("hello", None)]);
        let mut frontend = Recorder::default();
        agent.run("hi", &mut frontend, &CancelToken::new()).await;
        assert!(agent.tools.get("shell").is_some());

        let mut reading_only = Profile {
            name: "reading".to_string(),
            ..Profile::default()
        };
        reading_only.tools.enabled = vec!["read".to_string()];
        reading_only.prompt.append = "Only read.".to_string();
        agent.set_profile(reading_only).unwrap();

        assert!(agent.tools.get("shell").is_none());
        assert!(agent.tools.get("read").is_some());
        assert!(agent.system_prompt().contains("Only read."));
        assert_eq!(agent.messages().len(), 2);
    }

    fn failure(transient: bool) -> Vec<ModelEvent> {
        vec![ModelEvent::Error(ProviderError {
            message: "The service is busy.".to_string(),
            transient,
            // A real provider asks for seconds. The test cannot wait that long.
            retry_after: Some(Duration::from_millis(1)),
        })]
    }

    fn warnings(events: &[AgentEvent]) -> Vec<&str> {
        events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::Warning { message } => Some(message.as_str()),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_temporary_failure_is_retried() {
        // Two temporary failures, then an answer.
        let (mut agent, _dir) = agent(vec![
            failure(true),
            failure(true),
            text_reply("Here now.", None),
        ]);
        let mut frontend = Recorder::default();
        let outcome = agent.run("hi", &mut frontend, &CancelToken::new()).await;
        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(
            warnings(&frontend.0),
            [
                "The service is busy. Trying again in 1 milliseconds (retry 1 of 4).",
                "The service is busy. Trying again in 1 milliseconds (retry 2 of 4).",
            ]
        );
    }

    #[tokio::test]
    async fn a_lasting_failure_is_not_retried() {
        let (mut agent, _dir) = agent(vec![failure(false), text_reply("never", None)]);
        let mut frontend = Recorder::default();
        let outcome = agent.run("hi", &mut frontend, &CancelToken::new()).await;
        assert_eq!(
            outcome,
            Outcome::Error {
                message: "The service is busy.".to_string()
            }
        );
        assert!(warnings(&frontend.0).is_empty());
    }

    #[tokio::test]
    async fn retries_stop_after_the_limit() {
        let (mut agent, _dir) = agent(vec![failure(true); 5]);
        let mut frontend = Recorder::default();
        let outcome = agent.run("hi", &mut frontend, &CancelToken::new()).await;
        assert_eq!(outcome.name(), "error");
        assert_eq!(warnings(&frontend.0).len(), 4);
    }

    #[tokio::test]
    async fn a_failure_part_way_through_a_reply_is_not_retried() {
        let mut cut_off = vec![ModelEvent::TextDelta("Half an ans".to_string())];
        cut_off.extend(failure(true));
        let (mut agent, _dir) = agent(vec![cut_off, text_reply("never", None)]);
        let mut frontend = Recorder::default();
        let outcome = agent.run("hi", &mut frontend, &CancelToken::new()).await;
        // The user has already seen half an answer. Asking again would show
        // a second one after it.
        assert_eq!(outcome.name(), "error");
        assert!(warnings(&frontend.0).is_empty());
    }

    #[tokio::test]
    async fn opaque_blocks_are_kept_in_place_until_history_is_rewritten() {
        let reasoning = json!({ "type": "thinking", "thinking": "", "signature": "abc" });
        let with_reasoning = |text: &str| {
            vec![
                ModelEvent::Opaque {
                    provider: "anthropic".to_string(),
                    data: reasoning.clone(),
                },
                ModelEvent::TextDelta(text.to_string()),
                ModelEvent::Stop(StopReason::EndTurn),
            ]
        };
        let (mut agent, _dir) = agent(vec![
            with_reasoning("one"),
            with_reasoning("two"),
            text_reply("SUMMARY", None),
        ]);
        agent.profile.context.keep_recent_turns = 1;
        let mut frontend = Recorder::default();
        let cancel = CancelToken::new();
        agent.run("first", &mut frontend, &cancel).await;
        agent.run("second", &mut frontend, &cancel).await;

        // Kept, before the text it came before.
        let opaque = ContentBlock::Opaque {
            provider: "anthropic".to_string(),
            data: reasoning.clone(),
        };
        assert_eq!(agent.messages()[1].content[0], opaque);
        assert_eq!(agent.messages()[3].content[0], opaque);

        // Compaction rewrites what came before the kept turn, so the kept
        // turn loses its opaque block and keeps its text.
        agent.compact(&mut frontend, &cancel).await.unwrap();
        assert_eq!(agent.messages().len(), 2);
        assert_eq!(
            agent.messages()[1].content,
            [ContentBlock::Text {
                text: "two".to_string()
            }]
        );
    }

    #[tokio::test]
    async fn the_system_prompt_is_fixed_once_a_session_has_started() {
        let (mut agent, dir) = agent(vec![text_reply("one", None)]);
        let mut frontend = Recorder::default();
        agent.run("hi", &mut frontend, &CancelToken::new()).await;
        let sent = agent.system_prompt();

        // Things that would change a freshly built prompt.
        std::fs::write(dir.path().join(".git"), "").unwrap();
        agent.session_context.push("late addition".to_string());
        agent.context.todos = serde_json::from_value(json!([
            { "content": "a task", "status": "pending" }
        ]))
        .unwrap();
        assert_eq!(agent.system_prompt(), sent);
        assert_ne!(agent.build_system_prompt(), sent);

        // A new profile is a new prompt.
        agent.set_profile(Profile::default()).unwrap();
        assert!(agent.system_prompt().contains("late addition"));
    }

    #[test]
    fn events_serialise_with_a_type_tag_and_a_flat_outcome() {
        let event = AgentEvent::RunFinished {
            outcome: Outcome::Error {
                message: "boom".to_string(),
            },
            metrics: RunMetrics::default(),
        };
        let json = serde_json::to_value(event).unwrap();
        assert_eq!(json["type"], "run_finished");
        assert_eq!(json["outcome"], "error");
        assert_eq!(json["message"], "boom");
        assert_eq!(json["metrics"]["turns"], 0);
    }
}
