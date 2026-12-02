//! Finding, showing, checking, and creating profiles.
//!
//! This module exists to connect the profile loader in `tack-core`, which
//! works on folders it is given, to a real machine: where the user's config
//! folder is, what the workspace is, and how the results are printed.

use std::path::PathBuf;

use anyhow::{Context as _, bail};
use tack_core::profile::{self, Flags, Loaded, Sources, Trust};
use tack_core::session::Store;

/// Set this environment variable to use a different folder for tack's user
/// configuration (profiles and the list of trusted projects). Tests use it
/// to stay away from the real one.
const CONFIG_DIR_VARIABLE: &str = "TACK_CONFIG_DIR";

/// Set this environment variable to use a different folder for tack's data
/// (saved sessions and the metrics log).
const DATA_DIR_VARIABLE: &str = "TACK_DATA_DIR";

/// The starter profile written by `tack init`.
const STARTER_PROFILE: &str = include_str!("../init/default.toml");
/// The example hooks written by `tack init`: (file name, content).
const EXAMPLE_HOOKS: &[(&str, &str)] = &[
    ("check_command.py", include_str!("../init/check_command.py")),
    (
        "tests_must_pass.py",
        include_str!("../init/tests_must_pass.py"),
    ),
];

/// Where profiles are looked for: the user's config folder and the current
/// folder as the workspace.
pub fn sources() -> anyhow::Result<Sources> {
    let user_dir = match std::env::var_os(CONFIG_DIR_VARIABLE) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => directories::BaseDirs::new().map(|dirs| dirs.config_dir().join("tack")),
    };
    let workspace = std::env::current_dir().context("cannot find the current folder")?;
    Ok(Sources {
        user_dir,
        workspace,
    })
}

/// The folder for tack's own data: saved sessions and the metrics log.
pub fn data_dir() -> anyhow::Result<PathBuf> {
    if let Some(dir) = std::env::var_os(DATA_DIR_VARIABLE) {
        return Ok(PathBuf::from(dir));
    }
    let dirs = directories::BaseDirs::new()
        .context("cannot find your home folder. Set TACK_DATA_DIR to a folder for tack's data")?;
    Ok(dirs.data_dir().join("tack"))
}

/// `tack sessions list`: the sessions saved for the current folder.
pub fn sessions() -> anyhow::Result<()> {
    let workspace = std::env::current_dir().context("cannot find the current folder")?;
    let sessions = Store::new(&data_dir()?).list(&workspace);
    if sessions.is_empty() {
        println!("No sessions have been saved for this folder.");
    }
    for session in sessions {
        // One line each: a long first prompt is cut short.
        let prompt: String = session.first_prompt.chars().take(60).collect();
        let prompt = prompt.replace('\n', " ");
        println!("{}  {}  {prompt}", session.id, session.started_at);
    }
    Ok(())
}

/// Loads a profile, and warns on standard error if the project defines
/// commands that were left out because the project is not trusted.
pub fn load(name: &str, flags: &Flags, trust: Trust) -> anyhow::Result<Loaded> {
    let loaded = profile::load(name, &sources()?, flags, trust)?;
    if let Some(commands) = &loaded.project_commands
        && !commands.trusted
    {
        eprintln!(
            "warning: this project's profile defines the following, and the project is not \
             trusted. Its hooks and custom tools were not loaded, and its permission rules \
             only apply where they are stricter than yours:"
        );
        for command in &commands.commands {
            eprintln!("  {command}");
        }
        eprintln!("Read them. To put them into effect, pass --trust-project to `tack run`.");
    }
    Ok(loaded)
}

/// `tack config show`: prints the merged profile.
pub fn show(name: &str, with_origin: bool) -> anyhow::Result<()> {
    let loaded = load(name, &Flags::default(), Trust::StoredOnly)?;
    if !with_origin {
        let text =
            toml::to_string_pretty(&loaded.profile).context("cannot write the profile as TOML")?;
        print!("{text}");
        return Ok(());
    }

    let merged = toml::Value::try_from(&loaded.profile).context("cannot read the profile")?;
    let mut lines = Vec::new();
    flatten(&merged, "", &mut lines);
    for (key, value) in lines {
        let origin = loaded
            .origins
            .get(&key)
            .map_or("default value", String::as_str);
        println!("{key} = {value}    # {origin}");
    }
    Ok(())
}

/// Lists every setting as (dotted key, value). Tables are walked into;
/// arrays count as one value, because a layer replaces them whole.
fn flatten(value: &toml::Value, prefix: &str, lines: &mut Vec<(String, String)>) {
    match value {
        toml::Value::Table(table) => {
            for (key, item) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(item, &path, lines);
            }
        }
        other => lines.push((prefix.to_string(), other.to_string())),
    }
}

/// `tack config validate`: checks the profile, including the project's hooks
/// and custom tools, without running anything.
pub fn validate(name: &str) -> anyhow::Result<()> {
    // Trusting the project here only means its commands are checked too.
    profile::load(name, &sources()?, &Flags::default(), Trust::Project)?;
    println!("The profile `{name}` is valid.");
    Ok(())
}

/// `tack profiles list`.
pub fn list() -> anyhow::Result<()> {
    for (name, layers) in profile::list(&sources()?) {
        println!("{name}  ({})", layers.join(", "));
    }
    Ok(())
}

/// `tack init`: writes a starter profile and example hooks into `.tack/`.
/// Refuses to overwrite anything.
pub fn init() -> anyhow::Result<()> {
    let sources = sources()?;
    let tack_dir = sources.workspace.join(".tack");
    let mut files = vec![(sources.project_dir().join("default.toml"), STARTER_PROFILE)];
    for (name, content) in EXAMPLE_HOOKS {
        files.push((tack_dir.join("hooks").join(name), content));
    }

    if let Some((existing, _)) = files.iter().find(|(path, _)| path.exists()) {
        bail!(
            "{} already exists. `tack init` does not overwrite files; remove it first if you \
             want a fresh one",
            existing.display()
        );
    }
    for (path, content) in &files {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        std::fs::write(path, content)
            .with_context(|| format!("cannot write {}", path.display()))?;
        println!("created {}", path.display());
    }
    println!("Edit .tack/profiles/default.toml, then check it with `tack config validate`.");
    Ok(())
}
