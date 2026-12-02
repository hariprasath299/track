//! The runtime: connects the pure interface to the agent and the terminal.
//!
//! [`App`] holds the state and carries out the effects that
//! [`crate::update::update`] returns: it starts runs, cancels them, answers
//! permission requests, and runs the slash commands that need the disk or
//! the agent. [`run`] is the loop for a real terminal. Tests use [`App`]
//! directly, feeding it key presses and worker events, with no terminal.

use std::path::PathBuf;

use ratatui::crossterm::event::{Event, KeyEvent};
use tack_core::agent::Agent;
use tack_core::cancel::CancelToken;
use tack_core::event::{AgentEvent, PermissionReply};
use tack_core::metrics;
use tack_core::model::Provider;
use tack_core::profile::{self, Flags, Profile, ProjectCommands, Sources, Trust, trust};
use tack_core::secrets::Secrets;
use tack_core::session::Store;
use tokio::sync::{mpsc, oneshot};

use crate::commands::SlashCommand;
use crate::state::AppState;
use crate::update::{Effect, Msg, update};
use crate::view;
use crate::worker::{self, Command, WorkerEvent};

/// Builds the provider a profile's `[model]` table asks for, and gathers
/// the API keys that profile refers to. The error is a message for the user.
pub type ProviderFactory =
    Box<dyn Fn(&Profile) -> Result<(Box<dyn Provider>, Secrets), String> + Send>;

/// Everything the interface needs to start.
pub struct Setup {
    /// The agent, ready to run (and already recording to its session file).
    pub agent: Agent,
    /// The profile the agent was built with.
    pub profile: Profile,
    /// Where profiles are looked for, for `/profile` and for trusting.
    pub sources: Sources,
    /// The command-line flags, applied again when the profile is reloaded.
    pub flags: Flags,
    /// Where sessions are saved, for `/sessions`.
    pub sessions: Store,
    /// The metrics log each run is appended to.
    pub metrics_log: PathBuf,
    /// The project's commands, if it defines any and they were left out
    /// because the project is not trusted. The user is asked at startup.
    pub untrusted: Option<ProjectCommands>,
    /// Builds a provider when the profile changes.
    pub provider_for: ProviderFactory,
}

/// The interface and its connections.
pub struct App {
    /// What the screen shows.
    pub state: AppState,
    commands: mpsc::UnboundedSender<Command>,
    /// The channel for answering the open permission request.
    permission_answer: Option<oneshot::Sender<PermissionReply>>,
    /// Cancels what the agent is doing now.
    cancel: CancelToken,
    profile: Profile,
    sources: Sources,
    flags: Flags,
    sessions: Store,
    metrics_log: PathBuf,
    untrusted: Option<ProjectCommands>,
    provider_for: ProviderFactory,
}

impl App {
    /// Starts the worker and returns the app with the channel its events
    /// arrive on. Must be called inside a tokio runtime.
    pub fn new(setup: Setup) -> (Self, mpsc::UnboundedReceiver<WorkerEvent>) {
        let (commands, events) = worker::spawn(setup.agent);
        let mut app = Self {
            state: AppState::default(),
            commands,
            permission_answer: None,
            cancel: CancelToken::new(),
            profile: setup.profile,
            sources: setup.sources,
            flags: setup.flags,
            sessions: setup.sessions,
            metrics_log: setup.metrics_log,
            untrusted: setup.untrusted,
            provider_for: setup.provider_for,
        };
        if let Some(untrusted) = &app.untrusted {
            update(&mut app.state, Msg::AskTrust(untrusted.commands.clone()));
        }
        (app, events)
    }

    /// Handles a key press.
    pub fn on_key(&mut self, key: KeyEvent) {
        let effects = update(&mut self.state, Msg::Key(key));
        self.perform(effects);
    }

    /// Handles something the worker reported.
    pub fn on_worker(&mut self, event: WorkerEvent) {
        let msg = match event {
            WorkerEvent::Agent(event) => {
                if let AgentEvent::RunFinished { metrics, .. } = &event
                    && let Err(error) = metrics::append(&self.metrics_log, metrics)
                {
                    self.notice(format!("Cannot write to the metrics log: {error}."));
                }
                Msg::Agent(event)
            }
            WorkerEvent::AskPermission(request, answer) => {
                self.permission_answer = Some(answer);
                Msg::AskPermission(request)
            }
            WorkerEvent::Notice(text) => Msg::Notice(text),
            WorkerEvent::Status(status) => Msg::Status(status),
            WorkerEvent::Busy(busy) => Msg::Busy(busy),
        };
        let effects = update(&mut self.state, msg);
        self.perform(effects);
    }

    fn notice(&mut self, text: String) {
        update(&mut self.state, Msg::Notice(text));
    }

    /// Sends a command to the worker. If the worker has stopped there is
    /// nothing to do but say so.
    fn send(&mut self, command: Command) {
        if self.commands.send(command).is_err() {
            self.state.running = false;
            self.notice("The agent has stopped. Restart tack.".to_string());
        }
    }

    fn perform(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Submit(prompt) => {
                    self.cancel = CancelToken::new();
                    let cancel = self.cancel.clone();
                    self.send(Command::Run { prompt, cancel });
                }
                Effect::Cancel => {
                    self.cancel.cancel();
                    // Dropping the channel answers an open request with "deny".
                    self.permission_answer = None;
                }
                Effect::ReplyPermission(reply) => {
                    if let Some(answer) = self.permission_answer.take() {
                        // The agent may have been cancelled meanwhile; then
                        // nobody is waiting for the answer.
                        let _ = answer.send(reply);
                    }
                }
                Effect::ReplyTrust(trusted) => self.answer_trust(trusted),
                Effect::Command(command) => self.run_command(command),
            }
        }
    }

    /// The user answered the trust question. On "yes" the decision is
    /// remembered and the profile is loaded again, this time with the
    /// project's hooks and custom tools.
    fn answer_trust(&mut self, trusted: bool) {
        let Some(commands) = self.untrusted.take() else {
            return;
        };
        if !trusted {
            self.notice(
                "Not trusted: the project's hooks and custom tools are not loaded, and its \
                 permission rules only apply where they are stricter than yours. You will be \
                 asked again next time."
                    .to_string(),
            );
            return;
        }
        if let Some(user_dir) = &self.sources.user_dir
            && let Err(error) = trust::remember(user_dir, &self.sources.workspace, &commands.hash)
        {
            self.notice(format!(
                "The project is trusted for this session, but that could not be saved: {error}."
            ));
        }
        let name = self.profile.name.clone();
        self.switch_profile(&name, Trust::Project);
    }

    /// Loads the profile `name` and hands it to the agent.
    fn switch_profile(&mut self, name: &str, trust: Trust) {
        let loaded = match profile::load(name, &self.sources, &self.flags, trust) {
            Ok(loaded) => loaded,
            Err(error) => return self.notice(format!("{error}")),
        };
        let (provider, secrets) = match (self.provider_for)(&loaded.profile) {
            Ok(built) => built,
            Err(error) => return self.notice(format!("Cannot use the profile `{name}`: {error}")),
        };
        if let Some(commands) = &loaded.project_commands
            && !commands.trusted
        {
            self.notice(
                "This project is not trusted: its hooks and custom tools are not loaded, and \
                 its permission rules only apply where they are stricter than yours."
                    .to_string(),
            );
        }
        self.profile = loaded.profile.clone();
        self.send(Command::SetProfile {
            profile: Box::new(loaded.profile),
            provider,
            secrets,
        });
    }

    /// Carries out a slash command that needs more than the state.
    fn run_command(&mut self, command: SlashCommand) {
        match command {
            SlashCommand::Profile(Some(name)) => self.switch_profile(&name, Trust::StoredOnly),
            SlashCommand::Profile(None) => {
                let mut lines = vec![format!("The active profile is `{}`.", self.profile.name)];
                for (name, layers) in profile::list(&self.sources) {
                    lines.push(format!("  {name}  ({})", layers.join(", ")));
                }
                lines.push("Switch with /profile <name>.".to_string());
                self.notice(lines.join("\n"));
            }
            SlashCommand::Compact => {
                self.cancel = CancelToken::new();
                let cancel = self.cancel.clone();
                self.send(Command::Compact { cancel });
            }
            SlashCommand::Undo => self.send(Command::Undo),
            SlashCommand::Sessions => {
                let sessions = self.sessions.list(&self.sources.workspace);
                let mut lines = vec!["Saved sessions of this folder, oldest first:".to_string()];
                for session in &sessions {
                    let prompt: String = session.first_prompt.chars().take(50).collect();
                    lines.push(format!(
                        "  {}  {}  {}",
                        session.id,
                        session.started_at,
                        prompt.replace('\n', " ")
                    ));
                }
                lines.push("Continue one with `tack --resume=<id>`.".to_string());
                self.notice(lines.join("\n"));
            }
            SlashCommand::Config => {
                let text = toml::to_string_pretty(&self.profile)
                    .unwrap_or_else(|error| format!("The profile cannot be shown: {error}"));
                self.notice(text.trim_end().to_string());
            }
            // These three are handled by `update` and never reach here.
            SlashCommand::Help | SlashCommand::Clear | SlashCommand::Quit => {}
        }
    }
}

/// Runs the interface on the real terminal until the user quits.
pub async fn run(setup: Setup) -> std::io::Result<()> {
    let (mut app, mut worker_events) = App::new(setup);

    // Reading the terminal blocks, so it gets a thread of its own, which
    // ends with the process.
    let (input_sender, mut input) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        while let Ok(event) = ratatui::crossterm::event::read() {
            if input_sender.send(event).is_err() {
                break;
            }
        }
    });

    // `init` switches the terminal to the full-screen mode and makes sure a
    // panic switches it back.
    let mut terminal = ratatui::init();
    let result = loop {
        if let Err(error) = terminal.draw(|frame| view::render(&app.state, frame)) {
            break Err(error);
        }
        if app.state.should_quit {
            break Ok(());
        }
        tokio::select! {
            event = input.recv() => match event {
                Some(Event::Key(key)) => app.on_key(key),
                // A resize needs nothing but the redraw at the top of the loop.
                Some(_) => {}
                None => break Ok(()),
            },
            event = worker_events.recv() => match event {
                Some(event) => app.on_worker(event),
                None => break Ok(()),
            },
        }
    };
    ratatui::restore();
    result
}
