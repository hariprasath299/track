//! Everything the screen shows, as plain data.
//!
//! This module exists because the interface is built in three separate
//! steps: events change the state ([`crate::update`]), and the screen is
//! drawn from the state alone ([`crate::view`]). Nothing here does any I/O,
//! so a test can build any state it likes and look at the result.

use serde_json::Value;
use tack_core::event::{PermissionRequest, ToolStatus};
use tack_core::tools::todo::TodoItem;

/// The whole state of the interface.
#[derive(Debug, Clone, Default)]
pub struct AppState {
    /// The transcript, oldest first.
    pub items: Vec<Item>,
    /// The text being typed.
    pub input: InputLine,
    /// Earlier inputs, oldest first, for the up and down arrows.
    pub history: Vec<String>,
    /// Which history entry is shown in the input, if any.
    pub history_at: Option<usize>,
    /// The facts in the status bar.
    pub status: Status,
    /// The agent's task list.
    pub todos: Vec<TodoItem>,
    /// Whether the task list panel is shown.
    pub show_todos: bool,
    /// Whether tool cards show their output.
    pub expand_tools: bool,
    /// A question that must be answered before anything else.
    pub dialog: Option<Dialog>,
    /// True while the agent is working.
    pub running: bool,
    /// True after one Ctrl+C: the next one quits.
    pub quit_armed: bool,
    /// How many lines the transcript is scrolled up from its end.
    pub scroll: usize,
    /// Set when the user has asked to leave.
    pub should_quit: bool,
}

/// One entry in the transcript.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// Something the user sent.
    User(String),
    /// Text from the model. Grows while it streams.
    Assistant(String),
    /// A tool call.
    Tool(ToolCard),
    /// A message from tack itself: a warning, or the answer to a command.
    Notice(String),
}

/// A tool call as shown in the transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCard {
    /// Identifier of the call, to match its result to it.
    pub id: String,
    /// Name of the tool.
    pub name: String,
    /// The input the model gave.
    pub input: Value,
    /// `None` while the tool is running.
    pub result: Option<ToolResult>,
}

/// How a tool call ended.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    /// How far through the pipeline the call got.
    pub status: ToolStatus,
    /// True when the content describes a failure.
    pub is_error: bool,
    /// What the model was told.
    pub content: String,
}

/// A question shown over the transcript.
#[derive(Debug, Clone, PartialEq)]
pub enum Dialog {
    /// A tool call needs approval.
    Permission(PermissionRequest),
    /// The project defines commands and has not been trusted. Each entry
    /// describes one hook or custom tool.
    Trust(Vec<String>),
}

/// The facts in the status bar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// Name of the active profile.
    pub profile: String,
    /// The provider and model.
    pub model: String,
    /// The workspace folder.
    pub workspace: String,
    /// The estimated size of the context, in tokens.
    pub context_tokens: u64,
    /// The size at which the context is compacted.
    pub context_limit: u64,
    /// Input tokens reported by the provider in this session.
    pub input_tokens: u64,
    /// Output tokens reported by the provider in this session.
    pub output_tokens: u64,
}

/// The input box: its text and where the cursor is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputLine {
    /// The text. May hold several lines.
    pub text: String,
    /// The cursor, as a byte position in `text`, always between characters.
    pub cursor: usize,
}

impl InputLine {
    /// Inserts a character at the cursor.
    pub fn insert(&mut self, character: char) {
        self.text.insert(self.cursor, character);
        self.cursor += character.len_utf8();
    }

    /// Removes the character before the cursor.
    pub fn backspace(&mut self) {
        if let Some(previous) = self.text[..self.cursor].chars().next_back() {
            self.cursor -= previous.len_utf8();
            self.text.remove(self.cursor);
        }
    }

    /// Removes the character at the cursor.
    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    /// Moves the cursor one character left.
    pub fn left(&mut self) {
        if let Some(previous) = self.text[..self.cursor].chars().next_back() {
            self.cursor -= previous.len_utf8();
        }
    }

    /// Moves the cursor one character right.
    pub fn right(&mut self) {
        if let Some(next) = self.text[self.cursor..].chars().next() {
            self.cursor += next.len_utf8();
        }
    }

    /// Replaces the text and puts the cursor at its end.
    pub fn set(&mut self, text: &str) {
        self.text = text.to_string();
        self.cursor = self.text.len();
    }

    /// Empties the input and returns what it held.
    pub fn take(&mut self) -> String {
        self.cursor = 0;
        std::mem::take(&mut self.text)
    }
}
