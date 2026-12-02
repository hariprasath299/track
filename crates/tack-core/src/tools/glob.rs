//! The `glob` tool: find files by name pattern.

use globset::GlobBuilder;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{parse_input, walk};
use crate::tool::{BoxFuture, Tool, ToolContext, ToolOutput};

/// At most this many paths are returned.
const MAX_RESULTS: usize = 1000;

#[derive(Deserialize)]
struct Input {
    pattern: String,
    path: Option<String>,
}

/// The `glob` tool.
pub struct GlobTool;

impl Tool for GlobTool {
    fn name(&self) -> &str {
        "glob"
    }

    fn description(&self) -> &str {
        "Find files in the workspace whose path matches a glob pattern, for example \
         `**/*.rs` or `src/*.toml`. `*` stays within one folder and `**` crosses folders. \
         Files ignored by .gitignore are left out. Returns sorted paths."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Glob pattern, matched against paths relative to `path`."
                },
                "path": {
                    "type": "string",
                    "description": "Folder to search in. Defaults to the workspace root."
                }
            },
            "required": ["pattern"],
            "additionalProperties": false
        })
    }

    fn run<'a>(&'a self, input: Value, context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move { glob(input, context).into() })
    }
}

fn glob(input: Value, context: &mut ToolContext) -> Result<String, String> {
    let Input { pattern, path } = parse_input(input)?;
    let root = context
        .workspace
        .resolve(path.as_deref().unwrap_or("."))
        .map_err(|error| error.to_string())?;
    let matcher = GlobBuilder::new(&pattern)
        .literal_separator(true)
        .build()
        .map_err(|error| format!("Invalid glob pattern: {error}."))?
        .compile_matcher();

    let found: Vec<String> = walk::files(&root)
        .iter()
        .filter(|file| {
            file.strip_prefix(&root)
                .is_ok_and(|relative| matcher.is_match(relative))
        })
        .map(|file| context.workspace.display(file))
        .collect();

    if found.is_empty() {
        return Ok(format!("No files match `{pattern}`."));
    }
    let mut out = found[..found.len().min(MAX_RESULTS)].join("\n");
    if found.len() > MAX_RESULTS {
        out.push_str(&format!(
            "\n[{} more files not shown. Use a narrower pattern.]",
            found.len() - MAX_RESULTS
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::Sandbox;

    #[tokio::test]
    async fn finds_files_sorted_and_skips_ignored_ones() {
        let mut sandbox = Sandbox::new(&[
            ("src/b.rs", ""),
            ("src/a.rs", ""),
            ("src/deep/c.rs", ""),
            ("top.rs", ""),
            ("notes.md", ""),
            ("target/built.rs", ""),
            (".gitignore", "target/\n"),
            (".git/config.rs", ""),
        ]);

        let all = sandbox
            .run(&GlobTool, json!({ "pattern": "**/*.rs" }))
            .await;
        assert_eq!(all.content, "src/a.rs\nsrc/b.rs\nsrc/deep/c.rs\ntop.rs");

        let one_level = sandbox
            .run(&GlobTool, json!({ "pattern": "src/*.rs" }))
            .await;
        assert_eq!(one_level.content, "src/a.rs\nsrc/b.rs");

        let within = sandbox
            .run(&GlobTool, json!({ "pattern": "*.rs", "path": "src/deep" }))
            .await;
        assert_eq!(within.content, "src/deep/c.rs");

        let none = sandbox.run(&GlobTool, json!({ "pattern": "*.py" })).await;
        assert_eq!(none.content, "No files match `*.py`.");
    }
}
