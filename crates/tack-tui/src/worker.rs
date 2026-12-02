//! The worker: a background task that owns the agent.
//!
//! The interface must keep drawing and reading keys while the agent works,
//! so the agent lives in its own task. The interface sends it [`Command`]s
//! and gets [`WorkerEvent`]s back, both over channels. This is also where
//! the TUI implements the core's `Frontend` trait: every agent event is
//! forwarded, and a permission request is sent along with a one-shot channel
//! for the answer.

use tack_core::agent::Agent;
use tack_core::cancel::CancelToken;
use tack_core::event::{AgentEvent, Frontend, PermissionReply, PermissionRequest};
use tack_core::model::Provider;
use tack_core::profile::Profile;
use tack_core::secrets::Secrets;
use tack_core::tool::BoxFuture;
use tokio::sync::{mpsc, oneshot};

use crate::state::Status;

/// Something for the agent to do.
pub enum Command {
    /// Send this input to the model.
    Run {
        /// The user's input.
        prompt: String,
        /// Cancels the run.
        cancel: CancelToken,
    },
    /// Summarise older turns now.
    Compact {
        /// Cancels the summary call.
        cancel: CancelToken,
    },
    /// Put back the files changed since the last input.
    Undo,
    /// Switch to another profile, with the provider it asks for.
    SetProfile {
        /// The new profile.
        profile: Box<Profile>,
        /// The provider for its `[model]` table.
        provider: Box<dyn Provider>,
        /// The API keys the new profile refers to.
        secrets: Secrets,
    },
}

/// Something the worker reports.
pub enum WorkerEvent {
    /// An event from the agent.
    Agent(AgentEvent),
    /// The agent needs a tool call approved. Send the answer through the
    /// channel. Dropping it counts as "deny".
    AskPermission(PermissionRequest, oneshot::Sender<PermissionReply>),
    /// Something to tell the user.
    Notice(String),
    /// The facts for the status bar.
    Status(Status),
    /// A command other than `Run` started (`true`) or finished (`false`).
    Busy(bool),
}

/// Starts the worker. Returns the channel to send it commands on, and the
/// channel its events arrive on. The worker stops when the command channel
/// is dropped.
pub fn spawn(
    mut agent: Agent,
) -> (
    mpsc::UnboundedSender<Command>,
    mpsc::UnboundedReceiver<WorkerEvent>,
) {
    let (command_sender, mut commands) = mpsc::unbounded_channel();
    let (events, event_receiver) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        // If the interface is gone, sending fails, and there is nobody left
        // to tell. That is why send errors are ignored throughout.
        let _ = events.send(WorkerEvent::Status(status_of(&agent)));
        while let Some(command) = commands.recv().await {
            let mut frontend = ChannelFrontend {
                events: events.clone(),
            };
            match command {
                Command::Run { prompt, cancel } => {
                    agent.run(&prompt, &mut frontend, &cancel).await;
                }
                Command::Compact { cancel } => {
                    let _ = events.send(WorkerEvent::Busy(true));
                    let notice = match agent.compact(&mut frontend, &cancel).await {
                        // The agent's own `Compacted` event tells the story.
                        Ok(true) => None,
                        Ok(false) => Some("There is nothing old enough to summarise yet.".into()),
                        Err(outcome) => Some(format!("The summary was not made: {outcome:?}")),
                    };
                    if let Some(text) = notice {
                        let _ = events.send(WorkerEvent::Notice(text));
                    }
                    let _ = events.send(WorkerEvent::Busy(false));
                }
                Command::Undo => {
                    let _ = events.send(WorkerEvent::Notice(undo(&mut agent)));
                }
                Command::SetProfile {
                    profile,
                    provider,
                    secrets,
                } => {
                    let name = profile.name.clone();
                    let notice = match agent.set_profile(*profile) {
                        Ok(()) => {
                            agent.set_provider(provider);
                            agent.set_secrets(secrets);
                            format!("Switched to the profile `{name}`.")
                        }
                        Err(error) => format!("Could not switch to `{name}`: {error}."),
                    };
                    let _ = events.send(WorkerEvent::Notice(notice));
                }
            }
            let _ = events.send(WorkerEvent::Status(status_of(&agent)));
        }
    });
    (command_sender, event_receiver)
}

/// Undoes the latest file changes and describes what was done.
fn undo(agent: &mut Agent) -> String {
    let Some(report) = agent.undo() else {
        return "There is nothing to undo.".to_string();
    };
    let workspace = &agent.context().workspace;
    let mut lines = Vec::new();
    for path in &report.restored {
        lines.push(format!("Restored {}", workspace.display(path)));
    }
    for path in &report.removed {
        lines.push(format!(
            "Removed {} (it did not exist before)",
            workspace.display(path)
        ));
    }
    for failure in &report.failed {
        lines.push(format!("Could not put back {failure}"));
    }
    if report.ran_untracked_commands {
        lines.push(
            "Note: a shell command or custom tool also ran in that turn. Whatever it changed \
             was NOT undone."
                .to_string(),
        );
    }
    lines.join("\n")
}

/// The facts for the status bar. Token totals are left at zero: the
/// interface counts those itself, from the agent's events.
fn status_of(agent: &Agent) -> Status {
    let profile = agent.profile();
    let model = if profile.model.model.is_empty() {
        profile.model.provider.name().to_string()
    } else {
        format!("{} {}", profile.model.provider.name(), profile.model.model)
    };
    let root = agent.context().workspace.root();
    let (context_tokens, context_limit) = agent.context_usage();
    Status {
        profile: profile.name.clone(),
        model,
        // The folder's name. The full path would take the whole bar.
        workspace: root.file_name().map_or_else(
            || root.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        ),
        context_tokens,
        context_limit,
        input_tokens: 0,
        output_tokens: 0,
    }
}

/// The TUI's implementation of the core's front-end trait: it passes
/// everything to the interface over a channel.
struct ChannelFrontend {
    events: mpsc::UnboundedSender<WorkerEvent>,
}

impl Frontend for ChannelFrontend {
    fn on_event(&mut self, event: &AgentEvent) {
        let _ = self.events.send(WorkerEvent::Agent(event.clone()));
    }

    fn ask_permission<'a>(
        &'a mut self,
        request: &'a PermissionRequest,
    ) -> BoxFuture<'a, PermissionReply> {
        Box::pin(async move {
            let (answer, answered) = oneshot::channel();
            let asked = self
                .events
                .send(WorkerEvent::AskPermission(request.clone(), answer));
            if asked.is_err() {
                return PermissionReply::Deny;
            }
            // If the interface drops the channel without answering (it is
            // shutting down, or the user cancelled), that is a "deny".
            answered.await.unwrap_or(PermissionReply::Deny)
        })
    }
}
