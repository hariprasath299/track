//! Custom tools: tools a profile defines as a command to run.
//!
//! The profile gives the command as a list: the program, then its arguments.
//! `{param}` in an argument is replaced by the value the model gave for that
//! parameter. The list is handed to the operating system as it is. No shell
//! ever reads it, so whatever a value contains (spaces, quotes, `;`, `&&`,
//! `$(...)`) it stays inside its one argument and cannot add arguments or
//! commands.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use tokio::process::Command;

use super::shell::run_and_report;
use crate::profile::{CustomToolSpec, PLACEHOLDER, ParamSpec};
use crate::tool::{BoxFuture, Effects, Tool, ToolContext, ToolOutput};

/// A tool defined by a `[[tools.custom]]` entry.
pub struct CustomTool {
    spec: CustomToolSpec,
}

impl CustomTool {
    /// The tool described by `spec`.
    pub fn new(spec: CustomToolSpec) -> Self {
        Self { spec }
    }
}

impl Tool for CustomTool {
    fn name(&self) -> &str {
        &self.spec.name
    }

    fn description(&self) -> &str {
        &self.spec.description
    }

    fn input_schema(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for (name, param) in &self.spec.params {
            properties.insert(
                name.clone(),
                json!({ "type": param.kind.schema_name(), "description": param.description }),
            );
            if param.required {
                required.push(name.clone());
            }
        }
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        })
    }

    fn effects(&self, _input: &Value) -> Effects {
        Effects::Untracked
    }

    fn run<'a>(&'a self, input: Value, context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move {
            let argv = build_argv(&self.spec.command, &self.spec.params, &input);
            let Some((program, arguments)) = argv.split_first() else {
                return ToolOutput::error("This tool's command is empty.");
            };
            let mut command = Command::new(program);
            command
                .args(arguments)
                .current_dir(context.workspace.root());
            let report = run_and_report(
                command,
                self.spec.timeout_secs,
                context.max_output_bytes,
                &context.secrets.variables,
            )
            .await;
            match report {
                Ok(report) => report.into(),
                Err(error) => ToolOutput::error(format!("Cannot start `{program}`: {error}.")),
            }
        })
    }
}

/// Fills in a command template. Each `{param}` becomes that parameter's
/// value, as text. An argument that mentions a parameter the model left out
/// is dropped entirely, so an optional `{filter}` leaves no empty argument.
fn build_argv(
    template: &[String],
    params: &BTreeMap<String, ParamSpec>,
    input: &Value,
) -> Vec<String> {
    let mut argv = Vec::new();
    for part in template {
        let mut missing = false;
        // One pass over the argument: text that came from a value is never
        // looked at again, so a value containing `{other}` stays literal.
        let filled = PLACEHOLDER.replace_all(part, |found: &regex::Captures<'_>| {
            let name = &found[1];
            match input.get(name) {
                Some(Value::String(text)) => text.clone(),
                Some(Value::Null) | None => {
                    // Not a parameter at all: leave the text as it is.
                    if !params.contains_key(name) {
                        return found[0].to_string();
                    }
                    missing = true;
                    String::new()
                }
                Some(other) => other.to_string(),
            }
        });
        if !missing {
            argv.push(filled.into_owned());
        }
    }
    argv
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::ParamKind;

    fn params(names: &[&str]) -> BTreeMap<String, ParamSpec> {
        names
            .iter()
            .map(|name| {
                let spec = ParamSpec {
                    kind: ParamKind::String,
                    description: String::new(),
                    required: false,
                };
                (name.to_string(), spec)
            })
            .collect()
    }

    fn template(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| part.to_string()).collect()
    }

    #[test]
    fn each_value_stays_one_argument() {
        let argv = build_argv(
            &template(&["cargo", "test", "{filter}", "--jobs={jobs}"]),
            &params(&["filter", "jobs"]),
            &json!({ "filter": "a b; rm -rf / && $(whoami) {jobs}", "jobs": 4 }),
        );
        assert_eq!(
            argv,
            [
                "cargo",
                "test",
                "a b; rm -rf / && $(whoami) {jobs}",
                "--jobs=4"
            ]
        );
    }

    #[test]
    fn arguments_for_absent_parameters_are_dropped() {
        let argv = build_argv(
            &template(&["cargo", "test", "{filter}", "--jobs={jobs}", "--quiet"]),
            &params(&["filter", "jobs"]),
            &json!({}),
        );
        assert_eq!(argv, ["cargo", "test", "--quiet"]);
    }
}
