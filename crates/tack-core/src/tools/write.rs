//! The `write` tool: create a file or replace its whole content.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{content_hash, parse_input};
use crate::tool::{BoxFuture, Effects, Tool, ToolContext, ToolOutput};

#[derive(Deserialize)]
struct Input {
    path: String,
    content: String,
}

/// The `write` tool.
pub struct WriteTool;

impl Tool for WriteTool {
    fn name(&self) -> &str {
        "write"
    }

    fn description(&self) -> &str {
        "Create a file in the workspace, or replace the whole content of an existing one. \
         Missing parent folders are created. To change part of a file, use the edit tool."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path of the file, relative to the workspace."
                },
                "content": {
                    "type": "string",
                    "description": "The complete new content of the file."
                }
            },
            "required": ["path", "content"],
            "additionalProperties": false
        })
    }

    fn effects(&self, input: &Value) -> Effects {
        match input.get("path").and_then(Value::as_str) {
            Some(path) => Effects::File(path.to_string()),
            None => Effects::None,
        }
    }

    fn run<'a>(&'a self, input: Value, context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move { write(input, context).into() })
    }
}

fn write(input: Value, context: &mut ToolContext) -> Result<String, String> {
    let Input { path, content } = parse_input(input)?;
    let resolved = context
        .workspace
        .resolve(&path)
        .map_err(|error| error.to_string())?;
    let shown = context.workspace.display(&resolved);
    let cannot_write = |error| format!("Cannot write `{shown}`: {error}.");

    if let Some(parent) = resolved.parent() {
        std::fs::create_dir_all(parent).map_err(cannot_write)?;
    }
    let existed = resolved.exists();
    std::fs::write(&resolved, &content).map_err(cannot_write)?;
    // The model wrote this content, so it has seen it and may edit it next.
    context
        .files_seen
        .insert(resolved, content_hash(content.as_bytes()));

    let verb = if existed { "Overwrote" } else { "Created" };
    Ok(format!("{verb} `{shown}` ({} bytes).", content.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::Sandbox;

    #[tokio::test]
    async fn creates_with_parent_folders_then_overwrites() {
        let mut sandbox = Sandbox::new(&[]);

        let created = sandbox
            .run(&WriteTool, json!({ "path": "a/b/c.txt", "content": "one" }))
            .await;
        assert_eq!(created.content, "Created `a/b/c.txt` (3 bytes).");
        assert_eq!(sandbox.file("a/b/c.txt"), "one");

        let replaced = sandbox
            .run(
                &WriteTool,
                json!({ "path": "a/b/c.txt", "content": "three" }),
            )
            .await;
        assert_eq!(replaced.content, "Overwrote `a/b/c.txt` (5 bytes).");
        assert_eq!(sandbox.file("a/b/c.txt"), "three");

        // A folder cannot be overwritten.
        let folder = sandbox
            .run(&WriteTool, json!({ "path": "a/b", "content": "x" }))
            .await;
        assert!(folder.is_error);
    }
}
