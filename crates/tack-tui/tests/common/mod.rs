//! Shared by the TUI tests: drawing a state to text, comparing it with a
//! saved snapshot, and running the interface against a scripted model with
//! no terminal.

// Each test file uses a different part of this module.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use regex::Regex;
use tack_core::agent::Agent;
use tack_core::model::Provider;
use tack_core::profile::{self, Flags, Sources, Trust};
use tack_core::secrets::Secrets;
use tack_core::session::Store;
use tack_core::workspace::Workspace;
use tack_providers::scripted::{ScriptedProvider, load_script};
use tack_tui::app::{App, Setup};
use tack_tui::state::AppState;
use tack_tui::view;
use tack_tui::worker::WorkerEvent;
use tokio::sync::mpsc::UnboundedReceiver;

/// Draws `state` on a screen of the given size and returns it as text, one
/// line per row, without trailing spaces. Only the characters are kept:
/// whatever the screen says must be said without colour.
pub fn screen(state: &AppState, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| view::render(state, frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..height {
        let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
        text.push_str(row.trim_end());
        text.push('\n');
    }
    text
}

/// Compares `actual` with the snapshot file `tests/snapshots/<name>.txt`.
///
/// To create or update snapshots, run the tests with the environment
/// variable `TACK_UPDATE_SNAPSHOTS=1`, then read the changed files: a
/// snapshot is only worth something if a person has looked at it.
pub fn assert_snapshot(name: &str, actual: &str) {
    let actual = normalise(actual);
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "snapshots"]
        .iter()
        .collect::<PathBuf>()
        .join(format!("{name}.txt"));
    if std::env::var_os("TACK_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| {
            panic!(
                "no snapshot {}. Run with TACK_UPDATE_SNAPSHOTS=1",
                path.display()
            )
        })
        .replace("\r\n", "\n");
    assert!(
        actual == expected,
        "the screen does not match the snapshot `{name}`.\n--- expected ---\n{expected}\n--- actual ---\n{actual}"
    );
}

/// Replaces what differs from run to run: session ids, times, and token
/// estimates that depend on the length of the temporary folder's path.
fn normalise(text: &str) -> String {
    let rules = [
        (r"\d{8}-\d{6}-[0-9a-f]+", "<session>"),
        (r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}", "<time>"),
        (
            r"about \d+ tokens before, \d+ after",
            "about <n> tokens before, <n> after",
        ),
    ];
    rules
        .iter()
        .fold(text.to_string(), |text, (pattern, replacement)| {
            Regex::new(pattern)
                .unwrap()
                .replace_all(&text, *replacement)
                .into_owned()
        })
}

/// A key press without modifiers.
pub fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// The interface running against a scripted model, in temporary folders.
pub struct Harness {
    pub app: App,
    events: UnboundedReceiver<WorkerEvent>,
    /// The project folder.
    pub project: PathBuf,
    /// tack's data folder (sessions and the metrics log).
    pub data: PathBuf,
    _keep: tempfile::TempDir,
}

impl Harness {
    /// Starts the interface in a project the user has trusted. `script` is
    /// the scripted model's replies, as TOML. `project_profile` is the
    /// content of the project's `default` profile, or empty for none.
    pub async fn new(script: &str, project_profile: &str) -> Self {
        Self::start(script, project_profile, Trust::Project).await
    }

    /// The same, in a project the user has not trusted yet.
    pub async fn untrusted(script: &str, project_profile: &str) -> Self {
        Self::start(script, project_profile, Trust::StoredOnly).await
    }

    async fn start(script: &str, project_profile: &str, trust: Trust) -> Self {
        let keep = tempfile::tempdir().unwrap();
        let project = keep.path().join("project");
        let data = keep.path().join("data");
        std::fs::create_dir_all(&project).unwrap();
        if !project_profile.is_empty() {
            write(
                &project.join(".tack").join("profiles").join("default.toml"),
                project_profile,
            );
        }
        let script_file = keep.path().join("script.toml");
        write(&script_file, script);

        let sources = Sources {
            user_dir: Some(keep.path().join("config")),
            workspace: project.clone(),
        };
        let flags = Flags::default();
        let loaded = profile::load("default", &sources, &flags, trust).unwrap();
        let untrusted = loaded.project_commands.filter(|commands| !commands.trusted);

        let sessions = Store::new(&data);
        let transcript = sessions.create(&project, "default").unwrap();
        let steps = if script.trim().is_empty() {
            Vec::new()
        } else {
            load_script(&script_file).unwrap()
        };
        let provider = ScriptedProvider::new(steps);
        let mut agent = Agent::new(
            Box::new(provider),
            loaded.profile.clone(),
            Workspace::new(&project).unwrap(),
            transcript.id().to_string(),
        )
        .unwrap();
        agent.record_to(transcript);

        let (app, events) = App::new(Setup {
            agent,
            profile: loaded.profile,
            sources,
            flags,
            sessions,
            metrics_log: data.join("metrics.jsonl"),
            untrusted,
            // A profile switch gets a model with nothing to say.
            provider_for: Box::new(|_| {
                let provider: Box<dyn Provider> = Box::new(ScriptedProvider::new(Vec::new()));
                Ok((provider, Secrets::default()))
            }),
        });
        let mut harness = Self {
            app,
            events,
            project,
            data,
            _keep: keep,
        };
        harness.settle().await;
        harness
    }

    /// Presses one key.
    pub fn press(&mut self, code: KeyCode) {
        self.app.on_key(key(code));
    }

    /// Types `text` and presses Enter.
    pub fn enter(&mut self, text: &str) {
        for character in text.chars() {
            self.press(KeyCode::Char(character));
        }
        self.press(KeyCode::Enter);
    }

    /// Lets the agent work until it is waiting for the user: it has gone
    /// quiet, and it is either idle or showing a dialog.
    pub async fn settle(&mut self) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            match tokio::time::timeout(Duration::from_millis(250), self.events.recv()).await {
                Ok(Some(event)) => self.app.on_worker(event),
                Ok(None) => return,
                Err(_) if !self.app.state.running || self.app.state.dialog.is_some() => return,
                Err(_) => {}
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the interface did not settle within 30 seconds"
            );
        }
    }

    /// The screen at the usual test size.
    pub fn screen(&self) -> String {
        screen(&self.app.state, 80, 24)
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}
