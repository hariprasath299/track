//! What a tool is, and the set of tools an agent has.
//!
//! This module exists so the loop can treat every tool alike: built-in tools,
//! custom tools from a profile, and test tools all implement [`Tool`]. How a
//! call is checked and run is in [`crate::pipeline`].

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::model::ToolDefinition;

/// A boxed future, so an async method can be called through `dyn Tool`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a tool call produced. This becomes the tool result the model reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    /// The output, or a description of what went wrong.
    pub content: String,
    /// True when the content describes a failure.
    pub is_error: bool,
}

impl ToolOutput {
    /// A successful result.
    pub fn ok(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
        }
    }

    /// A failed result. The content should tell the model what to do next.
    pub fn error(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
        }
    }
}

/// Something the model can ask the agent to do.
pub trait Tool: Send + Sync {
    /// The name the model calls the tool by.
    fn name(&self) -> &str;

    /// What the tool does and when to use it, written for the model.
    fn description(&self) -> &str;

    /// JSON schema of the input. Input is checked against it before `run`.
    fn input_schema(&self) -> Value;

    /// Runs the tool. `input` has already passed the schema. A failure is
    /// returned as [`ToolOutput::error`], never as a panic. The future may be
    /// dropped before it finishes if the user cancels.
    fn run(&self, input: Value) -> BoxFuture<'_, ToolOutput>;
}

/// The tools available to an agent, in the order they were added.
#[derive(Default)]
pub struct ToolRegistry {
    tools: Vec<Box<dyn Tool>>,
}

impl ToolRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a tool. If two tools share a name, the first one added is used.
    pub fn register(&mut self, tool: Box<dyn Tool>) {
        self.tools.push(tool);
    }

    /// Finds a tool by name.
    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.tools
            .iter()
            .find(|tool| tool.name() == name)
            .map(|tool| &**tool)
    }

    /// The names of all tools.
    pub fn names(&self) -> Vec<&str> {
        self.tools.iter().map(|tool| tool.name()).collect()
    }

    /// The tools as described to the model.
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.tools
            .iter()
            .map(|tool| ToolDefinition {
                name: tool.name().to_string(),
                description: tool.description().to_string(),
                input_schema: tool.input_schema(),
            })
            .collect()
    }
}
