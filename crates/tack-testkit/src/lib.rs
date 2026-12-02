//! `tack-testkit`: test support, never shipped in the binary.
//!
//! This crate exists so every scenario in `scenarios/` is run the same way:
//! [`load`] reads a scenario file and [`run`] executes it in a temporary
//! workspace against the real core with the scripted provider, then compares
//! what happened with what the file expects.
//!
//! # Scenario file format
//!
//! ```toml
//! name = "What this scenario proves"
//! prompt = "The user's input"
//! # platform = "unix"         run only on unix or only on windows
//! # cancel_after_ms = 500     cancel the run this long after it starts
//!
//! [profile.loop]              # optional inline profile, shaped like a profile file
//! max_turns = 2
//! [profile.context]
//! tool_output_max_bytes = 600
//! [profile.tools.shell]
//! timeout_secs = 5
//! [profile.permissions]       # default is "ask", which the test front end denies
//! default = "allow"
//! [[profile.permissions.rules]]
//! tool = "write"
//! action = "deny"
//!
//! [[files]]                   # files in the workspace before the run
//! path = "notes.txt"
//! content = "hello\n"
//!
//! [[outside_files]]           # files in a second folder, outside the workspace
//! path = "secret.txt"
//! content = "..."
//! links_to_outside = ["escape"]   # workspace paths that link to that folder
//!
//! [[script]]                  # one table per model call, in order
//! text = "Text the model writes"
//! tool_calls = [{ name = "read", input = { path = "notes.txt" } }]
//! # error = "..."             ends the reply with a provider error
//! # usage = { input_tokens = 10, output_tokens = 5 }
//! # delay_ms = 50
//! # expect_request_contains = ["text that must be in this request"]
//!
//! [expect]
//! outcome = "finished"        # finished | max_turns | error | cancelled
//! exit_code = 0
//! events = ["text_delta", "turn_finished", "run_finished"]   # optional
//! error_contains = "..."      # optional, for outcome = "error"
//! absent = ["late.txt"]       # workspace paths that must not exist
//! settle_ms = 3000            # wait this long before checking files
//! [[expect.files]]            # workspace files that must have exactly this content
//! path = "notes.txt"
//! content = "hello\n"
//! ```
//!
//! The `[[script]]` keys are those of `tack_providers::scripted::ScriptStep`.
//! `events` lists event types in order; a run of consecutive `text_delta`
//! events counts as one. Unknown keys anywhere are an error.
//!
//! A scenario that needs shell syntax differing between platforms is written
//! as two files, one with `platform = "unix"` and one with `platform =
//! "windows"`, so every platform still runs it.
//!
//! Scenarios have every built-in tool plus one that exists only here:
//! [`EchoTool`]. The test front end denies every permission request, as
//! headless mode does.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::agent::{Agent, AgentConfig};
use tack_core::cancel::CancelToken;
use tack_core::event::{AgentEvent, Frontend, Outcome, PermissionReply, PermissionRequest};
use tack_core::permission::Permissions;
use tack_core::tool::{BoxFuture, Tool, ToolContext, ToolOutput};
use tack_core::tools::shell::ShellSettings;
use tack_core::workspace::Workspace;
use tack_providers::scripted::{ScriptStep, ScriptedProvider};
use thiserror::Error;

/// A scenario that runs longer than this has hung and fails.
const SCENARIO_TIMEOUT: Duration = Duration::from_secs(60);

/// One scenario file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// What the scenario proves.
    pub name: String,
    /// The user's input.
    pub prompt: String,
    /// If set, the only platform the scenario runs on.
    pub platform: Option<Platform>,
    /// If set, the run is cancelled this many milliseconds after it starts.
    pub cancel_after_ms: Option<u64>,
    /// Settings that differ from the defaults.
    #[serde(default)]
    pub profile: InlineProfile,
    /// Files in the workspace before the run.
    #[serde(default)]
    pub files: Vec<FileSpec>,
    /// Files in a second temporary folder outside the workspace.
    #[serde(default)]
    pub outside_files: Vec<FileSpec>,
    /// Workspace paths to create as links to the outside folder.
    #[serde(default)]
    pub links_to_outside: Vec<String>,
    /// The model's replies, one per model call.
    pub script: Vec<ScriptStep>,
    /// What must be true after the run.
    pub expect: Expect,
}

/// A family of operating systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    /// Linux, macOS, and other Unix systems.
    Unix,
    /// Windows.
    Windows,
}

impl Scenario {
    /// False when the scenario is marked for a platform other than this one.
    pub fn runs_here(&self) -> bool {
        match self.platform {
            None => true,
            Some(Platform::Windows) => cfg!(windows),
            Some(Platform::Unix) => cfg!(unix),
        }
    }
}

/// A file and its content. Paths use `/` and are relative.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSpec {
    /// The path.
    pub path: String,
    /// The exact content.
    pub content: String,
}

/// The part of a profile a scenario can set. It grows with the profile system
/// (Phase 3) and keeps the shape of a profile file.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InlineProfile {
    /// The `[profile.loop]` table.
    #[serde(rename = "loop")]
    pub loop_settings: LoopSettings,
    /// The `[profile.context]` table.
    pub context: ContextSettings,
    /// The `[profile.tools]` table.
    pub tools: ToolsSettings,
    /// The `[profile.permissions]` table.
    pub permissions: Permissions,
}

/// The `[loop]` table of a profile.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopSettings {
    /// The most turns one run may take.
    pub max_turns: Option<u32>,
}

/// The `[context]` table of a profile.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextSettings {
    /// The size limit for one tool's output, in bytes.
    pub tool_output_max_bytes: Option<usize>,
}

/// The `[tools]` table of a profile.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolsSettings {
    /// The `[tools.shell]` table.
    pub shell: ShellSettings,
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
    /// Workspace files that must exist with exactly this content.
    #[serde(default)]
    pub files: Vec<FileSpec>,
    /// Workspace paths that must not exist.
    #[serde(default)]
    pub absent: Vec<String>,
    /// How long to wait after the run before checking files, in milliseconds.
    /// Used to prove that a killed process did not carry on working.
    #[serde(default)]
    pub settle_ms: u64,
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
    match tokio::time::timeout(SCENARIO_TIMEOUT, run_unlimited(scenario)).await {
        Ok(Ok(problems)) => problems,
        Ok(Err(error)) => vec![format!("setup failed: {error}")],
        Err(_) => vec![format!(
            "the scenario did not finish within {} seconds",
            SCENARIO_TIMEOUT.as_secs()
        )],
    }
}

async fn run_unlimited(scenario: &Scenario) -> std::io::Result<Vec<String>> {
    // Set up the workspace, and the folder outside it.
    let workspace_dir = tempfile::tempdir()?;
    let outside_dir = tempfile::tempdir()?;
    write_files(workspace_dir.path(), &scenario.files)?;
    write_files(outside_dir.path(), &scenario.outside_files)?;
    for link in &scenario.links_to_outside {
        link_folder(&workspace_dir.path().join(link), outside_dir.path())?;
    }
    let workspace = Workspace::new(workspace_dir.path()).map_err(std::io::Error::other)?;

    // Build the agent from the inline profile.
    let profile = &scenario.profile;
    profile
        .permissions
        .validate()
        .map_err(std::io::Error::other)?;
    let mut config = AgentConfig {
        permissions: profile.permissions.clone(),
        shell: profile.tools.shell.clone(),
        ..AgentConfig::default()
    };
    if let Some(max_turns) = profile.loop_settings.max_turns {
        config.max_turns = max_turns;
    }
    if let Some(max_bytes) = profile.context.tool_output_max_bytes {
        config.tool_output_max_bytes = max_bytes;
    }
    let mut tools = tack_core::tools::builtin();
    tools.register(Box::new(EchoTool));
    let provider = ScriptedProvider::new(scenario.script.clone());
    let mut agent = Agent::new(Box::new(provider), tools, config, workspace);

    // Run, cancelling part-way if the scenario asks for it.
    let cancel = CancelToken::new();
    if let Some(delay) = scenario.cancel_after_ms {
        let cancel = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            cancel.cancel();
        });
    }
    let mut recorder = Recorder::default();
    let outcome = agent.run(&scenario.prompt, &mut recorder, &cancel).await;

    // Compare.
    let expect = &scenario.expect;
    tokio::time::sleep(Duration::from_millis(expect.settle_ms)).await;
    let mut problems = compare_run(expect, &outcome, &recorder.events);
    compare_files(expect, workspace_dir.path(), &mut problems);
    Ok(problems)
}

fn write_files(root: &Path, files: &[FileSpec]) -> std::io::Result<()> {
    for file in files {
        let path = root.join(&file.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, &file.content)?;
    }
    Ok(())
}

/// Makes `link` a folder link to `target`.
#[cfg(unix)]
fn link_folder(link: &Path, target: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Makes `link` a folder link to `target`.
///
/// This is a junction rather than a symlink: creating a symlink on Windows
/// needs a privilege that ordinary accounts lack. Both are followed when a
/// path is resolved, which is what the scenarios test.
#[cfg(windows)]
fn link_folder(link: &Path, target: &Path) -> std::io::Result<()> {
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("`mklink /J` failed"))
    }
}

fn compare_run(expect: &Expect, outcome: &Outcome, events: &[AgentEvent]) -> Vec<String> {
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

fn compare_files(expect: &Expect, workspace: &Path, problems: &mut Vec<String>) {
    for file in &expect.files {
        match std::fs::read_to_string(workspace.join(&file.path)) {
            Ok(content) if content == file.content => {}
            Ok(content) => problems.push(format!(
                "file {}: expected {:?}, got {content:?}",
                file.path, file.content
            )),
            Err(error) => problems.push(format!("file {}: {error}", file.path)),
        }
    }
    for path in &expect.absent {
        if workspace.join(path).exists() {
            problems.push(format!("file {path}: should not exist, but it does"));
        }
    }
}

/// The `type` tag an event has when written as JSON, for example `tool_started`.
fn event_type(event: &AgentEvent) -> String {
    serde_json::to_value(event)
        .ok()
        .and_then(|json| json.get("type").and_then(Value::as_str).map(String::from))
        .unwrap_or_else(|| "unknown".to_string())
}

/// A front end that keeps every event and, like headless mode, denies every
/// permission request.
#[derive(Debug, Default)]
pub struct Recorder {
    /// The events received so far, in order.
    pub events: Vec<AgentEvent>,
}

impl Frontend for Recorder {
    fn on_event(&mut self, event: &AgentEvent) {
        self.events.push(event.clone());
    }

    fn ask_permission<'a>(
        &'a mut self,
        _request: &'a PermissionRequest,
    ) -> BoxFuture<'a, PermissionReply> {
        Box::pin(async { PermissionReply::Deny })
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

    fn run<'a>(&'a self, input: Value, _context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move {
            let text = input
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            ToolOutput::ok(text)
        })
    }
}
