//! The `tack` binary: argument parsing and headless mode.
//!
//! This crate exists to turn a command line into calls on `tack-core`, so the
//! core never has to know how it was started. Argument parsing is here;
//! `tack run` is in [`headless`].

#![forbid(unsafe_code)]

mod headless;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

/// Command-line arguments for `tack`.
#[derive(Parser)]
#[command(name = "tack", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run one prompt without the full-screen interface, print the result, and exit.
    ///
    /// Exit codes: 0 finished, 1 error, 2 stopped at the turn limit, 3 cancelled.
    Run(RunArgs),
}

/// Arguments of `tack run`.
#[derive(Args)]
struct RunArgs {
    /// The prompt to send to the model.
    prompt: String,

    /// Stop after this many turns (model calls).
    #[arg(long, value_name = "N")]
    max_turns: Option<u32>,

    /// Use the scripted provider, replaying model replies from this TOML file.
    #[arg(long, value_name = "FILE")]
    script: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Some(Command::Run(args)) => headless::run(args).await,
        None => {
            println!("The full-screen interface is not built yet. Try `tack run --help`.");
            Ok(0)
        }
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(1)
        }
    }
}
