//! What the core sends to a model and what comes back.
//!
//! This module exists to define the boundary between the loop and a provider:
//! a [`ModelRequest`] goes in, a stream of [`ModelEvent`] values comes out.
//! The core contains no provider HTTP. Implementations of [`Provider`] live in
//! `tack-providers`.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::message::Message;

/// A tool as described to the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    /// Name the model uses to call the tool.
    pub name: String,
    /// What the tool does, written for the model.
    pub description: String,
    /// JSON schema of the tool's input.
    pub input_schema: Value,
}

/// Settings that select and limit the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelSettings {
    /// Model identifier. Empty for the scripted provider.
    pub model: String,
    /// Upper limit on tokens in one reply.
    pub max_output_tokens: u32,
}

impl Default for ModelSettings {
    fn default() -> Self {
        Self {
            model: String::new(),
            max_output_tokens: 8192,
        }
    }
}

/// Everything a provider needs for one model call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRequest {
    /// The system prompt.
    pub system: String,
    /// The conversation so far.
    pub messages: Vec<Message>,
    /// The tools the model may call.
    pub tools: Vec<ToolDefinition>,
    /// Which model, and its limits.
    pub settings: ModelSettings,
}

/// Token counts reported by a provider for one reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Usage {
    /// Tokens the model read.
    pub input_tokens: u64,
    /// Tokens the model wrote.
    pub output_tokens: u64,
}

/// Why the model stopped writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The model finished what it wanted to say.
    EndTurn,
    /// The model is waiting for tool results.
    ToolUse,
    /// The reply hit the output token limit and may be incomplete.
    MaxTokens,
    /// The model, or a filter in front of it, declined to answer.
    Refusal,
}

/// A failed model call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderError {
    /// What went wrong, for the user.
    pub message: String,
    /// True if the same call might work if made again: the service was
    /// busy, the rate limit was hit, the connection dropped.
    pub transient: bool,
    /// How long the provider asked to wait before trying again.
    pub retry_after: Option<Duration>,
}

impl ProviderError {
    /// An error that trying again will not fix.
    pub fn fatal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            transient: false,
            retry_after: None,
        }
    }

    /// An error that may go away if the call is made again.
    pub fn transient(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            transient: true,
            retry_after: None,
        }
    }
}

/// One item in the stream of a model's reply.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelEvent {
    /// More text.
    TextDelta(String),
    /// The model began a tool call.
    ToolUseStart {
        /// Identifier of the call.
        id: String,
        /// Name of the tool.
        name: String,
    },
    /// More of a tool call's input, as a fragment of JSON text.
    ToolInputDelta {
        /// Which call the fragment belongs to.
        id: String,
        /// The fragment. Fragments concatenate to the full JSON input.
        json: String,
    },
    /// A tool call's input is complete.
    ToolUseEnd {
        /// Identifier of the call.
        id: String,
    },
    /// Token counts for this reply. If sent more than once, the last one wins,
    /// so a provider must send totals, not increments.
    Usage(Usage),
    /// The reply is complete. Always the last event of a successful reply.
    Stop(StopReason),
    /// A block the provider wants back unchanged when the conversation is
    /// sent again (see `ContentBlock::Opaque`). It keeps its place among the
    /// text and the tool calls.
    Opaque {
        /// The provider the block belongs to.
        provider: String,
        /// The block as the provider sent it.
        data: Value,
    },
    /// The call failed. Always the last event of a failed reply.
    Error(ProviderError),
}

/// The stream of one reply. It ends after `Stop` or `Error`. Dropping the
/// receiver tells the provider to abandon the call.
pub type ModelStream = mpsc::Receiver<ModelEvent>;

/// A source of model replies.
///
/// The method is not `async`: it starts the call and returns at once, and the
/// reply then arrives through the returned channel. This keeps the trait
/// usable as `dyn Provider` without extra crates (see `DECISIONS.md`).
/// Implementations may spawn a tokio task, so call it from inside a runtime.
pub trait Provider: Send + Sync {
    /// Starts one model call and returns the stream of its reply.
    fn stream(&self, request: ModelRequest) -> ModelStream;
}
