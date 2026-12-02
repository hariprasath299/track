//! Headless mode: `tack run "<prompt>"` runs once, prints, and exits.
//!
//! This module exists as the second front end beside the TUI. It shows how
//! little a front end needs: load a profile, build an agent, hand it
//! something that receives events and answers permission requests, and turn
//! the outcome into an exit code.
//!
//! The model's text goes to stdout. Everything else (tool activity, hook
//! results, warnings, errors) goes to stderr, so stdout can be piped.

use std::io::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, bail};
use tack_core::agent::Agent;
use tack_core::cancel::CancelToken;
use tack_core::event::{
    AgentEvent, Frontend, Outcome, PermissionReply, PermissionRequest, ToolStatus,
};
use tack_core::hooks::HookExit;
use tack_core::model::Provider;
use tack_core::profile::{Flags, ModelSection, ProviderKind, Trust};
use tack_core::tool::BoxFuture;
use tack_core::workspace::Workspace;
use tack_providers::scripted::{ScriptedProvider, load_script};

use crate::RunArgs;
use crate::config;

/// Runs one prompt and returns the process exit code.
pub async fn run(args: RunArgs) -> anyhow::Result<u8> {
    let flags = Flags {
        max_turns: args.max_turns,
        script: args.script.clone(),
    };
    // Headless mode never asks whether to trust a project. Its commands load
    // only with the flag, or if the project was trusted before.
    let trust = if args.trust_project {
        Trust::Project
    } else {
        Trust::StoredOnly
    };
    let profile = config::load(&args.profile, &flags, trust)?.profile;

    let current_dir = std::env::current_dir().context("cannot find the current folder")?;
    let workspace = Workspace::new(current_dir)?;
    let provider = provider(&profile.model)?;
    let mut agent = Agent::new(provider, profile, workspace, new_session_id())?;

    // Ctrl+C cancels the run instead of killing the process, so the run ends
    // with the "cancelled" outcome and its exit code, and a running command
    // is killed along with everything it started.
    let cancel = CancelToken::new();
    let on_ctrl_c = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            on_ctrl_c.cancel();
        }
    });

    let mut frontend = TextFrontend::default();
    let outcome = agent.run(&args.prompt, &mut frontend, &cancel).await;
    Ok(outcome.exit_code())
}

/// The provider a profile's `[model]` table asks for.
fn provider(model: &ModelSection) -> anyhow::Result<Box<dyn Provider>> {
    match model.provider {
        ProviderKind::Scripted => {
            if model.script.is_empty() {
                bail!(
                    "the scripted provider needs a file of replies. Pass `--script <FILE>`, or \
                     set `script = \"<FILE>\"` under `[model]` in the profile"
                );
            }
            let steps = load_script(Path::new(&model.script))
                .context("cannot start the scripted provider")?;
            Ok(Box::new(ScriptedProvider::new(steps)))
        }
        ProviderKind::Anthropic | ProviderKind::OpenaiCompatible => bail!(
            "real model providers are not built yet. Use the scripted provider: pass \
             `--script <FILE>`"
        ),
    }
}

/// An identifier for a new session: the time in milliseconds and the process
/// id, in hexadecimal.
// ponytail: unique enough for one user on one machine. Phase 4 (sessions)
// decides whether transcripts need something stronger.
fn new_session_id() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    format!("{millis:x}-{:x}", std::process::id())
}

/// Prints events as plain text.
#[derive(Default)]
struct TextFrontend {
    /// True while stdout is part-way through a line of model text.
    mid_line: bool,
}

impl TextFrontend {
    /// Ends the current line of model text, if there is one.
    fn end_line(&mut self) {
        if self.mid_line {
            println!();
            self.mid_line = false;
        }
    }
}

impl Frontend for TextFrontend {
    fn on_event(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::TextDelta { text } => {
                print!("{text}");
                // If stdout is closed there is nobody to tell, so a failed
                // flush is ignored.
                let _ = std::io::stdout().flush();
                self.mid_line = !text.ends_with('\n');
            }
            AgentEvent::ToolStarted { name, input, .. } => {
                self.end_line();
                eprintln!("[tool] {name} {input}");
            }
            AgentEvent::PermissionRequested { name, .. } => {
                eprintln!("[permission] {name} needs approval, and headless mode cannot ask");
            }
            AgentEvent::ToolFinished {
                name,
                status,
                content,
                is_error: true,
                ..
            } => {
                let what = match status {
                    ToolStatus::Ran => "failed",
                    ToolStatus::Invalid => "was called wrongly",
                    ToolStatus::Denied => "was denied",
                    ToolStatus::Blocked => "was blocked",
                    ToolStatus::Cancelled => "was cancelled",
                };
                eprintln!("[tool] {name} {what}: {content}");
            }
            AgentEvent::ToolFinished { .. } => {}
            // A hook that passed is routine. One that objected or failed is
            // something the user set up and will want to know about.
            AgentEvent::HookRan {
                exit: HookExit::Passed,
                ..
            } => {}
            AgentEvent::HookRan {
                command,
                exit,
                message,
                ..
            } => {
                self.end_line();
                let what = if *exit == HookExit::Refused {
                    "objected"
                } else {
                    "failed"
                };
                eprintln!("[hook] `{command}` {what}: {message}");
            }
            AgentEvent::Warning { message } => {
                self.end_line();
                eprintln!("warning: {message}");
            }
            AgentEvent::TurnFinished { .. } => self.end_line(),
            AgentEvent::RunFinished { outcome } => {
                self.end_line();
                match outcome {
                    Outcome::Finished => {}
                    Outcome::MaxTurns => {
                        eprintln!("stopped: the turn limit (max_turns) was reached");
                    }
                    Outcome::Error { message } => eprintln!("error: {message}"),
                    Outcome::Cancelled => eprintln!("cancelled"),
                }
            }
        }
    }

    /// Headless mode has nobody to ask, so every request is denied.
    fn ask_permission<'a>(
        &'a mut self,
        _request: &'a PermissionRequest,
    ) -> BoxFuture<'a, PermissionReply> {
        Box::pin(async { PermissionReply::Deny })
    }
}
