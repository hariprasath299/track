//! Runs the built `tack` binary in headless mode against scripted replies.
//!
//! The scenario suite exercises the core through a library call. These tests
//! cover what only the binary does: arguments, the current folder as the
//! workspace, the built-in profile, printing, and exit codes.

mod common;

use std::path::PathBuf;

use common::{Sandbox, stderr, stdout};

/// The path of a file in `tests/fixtures`, as text.
fn fixture(name: &str) -> String {
    let path: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name]
        .iter()
        .collect();
    path.to_string_lossy().into_owned()
}

/// A project holding `notes.txt`.
fn project() -> Sandbox {
    let sandbox = Sandbox::new();
    sandbox.write("notes.txt", "hello\n");
    sandbox
}

#[test]
fn reads_freely_but_cannot_write_without_approval() {
    let sandbox = project();
    let output = sandbox.tack(&["run", "hello", "--script", &fixture("hello.toml")]);
    let stderr = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "stderr: {stderr}");
    assert_eq!(stdout(&output), "Let me look.\nThe notes say hello.\n");
    assert!(
        stderr.contains("[tool] read {\"path\":\"notes.txt\"}"),
        "{stderr}"
    );
    assert!(
        stderr.contains("[permission] write needs approval"),
        "{stderr}"
    );
    assert!(stderr.contains("[tool] write was denied"), "{stderr}");
    assert!(!sandbox.project.path().join("copy.txt").exists());
}

#[test]
fn max_turns_flag_stops_the_run_with_exit_code_two() {
    let sandbox = project();
    let script = fixture("hello.toml");
    let output = sandbox.tack(&["run", "hello", "--script", &script, "--max-turns", "1"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout(&output), "Let me look.\n");
    assert!(stderr(&output).contains("max_turns"));
}

#[test]
fn provider_error_exits_one_with_the_message() {
    let sandbox = project();
    let output = sandbox.tack(&["run", "hello", "--script", &fixture("provider-error.toml")]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("error: The provider is down."));
}

#[test]
fn missing_script_is_a_clear_error() {
    let sandbox = project();

    let output = sandbox.tack(&["run", "hello", "--script", &fixture("no-such-file.toml")]);
    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(message.contains("cannot read the script file"), "{message}");
    assert!(message.contains("no-such-file.toml"), "{message}");

    // No script at all: the error says what to do.
    let output = sandbox.tack(&["run", "hello"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("Pass `--script <FILE>`"));
}

#[test]
fn the_readme_quickstart_works_as_described() {
    let script: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "examples",
        "quickstart.toml",
    ]
    .iter()
    .collect();
    let script = script.to_string_lossy().into_owned();
    let sandbox = project();

    // Step 1: reading is allowed, writing is refused, nothing is written.
    let output = sandbox.tack(&["run", "Summarise my notes", "--script", &script]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "I'll look at the notes first.\nNow I'll save a summary next to them.\nThat is everything I was scripted to do.\n"
    );
    let log = stderr(&output);
    assert!(
        log.contains("[tool] read {\"path\":\"notes.txt\"}"),
        "{log}"
    );
    assert!(log.contains("[permission] write needs approval"), "{log}");
    assert!(log.contains("[tool] write was denied"), "{log}");
    assert!(!sandbox.project.path().join("summary.txt").exists());

    // Step 3: `tack init`, one more rule, and the write goes through, once
    // the project is trusted. Without that, the rule changes nothing.
    assert_eq!(sandbox.tack(&["init"]).status.code(), Some(0));
    let profile = sandbox
        .project
        .path()
        .join(".tack")
        .join("profiles")
        .join("default.toml");
    let mut text = std::fs::read_to_string(&profile).unwrap();
    text.push_str("\n[[permissions.rules]]\ntool = \"write\"\naction = \"allow\"\n");
    std::fs::write(&profile, text).unwrap();
    let output = sandbox.tack(&["run", "Summarise my notes", "--script", &script]);
    assert!(stderr(&output).contains("permission rule: allow `write`"));
    assert!(!sandbox.project.path().join("summary.txt").exists());

    let trusting = [
        "run",
        "Summarise my notes",
        "--script",
        &script,
        "--trust-project",
    ];
    let output = sandbox.tack(&trusting);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(sandbox.project.path().join("summary.txt").exists());
}

#[test]
fn without_a_terminal_the_interface_says_what_to_use_instead() {
    // The test harness captures the output, so there is no terminal.
    let sandbox = project();
    let output = sandbox.tack(&[]);
    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(message.contains("needs a terminal"), "{message}");
    assert!(message.contains("tack run"), "{message}");
}

#[test]
fn project_hooks_load_only_with_the_trust_flag() {
    let sandbox = project();
    // A project profile whose hook could never start. If it is loaded, the
    // read is blocked; if it is not, the read works.
    sandbox.write(
        ".tack/profiles/default.toml",
        "[[hooks.pre_tool]]\nmatch = \"read\"\ncommand = [\"no-such-program-for-tack-tests\"]\n",
    );
    let script = fixture("hello.toml");

    let output = sandbox.tack(&["run", "hello", "--script", &script]);
    let message = stderr(&output);
    assert_eq!(output.status.code(), Some(0), "{message}");
    assert!(message.contains("the project is not trusted"), "{message}");
    assert!(
        message
            .contains("pre_tool hook (for tools matching `read`): no-such-program-for-tack-tests"),
        "{message}"
    );
    assert!(!message.contains("[hook]"), "{message}");

    let output = sandbox.tack(&["run", "hello", "--script", &script, "--trust-project"]);
    let message = stderr(&output);
    assert!(!message.contains("the project is not trusted"), "{message}");
    assert!(
        message.contains("[hook] `no-such-program-for-tack-tests` failed"),
        "{message}"
    );
    assert!(message.contains("[tool] read was blocked"), "{message}");
}
