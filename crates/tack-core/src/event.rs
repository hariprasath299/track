//! What a front end sees: the events of a run, and how a run can end.
//!
//! This module exists because the core knows nothing about terminals. It
//! reports everything through [`AgentEvent`] values handed to a [`Frontend`].
//! The TUI, headless mode, and the tests are three implementations.

use serde::Serialize;
use serde_json::Value;

use crate::model::{StopReason, Usage};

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
    /// A tool call was handled. `content` is what the model will be told.
    ToolFinished {
        /// Identifier of the call.
        id: String,
        /// Name of the tool.
        name: String,
        /// The tool's output, or the reason it did not run.
        content: String,
        /// True when the content describes a failure.
        is_error: bool,
    },
    /// One model call and the tools it asked for are done.
    TurnFinished {
        /// Number of this turn within the run, starting at 1.
        turn: u32,
        /// Why the model stopped writing.
        stop_reason: StopReason,
        /// Token counts, if the provider reported them.
        usage: Option<Usage>,
    },
    /// The run is over. Always the last event of a run.
    RunFinished {
        /// How it ended.
        #[serde(flatten)]
        outcome: Outcome,
    },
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

/// The receiving side of a run: whatever shows the agent's work to a person
/// or records it.
pub trait Frontend: Send {
    /// Called for every event, in order.
    fn on_event(&mut self, event: &AgentEvent);
}
