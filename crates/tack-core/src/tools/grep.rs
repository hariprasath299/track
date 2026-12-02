//! The `grep` tool: search file contents with a regular expression.
//!
//! The search runs inside tack, so it works the same on every platform and
//! needs no `grep` or `rg` installed.

use globset::GlobBuilder;
use regex::RegexBuilder;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{parse_input, walk};
use crate::tool::{BoxFuture, Tool, ToolContext, ToolOutput};

/// The search stops after this many matching lines.
const MAX_MATCHES: usize = 500;

#[derive(Deserialize)]
struct Input {
    pattern: String,
    path: Option<String>,
    glob: Option<String>,
    #[serde(default)]
    context: usize,
    #[serde(default)]
    ignore_case: bool,
}

/// The `grep` tool.
pub struct GrepTool;

impl Tool for GrepTool {
    fn name(&self) -> &str {
        "grep"
    }

    fn description(&self) -> &str {
        "Search the contents of files in the workspace with a regular expression. Returns \
         matching lines as `path:line:text`. With `context`, nearby lines are included as \
         `path-line-text`. Files ignored by .gitignore and binary files are skipped."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regular expression, matched against each line."
                },
                "path": {
                    "type": "string",
                    "description": "File or folder to search. Defaults to the workspace root."
                },
                "glob": {
                    "type": "string",
                    "description": "Only search files whose path matches this glob, for example `*.rs`."
                },
                "context": {
                    "type": "integer",
                    "description": "Number of lines to show before and after each match."
                },
                "ignore_case": {
                    "type": "boolean",
                    "description": "Match letters regardless of case."
                }
            },
            "required": ["pattern"],
            "additionalProperties": false
        })
    }

    fn run<'a>(&'a self, input: Value, context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move { grep(input, context).into() })
    }
}

fn grep(input: Value, tool_context: &mut ToolContext) -> Result<String, String> {
    let Input {
        pattern,
        path,
        glob,
        context,
        ignore_case,
    } = parse_input(input)?;
    let workspace = &tool_context.workspace;
    let root = workspace
        .resolve(path.as_deref().unwrap_or("."))
        .map_err(|error| error.to_string())?;
    let regex = RegexBuilder::new(&pattern)
        .case_insensitive(ignore_case)
        .build()
        .map_err(|error| format!("Invalid regular expression: {error}"))?;
    // Unlike the glob tool, `*` here crosses folders, so `*.rs` filters by
    // extension at any depth, as it does in ripgrep.
    let filter = glob
        .map(|glob| GlobBuilder::new(&glob).build())
        .transpose()
        .map_err(|error| format!("Invalid glob pattern: {error}."))?
        .map(|glob| glob.compile_matcher());

    let mut out: Vec<String> = Vec::new();
    let mut matches = 0;
    let mut capped = false;
    'files: for file in walk::files(&root) {
        let shown = workspace.display(&file);
        if filter
            .as_ref()
            .is_some_and(|filter| !filter.is_match(&shown))
        {
            continue;
        }
        // Unreadable, binary, and non-UTF-8 files are skipped.
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        if text.contains('\0') {
            continue;
        }

        let lines: Vec<&str> = text.lines().collect();
        // Lines of this file before this index are already in `out`.
        let mut printed_to = 0;
        for (index, line) in lines.iter().enumerate() {
            if !regex.is_match(line) {
                continue;
            }
            if matches == MAX_MATCHES {
                capped = true;
                break 'files;
            }
            matches += 1;

            let start = index.saturating_sub(context).max(printed_to);
            let end = (index + context + 1).min(lines.len());
            // With context lines, `--` separates groups that do not touch.
            if context > 0 && !out.is_empty() && (printed_to == 0 || start > printed_to) {
                out.push("--".to_string());
            }
            for (number, line) in lines.iter().enumerate().take(end).skip(start) {
                let mark = if regex.is_match(line) { ':' } else { '-' };
                out.push(format!("{shown}{mark}{}{mark}{line}", number + 1));
            }
            printed_to = printed_to.max(end);
        }
    }

    if out.is_empty() {
        return Ok(format!("No matches for `{pattern}`."));
    }
    if capped {
        out.push(format!(
            "[stopped after {MAX_MATCHES} matches. Use a narrower pattern or path.]"
        ));
    }
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::Sandbox;

    fn sandbox() -> Sandbox {
        Sandbox::new(&[
            (
                "src/a.rs",
                "fn main() {\n    let total = 1;\n    print(total);\n}\n",
            ),
            ("src/b.txt", "Total: 5\n"),
            ("ignored/c.rs", "let total = 2;\n"),
            (".gitignore", "ignored/\n"),
        ])
    }

    #[tokio::test]
    async fn finds_matching_lines_with_filters() {
        let mut sandbox = sandbox();
        std::fs::write(sandbox.dir.path().join("blob.bin"), b"total\0total").unwrap();

        let plain = sandbox.run(&GrepTool, json!({ "pattern": "total" })).await;
        assert_eq!(
            plain.content,
            "src/a.rs:2:    let total = 1;\nsrc/a.rs:3:    print(total);"
        );

        let any_case = sandbox
            .run(
                &GrepTool,
                json!({ "pattern": "total", "ignore_case": true, "glob": "*.txt" }),
            )
            .await;
        assert_eq!(any_case.content, "src/b.txt:1:Total: 5");

        let one_file = sandbox
            .run(&GrepTool, json!({ "pattern": "^fn ", "path": "src/a.rs" }))
            .await;
        assert_eq!(one_file.content, "src/a.rs:1:fn main() {");

        let none = sandbox.run(&GrepTool, json!({ "pattern": "absent" })).await;
        assert_eq!(none.content, "No matches for `absent`.");

        let bad = sandbox.run(&GrepTool, json!({ "pattern": "(" })).await;
        assert!(bad.is_error);
    }

    #[tokio::test]
    async fn shows_context_once_and_separates_groups() {
        let mut sandbox = Sandbox::new(&[("a.txt", "1\nhit\n3\nhit\n5\n6\n7\n8\nhit\n")]);
        let found = sandbox
            .run(&GrepTool, json!({ "pattern": "hit", "context": 1 }))
            .await;
        assert_eq!(
            found.content,
            "a.txt-1-1\na.txt:2:hit\na.txt-3-3\na.txt:4:hit\na.txt-5-5\n--\na.txt-8-8\na.txt:9:hit"
        );
    }
}
