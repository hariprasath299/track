//! The `edit` tool: replace one piece of text in a file with another.
//!
//! An edit is refused unless the model has read the file in this session and
//! the file is unchanged on disk since. Without that rule a model edits from
//! memory, and silently overwrites changes made by the user or by a command.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{content_hash, parse_input};
use crate::tool::{BoxFuture, Effects, Tool, ToolContext, ToolOutput};

#[derive(Deserialize)]
struct Input {
    path: String,
    old_string: String,
    new_string: String,
    #[serde(default)]
    replace_all: bool,
}

/// The `edit` tool.
pub struct EditTool;

impl Tool for EditTool {
    fn name(&self) -> &str {
        "edit"
    }

    fn description(&self) -> &str {
        "Replace `old_string` with `new_string` in a file in the workspace. Read the file \
         first. `old_string` must match the file exactly, including indentation, and must \
         match in exactly one place unless `replace_all` is true. Include enough surrounding \
         lines to make it unique."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path of the file, relative to the workspace."
                },
                "old_string": {
                    "type": "string",
                    "description": "The exact text to replace."
                },
                "new_string": {
                    "type": "string",
                    "description": "The text to put in its place."
                },
                "replace_all": {
                    "type": "boolean",
                    "description": "Replace every occurrence instead of requiring exactly one."
                }
            },
            "required": ["path", "old_string", "new_string"],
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
        Box::pin(async move { edit(input, context).into() })
    }
}

fn edit(input: Value, context: &mut ToolContext) -> Result<String, String> {
    let Input {
        path,
        old_string,
        new_string,
        replace_all,
    } = parse_input(input)?;
    let resolved = context
        .workspace
        .resolve(&path)
        .map_err(|error| error.to_string())?;
    let shown = context.workspace.display(&resolved);

    let Some(&seen) = context.files_seen.get(&resolved) else {
        return Err(format!(
            "`{shown}` has not been read in this session. Read it first, then retry the edit."
        ));
    };
    let bytes =
        std::fs::read(&resolved).map_err(|error| format!("Cannot read `{shown}`: {error}."))?;
    if content_hash(&bytes) != seen {
        return Err(format!(
            "`{shown}` has changed on disk since it was last read. Read it again, then retry \
             the edit."
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("`{shown}` is not UTF-8 text."))?;

    if old_string.is_empty() {
        return Err("`old_string` is empty. Give the exact text to replace.".to_string());
    }
    if old_string == new_string {
        return Err("`old_string` and `new_string` are the same, so nothing would change.".into());
    }

    // Models write `\n`. A file with Windows line endings is matched and
    // edited as if it used `\n`, then written back with `\r\n`.
    let windows_endings = text.contains("\r\n");
    let unix = |text: String| {
        if windows_endings {
            text.replace("\r\n", "\n")
        } else {
            text
        }
    };
    let (text, old_string, new_string) = (unix(text), unix(old_string), unix(new_string));

    let count = text.matches(&old_string).count();
    let edited = match count {
        0 => {
            return Err(format!(
                "`old_string` was not found in `{shown}`. It must match the file exactly, \
                 including spaces and indentation."
            ));
        }
        1 => text.replacen(&old_string, &new_string, 1),
        _ if replace_all => text.replace(&old_string, &new_string),
        _ => {
            return Err(format!(
                "`old_string` matches {count} places in `{shown}`. Add surrounding lines so it \
                 matches exactly one, or set `replace_all` to change them all."
            ));
        }
    };
    let edited = if windows_endings {
        edited.replace('\n', "\r\n")
    } else {
        edited
    };

    std::fs::write(&resolved, &edited)
        .map_err(|error| format!("Cannot write `{shown}`: {error}."))?;
    context
        .files_seen
        .insert(resolved, content_hash(edited.as_bytes()));
    let places = if count == 1 { "place" } else { "places" };
    Ok(format!("Edited `{shown}`: replaced {count} {places}."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::read::ReadTool;
    use crate::tools::test_support::Sandbox;

    #[tokio::test]
    async fn requires_a_read_and_an_unchanged_file() {
        let mut sandbox = Sandbox::new(&[("a.txt", "red green blue\n")]);
        let change = json!({ "path": "a.txt", "old_string": "green", "new_string": "GREEN" });

        let unread = sandbox.run(&EditTool, change.clone()).await;
        assert!(unread.is_error);
        assert!(unread.content.contains("has not been read"));

        sandbox.run(&ReadTool, json!({ "path": "a.txt" })).await;
        std::fs::write(sandbox.dir.path().join("a.txt"), "red green blue!\n").unwrap();
        let stale = sandbox.run(&EditTool, change.clone()).await;
        assert!(stale.is_error);
        assert!(stale.content.contains("has changed on disk"));

        sandbox.run(&ReadTool, json!({ "path": "a.txt" })).await;
        let done = sandbox.run(&EditTool, change).await;
        assert_eq!(done.content, "Edited `a.txt`: replaced 1 place.");
        assert_eq!(sandbox.file("a.txt"), "red GREEN blue!\n");

        // A second edit needs no new read: the tool knows what it wrote.
        let again = sandbox
            .run(
                &EditTool,
                json!({ "path": "a.txt", "old_string": "red", "new_string": "RED" }),
            )
            .await;
        assert!(!again.is_error, "{}", again.content);
    }

    #[tokio::test]
    async fn needs_a_unique_match_unless_replacing_all() {
        let mut sandbox = Sandbox::new(&[("a.txt", "x = 1\ny = 1\n")]);
        sandbox.run(&ReadTool, json!({ "path": "a.txt" })).await;

        let none = sandbox
            .run(
                &EditTool,
                json!({ "path": "a.txt", "old_string": "z", "new_string": "w" }),
            )
            .await;
        assert!(none.content.contains("was not found"));

        let twice = sandbox
            .run(
                &EditTool,
                json!({ "path": "a.txt", "old_string": "1", "new_string": "2" }),
            )
            .await;
        assert!(twice.is_error);
        assert!(twice.content.contains("matches 2 places"));
        assert_eq!(sandbox.file("a.txt"), "x = 1\ny = 1\n");

        let all = sandbox
            .run(
                &EditTool,
                json!({ "path": "a.txt", "old_string": "1", "new_string": "2", "replace_all": true }),
            )
            .await;
        assert_eq!(all.content, "Edited `a.txt`: replaced 2 places.");
        assert_eq!(sandbox.file("a.txt"), "x = 2\ny = 2\n");
    }

    #[tokio::test]
    async fn keeps_windows_line_endings() {
        let mut sandbox = Sandbox::new(&[("a.txt", "one\r\ntwo\r\nthree\r\n")]);
        sandbox.run(&ReadTool, json!({ "path": "a.txt" })).await;

        // The model writes `\n`, as it saw in the read output.
        let done = sandbox
            .run(
                &EditTool,
                json!({ "path": "a.txt", "old_string": "one\ntwo", "new_string": "1\n2\n2.5" }),
            )
            .await;
        assert!(!done.is_error, "{}", done.content);
        assert_eq!(sandbox.file("a.txt"), "1\r\n2\r\n2.5\r\nthree\r\n");
    }
}
