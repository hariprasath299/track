//! Runs the built `tack` binary for the commands that show, check, list, and
//! create profiles.

mod common;

use common::{Sandbox, stderr, stdout};

#[test]
fn init_writes_a_valid_starter_and_refuses_to_overwrite() {
    let sandbox = Sandbox::new();

    let output = sandbox.tack(&["init"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let tack_dir = sandbox.project.path().join(".tack");
    assert!(tack_dir.join("profiles").join("default.toml").is_file());
    assert!(tack_dir.join("hooks").join("check_command.py").is_file());
    assert!(tack_dir.join("hooks").join("tests_must_pass.py").is_file());

    // The file it wrote is a valid profile.
    let output = sandbox.tack(&["config", "validate"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "The profile `default` is valid.\n");
    // Its permission rules repeat the built-in ones, so the project does not
    // need trusting for them.
    assert!(
        !stderr(&output).contains("not trusted"),
        "{}",
        stderr(&output)
    );

    let output = sandbox.tack(&["init"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("already exists"));
}

#[test]
fn config_show_prints_the_merged_profile_and_its_origins() {
    let sandbox = Sandbox::new();
    sandbox.write(".tack/profiles/default.toml", "[loop]\nmax_turns = 7\n");

    let output = sandbox.tack(&["config", "show"]);
    let text = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(text.contains("name = \"default\""), "{text}");
    assert!(text.contains("max_turns = 7"), "{text}");
    // What it prints is itself a valid profile file.
    assert!(toml_is_valid(&text), "{text}");

    let output = sandbox.tack(&["config", "show", "--origin"]);
    let text = stdout(&output);
    let line = |key: &str| {
        text.lines()
            .find(|line| line.starts_with(key))
            .unwrap_or_else(|| panic!("no line for {key} in:\n{text}"))
            .to_string()
    };
    assert!(line("loop.max_turns = 7").contains("# project profile "));
    assert!(line("loop.max_finish_retries = 3").ends_with("# built-in profile `default`"));
    assert!(line("permissions.default = \"ask\"").ends_with("# built-in profile `default`"));
}

/// True if `text` parses as TOML.
fn toml_is_valid(text: &str) -> bool {
    // The test crate has no TOML parser of its own, so ask tack: write the
    // text as a user profile and validate it.
    let sandbox = Sandbox::new();
    let profiles = sandbox.config.path().join("profiles");
    std::fs::create_dir_all(&profiles).expect("the folder should be creatable");
    std::fs::write(profiles.join("default.toml"), text).expect("the file should be writable");
    sandbox.tack(&["config", "validate"]).status.success()
}

#[test]
fn validate_reports_an_unknown_key_with_its_file() {
    let sandbox = Sandbox::new();
    sandbox.write(".tack/profiles/default.toml", "[loop]\nmax_turn = 7\n");

    let output = sandbox.tack(&["config", "validate"]);
    let message = stderr(&output);
    assert_eq!(output.status.code(), Some(1));
    assert!(message.contains("unknown field `max_turn`"), "{message}");
    assert!(message.contains("default.toml"), "{message}");
}

#[test]
fn profiles_list_names_each_profile_and_its_layers() {
    let sandbox = Sandbox::new();
    sandbox.write(".tack/profiles/default.toml", "");
    sandbox.write(".tack/profiles/review.toml", "extends = \"default\"\n");

    let output = sandbox.tack(&["profiles", "list"]);
    assert_eq!(
        stdout(&output),
        "default  (built-in, project)\nplan  (built-in)\nreview  (project)\n"
    );

    // A profile that extends the default can be selected by name.
    let output = sandbox.tack(&["config", "show", "--profile", "review"]);
    assert!(stdout(&output).contains("name = \"review\""));
}
