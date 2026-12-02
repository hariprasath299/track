//! The `read` tool: show a text file to the model, with line numbers.

use std::fmt::Write as _;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{content_hash, parse_input};
use crate::tool::{BoxFuture, Tool, ToolContext, ToolOutput};

/// Files larger than this are refused.
const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
/// How many lines are returned when the model does not say.
const DEFAULT_LIMIT: usize = 2000;

#[derive(Deserialize)]
struct Input {
    path: String,
    offset: Option<usize>,
    limit: Option<usize>,
}

/// The `read` tool.
pub struct ReadTool;

impl Tool for ReadTool {
    fn name(&self) -> &str {
        "read"
    }

    fn description(&self) -> &str {
        "Read a text file in the workspace. Returns its lines, each prefixed with its line \
         number and a tab. Returns up to 2000 lines; use `offset` and `limit` to read other \
         parts of a long file. Binary files are refused."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path of the file, relative to the workspace."
                },
                "offset": {
                    "type": "integer",
                    "description": "Line number to start at, counting from 1."
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum number of lines to return."
                }
            },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    fn run<'a>(&'a self, input: Value, context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move { read(input, context).into() })
    }
}

fn read(input: Value, context: &mut ToolContext) -> Result<String, String> {
    let Input {
        path,
        offset,
        limit,
    } = parse_input(input)?;
    let resolved = context
        .workspace
        .resolve(&path)
        .map_err(|error| error.to_string())?;
    let cannot_read = |error| format!("Cannot read `{path}`: {error}.");

    let metadata = std::fs::metadata(&resolved).map_err(cannot_read)?;
    if metadata.is_dir() {
        return Err(format!(
            "`{path}` is a folder. Use the glob tool to list its files."
        ));
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(format!(
            "`{path}` is {} bytes, which is over the {MAX_FILE_BYTES} byte limit for reading. \
             Use the grep tool to find the part you need.",
            metadata.len()
        ));
    }
    let bytes = std::fs::read(&resolved).map_err(cannot_read)?;
    let hash = content_hash(&bytes);
    let text = match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => text,
        _ => {
            return Err(format!(
                "`{path}` is a binary file or is not UTF-8 text, so it cannot be read."
            ));
        }
    };
    context.files_seen.insert(resolved, hash);

    let total = text.lines().count();
    let first = offset.unwrap_or(1).max(1);
    let limit = limit.unwrap_or(DEFAULT_LIMIT);
    let mut out = String::new();
    for (index, line) in text.lines().enumerate().skip(first - 1).take(limit) {
        // Writing to a String cannot fail.
        let _ = writeln!(out, "{:>6}\t{line}", index + 1);
    }
    if total == 0 {
        return Ok("(the file is empty)".to_string());
    }
    if out.is_empty() {
        return Ok(format!("(the file has only {total} lines)"));
    }
    let last = (first - 1).saturating_add(limit).min(total);
    if last < total {
        let _ = writeln!(
            out,
            "[lines {first} to {last} of {total}. Use `offset` to read more.]"
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::Sandbox;

    #[tokio::test]
    async fn numbers_lines_and_pages_through_a_file() {
        let mut sandbox = Sandbox::new(&[("a.txt", "one\r\ntwo\nthree\n"), ("empty.txt", "")]);

        let all = sandbox.run(&ReadTool, json!({ "path": "a.txt" })).await;
        assert_eq!(all.content, "     1\tone\n     2\ttwo\n     3\tthree\n");
        assert!(!all.is_error);

        let page = sandbox
            .run(
                &ReadTool,
                json!({ "path": "a.txt", "offset": 2, "limit": 1 }),
            )
            .await;
        assert_eq!(
            page.content,
            "     2\ttwo\n[lines 2 to 2 of 3. Use `offset` to read more.]\n"
        );

        let past = sandbox
            .run(&ReadTool, json!({ "path": "a.txt", "offset": 9 }))
            .await;
        assert_eq!(past.content, "(the file has only 3 lines)");

        let empty = sandbox.run(&ReadTool, json!({ "path": "empty.txt" })).await;
        assert_eq!(empty.content, "(the file is empty)");
    }

    #[tokio::test]
    async fn refuses_binary_missing_and_folders() {
        let mut sandbox = Sandbox::new(&[("src/a.txt", "a")]);
        std::fs::write(sandbox.dir.path().join("image.bin"), [0u8, 159, 146, 150]).unwrap();

        let binary = sandbox.run(&ReadTool, json!({ "path": "image.bin" })).await;
        assert!(binary.is_error);
        assert!(binary.content.contains("binary file"));

        let missing = sandbox.run(&ReadTool, json!({ "path": "nope.txt" })).await;
        assert!(missing.is_error);
        assert!(missing.content.starts_with("Cannot read `nope.txt`"));

        let folder = sandbox.run(&ReadTool, json!({ "path": "src" })).await;
        assert!(folder.is_error);
        assert!(folder.content.contains("is a folder"));
    }
}
