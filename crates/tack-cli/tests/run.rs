//! Runs the built `tack` binary in headless mode against scripted replies.
//!
//! The scenario suite exercises the core through a library call. These tests
//! cover what only the binary does: arguments, printing, and exit codes.

use std::path::PathBuf;
use std::process::{Command, Output};

fn tack_run(fixture: &str, extra: &[&str]) -> Output {
    let script: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", fixture]
        .iter()
        .collect();
    Command::new(env!("CARGO_BIN_EXE_tack"))
        .args(["run", "hello", "--script"])
        .arg(script)
        .args(extra)
        .output()
        .expect("the tack binary should start")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn prints_model_text_to_stdout_and_exits_zero() {
    let output = tack_run("hello.toml", &[]);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "Let me check.\nHello from the script.\n");
    // No tools exist yet, so the scripted call fails and is reported.
    assert!(stderr(&output).contains("[tool] echo failed: There is no tool named `echo`"));
}

#[test]
fn max_turns_flag_stops_the_run_with_exit_code_two() {
    let output = tack_run("hello.toml", &["--max-turns", "1"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout(&output), "Let me check.\n");
    assert!(stderr(&output).contains("max_turns"));
}

#[test]
fn provider_error_exits_one_with_the_message() {
    let output = tack_run("provider-error.toml", &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("error: The provider is down."));
}

#[test]
fn missing_script_file_is_a_clear_error() {
    let output = tack_run("no-such-file.toml", &[]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = stderr(&output);
    assert!(stderr.contains("cannot read the script file"), "{stderr}");
    assert!(stderr.contains("no-such-file.toml"), "{stderr}");
}
