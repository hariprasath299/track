//! `tack-testkit`: test support, never shipped in the binary.
//!
//! This crate exists so every scenario in `scenarios/` is run the same way:
//! [`load`] reads a scenario file and [`run`] executes it against the real
//! core with the scripted provider, then compares what happened with what the
//! file expects.
//!
//! # Scenario file format
//!
//! ```toml
//! name = "What this scenario proves"
//! prompt = "The user's input"
//!
//! [profile.loop]          # optional inline profile, same shape as a profile file
//! max_turns = 2
//!
//! [[script]]              # one table per model call, in order
//! text = "Text the model writes"
//! tool_calls = [{ name = "echo", input = { text = "hi" } }]
//! # error = "..."         ends the reply with a provider error
//! # usage = { input_tokens = 10, output_tokens = 5 }
//! # delay_ms = 50
//! # expect_request_contains = ["text that must be in this request"]
//!
//! [expect]
//! outcome = "finished"    # finished | max_turns | error | cancelled
//! exit_code = 0
//! events = ["text_delta", "turn_finished", "run_finished"]   # optional
//! error_contains = "..."  # optional, for outcome = "error"
//! ```
//!
//! The `[[script]]` keys are those of `tack_providers::scripted::ScriptStep`.
//! `events` lists event types in order; a run of consecutive `text_delta`
//! events counts as one. Unknown keys anywhere are an error.
//!
//! Scenarios can call one tool that exists only here: [`EchoTool`].

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::agent::{Agent, AgentConfig};
use tack_core::cancel::CancelToken;
use tack_core::event::{AgentEvent, Frontend, Outcome};
use tack_core::tool::{BoxFuture, Tool, ToolOutput, ToolRegistry};
use tack_providers::scripted::{ScriptStep, ScriptedProvider};
use thiserror::Error;

/// One scenario file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// What the scenario proves.
    pub name: String,
    /// The user's input.
    pub prompt: String,
    /// Settings that differ from the defaults.
    #[serde(default)]
    pub profile: InlineProfile,
    /// The model's replies, one per model call.
    pub script: Vec<ScriptStep>,
    /// What must be true after the run.
    pub expect: Expect,
}

/// The part of a profile a scenario can set. It grows with the profile system
/// (Phase 3) and keeps the shape of a profile file.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InlineProfile {
    /// The `[profile.loop]` table.
    #[serde(default, rename = "loop")]
    pub loop_settings: LoopSettings,
}

/// The `[loop]` table of a profile.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopSettings {
    /// The most turns one run may take.
    pub max_turns: Option<u32>,
}

/// What a scenario expects of its run.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    /// The outcome's name: `finished`, `max_turns`, `error`, or `cancelled`.
    pub outcome: String,
    /// The headless exit code.
    pub exit_code: u8,
    /// The types of the events, in order. Not checked when left out.
    pub events: Option<Vec<String>>,
    /// Text the error message must contain. Not checked when left out.
    pub error_contains: Option<String>,
}

/// Why a scenario file could not be loaded.
#[derive(Debug, Error)]
pub enum ScenarioError {
    /// The file could not be read.
    #[error("cannot read the scenario file {}: {source}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The file is not a valid scenario.
    #[error("the scenario file {} is not valid: {source}", path.display())]
    Parse {
        /// The file.
        path: PathBuf,
        /// The underlying error, which names the line and key.
        source: toml::de::Error,
    },
}

/// Loads a scenario from a TOML file.
pub fn load(path: &Path) -> Result<Scenario, ScenarioError> {
    let text = std::fs::read_to_string(path).map_err(|source| ScenarioError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    toml::from_str(&text).map_err(|source| ScenarioError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Runs a scenario and returns every way the run differed from what the
/// scenario expects. An empty list means the scenario passed.
pub async fn run(scenario: &Scenario) -> Vec<String> {
    let mut config = AgentConfig::default();
    if let Some(max_turns) = scenario.profile.loop_settings.max_turns {
        config.max_turns = max_turns;
    }
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));
    let provider = ScriptedProvider::new(scenario.script.clone());
    let mut agent = Agent::new(Box::new(provider), tools, config);

    let mut recorder = Recorder::default();
    let outcome = agent
        .run(&scenario.prompt, &mut recorder, &CancelToken::new())
        .await;

    compare(&scenario.expect, &outcome, &recorder.events)
}

fn compare(expect: &Expect, outcome: &Outcome, events: &[AgentEvent]) -> Vec<String> {
    let mut problems = Vec::new();
    if outcome.name() != expect.outcome {
        problems.push(format!(
            "outcome: expected {}, got {outcome:?}",
            expect.outcome
        ));
    }
    if outcome.exit_code() != expect.exit_code {
        problems.push(format!(
            "exit code: expected {}, got {}",
            expect.exit_code,
            outcome.exit_code()
        ));
    }
    if let Some(expected) = &expect.error_contains {
        match outcome {
            Outcome::Error { message } if message.contains(expected.as_str()) => {}
            other => problems.push(format!(
                "error: expected a message containing {expected:?}, got {other:?}"
            )),
        }
    }
    if let Some(expected) = &expect.events {
        let mut actual: Vec<String> = events.iter().map(event_type).collect();
        actual.dedup_by(|next, previous| next == "text_delta" && previous == "text_delta");
        if actual != *expected {
            problems.push(format!("events: expected {expected:?}, got {actual:?}"));
        }
    }
    problems
}

/// The `type` tag an event has when written as JSON, for example `tool_started`.
fn event_type(event: &AgentEvent) -> String {
    serde_json::to_value(event)
        .ok()
        .and_then(|json| json.get("type").and_then(Value::as_str).map(String::from))
        .unwrap_or_else(|| "unknown".to_string())
}

/// A front end that keeps every event.
#[derive(Debug, Default)]
pub struct Recorder {
    /// The events received so far, in order.
    pub events: Vec<AgentEvent>,
}

impl Frontend for Recorder {
    fn on_event(&mut self, event: &AgentEvent) {
        self.events.push(event.clone());
    }
}

/// A tool that returns its `text` input unchanged. It exists so the loop and
/// the pipeline can be exercised without touching files or processes.
#[derive(Debug)]
pub struct EchoTool;

impl Tool for EchoTool {
    fn name(&self) -> &str {
        "echo"
    }

    fn description(&self) -> &str {
        "Returns the given text unchanged."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": { "text": { "type": "string" } },
            "required": ["text"],
            "additionalProperties": false
        })
    }

    fn run(&self, input: Value) -> BoxFuture<'_, ToolOutput> {
        Box::pin(async move {
            let text = input
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            ToolOutput::ok(text)
        })
    }
}
