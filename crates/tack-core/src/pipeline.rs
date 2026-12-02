//! The tool pipeline: every step between "the model asked for a tool" and
//! "here is the result".
//!
//! This module exists so the order of those steps is written down in one
//! place. The order is part of the specification (`MASTER-PROMPT.md`, section
//! 4). Whatever happens, the pipeline produces a [`ToolOutput`] for the model.
//! A bad tool call never ends the run.

use serde_json::Value;

use crate::cancel::CancelToken;
use crate::schema;
use crate::tool::{ToolOutput, ToolRegistry};

/// One tool call requested by the model.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    /// Identifier chosen by the provider.
    pub id: String,
    /// Name of the tool the model asked for.
    pub name: String,
    /// The input. An empty object when `input_error` is set.
    pub input: Value,
    /// Set when the model's input was not valid JSON: the parser's message.
    pub input_error: Option<String>,
}

/// Runs one tool call through the pipeline and returns what to tell the model.
pub async fn run_tool_call(
    tools: &ToolRegistry,
    call: &ToolCall,
    cancel: &CancelToken,
) -> ToolOutput {
    let name = &call.name;

    // Before step 1: there must be a tool, and input to check.
    let Some(tool) = tools.get(name) else {
        let available = match tools.names() {
            names if names.is_empty() => "No tools are available.".to_string(),
            names => format!("Available tools: {}.", names.join(", ")),
        };
        return ToolOutput::error(format!("There is no tool named `{name}`. {available}"));
    };
    if let Some(reason) = &call.input_error {
        return ToolOutput::error(format!(
            "The input for `{name}` was not valid JSON ({reason}). Call the tool again with valid JSON."
        ));
    }

    // Step 1: validate the input against the tool's schema.
    if let Err(violation) = schema::validate(&tool.input_schema(), &call.input) {
        return ToolOutput::error(format!("Invalid input for `{name}`: {violation}."));
    }

    // Steps 2 to 5 (permission decision, `pre_tool` hooks, asking the front
    // end, checkpoint) arrive in phases 2 to 4.

    // Step 6: execute. Cancellation drops the tool's future. The timeout and
    // the output size cap arrive in Phase 2.
    tokio::select! {
        biased;
        () = cancel.cancelled() => {
            ToolOutput::error("The user cancelled before the tool finished.")
        }
        output = tool.run(call.input.clone()) => output,
    }

    // Step 7 (`post_tool` hooks) arrives in Phase 3.
}
