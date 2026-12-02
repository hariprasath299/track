//! Runs the built `tack` binary in headless mode against scripted replies.
//!
//! The scenario suite exercises the core through a library call. These tests
//! cover what only the binary does: arguments, the current folder as the
//! workspace, default permissions, printing, and exit codes.

use std::path::PathBuf;
use std::process::{Command, Output};

/// Runs `tack run hello --script <fixture>` in a fresh folder holding
/// `notes.txt`. Returns the output and the folder.
fn tack_run(fixture: &str, extra: &[&str]) -> (Output, tempfile::TempDir) {
    let script: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", fixture]
        .iter()
        .collect();
    let dir = tempfile::tempdir().expect("a temporary folder should be creatable");
    std::fs::write(dir.path().join("notes.txt"), "hello\n").expect("notes.txt should be writable");
    let output = Command::new(env!("CARGO_BIN_EXE_tack"))
        .current_dir(dir.path())
        .args(["run", "hello", "--script"])
        .arg(script)
        .args(extra)
        .output()
        .expect("the tack binary should start");
    (output, dir)
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn reads_freely_but_cannot_write_without_approval() {
    let (output, dir) = tack_run("hello.toml", &[]);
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
    assert!(!dir.path().join("copy.txt").exists());
}

#[test]
fn max_turns_flag_stops_the_run_with_exit_code_two() {
    let (output, _dir) = tack_run("hello.toml", &["--max-turns", "1"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout(&output), "Let me look.\n");
    assert!(stderr(&output).contains("max_turns"));
}

#[test]
fn provider_error_exits_one_with_the_message() {
    let (output, _dir) = tack_run("provider-error.toml", &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("error: The provider is down."));
}

#[test]
fn missing_script_file_is_a_clear_error() {
    let (output, _dir) = tack_run("no-such-file.toml", &[]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = stderr(&output);
    assert!(stderr.contains("cannot read the script file"), "{stderr}");
    assert!(stderr.contains("no-such-file.toml"), "{stderr}");
}
