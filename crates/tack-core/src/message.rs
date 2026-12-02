//! The one internal conversation format.
//!
//! Every provider has its own wire format. Rather than let those leak into the
//! loop, the core speaks only this format and each provider adapter translates
//! to and from it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The person, or tool results being returned to the model.
    User,
    /// The model.
    Assistant,
}

/// One entry in the conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Who wrote it.
    pub role: Role,
    /// What it contains, in order.
    pub content: Vec<ContentBlock>,
}

impl Message {
    /// A user message holding plain text.
    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: vec![ContentBlock::Text { text: text.into() }],
        }
    }
}

/// One piece of a message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    /// Plain text.
    Text {
        /// The text.
        text: String,
    },
    /// The model asking for a tool to be run. Appears in assistant messages.
    ToolUse {
        /// Identifier chosen by the provider; the result refers back to it.
        id: String,
        /// Name of the tool.
        name: String,
        /// The tool's input, as JSON.
        input: Value,
    },
    /// The outcome of a tool call. Appears in user messages.
    ToolResult {
        /// The `id` of the `ToolUse` this answers.
        tool_use_id: String,
        /// What the tool produced, or why it did not run.
        content: String,
        /// True when the content describes a failure.
        is_error: bool,
    },
}
