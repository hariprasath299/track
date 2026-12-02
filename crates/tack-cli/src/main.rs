//! The `tack` binary: argument parsing and, later, headless mode.
//!
//! This crate exists to turn a command line into calls on `tack-core`, so the
//! core never has to know how it was started. Phase 0 answers only `--version`
//! and `--help`.

#![forbid(unsafe_code)]

use clap::Parser;

/// Command-line arguments for `tack`.
#[derive(Parser)]
#[command(name = "tack", version, about)]
struct Cli {}

fn main() {
    Cli::parse();
    println!(
        "tack {}: nothing to run yet. Try `tack --help`.",
        env!("CARGO_PKG_VERSION")
    );
}
