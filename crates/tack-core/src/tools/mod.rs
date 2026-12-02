//! The built-in tools: `read`, `write`, `edit`, `glob`, `grep`, `shell`, and
//! `todo`. Also custom tools, which a profile defines as commands.
//!
//! Each tool is one file with the same shape: an `Input` struct, a `Tool`
//! implementation holding the name, the description and the schema the model
//! sees, and a function that does the work and returns `Result<String,
//! String>` (the text for the model, or the reason it failed).
//!
//! File tools read and write with blocking `std::fs` calls.
// ponytail: blocking I/O on the async thread. Fine for single files and
// modest trees. Move `glob` and `grep` to `spawn_blocking` if large
// repositories make the interface stutter.

mod custom;
mod edit;
mod glob;
mod grep;
mod read;
pub mod shell;
pub mod todo;
mod walk;
mod write;

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::profile::ToolsSection;
use crate::tool::{Tool, ToolRegistry};

/// The names of the built-in tools, in the order the model is shown them.
pub const BUILTIN_NAMES: [&str; 7] = ["read", "write", "edit", "glob", "grep", "shell", "todo"];

/// The built-in tool of this name.
fn builtin(name: &str) -> Option<Box<dyn Tool>> {
    Some(match name {
        "read" => Box::new(read::ReadTool),
        "write" => Box::new(write::WriteTool),
        "edit" => Box::new(edit::EditTool),
        "glob" => Box::new(glob::GlobTool),
        "grep" => Box::new(grep::GrepTool),
        "shell" => Box::new(shell::ShellTool),
        "todo" => Box::new(todo::TodoTool),
        _ => return None,
    })
}

/// The tools a profile gives the model: the built-in tools it enables, then
/// its custom tools. Names that are not built-in tools are skipped; profile
/// validation has already reported them.
pub fn from_profile(tools: &ToolsSection) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    for tool in tools.enabled.iter().filter_map(|name| builtin(name)) {
        registry.register(tool);
    }
    for spec in &tools.custom {
        registry.register(Box::new(custom::CustomTool::new(spec.clone())));
    }
    registry
}

/// Turns a tool's JSON input into its `Input` struct. The input has already
/// passed the tool's schema, so this fails only for what the schema check
/// does not cover, such as a negative number where a count is expected.
fn parse_input<T: DeserializeOwned>(input: Value) -> Result<T, String> {
    serde_json::from_value(input).map_err(|error| format!("Invalid input: {error}."))
}

/// A fingerprint of a file's content, used to notice that a file changed
/// after the model last saw it. It is only compared within one session.
fn content_hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod test_support {
    //! A temporary workspace for tool tests.

    use serde_json::Value;

    use super::shell::ShellSettings;
    use crate::tool::{Tool, ToolContext, ToolOutput};
    use crate::workspace::Workspace;

    /// A temporary folder and a tool context working in it.
    pub struct Sandbox {
        pub dir: tempfile::TempDir,
        pub context: ToolContext,
    }

    impl Sandbox {
        /// A sandbox holding `files` (path, content). Paths use `/`.
        pub fn new(files: &[(&str, &str)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            for (path, content) in files {
                let path = dir.path().join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
            let workspace = Workspace::new(dir.path()).unwrap();
            let context = ToolContext::new(workspace, ShellSettings::default(), 30_000);
            Self { dir, context }
        }

        /// Runs a tool and returns its output.
        pub async fn run(&mut self, tool: &dyn Tool, input: Value) -> ToolOutput {
            crate::schema::validate(&tool.input_schema(), &input).unwrap();
            tool.run(input, &mut self.context).await
        }

        /// The content of a file in the sandbox.
        pub fn file(&self, path: &str) -> String {
            std::fs::read_to_string(self.dir.path().join(path)).unwrap()
        }
    }
}
