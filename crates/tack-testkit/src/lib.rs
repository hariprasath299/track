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
//! # resume_prompt = "..."     then start again, resume the session, and send this
//! # transcript = '''...'''    an earlier session's file, to resume instead of starting fresh
//! # undo = 1                  after the run, undo this many times
//!
//! [profile]                   # the project's `default` profile, as in a profile file
//! [profile.permissions]       # (the built-in default is "ask", which the
//! default = "allow"           #  test front end denies)
//!
//! [user_profile]              # the user's `default` profile, same shape
//!
//! [flags]                     # command-line flags
//! profile = "plan"            # the profile to load; "default" when left out
//! max_turns = 2
//! trust_project = true        # needed for the project's hooks and custom tools to load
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
//! [[http]]                    # pages served by a local mock HTTP server
//! path = "/page"
//! content_type = "text/html"
//! body = "<h1>Hello</h1>"
//! # status = 302              the default is 200
//! # location = "/page"        adds a Location header, for a redirect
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
//! error_contains = ["..."]    # for outcome = "error": parts of the message
//! project_trusted = false     # whether the project's commands were loaded
//! absent = ["late.txt"]       # workspace paths that must not exist
//! settle_ms = 3000            # wait this long before checking files
//! [expect.config]             # values of the merged profile, by dotted key
//! "loop.max_turns" = 2
//! [expect.metrics]            # values of the run's metrics, by dotted key
//! "tool_calls.read" = 1
//! [[expect.files]]            # workspace files that must have exactly this content
//! path = "notes.txt"
//! content = "hello\n"
//! ```
//!
//! The run loads the profile through the real loader: the built-in profile,
//! then `[user_profile]`, then `[profile]`, then `[flags]`. A profile that
//! fails to load counts as a run with the outcome `error` and no events.
//!
//! Every run is saved to a session file, as `tack run` does. With
//! `resume_prompt`, the expectations describe the second run. With `undo`,
//! files are checked after the undo.
//!
//! In `[profile]` and `[user_profile]`, the text `{helper}` is replaced by the
//! path of the `tack-test-helper` program, for use as a hook or custom tool
//! command (see `src/bin/tack-test-helper.rs`).
//!
//! In `[[script]]` tool inputs and expectations, the text `{server}` is
//! replaced by the address of the mock HTTP server, for example
//! `http://127.0.0.1:49152`.
//!
//! The `[[script]]` keys are those of `tack_providers::scripted::ScriptStep`.
//! `events` lists event types in order; a run of consecutive `text_delta`
//! events counts as one. Unknown keys anywhere are an error.
//!
//! A scenario that needs shell syntax differing between platforms is written
//! as two files, one with `platform = "unix"` and one with `platform =
//! "windows"`, so every platform still runs it.
//!
//! Scenarios have the profile's tools plus one that exists only here:
//! [`EchoTool`]. The test front end denies every permission request, as
//! headless mode does.

#![forbid(unsafe_code)]

pub mod mock_http;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::agent::Agent;
use tack_core::cancel::CancelToken;
use tack_core::event::{AgentEvent, Frontend, Outcome, PermissionReply, PermissionRequest};
use tack_core::metrics::RunMetrics;
use tack_core::model::{ModelRequest, ModelStream, Provider};
use tack_core::profile::{self, Flags, Profile, Sources, Trust};
use tack_core::session::Store;
use tack_core::tool::{BoxFuture, Tool, ToolContext, ToolOutput};
use tack_core::workspace::Workspace;
use tack_providers::scripted::{ScriptStep, ScriptedProvider};
use thiserror::Error;

use crate::mock_http::{MockServer, Route};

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
    /// If set: after the first run, a new agent resumes the session and is
    /// sent this. The expectations then describe that second run.
    pub resume_prompt: Option<String>,
    /// If set: the content of an earlier session's file. The run resumes
    /// that session instead of starting a new one.
    pub transcript: Option<String>,
    /// How many times to undo after the run.
    #[serde(default)]
    pub undo: u32,
    /// The project's `default` profile. Not written when empty.
    #[serde(default)]
    pub profile: toml::Table,
    /// The user's `default` profile. Not written when empty.
    #[serde(default)]
    pub user_profile: toml::Table,
    /// Command-line flags.
    #[serde(default)]
    pub flags: ScenarioFlags,
    /// Files in the workspace before the run.
    #[serde(default)]
    pub files: Vec<FileSpec>,
    /// Files in a second temporary folder outside the workspace.
    #[serde(default)]
    pub outside_files: Vec<FileSpec>,
    /// Workspace paths to create as links to the outside folder.
    #[serde(default)]
    pub links_to_outside: Vec<String>,
    /// Pages served by a local mock HTTP server during the run.
    #[serde(default)]
    pub http: Vec<Page>,
    /// The model's replies, one per model call.
    #[serde(default)]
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

/// The command-line flags a scenario passes.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioFlags {
    /// `--profile`. The profile `default` when left out.
    pub profile: Option<String>,
    /// `--max-turns`.
    pub max_turns: Option<u32>,
    /// `--trust-project`.
    #[serde(default)]
    pub trust_project: bool,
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

/// One page of the mock HTTP server: the answer to `GET <path>`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// The path, starting with `/`.
    pub path: String,
    /// The status code. 200 when left out.
    pub status: Option<u16>,
    /// The `Content-Type` header.
    #[serde(default)]
    pub content_type: String,
    /// If set, a `Location` header with this value (for redirects).
    pub location: Option<String>,
    /// The body.
    #[serde(default)]
    pub body: String,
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
    /// Pieces of text the error message must contain.
    #[serde(default)]
    pub error_contains: Vec<String>,
    /// Whether the project's hooks and custom tools were loaded. Not checked
    /// when left out.
    pub project_trusted: Option<bool>,
    /// Values the merged profile must have, by dotted key.
    #[serde(default)]
    pub config: toml::Table,
    /// Values the run's metrics must have, by dotted key.
    #[serde(default)]
    pub metrics: toml::Table,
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
///
/// `helper` is the path of the `tack-test-helper` program.
pub async fn run(scenario: &Scenario, helper: &Path) -> Vec<String> {
    match tokio::time::timeout(SCENARIO_TIMEOUT, run_unlimited(scenario, helper)).await {
        Ok(Ok(problems)) => problems,
        Ok(Err(error)) => vec![format!("setup failed: {error}")],
        Err(_) => vec![format!(
            "the scenario did not finish within {} seconds",
            SCENARIO_TIMEOUT.as_secs()
        )],
    }
}

/// What a run produced, for comparing with the expectations.
struct Observed {
    outcome: Outcome,
    events: Vec<AgentEvent>,
    /// The merged profile, if it loaded.
    profile: Option<Profile>,
    /// Whether the project's commands were loaded, if it defines any.
    project_trusted: Option<bool>,
    /// The metrics of the run, from its last event.
    metrics: Option<RunMetrics>,
}

async fn run_unlimited(scenario: &Scenario, helper: &Path) -> std::io::Result<Vec<String>> {
    // Set up the workspace, the folder outside it, and the user's config folder.
    let workspace_dir = tempfile::tempdir()?;
    let outside_dir = tempfile::tempdir()?;
    let user_dir = tempfile::tempdir()?;
    write_files(workspace_dir.path(), &scenario.files)?;
    write_files(outside_dir.path(), &scenario.outside_files)?;
    for link in &scenario.links_to_outside {
        link_folder(&workspace_dir.path().join(link), outside_dir.path())?;
    }
    let sources = Sources {
        user_dir: Some(user_dir.path().to_path_buf()),
        workspace: workspace_dir.path().to_path_buf(),
    };
    let helper = helper.to_string_lossy();
    write_profile(
        &sources.project_dir().join("default.toml"),
        &scenario.profile,
        &helper,
    )?;
    write_profile(
        &user_dir.path().join("profiles").join("default.toml"),
        &scenario.user_profile,
        &helper,
    )?;

    let observed = observe(scenario, &sources).await?;

    let expect = &scenario.expect;
    tokio::time::sleep(Duration::from_millis(expect.settle_ms)).await;
    let mut problems = compare_run(expect, &observed);
    compare_files(expect, workspace_dir.path(), &mut problems);
    Ok(problems)
}

/// Loads the profile and runs the agent, as `tack run` would.
async fn observe(scenario: &Scenario, sources: &Sources) -> std::io::Result<Observed> {
    let failed_before_start = |message: String| Observed {
        outcome: Outcome::Error { message },
        events: Vec::new(),
        profile: None,
        project_trusted: None,
        metrics: None,
    };

    let flags = Flags {
        max_turns: scenario.flags.max_turns,
        script: None,
    };
    let trust = if scenario.flags.trust_project {
        Trust::Project
    } else {
        Trust::StoredOnly
    };
    let name = scenario.flags.profile.as_deref().unwrap_or("default");
    let loaded = match profile::load(name, sources, &flags, trust) {
        Ok(loaded) => loaded,
        Err(error) => return Ok(failed_before_start(error.to_string())),
    };
    let project_trusted = loaded.project_commands.map(|commands| commands.trusted);

    // Sessions are saved as `tack run` saves them, in a folder of their own.
    let data_dir = tempfile::tempdir()?;
    let store = Store::new(data_dir.path());
    // The mock HTTP server, and the script with its address filled in.
    let routes = scenario
        .http
        .iter()
        .map(|page| {
            let route = Route::new("GET", &page.path, &page.content_type, &page.body)
                .with_status(page.status.unwrap_or(200));
            match &page.location {
                Some(location) => route.with_header("Location", location),
                None => route,
            }
        })
        .collect();
    let server = MockServer::start(routes).await?;
    let script = with_server_address(&scenario.script, &server.url());
    let provider = Arc::new(ScriptedProvider::new(script));
    let cancel = CancelToken::new();
    if let Some(delay) = scenario.cancel_after_ms {
        let cancel = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            cancel.cancel();
        });
    }

    // One pass per prompt. Each pass builds a new agent, as a new `tack`
    // process would. The second pass, if there is one, resumes the session.
    let mut prompts = vec![(scenario.prompt.as_str(), scenario.transcript.is_some())];
    prompts.extend(
        scenario
            .resume_prompt
            .as_deref()
            .map(|prompt| (prompt, true)),
    );
    if let Some(transcript) = &scenario.transcript {
        let file = store.file(&sources.workspace, "earlier");
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(file, transcript)?;
    }

    let mut observed = failed_before_start("the scenario has no prompt".to_string());
    for (prompt, resume) in prompts {
        let (restored, transcript) = if resume {
            let id = store
                .latest(&sources.workspace)
                .map_err(std::io::Error::other)?;
            let (restored, transcript) = store
                .resume(&sources.workspace, &id)
                .map_err(std::io::Error::other)?;
            (Some(restored), transcript)
        } else {
            let transcript = store
                .create(&sources.workspace, name)
                .map_err(std::io::Error::other)?;
            (None, transcript)
        };

        let workspace = Workspace::new(&sources.workspace).map_err(std::io::Error::other)?;
        let mut agent = match Agent::new(
            Box::new(Shared(Arc::clone(&provider))),
            loaded.profile.clone(),
            workspace,
            transcript.id().to_string(),
        ) {
            Ok(agent) => agent,
            Err(error) => return Ok(failed_before_start(error.to_string())),
        };
        agent.register_tool(Box::new(EchoTool));
        agent.record_to(transcript);
        if let Some(restored) = restored {
            agent.restore(restored);
        }

        let mut recorder = Recorder::default();
        let outcome = agent.run(prompt, &mut recorder, &cancel).await;
        for _ in 0..scenario.undo {
            agent.undo();
        }
        let metrics = recorder.events.iter().find_map(|event| match event {
            AgentEvent::RunFinished { metrics, .. } => Some(metrics.clone()),
            _ => None,
        });
        observed = Observed {
            outcome,
            events: recorder.events,
            profile: Some(agent.profile().clone()),
            project_trusted,
            metrics,
        };
    }
    Ok(observed)
}

/// Replaces `{server}` in a script's tool inputs and expectations.
fn with_server_address(script: &[ScriptStep], address: &str) -> Vec<ScriptStep> {
    fn fill(value: &mut Value, address: &str) {
        match value {
            Value::String(text) => *text = text.replace("{server}", address),
            Value::Array(items) => items.iter_mut().for_each(|item| fill(item, address)),
            Value::Object(fields) => fields.values_mut().for_each(|item| fill(item, address)),
            _ => {}
        }
    }
    let mut script = script.to_vec();
    for step in &mut script {
        for call in &mut step.tool_calls {
            fill(&mut call.input, address);
        }
        let expectations = step
            .expect_request_contains
            .iter_mut()
            .chain(&mut step.expect_request_excludes);
        for text in expectations {
            *text = text.replace("{server}", address);
        }
    }
    script
}

/// Lets several agents, one after another, draw on one script.
struct Shared(Arc<ScriptedProvider>);

impl Provider for Shared {
    fn stream(&self, request: ModelRequest) -> ModelStream {
        self.0.stream(request)
    }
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

/// Writes an inline profile to `path`, with `{helper}` filled in. Writes
/// nothing for an empty profile, so that layer then does not exist.
fn write_profile(path: &Path, profile: &toml::Table, helper: &str) -> std::io::Result<()> {
    if profile.is_empty() {
        return Ok(());
    }
    let mut profile = toml::Value::Table(profile.clone());
    fill_in_helper(&mut profile, helper);
    let text = toml::to_string(&profile).map_err(std::io::Error::other)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)
}

/// Replaces `{helper}` in every string of a TOML value.
fn fill_in_helper(value: &mut toml::Value, helper: &str) {
    match value {
        toml::Value::String(text) => *text = text.replace("{helper}", helper),
        toml::Value::Array(items) => {
            for item in items {
                fill_in_helper(item, helper);
            }
        }
        toml::Value::Table(table) => {
            for (_, item) in table.iter_mut() {
                fill_in_helper(item, helper);
            }
        }
        _ => {}
    }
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

fn compare_run(expect: &Expect, observed: &Observed) -> Vec<String> {
    let outcome = &observed.outcome;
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
    for expected in &expect.error_contains {
        match outcome {
            Outcome::Error { message } if message.contains(expected.as_str()) => {}
            other => problems.push(format!(
                "error: expected a message containing {expected:?}, got {other:?}"
            )),
        }
    }
    if let Some(expected) = &expect.events {
        let mut actual: Vec<String> = observed.events.iter().map(event_type).collect();
        actual.dedup_by(|next, previous| next == "text_delta" && previous == "text_delta");
        if actual != *expected {
            problems.push(format!("events: expected {expected:?}, got {actual:?}"));
        }
    }
    if let Some(expected) = expect.project_trusted
        && observed.project_trusted != Some(expected)
    {
        problems.push(format!(
            "project trusted: expected {expected}, got {:?} (None means the project defines \
             no commands)",
            observed.project_trusted
        ));
    }
    let profile = observed
        .profile
        .as_ref()
        .and_then(|profile| toml::Value::try_from(profile).ok());
    compare_values("config", &expect.config, profile.as_ref(), &mut problems);
    let metrics = observed
        .metrics
        .as_ref()
        .and_then(|metrics| toml::Value::try_from(metrics).ok());
    compare_values("metrics", &expect.metrics, metrics.as_ref(), &mut problems);
    problems
}

/// Checks that `actual` holds each expected value at its dotted key.
fn compare_values(
    what: &str,
    expected: &toml::Table,
    actual: Option<&toml::Value>,
    problems: &mut Vec<String>,
) {
    for (key, expected) in expected {
        let found = actual.and_then(|actual| {
            key.split('.')
                .try_fold(actual, |value, part| value.get(part))
        });
        if found != Some(expected) {
            problems.push(format!("{what} {key}: expected {expected}, got {found:?}"));
        }
    }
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
