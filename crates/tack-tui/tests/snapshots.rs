//! Snapshot tests: a state is built by sending messages through the update
//! function, drawn on a test screen, and compared with a saved text file in
//! `tests/snapshots/`.
//!
//! The first group needs no agent at all. The second runs slash commands
//! that do need one, against a scripted model.

mod common;

use common::{Harness, assert_snapshot, key, screen};
use ratatui::crossterm::event::KeyCode;
use serde_json::json;
use tack_core::event::{AgentEvent, Outcome, PermissionRequest, ToolStatus};
use tack_core::metrics::RunMetrics;
use tack_core::model::{StopReason, Usage};
use tack_tui::state::{AppState, Status};
use tack_tui::update::{Msg, update};

/// A state with a filled-in status bar.
fn state() -> AppState {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::Status(Status {
            profile: "default".to_string(),
            model: "scripted".to_string(),
            workspace: "project".to_string(),
            context_tokens: 1200,
            context_limit: 160_000,
            input_tokens: 0,
            output_tokens: 0,
        }),
    );
    state
}

fn send(state: &mut AppState, events: Vec<AgentEvent>) {
    for event in events {
        update(state, Msg::Agent(event));
    }
}

fn type_and_enter(state: &mut AppState, text: &str) {
    for character in text.chars() {
        update(state, Msg::Key(key(KeyCode::Char(character))));
    }
    update(state, Msg::Key(key(KeyCode::Enter)));
}

fn tool(id: &str, name: &str, input: serde_json::Value) -> AgentEvent {
    AgentEvent::ToolStarted {
        id: id.to_string(),
        name: name.to_string(),
        input,
    }
}

fn result(id: &str, name: &str, status: ToolStatus, is_error: bool, content: &str) -> AgentEvent {
    AgentEvent::ToolFinished {
        id: id.to_string(),
        name: name.to_string(),
        status,
        content: content.to_string(),
        is_error,
    }
}

fn turn_finished(usage: Option<Usage>) -> AgentEvent {
    AgentEvent::TurnFinished {
        turn: 1,
        stop_reason: StopReason::EndTurn,
        usage,
        context_tokens: 2400,
    }
}

fn run_finished(outcome: Outcome) -> AgentEvent {
    AgentEvent::RunFinished {
        outcome,
        metrics: RunMetrics::default(),
    }
}

#[test]
fn transcript() {
    let mut state = state();
    type_and_enter(&mut state, "What does this project do?");
    // Text arrives in pieces and is joined.
    send(
        &mut state,
        vec![
            AgentEvent::TextDelta {
                text: "It is a terminal coding agent. ".to_string(),
            },
            AgentEvent::TextDelta {
                text: "Its harness is customised through profiles and hooks, which are plain files a user can edit.".to_string(),
            },
            turn_finished(Some(Usage {
                input_tokens: 812,
                output_tokens: 31,
            })),
            run_finished(Outcome::Finished),
        ],
    );
    type_and_enter(&mut state, "And who wrote it?");
    send(
        &mut state,
        vec![run_finished(Outcome::Error {
            message: "The provider rejected the request.".to_string(),
        })],
    );
    assert_snapshot("transcript", &screen(&state, 80, 24));
}

#[test]
fn tool_cards() {
    let mut state = state();
    type_and_enter(&mut state, "Look around.");
    send(
        &mut state,
        vec![
            tool("1", "read", json!({ "path": "notes.txt" })),
            result(
                "1",
                "read",
                ToolStatus::Ran,
                false,
                "     1\talpha\n     2\tbeta\n",
            ),
            tool("2", "shell", json!({ "command": "cargo test" })),
            result(
                "2",
                "shell",
                ToolStatus::Ran,
                true,
                "test a ... FAILED\nassertion failed\nmore\nExit code: 101",
            ),
            tool("3", "write", json!({ "path": "x.txt", "content": "x" })),
            result(
                "3",
                "write",
                ToolStatus::Denied,
                true,
                "Permission denied: this call to `write` needed the user's approval and did not get it.",
            ),
            tool("4", "shell", json!({ "command": "rm -rf build" })),
            result(
                "4",
                "shell",
                ToolStatus::Blocked,
                true,
                "A pre_tool hook blocked this call to `shell`: not allowed",
            ),
            tool("5", "grep", json!({ "pattern": "TODO" })),
        ],
    );
    // Collapsed: one line per call, plus the reason for each failure.
    assert_snapshot("tool-cards-collapsed", &screen(&state, 80, 24));

    // Ctrl+O shows the output of every call.
    state.expand_tools = true;
    assert_snapshot("tool-cards-expanded", &screen(&state, 80, 24));
}

#[test]
fn diff() {
    let mut state = state();
    state.expand_tools = true;
    type_and_enter(&mut state, "Rename the function.");
    send(
        &mut state,
        vec![
            tool(
                "1",
                "edit",
                json!({
                    "path": "src/main.rs",
                    "old_string": "fn old_name() {\n    work();\n}",
                    "new_string": "fn new_name() {\n    work();\n    log();\n}",
                }),
            ),
            result(
                "1",
                "edit",
                ToolStatus::Ran,
                false,
                "Edited `src/main.rs`: replaced 1 place.",
            ),
            tool(
                "2",
                "write",
                json!({ "path": "NOTES.md", "content": "# Notes\n\nRenamed.\n" }),
            ),
            result(
                "2",
                "write",
                ToolStatus::Ran,
                false,
                "Created `NOTES.md` (18 bytes).",
            ),
        ],
    );
    assert_snapshot("diff", &screen(&state, 80, 24));
}

#[test]
fn permission_dialog() {
    let mut state = state();
    type_and_enter(&mut state, "Run the tests.");
    send(
        &mut state,
        vec![tool(
            "1",
            "shell",
            json!({ "command": "cargo test --workspace" }),
        )],
    );
    update(
        &mut state,
        Msg::AskPermission(PermissionRequest {
            tool: "shell".to_string(),
            input: json!({ "command": "cargo test --workspace" }),
        }),
    );
    assert_snapshot("permission-dialog-command", &screen(&state, 80, 24));

    // For an edit, the dialog shows the diff.
    update(
        &mut state,
        Msg::AskPermission(PermissionRequest {
            tool: "edit".to_string(),
            input: json!({
                "path": "src/lib.rs",
                "old_string": "let limit = 10;",
                "new_string": "let limit = 20;",
            }),
        }),
    );
    assert_snapshot("permission-dialog-diff", &screen(&state, 80, 24));
}

#[test]
fn trust_dialog() {
    let mut state = state();
    update(
        &mut state,
        Msg::AskTrust(vec![
            "pre_tool hook (for tools matching `shell`): python .tack/hooks/check_command.py"
                .to_string(),
            "custom tool `run_tests`: cargo test {filter}".to_string(),
            "permission rule: allow `shell` for commands matching `cargo test*`".to_string(),
        ]),
    );
    assert_snapshot("trust-dialog", &screen(&state, 80, 24));
}

#[test]
fn task_panel() {
    let mut state = state();
    type_and_enter(&mut state, "Fix the bug.");
    let todos = serde_json::from_value(json!([
        { "content": "Read the failing test", "status": "completed" },
        { "content": "Find the cause in the parser module", "status": "in_progress" },
        { "content": "Fix it", "status": "pending" },
    ]))
    .unwrap();
    send(&mut state, vec![AgentEvent::TodosChanged { todos }]);
    // Hidden: the status bar still counts the tasks.
    assert_snapshot("task-panel-hidden", &screen(&state, 80, 24));

    state.show_todos = true;
    assert_snapshot("task-panel", &screen(&state, 80, 24));
}

#[test]
fn narrow_terminal() {
    let mut state = state();
    state.show_todos = true;
    type_and_enter(&mut state, "Summarise the README for me, please.");
    let todos =
        serde_json::from_value(json!([{ "content": "Read", "status": "pending" }])).unwrap();
    send(
        &mut state,
        vec![
            AgentEvent::TodosChanged { todos },
            tool("1", "read", json!({ "path": "README.md" })),
            result("1", "read", ToolStatus::Ran, false, "     1\t# tack\n"),
            AgentEvent::TextDelta {
                text: "It describes a terminal coding agent with a customisable harness."
                    .to_string(),
            },
        ],
    );
    update(
        &mut state,
        Msg::AskPermission(PermissionRequest {
            tool: "shell".to_string(),
            input: json!({ "command": "git log --oneline -20" }),
        }),
    );
    assert_snapshot("narrow-terminal", &screen(&state, 40, 20));

    // Narrow, without the dialog.
    state.dialog = None;
    assert_snapshot("narrow-terminal-no-dialog", &screen(&state, 40, 20));
}

#[test]
fn slash_help_clear_quit_and_unknown() {
    let mut state = state();
    type_and_enter(&mut state, "/help");
    type_and_enter(&mut state, "/nonsense");
    assert_snapshot("slash-help", &screen(&state, 80, 30));

    type_and_enter(&mut state, "/clear");
    assert_snapshot("slash-clear", &screen(&state, 80, 24));

    assert!(!state.should_quit);
    type_and_enter(&mut state, "/quit");
    assert!(state.should_quit);
}

/// A model that answers twice and then writes a summary.
const THREE_REPLIES: &str = r#"
[[script]]
text = "First answer."

[[script]]
text = "Second answer."

[[script]]
text = "The user asked two questions and got two answers."
"#;

#[tokio::test]
async fn slash_profile() {
    let mut harness = Harness::new("", "").await;
    harness.enter("/profile");
    harness.settle().await;
    harness.enter("/profile plan");
    harness.settle().await;
    assert_snapshot("slash-profile", &harness.screen());

    // An unknown profile is reported, and the active one stays. (Not in the
    // snapshot: the message lists the files it looked for, and their paths
    // differ from run to run.)
    harness.enter("/profile nonexistent");
    harness.settle().await;
    let screen = harness.screen();
    assert!(
        screen.contains("there is no profile named `nonexistent`"),
        "{screen}"
    );
    assert!(screen.contains(" profile plan | "), "{screen}");
}

#[tokio::test]
async fn slash_compact() {
    // Keeping one recent turn leaves something to summarise after two.
    let mut harness = Harness::new(THREE_REPLIES, "[context]\nkeep_recent_turns = 1\n").await;
    harness.enter("/compact");
    harness.settle().await;
    harness.enter("First question");
    harness.settle().await;
    harness.enter("Second question");
    harness.settle().await;
    harness.enter("/compact");
    harness.settle().await;
    assert_snapshot("slash-compact", &harness.screen());
}

#[tokio::test]
async fn slash_undo() {
    let script = r#"
[[script]]
tool_calls = [
    { name = "write", input = { path = "new.txt", content = "new" } },
    { name = "shell", input = { command = "echo hi" } },
]

[[script]]
text = "Done."
"#;
    let mut harness = Harness::new(script, "[permissions]\ndefault = \"allow\"\n").await;
    harness.enter("/undo");
    harness.settle().await;
    harness.enter("Make a file");
    harness.settle().await;
    assert!(harness.project.join("new.txt").exists());

    harness.enter("/undo");
    harness.settle().await;
    assert!(!harness.project.join("new.txt").exists());
    // The screen says that the shell command was not undone.
    assert_snapshot("slash-undo", &harness.screen());
}

#[tokio::test]
async fn slash_sessions() {
    let mut harness = Harness::new(THREE_REPLIES, "").await;
    harness.enter("First question");
    harness.settle().await;
    harness.enter("/sessions");
    harness.settle().await;
    assert_snapshot("slash-sessions", &harness.screen());
}

#[tokio::test]
async fn slash_config() {
    let mut harness = Harness::new("", "[loop]\nmax_turns = 7\n").await;
    harness.enter("/config");
    harness.settle().await;
    // The profile is longer than the screen. Scroll to its start.
    for _ in 0..12 {
        harness.press(KeyCode::PageUp);
    }
    assert_snapshot("slash-config", &common::screen(&harness.app.state, 80, 40));
}

#[tokio::test]
async fn trusting_a_project_is_remembered_and_loads_its_commands() {
    let project_profile = "[[hooks.pre_tool]]\ncommand = [\"a-project-hook\"]\n";

    // The project defines a hook and is not trusted, so the interface asks.
    let mut harness = Harness::untrusted("", project_profile).await;
    assert!(harness.screen().contains("Trust this project?"));
    assert!(harness.screen().contains("a-project-hook"));
    let trust_file = harness
        .project
        .parent()
        .unwrap()
        .join("config")
        .join("trusted.toml");

    // "Not now": nothing is loaded and nothing is remembered.
    harness.press(KeyCode::Char('n'));
    harness.settle().await;
    assert!(harness.screen().contains("are not loaded"));
    harness.enter("/config");
    harness.settle().await;
    assert!(!harness.screen().contains("a-project-hook"));
    assert!(!trust_file.exists());

    // "Trust": the answer is saved, and the profile is loaded again with
    // the hook in it.
    let mut harness = Harness::untrusted("", project_profile).await;
    let trust_file = harness
        .project
        .parent()
        .unwrap()
        .join("config")
        .join("trusted.toml");
    harness.press(KeyCode::Char('t'));
    harness.settle().await;
    assert!(
        harness
            .screen()
            .contains("Switched to the profile `default`.")
    );
    assert!(trust_file.exists());
    harness.enter("/config");
    harness.settle().await;
    assert!(harness.screen().contains("a-project-hook"));
}
