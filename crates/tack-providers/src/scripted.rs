//! The scripted provider: a fake model that replays replies from a script.
//!
//! This module exists so the whole agent can be exercised without a real
//! model. Every scenario and test uses it, and so can a person trying tack
//! without an API key. A script is a list of steps. The first model call gets
//! the first step, the second call the second, and so on.
//!
//! A step can also state what the request it answers must contain, which is
//! how tests check what the agent sent to the model.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use tack_core::message::{ContentBlock, Role};
use tack_core::model::{
    ModelEvent, ModelRequest, ModelStream, Provider, ProviderError, StopReason, Usage,
};
use thiserror::Error;
use tokio::sync::mpsc;

/// The scripted reply to one model call.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptStep {
    /// Text the model writes.
    #[serde(default)]
    pub text: String,
    /// Tool calls the model makes, after the text.
    #[serde(default)]
    pub tool_calls: Vec<ScriptToolCall>,
    /// If set, the reply ends with this error instead of stopping normally.
    pub error: Option<String>,
    /// Whether that error is a temporary one, which the agent retries.
    #[serde(default)]
    pub transient: bool,
    /// For a temporary error: how long the agent is asked to wait before
    /// retrying, in milliseconds.
    pub retry_after_ms: Option<u64>,
    /// Token counts to report.
    pub usage: Option<Usage>,
    /// How long to wait before replying, in milliseconds.
    #[serde(default)]
    pub delay_ms: u64,
    /// Pieces of text that must each appear in the request this step answers.
    /// If one is missing the step fails with an error that shows the request.
    /// See [`request_text`] for what is searched.
    #[serde(default)]
    pub expect_request_contains: Vec<String>,
    /// Pieces of text that must not appear in the request this step answers.
    #[serde(default)]
    pub expect_request_excludes: Vec<String>,
}

/// One tool call in a scripted reply.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptToolCall {
    /// Identifier of the call. Generated when left out.
    pub id: Option<String>,
    /// Name of the tool.
    pub name: String,
    /// The input. An empty object when left out.
    #[serde(default = "empty_object")]
    pub input: Value,
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

/// A script file: `[[script]]` tables, one per model call.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScriptFile {
    script: Vec<ScriptStep>,
}

/// Why a script file could not be loaded.
#[derive(Debug, Error)]
pub enum ScriptError {
    /// The file could not be read.
    #[error("cannot read the script file {}: {source}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The file is not a valid script.
    #[error("the script file {} is not valid: {source}", path.display())]
    Parse {
        /// The file.
        path: PathBuf,
        /// The underlying error, which names the line and key.
        source: toml::de::Error,
    },
}

/// Loads the steps from a TOML script file.
pub fn load_script(path: &Path) -> Result<Vec<ScriptStep>, ScriptError> {
    let text = std::fs::read_to_string(path).map_err(|source| ScriptError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let file: ScriptFile = toml::from_str(&text).map_err(|source| ScriptError::Parse {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(file.script)
}

/// A provider that replays a script.
#[derive(Debug)]
pub struct ScriptedProvider {
    steps: Vec<ScriptStep>,
    /// How many model calls have been made so far.
    calls: AtomicUsize,
}

impl ScriptedProvider {
    /// A provider that answers its calls with `steps`, in order.
    pub fn new(steps: Vec<ScriptStep>) -> Self {
        Self {
            steps,
            calls: AtomicUsize::new(0),
        }
    }
}

impl Provider for ScriptedProvider {
    fn stream(&self, request: ModelRequest) -> ModelStream {
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        let (delay, events) = match self.steps.get(index) {
            Some(step) => (
                Duration::from_millis(step.delay_ms),
                step_events(step, index + 1, &request),
            ),
            None => {
                let message = format!(
                    "scripted provider: the model was called {} times, but the script has only {} steps.",
                    index + 1,
                    self.steps.len()
                );
                let error = ModelEvent::Error(ProviderError::fatal(message));
                (Duration::ZERO, vec![error])
            }
        };

        // A channel needs room for at least one event.
        let (sender, receiver) = mpsc::channel(events.len().max(1));
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            for event in events {
                // The receiver is gone when the agent abandoned the call.
                if sender.send(event).await.is_err() {
                    break;
                }
            }
        });
        receiver
    }
}

/// The events for one step. `number` is the step's position, starting at 1.
fn step_events(step: &ScriptStep, number: usize, request: &ModelRequest) -> Vec<ModelEvent> {
    let seen = request_text(request);
    for expected in &step.expect_request_contains {
        if !seen.contains(expected.as_str()) {
            return vec![ModelEvent::Error(ProviderError::fatal(format!(
                "scripted provider: request {number} does not contain {expected:?}. The request was:\n{seen}"
            )))];
        }
    }

    for unexpected in &step.expect_request_excludes {
        if seen.contains(unexpected.as_str()) {
            return vec![ModelEvent::Error(ProviderError::fatal(format!(
                "scripted provider: request {number} contains {unexpected:?}, which it must \
                 not. The request was:\n{seen}"
            )))];
        }
    }

    let mut events = Vec::new();
    if !step.text.is_empty() {
        events.push(ModelEvent::TextDelta(step.text.clone()));
    }
    for (position, call) in step.tool_calls.iter().enumerate() {
        let id = call
            .id
            .clone()
            .unwrap_or_else(|| format!("call_{number}_{}", position + 1));
        events.push(ModelEvent::ToolUseStart {
            id: id.clone(),
            name: call.name.clone(),
        });
        events.push(ModelEvent::ToolInputDelta {
            id: id.clone(),
            json: call.input.to_string(),
        });
        events.push(ModelEvent::ToolUseEnd { id });
    }
    if let Some(message) = &step.error {
        events.push(ModelEvent::Error(ProviderError {
            message: message.clone(),
            transient: step.transient,
            retry_after: step.retry_after_ms.map(Duration::from_millis),
        }));
        return events;
    }
    if let Some(usage) = step.usage {
        events.push(ModelEvent::Usage(usage));
    }
    events.push(ModelEvent::Stop(if step.tool_calls.is_empty() {
        StopReason::EndTurn
    } else {
        StopReason::ToolUse
    }));
    events
}

/// A request written out as plain text, for `expect_request_contains` to
/// search and for error messages to show. Each part starts with a label in
/// square brackets, for example `[tool_result error]`.
pub fn request_text(request: &ModelRequest) -> String {
    let mut out = format!("[system]\n{}\n", request.system);
    let names: Vec<&str> = request
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
    // Writing to a String cannot fail, so the results are ignored.
    let _ = writeln!(out, "[tools]\n{}", names.join(", "));
    for message in &request.messages {
        let role = match message.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        for block in &message.content {
            let _ = match block {
                ContentBlock::Text { text } => writeln!(out, "[{role}]\n{text}"),
                ContentBlock::ToolUse { name, input, .. } => {
                    writeln!(out, "[tool_use {name}]\n{input}")
                }
                ContentBlock::ToolResult {
                    content, is_error, ..
                } => {
                    let label = if *is_error { " error" } else { "" };
                    writeln!(out, "[tool_result{label}]\n{content}")
                }
                ContentBlock::Opaque { provider, .. } => writeln!(out, "[opaque {provider}]"),
            };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use tack_core::message::Message;
    use tack_core::model::ModelSettings;

    use super::*;

    fn request(text: &str) -> ModelRequest {
        ModelRequest {
            system: "be helpful".to_string(),
            messages: vec![Message::user_text(text)],
            tools: Vec::new(),
            settings: ModelSettings::default(),
        }
    }

    async fn collect(mut stream: ModelStream) -> Vec<ModelEvent> {
        let mut events = Vec::new();
        while let Some(event) = stream.recv().await {
            events.push(event);
        }
        events
    }

    #[tokio::test]
    async fn replays_steps_in_order_then_reports_an_exhausted_script() {
        let steps: Vec<ScriptStep> = toml::from_str::<ScriptFile>(
            r#"
            [[script]]
            text = "Looking."
            tool_calls = [{ name = "echo", input = { text = "hi" } }]

            [[script]]
            text = "Done."
            usage = { input_tokens = 7, output_tokens = 2 }
            expect_request_contains = ["be helpful", "second"]
            "#,
        )
        .unwrap()
        .script;
        let provider = ScriptedProvider::new(steps);

        assert_eq!(
            collect(provider.stream(request("first"))).await,
            vec![
                ModelEvent::TextDelta("Looking.".to_string()),
                ModelEvent::ToolUseStart {
                    id: "call_1_1".to_string(),
                    name: "echo".to_string()
                },
                ModelEvent::ToolInputDelta {
                    id: "call_1_1".to_string(),
                    json: r#"{"text":"hi"}"#.to_string()
                },
                ModelEvent::ToolUseEnd {
                    id: "call_1_1".to_string()
                },
                ModelEvent::Stop(StopReason::ToolUse),
            ]
        );
        assert_eq!(
            collect(provider.stream(request("second"))).await,
            vec![
                ModelEvent::TextDelta("Done.".to_string()),
                ModelEvent::Usage(Usage {
                    input_tokens: 7,
                    output_tokens: 2
                }),
                ModelEvent::Stop(StopReason::EndTurn),
            ]
        );
        match &collect(provider.stream(request("third"))).await[..] {
            [ModelEvent::Error(error)] => assert!(error.message.contains("only 2 steps")),
            other => panic!("expected one error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_request_missing_expected_text_fails_the_step() {
        let provider = ScriptedProvider::new(vec![ScriptStep {
            text: "never sent".to_string(),
            expect_request_contains: vec!["absent".to_string()],
            ..ScriptStep::default()
        }]);
        match &collect(provider.stream(request("present"))).await[..] {
            [ModelEvent::Error(error)] => {
                assert!(error.message.contains("does not contain \"absent\""));
                assert!(error.message.contains("[user]\npresent"));
            }
            other => panic!("expected one error, got {other:?}"),
        }

        let provider = ScriptedProvider::new(vec![ScriptStep {
            expect_request_excludes: vec!["present".to_string()],
            ..ScriptStep::default()
        }]);
        match &collect(provider.stream(request("present"))).await[..] {
            [ModelEvent::Error(error)] => {
                assert!(
                    error
                        .message
                        .contains("contains \"present\", which it must not")
                );
            }
            other => panic!("expected one error, got {other:?}"),
        }
    }
}
