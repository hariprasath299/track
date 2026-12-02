//! What a tool is, and the set of tools an agent has.
//!
//! This module exists so the loop can treat every tool alike: built-in tools,
//! custom tools from a profile, and test tools all implement [`Tool`]. How a
//! call is checked and run is in [`crate::pipeline`].

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use serde_json::Value;

use crate::model::ToolDefinition;
use crate::secrets::Secrets;
use crate::tools::shell::ShellSettings;
use crate::tools::todo::TodoItem;
use crate::workspace::Workspace;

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

/// `Ok` is a successful result and `Err` a failed one. Tools are written as
/// functions returning this, so they can use `?`.
impl From<Result<String, String>> for ToolOutput {
    fn from(result: Result<String, String>) -> Self {
        match result {
            Ok(content) => Self::ok(content),
            Err(content) => Self::error(content),
        }
    }
}

/// What tools share during a session: where they work, their settings, and
/// the state that outlives one call. The agent owns it and lends it to one
/// tool at a time, so tools need no locks.
#[derive(Debug)]
pub struct ToolContext {
    /// The folder file tools are confined to.
    pub workspace: Workspace,
    /// Settings of the shell tool.
    pub shell: ShellSettings,
    /// The program the shell tool runs, with `auto` settled for this machine.
    pub shell_program: &'static str,
    /// The size limit for one tool's output.
    pub max_output_bytes: usize,
    /// Files the model has seen in this session, with a hash of the content
    /// it saw. `edit` refuses a file that is missing here or whose content on
    /// disk no longer matches.
    pub files_seen: HashMap<PathBuf, u64>,
    /// The task list, as last set by the `todo` tool.
    pub todos: Vec<TodoItem>,
    /// API keys to keep out of commands and out of tool results.
    pub secrets: Secrets,
}

impl ToolContext {
    /// A context for a new session.
    pub fn new(workspace: Workspace, shell: ShellSettings, max_output_bytes: usize) -> Self {
        Self {
            workspace,
            shell_program: shell.shell.program(),
            shell,
            max_output_bytes,
            files_seen: HashMap::new(),
            todos: Vec::new(),
            secrets: Secrets::default(),
        }
    }
}

/// What a tool call changes outside the conversation. The pipeline uses it
/// to take undo checkpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effects {
    /// Nothing: the tool only looks.
    None,
    /// One file in the workspace, given as the model wrote its path.
    File(String),
    /// Something tack cannot track or undo, such as whatever a command does.
    Untracked,
}

/// Something the model can ask the agent to do.
pub trait Tool: Send + Sync {
    /// The name the model calls the tool by.
    fn name(&self) -> &str;

    /// What the tool does and when to use it, written for the model.
    fn description(&self) -> &str;

    /// JSON schema of the input. Input is checked against it before `run`.
    fn input_schema(&self) -> Value;

    /// What a call with this input would change. The default is nothing.
    fn effects(&self, _input: &Value) -> Effects {
        Effects::None
    }

    /// Runs the tool. `input` has already passed the schema. A failure is
    /// returned as [`ToolOutput::error`], never as a panic. The future may be
    /// dropped before it finishes if the user cancels.
    fn run<'a>(&'a self, input: Value, context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput>;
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
