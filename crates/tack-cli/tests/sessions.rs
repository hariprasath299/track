//! Runs the built `tack` binary for what Phase 4 added to it: saved sessions,
//! `--resume`, the output modes, and the metrics log.

mod common;

use std::path::PathBuf;

use common::{Sandbox, stderr, stdout};
use serde_json::Value;

/// The path of a file in `tests/fixtures`, as text.
fn fixture(name: &str) -> String {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name]
        .iter()
        .collect();
    path.to_string_lossy().into_owned()
}

#[test]
fn a_session_is_saved_listed_and_resumed() {
    let sandbox = Sandbox::new();
    let output = sandbox.tack(&["sessions", "list"]);
    assert_eq!(
        stdout(&output),
        "No sessions have been saved for this folder.\n"
    );

    let first = fixture("ada-first.toml");
    let output = sandbox.tack(&["run", "My name is Ada.", "--script", &first]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));

    let listing = stdout(&sandbox.tack(&["sessions", "list"]));
    assert_eq!(listing.lines().count(), 1, "{listing}");
    assert!(listing.trim_end().ends_with("My name is Ada."), "{listing}");
    let id = listing.split_whitespace().next().unwrap().to_string();

    // The script of the second run checks that the first run's conversation
    // is in its request, and fails the run if it is not.
    let second = fixture("ada-second.toml");
    let output = sandbox.tack(&["run", "What is my name?", "--script", &second, "--resume"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "Your name is Ada.\n");
    // Resuming continued the same session; it did not start another.
    assert_eq!(
        stdout(&sandbox.tack(&["sessions", "list"])).lines().count(),
        1
    );

    // Without `--resume` the same script fails: there is no history.
    let output = sandbox.tack(&["run", "What is my name?", "--script", &second]);
    assert_eq!(output.status.code(), Some(1));

    // A session can also be named.
    let by_id = format!("--resume={id}");
    let output = sandbox.tack(&["run", "Again?", "--script", &first, &by_id]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));

    let output = sandbox.tack(&["run", "Hi", "--script", &first, "--resume=no-such-session"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("there is no session `no-such-session`"));
}

#[test]
fn json_output_is_the_metrics_object_and_is_also_logged() {
    let sandbox = Sandbox::new();
    sandbox.write("notes.txt", "hello\n");
    let script = fixture("hello.toml");

    let output = sandbox.tack(&["run", "hello", "--script", &script, "--output", "json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let printed: Value = serde_json::from_str(&stdout(&output)).expect("stdout should be JSON");
    assert_eq!(printed["outcome"], "finished");
    assert_eq!(printed["profile"], "default");
    assert_eq!(printed["provider"], "scripted");
    assert_eq!(printed["turns"], 3);
    assert_eq!(printed["tool_calls"]["read"], 1);
    assert_eq!(printed["tool_calls"]["write"], 1);
    assert_eq!(printed["denials"], 1);
    assert_eq!(printed["text"], "Let me look.\nThe notes say hello.\n");

    // The metrics log has the same object, without the text, on one line.
    let log = std::fs::read_to_string(sandbox.data.path().join("metrics.jsonl"))
        .expect("the metrics log should exist");
    assert_eq!(log.lines().count(), 1);
    let mut logged: Value = serde_json::from_str(&log).expect("the log line should be JSON");
    assert_eq!(logged.get("text"), None);
    logged["text"] = printed["text"].clone();
    assert_eq!(logged, printed);

    // A second run adds a second line.
    sandbox.tack(&["run", "hello", "--script", &script]);
    let log = std::fs::read_to_string(sandbox.data.path().join("metrics.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 2);
}

#[test]
fn stream_json_output_is_one_event_per_line() {
    let sandbox = Sandbox::new();
    sandbox.write("notes.txt", "hello\n");
    let script = fixture("hello.toml");

    let output = sandbox.tack(&[
        "run",
        "hello",
        "--script",
        &script,
        "--output",
        "stream-json",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let events: Vec<Value> = stdout(&output)
        .lines()
        .map(|line| serde_json::from_str(line).expect("each line should be JSON"))
        .collect();
    let types: Vec<&str> = events
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "text_delta",
            "tool_started",
            "tool_finished",
            "turn_finished",
            "tool_started",
            "permission_requested",
            "tool_finished",
            "turn_finished",
            "text_delta",
            "turn_finished",
            "run_finished",
        ]
    );
    let last = events.last().unwrap();
    assert_eq!(last["outcome"], "finished");
    assert_eq!(last["metrics"]["turns"], 3);
    // Everything is in the events, so stderr is empty.
    assert_eq!(stderr(&output), "");
}
