//! Starting the full-screen interface: `tack` with no subcommand.
//!
//! This module gathers what the interface needs (the profile, the agent, the
//! session, the places to look for profiles) and hands it to `tack-tui`.
//! Everything about drawing and keys lives there.

use std::io::IsTerminal as _;

use anyhow::{Context as _, bail};
use tack_core::agent::Agent;
use tack_core::profile::{self, Flags, Trust};
use tack_core::session::Store;
use tack_core::workspace::Workspace;
use tack_tui::app::Setup;

use crate::headless::{provider, secrets};
use crate::{TuiArgs, config};

/// Runs the interface until the user quits. Returns the process exit code.
pub async fn run(args: TuiArgs) -> anyhow::Result<u8> {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        bail!(
            "the full-screen interface needs a terminal. To run one prompt without it, use \
             `tack run \"<prompt>\"`"
        );
    }

    let flags = Flags {
        max_turns: args.max_turns,
        script: args.script.clone(),
    };
    let trust = if args.trust_project {
        Trust::Project
    } else {
        Trust::StoredOnly
    };
    let sources = config::sources()?;
    // Loaded directly, not through `config::load`: if the project is not
    // trusted, the interface asks the user instead of printing a warning.
    let loaded = profile::load(&args.profile, &sources, &flags, trust)?;
    let untrusted = loaded.project_commands.filter(|commands| !commands.trusted);
    let profile = loaded.profile;

    let workspace = Workspace::new(&sources.workspace)?;
    let data_dir = config::data_dir()?;
    let sessions = Store::new(&data_dir);
    let (restored, transcript) = match &args.resume {
        None => (None, sessions.create(workspace.root(), &profile.name)?),
        Some(id) => {
            let id = if id.is_empty() {
                sessions.latest(workspace.root())?
            } else {
                id.clone()
            };
            let (restored, transcript) = sessions.resume(workspace.root(), &id)?;
            (Some(restored), transcript)
        }
    };

    let model_provider = provider(&profile.model)?;
    let keys = secrets(&profile);
    let mut agent = Agent::new(
        model_provider,
        profile.clone(),
        workspace,
        transcript.id().to_string(),
    )?;
    agent.set_secrets(keys);
    agent.record_to(transcript);
    if let Some(restored) = restored {
        agent.restore(restored);
    }

    let setup = Setup {
        agent,
        profile,
        sources,
        flags,
        sessions,
        metrics_log: data_dir.join("metrics.jsonl"),
        untrusted,
        provider_for: Box::new(|profile| {
            let model_provider = provider(&profile.model).map_err(|error| format!("{error:#}"))?;
            Ok((model_provider, secrets(profile)))
        }),
    };
    tack_tui::app::run(setup)
        .await
        .context("the terminal interface failed")?;
    Ok(0)
}
