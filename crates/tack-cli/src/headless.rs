//! Headless mode: `tack run "<prompt>"` runs once, prints, and exits.
//!
//! This module exists as the second front end beside the TUI. It shows how
//! little a front end needs: build an agent, hand it something that receives
//! events, and turn the outcome into an exit code.
//!
//! The model's text goes to stdout. Everything else (tool activity, errors)
//! goes to stderr, so stdout can be piped.

use std::io::Write as _;

use anyhow::{Context as _, bail};
use tack_core::agent::{Agent, AgentConfig};
use tack_core::cancel::CancelToken;
use tack_core::event::{AgentEvent, Frontend, Outcome};
use tack_core::tool::ToolRegistry;
use tack_providers::scripted::{ScriptedProvider, load_script};

use crate::RunArgs;

/// Runs one prompt and returns the process exit code.
pub async fn run(args: RunArgs) -> anyhow::Result<u8> {
    // Profiles (Phase 3) will choose the provider. Until then a script is the
    // only source of model replies.
    let Some(script) = &args.script else {
        bail!(
            "no model is configured. Pass `--script <FILE>` to replay scripted replies; \
             real providers are not built yet"
        );
    };
    let steps = load_script(script).context("cannot start the scripted provider")?;

    let mut config = AgentConfig::default();
    if let Some(max_turns) = args.max_turns {
        config.max_turns = max_turns;
    }
    // No tools yet: the real ones arrive in Phase 2.
    let mut agent = Agent::new(
        Box::new(ScriptedProvider::new(steps)),
        ToolRegistry::new(),
        config,
    );

    // Ctrl+C cancels the run instead of killing the process, so the run ends
    // with the "cancelled" outcome and its exit code.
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
            AgentEvent::ToolFinished {
                name,
                content,
                is_error: true,
                ..
            } => eprintln!("[tool] {name} failed: {content}"),
            AgentEvent::ToolFinished { .. } => {}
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
}
