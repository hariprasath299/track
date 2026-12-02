//! Headless mode: `tack run "<prompt>"` runs once, prints, and exits.
//!
//! This module exists as the second front end beside the TUI. It shows how
//! little a front end needs: load a profile, build an agent, hand it
//! something that receives events and answers permission requests, and turn
//! the outcome into an exit code.
//!
//! In the default output mode the model's text goes to stdout and everything
//! else (tool activity, hook results, warnings, errors) goes to stderr, so
//! stdout can be piped.

use std::io::Write as _;
use std::path::Path;

use anyhow::{Context as _, bail};
use tack_core::agent::Agent;
use tack_core::cancel::CancelToken;
use tack_core::event::{
    AgentEvent, Frontend, Outcome, PermissionReply, PermissionRequest, ToolStatus,
};
use tack_core::hooks::HookExit;
use tack_core::metrics::{self, RunMetrics};
use tack_core::model::Provider;
use tack_core::profile::{Flags, ModelSection, Profile, ProviderKind, Trust};
use tack_core::secrets::Secrets;
use tack_core::session::Store;
use tack_core::tool::BoxFuture;
use tack_core::workspace::Workspace;
use tack_providers::anthropic::AnthropicProvider;
use tack_providers::openai::OpenAiProvider;
use tack_providers::scripted::{ScriptedProvider, load_script};

use crate::config;
use crate::{Output, RunArgs};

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

    // Every run is saved as a session: a new one, or an earlier one continued.
    let data_dir = config::data_dir()?;
    let store = Store::new(&data_dir);
    let (restored, transcript) = match &args.resume {
        None => (None, store.create(workspace.root(), &profile.name)?),
        Some(id) => {
            let id = if id.is_empty() {
                store.latest(workspace.root())?
            } else {
                id.clone()
            };
            let (restored, transcript) = store.resume(workspace.root(), &id)?;
            (Some(restored), transcript)
        }
    };

    let secrets = secrets(&profile);
    let mut agent = Agent::new(provider, profile, workspace, transcript.id().to_string())?;
    agent.set_secrets(secrets);
    agent.record_to(transcript);
    if let Some(restored) = restored {
        agent.restore(restored);
    }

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

    let mut frontend = HeadlessFrontend::new(args.output);
    let outcome = agent.run(&args.prompt, &mut frontend, &cancel).await;

    if let Some(run_metrics) = &frontend.metrics {
        let log = data_dir.join("metrics.jsonl");
        if let Err(error) = metrics::append(&log, run_metrics) {
            eprintln!(
                "warning: cannot write to the metrics log {}: {error}",
                log.display()
            );
        }
    }
    Ok(outcome.exit_code())
}

/// The provider a profile's `[model]` table asks for.
pub fn provider(model: &ModelSection) -> anyhow::Result<Box<dyn Provider>> {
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
        ProviderKind::Anthropic => {
            let provider = AnthropicProvider::new(&model.base_url, api_key(model)?)
                .context("cannot set up the connection to Anthropic")?;
            Ok(Box::new(provider))
        }
        ProviderKind::OpenaiCompatible => {
            // A local server may need no key, and then names no variable.
            let key = if model.api_key_env.is_empty() {
                String::new()
            } else {
                api_key(model)?
            };
            let provider = OpenAiProvider::new(&model.base_url, key)
                .context("cannot set up the connection to the model server")?;
            Ok(Box::new(provider))
        }
    }
}

/// Reads the API key from the environment variable the profile names. The
/// key is never written to a profile, only the variable's name.
fn api_key(model: &ModelSection) -> anyhow::Result<String> {
    let variable = &model.api_key_env;
    match std::env::var(variable) {
        Ok(key) if !key.trim().is_empty() => Ok(key.trim().to_string()),
        _ => bail!(
            "the environment variable `{variable}` is not set. The profile names it \
             (`model.api_key_env`) as holding the API key"
        ),
    }
}

/// The keys a profile refers to, which must stay out of everything tack
/// writes or shows.
pub fn secrets(profile: &Profile) -> Secrets {
    Secrets::from_environment([
        profile.model.api_key_env.clone(),
        profile.web.search.api_key_env.clone(),
    ])
}

/// Prints a run in one of the three output modes.
struct HeadlessFrontend {
    output: Output,
    /// Text mode: true while stdout is part-way through a line of model text.
    mid_line: bool,
    /// JSON mode: the model's text so far.
    text: String,
    /// The run's metrics, once it has finished.
    metrics: Option<RunMetrics>,
}

impl HeadlessFrontend {
    fn new(output: Output) -> Self {
        Self {
            output,
            mid_line: false,
            text: String::new(),
            metrics: None,
        }
    }

    /// Ends the current line of model text, if there is one.
    fn end_line(&mut self) {
        if self.mid_line {
            println!();
            self.mid_line = false;
        }
    }

    /// Prints the single object of `--output json`: the metrics, as written
    /// to the metrics log, plus the model's text.
    fn print_json_result(&self, metrics: &RunMetrics) {
        let mut object = serde_json::to_value(metrics).unwrap_or_default();
        if let Some(fields) = object.as_object_mut() {
            fields.insert("text".to_string(), self.text.clone().into());
        }
        println!("{object}");
    }
}

impl Frontend for HeadlessFrontend {
    fn on_event(&mut self, event: &AgentEvent) {
        if let AgentEvent::RunFinished { metrics, .. } = event {
            self.metrics = Some(metrics.clone());
        }
        if self.output == Output::StreamJson {
            // The events say everything, so nothing goes to stderr.
            if let Ok(line) = serde_json::to_string(event) {
                println!("{line}");
            }
            return;
        }

        match event {
            AgentEvent::TextDelta { text } if self.output == Output::Json => {
                self.text.push_str(text);
            }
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
            AgentEvent::Compacted {
                messages_replaced,
                tokens_before,
                tokens_after,
            } => {
                self.end_line();
                eprintln!(
                    "[context] summarised {messages_replaced} older messages \
                     (about {tokens_before} tokens down to {tokens_after})"
                );
            }
            AgentEvent::Warning { message } => {
                self.end_line();
                eprintln!("warning: {message}");
            }
            AgentEvent::TodosChanged { todos } => {
                self.end_line();
                eprintln!("[tasks] {}", tack_core::tools::todo::render(todos));
            }
            AgentEvent::TurnFinished { .. } => {
                self.end_line();
                // In JSON mode, keep the text of separate turns apart.
                if !self.text.is_empty() && !self.text.ends_with('\n') {
                    self.text.push('\n');
                }
            }
            AgentEvent::RunFinished { outcome, metrics } => {
                self.end_line();
                match outcome {
                    Outcome::Finished => {}
                    Outcome::MaxTurns => {
                        eprintln!("stopped: the turn limit (max_turns) was reached");
                    }
                    Outcome::Error { message } => eprintln!("error: {message}"),
                    Outcome::Cancelled => eprintln!("cancelled"),
                }
                if self.output == Output::Json {
                    self.print_json_result(metrics);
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
