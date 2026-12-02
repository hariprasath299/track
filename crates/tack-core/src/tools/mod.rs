//! The built-in tools: `read`, `write`, `edit`, `glob`, `grep`, `shell`, and
//! `todo`.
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

use crate::tool::ToolRegistry;

/// A registry holding every built-in tool.
pub fn builtin() -> ToolRegistry {
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(read::ReadTool));
    tools.register(Box::new(write::WriteTool));
    tools.register(Box::new(edit::EditTool));
    tools.register(Box::new(glob::GlobTool));
    tools.register(Box::new(grep::GrepTool));
    tools.register(Box::new(shell::ShellTool));
    tools.register(Box::new(todo::TodoTool));
    tools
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
