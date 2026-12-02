//! The `tack` binary: argument parsing and headless mode.
//!
//! This crate exists to turn a command line into calls on `tack-core`, so the
//! core never has to know how it was started. Argument parsing is here;
//! `tack` alone starts the full-screen interface ([`tui`]); `tack run` is in
//! [`headless`]; the commands that inspect and create profiles, and list
//! sessions, are in [`config`].

#![forbid(unsafe_code)]

mod config;
mod headless;
mod tui;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Command-line arguments for `tack`.
#[derive(Parser)]
#[command(name = "tack", bin_name = "tack", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Without a subcommand, tack starts its full-screen interface. These
    /// options apply to that.
    #[command(flatten)]
    tui: TuiArgs,
}

/// Options of the full-screen interface (`tack` with no subcommand).
#[derive(Args)]
struct TuiArgs {
    /// The profile to start with. Switch later with `/profile`.
    #[arg(long, value_name = "NAME", default_value = "default")]
    profile: String,

    /// Continue an earlier session of this folder: the most recent one, or
    /// the one named with `--resume=ID` (see `tack sessions list`).
    #[arg(
        long,
        value_name = "ID",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = ""
    )]
    resume: Option<String>,

    /// Stop each run after this many turns (model calls). Overrides the profile.
    #[arg(long, value_name = "N")]
    max_turns: Option<u32>,

    /// Load the hooks and custom tools this project's profile defines
    /// without being asked.
    #[arg(long)]
    trust_project: bool,

    /// Use the scripted provider, replaying model replies from this TOML file.
    #[arg(long, value_name = "FILE")]
    script: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Run one prompt without the full-screen interface, print the result, and exit.
    ///
    /// Exit codes: 0 finished, 1 error, 2 stopped at the turn limit, 3 cancelled.
    Run(RunArgs),

    /// Write a commented starter profile and example hooks into `.tack/`.
    Init,

    /// Show or check the merged profile.
    #[command(subcommand)]
    Config(ConfigCommand),

    /// List the profiles that can be used.
    #[command(subcommand)]
    Profiles(ProfilesCommand),

    /// List the saved sessions of this folder.
    #[command(subcommand)]
    Sessions(SessionsCommand),
}

/// Arguments of `tack run`.
#[derive(Args)]
struct RunArgs {
    /// The prompt to send to the model.
    prompt: String,

    /// The profile to use.
    #[arg(long, value_name = "NAME", default_value = "default")]
    profile: String,

    /// Continue an earlier session of this folder: the most recent one, or
    /// the one named with `--resume=ID` (see `tack sessions list`).
    #[arg(
        long,
        value_name = "ID",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = ""
    )]
    resume: Option<String>,

    /// Stop after this many turns (model calls). Overrides the profile.
    #[arg(long, value_name = "N")]
    max_turns: Option<u32>,

    /// What to print on standard output.
    #[arg(long, value_enum, default_value_t = Output::Text)]
    output: Output,

    /// Load the hooks and custom tools this project's profile defines.
    /// Without this flag they are loaded only if the project was trusted before.
    #[arg(long)]
    trust_project: bool,

    /// Use the scripted provider, replaying model replies from this TOML file.
    /// Overrides the profile.
    #[arg(long, value_name = "FILE")]
    script: Option<PathBuf>,
}

/// What `tack run` prints on standard output.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Output {
    /// The model's text.
    Text,
    /// One JSON object when the run ends: its metrics, plus the model's text.
    Json,
    /// Every event as it happens, one JSON object per line.
    StreamJson,
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Print the profile after all layers are merged.
    Show {
        /// The profile to show.
        #[arg(long, value_name = "NAME", default_value = "default")]
        profile: String,
        /// Print one setting per line with the layer it came from.
        #[arg(long)]
        origin: bool,
    },
    /// Check the profile without running anything.
    Validate {
        /// The profile to check.
        #[arg(long, value_name = "NAME", default_value = "default")]
        profile: String,
    },
}

#[derive(Subcommand)]
enum ProfilesCommand {
    /// List profile names and the layers that define each.
    List,
}

#[derive(Subcommand)]
enum SessionsCommand {
    /// List this folder's sessions, oldest first.
    List,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Some(Command::Run(args)) => headless::run(args).await,
        Some(Command::Init) => config::init().map(|()| 0),
        Some(Command::Config(ConfigCommand::Show { profile, origin })) => {
            config::show(&profile, origin).map(|()| 0)
        }
        Some(Command::Config(ConfigCommand::Validate { profile })) => {
            config::validate(&profile).map(|()| 0)
        }
        Some(Command::Profiles(ProfilesCommand::List)) => config::list().map(|()| 0),
        Some(Command::Sessions(SessionsCommand::List)) => config::sessions().map(|()| 0),
        None => tui::run(cli.tui).await,
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(1)
        }
    }
}
