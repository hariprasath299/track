//! One whole session, end to end, with no terminal: keys go in, a real agent
//! with a scripted model does the work in a temporary folder, and the screen
//! is checked at each stop.

mod common;

use common::{Harness, assert_snapshot};
use ratatui::crossterm::event::KeyCode;

const SCRIPT: &str = r#"
[[script]]
text = "I will create the file."
tool_calls = [{ name = "write", input = { path = "hello.txt", content = "hello\n" } }]
usage = { input_tokens = 900, output_tokens = 40 }

[[script]]
text = "Created hello.txt."
usage = { input_tokens = 980, output_tokens = 6 }

[[script]]
tool_calls = [{ name = "write", input = { path = "second.txt", content = "two\n" } }]

[[script]]
text = "Understood, I will not write that one."
"#;

#[tokio::test]
async fn a_full_session() {
    // The default profile: writing needs approval.
    let mut harness = Harness::new(SCRIPT, "").await;
    assert_snapshot("session-1-start", &harness.screen());

    // The user asks. The model wants to write, so a dialog appears.
    harness.enter("Create hello.txt");
    harness.settle().await;
    assert!(harness.app.state.running);
    assert!(!harness.project.join("hello.txt").exists());
    assert_snapshot("session-2-permission", &harness.screen());

    // Typing does nothing while the dialog is open. `a` allows the call once.
    harness.press(KeyCode::Char('x'));
    assert_eq!(harness.app.state.input.text, "");
    harness.press(KeyCode::Char('a'));
    harness.settle().await;
    assert!(!harness.app.state.running);
    assert_eq!(
        std::fs::read_to_string(harness.project.join("hello.txt")).unwrap(),
        "hello\n"
    );
    assert_snapshot("session-3-finished", &harness.screen());

    // The run was saved as a session and counted in the metrics log.
    let metrics = std::fs::read_to_string(harness.data.join("metrics.jsonl")).unwrap();
    assert_eq!(metrics.lines().count(), 1);
    assert!(metrics.contains("\"outcome\":\"finished\""));
    assert!(metrics.contains("\"tool_calls\":{\"write\":1}"));

    // A second request. This time the user says no.
    harness.enter("And second.txt");
    harness.settle().await;
    harness.press(KeyCode::Char('d'));
    harness.settle().await;
    assert!(!harness.project.join("second.txt").exists());

    // Undo puts the first file back the way it was: gone.
    harness.enter("/undo");
    harness.settle().await;
    assert!(!harness.project.join("hello.txt").exists());

    // Ctrl+O opens the tool cards.
    harness.app.on_key(ratatui::crossterm::event::KeyEvent::new(
        KeyCode::Char('o'),
        ratatui::crossterm::event::KeyModifiers::CONTROL,
    ));
    assert_snapshot("session-4-end", &common::screen(&harness.app.state, 80, 36));

    harness.enter("/quit");
    assert!(harness.app.state.should_quit);
}
