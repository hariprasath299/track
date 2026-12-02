//! What a front end sees: the events of a run, and how a run can end.
//!
//! This module exists because the core knows nothing about terminals. It
//! reports everything through [`AgentEvent`] values handed to a [`Frontend`].
//! The TUI, headless mode, and the tests are three implementations.

use serde::Serialize;
use serde_json::Value;

use crate::hooks::{HookExit, HookPoint};
use crate::metrics::RunMetrics;
use crate::model::{StopReason, Usage};
use crate::tool::BoxFuture;
use crate::tools::todo::TodoItem;

/// Something that happened during a run, for a front end to render or log.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    /// The model wrote more text.
    TextDelta {
        /// The new text.
        text: String,
    },
    /// A tool call is about to be handled.
    ToolStarted {
        /// Identifier of the call.
        id: String,
        /// Name of the tool.
        name: String,
        /// The input the model gave.
        input: Value,
    },
    /// A tool call needs the user's approval. The front end is asked through
    /// [`Frontend::ask_permission`] straight after this event.
    PermissionRequested {
        /// Identifier of the call.
        id: String,
        /// Name of the tool.
        name: String,
        /// The input the model gave.
        input: Value,
    },
    /// A tool call was handled. `content` is what the model will be told.
    ToolFinished {
        /// Identifier of the call.
        id: String,
        /// Name of the tool.
        name: String,
        /// How far through the pipeline the call got.
        status: ToolStatus,
        /// The tool's output, or the reason it did not run.
        content: String,
        /// True when the content describes a failure.
        is_error: bool,
    },
    /// A hook ran. An `exit` other than `passed` is worth showing the user.
    HookRan {
        /// Which of the four hook points.
        point: HookPoint,
        /// The hook's command line.
        command: String,
        /// How the hook answered.
        exit: HookExit,
        /// For `refused`, what the hook wrote to standard error. For
        /// `failed`, what went wrong. Otherwise empty.
        message: String,
    },
    /// Older turns were replaced by a summary to make room in the context.
    Compacted {
        /// How many messages the summary replaced.
        messages_replaced: usize,
        /// The estimated size of the context before, in tokens.
        tokens_before: u64,
        /// The estimated size after.
        tokens_after: u64,
    },
    /// Something the user should know that is not an error.
    Warning {
        /// The warning.
        message: String,
    },
    /// The task list was replaced (by the `todo` tool).
    TodosChanged {
        /// The new list.
        todos: Vec<TodoItem>,
    },
    /// One model call and the tools it asked for are done.
    TurnFinished {
        /// Number of this turn within the run, starting at 1.
        turn: u32,
        /// Why the model stopped writing.
        stop_reason: StopReason,
        /// Token counts, if the provider reported them.
        usage: Option<Usage>,
        /// The estimated size of the context now, in tokens.
        context_tokens: u64,
    },
    /// The run is over. Always the last event of a run.
    RunFinished {
        /// How it ended.
        #[serde(flatten)]
        outcome: Outcome,
        /// The run in numbers.
        metrics: RunMetrics,
    },
}

/// How far a tool call got through the pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    /// The tool ran. Whether it succeeded is in `is_error`.
    Ran,
    /// The call named an unknown tool or its input was invalid.
    Invalid,
    /// A permission rule or the user refused the call.
    Denied,
    /// A `pre_tool` hook blocked the call.
    Blocked,
    /// The user cancelled before the tool finished.
    Cancelled,
}

/// How a run ended. Each variant is a distinct headless exit code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// The model stopped without asking for tools.
    Finished,
    /// The run used all of its allowed turns while the model still wanted more.
    MaxTurns,
    /// Something failed that the run could not recover from.
    Error {
        /// What failed, for the user.
        message: String,
    },
    /// The user cancelled.
    Cancelled,
}

impl Outcome {
    /// The name used in JSON output and in scenario files.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::MaxTurns => "max_turns",
            Self::Error { .. } => "error",
            Self::Cancelled => "cancelled",
        }
    }

    /// The exit code of `tack run` for this outcome.
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Finished => 0,
            Self::Error { .. } => 1,
            Self::MaxTurns => 2,
            Self::Cancelled => 3,
        }
    }
}

/// A tool call waiting for the user's approval.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionRequest {
    /// Name of the tool.
    pub tool: String,
    /// The input the model gave: for example the command to run, or the path
    /// and text of an edit.
    pub input: Value,
}

/// The user's answer to a [`PermissionRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionReply {
    /// Run this call.
    AllowOnce,
    /// Run this call, and do not ask again in this session for the same tool
    /// (for the shell, the same command).
    AllowSession,
    /// Do not run it.
    Deny,
}

/// The receiving side of a run: whatever shows the agent's work to a person
/// or records it.
pub trait Frontend: Send {
    /// Called for every event, in order.
    fn on_event(&mut self, event: &AgentEvent);

    /// Asks whether a tool call may run. A front end with nobody to ask, such
    /// as headless mode, answers [`PermissionReply::Deny`].
    fn ask_permission<'a>(
        &'a mut self,
        request: &'a PermissionRequest,
    ) -> BoxFuture<'a, PermissionReply>;
}
