//! The update function: `state + message -> state`.
//!
//! This module exists so every change to what the screen shows goes through
//! one function that does no I/O. [`update`] takes a [`Msg`] (a key press, an
//! event from the agent, an answer from the runtime), changes the
//! [`AppState`], and returns [`Effect`]s: things the runtime must go and do,
//! such as starting a run. That split is what lets tests drive the interface
//! with a scripted list of messages and no terminal.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use tack_core::event::{AgentEvent, Outcome, PermissionReply, PermissionRequest};
use tack_core::hooks::HookExit;

use crate::commands::{self, SlashCommand};
use crate::state::{AppState, Dialog, Item, Status, ToolCard, ToolResult};

/// How many lines Page Up and Page Down move the transcript.
const PAGE: usize = 10;

/// Something that happened.
#[derive(Debug, Clone)]
pub enum Msg {
    /// A key was pressed.
    Key(KeyEvent),
    /// The agent reported an event.
    Agent(AgentEvent),
    /// The agent needs a tool call approved.
    AskPermission(PermissionRequest),
    /// The project defines these commands and is not trusted.
    AskTrust(Vec<String>),
    /// The runtime has something to tell the user.
    Notice(String),
    /// The facts in the status bar changed (for example after `/profile`).
    Status(Status),
    /// The agent started (`true`) or finished (`false`) work that is not a
    /// run, such as `/compact`.
    Busy(bool),
}

/// Something the runtime must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Send this to the model.
    Submit(String),
    /// Carry out a command that needs the agent or the disk.
    Command(SlashCommand),
    /// Cancel what the agent is doing.
    Cancel,
    /// Answer the open permission request.
    ReplyPermission(PermissionReply),
    /// Answer the trust question.
    ReplyTrust(bool),
}

/// Applies one message to the state.
pub fn update(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::Key(key) => on_key(state, key),
        Msg::Agent(event) => {
            on_agent_event(state, event);
            Vec::new()
        }
        Msg::AskPermission(request) => {
            state.dialog = Some(Dialog::Permission(request));
            Vec::new()
        }
        Msg::AskTrust(commands) => {
            state.dialog = Some(Dialog::Trust(commands));
            Vec::new()
        }
        Msg::Notice(text) => {
            state.items.push(Item::Notice(text));
            Vec::new()
        }
        Msg::Status(status) => {
            // Token totals are counted here, from the agent's events.
            state.status = Status {
                input_tokens: state.status.input_tokens,
                output_tokens: state.status.output_tokens,
                ..status
            };
            Vec::new()
        }
        Msg::Busy(busy) => {
            state.running = busy;
            Vec::new()
        }
    }
}

fn on_key(state: &mut AppState, key: KeyEvent) -> Vec<Effect> {
    // Windows reports both the press and the release of a key.
    if key.kind != KeyEventKind::Press {
        return Vec::new();
    }
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);

    // Ctrl+C works everywhere: once to cancel, twice to quit.
    if control && key.code == KeyCode::Char('c') {
        return on_interrupt(state);
    }
    state.quit_armed = false;

    // A dialog takes every other key until it is answered.
    match state.dialog.take() {
        Some(Dialog::Permission(request)) => {
            let reply = match key.code {
                KeyCode::Char('a') => PermissionReply::AllowOnce,
                KeyCode::Char('s') => PermissionReply::AllowSession,
                KeyCode::Char('d') | KeyCode::Esc => PermissionReply::Deny,
                _ => {
                    state.dialog = Some(Dialog::Permission(request));
                    return Vec::new();
                }
            };
            return vec![Effect::ReplyPermission(reply)];
        }
        Some(Dialog::Trust(commands)) => {
            let trusted = match key.code {
                KeyCode::Char('t') => true,
                KeyCode::Char('n') | KeyCode::Esc => false,
                _ => {
                    state.dialog = Some(Dialog::Trust(commands));
                    return Vec::new();
                }
            };
            return vec![Effect::ReplyTrust(trusted)];
        }
        None => {}
    }

    match key.code {
        KeyCode::Char('t') if control => state.show_todos = !state.show_todos,
        KeyCode::Char('o') if control => state.expand_tools = !state.expand_tools,
        KeyCode::Char('j') if control => state.input.insert('\n'),
        KeyCode::Enter if alt => state.input.insert('\n'),
        KeyCode::Enter => return on_enter(state),
        KeyCode::Char(character) if !control => state.input.insert(character),
        KeyCode::Backspace => state.input.backspace(),
        KeyCode::Delete => state.input.delete(),
        KeyCode::Left => state.input.left(),
        KeyCode::Right => state.input.right(),
        KeyCode::Home => state.input.cursor = 0,
        KeyCode::End => state.input.cursor = state.input.text.len(),
        KeyCode::Up => history_step(state, true),
        KeyCode::Down => history_step(state, false),
        KeyCode::PageUp => state.scroll += PAGE,
        KeyCode::PageDown => state.scroll = state.scroll.saturating_sub(PAGE),
        _ => {}
    }
    Vec::new()
}

/// Ctrl+C. While the agent works, the first press cancels. Otherwise, and on
/// the second press in a row, it quits.
fn on_interrupt(state: &mut AppState) -> Vec<Effect> {
    if state.quit_armed {
        state.should_quit = true;
        return vec![Effect::Cancel];
    }
    state.quit_armed = true;
    if state.running {
        // An open permission request is answered "deny" by the cancellation.
        state.dialog = None;
        state.items.push(Item::Notice(
            "Cancelling. Press Ctrl+C again to quit.".into(),
        ));
        vec![Effect::Cancel]
    } else {
        state
            .items
            .push(Item::Notice("Press Ctrl+C again to quit.".into()));
        Vec::new()
    }
}

fn on_enter(state: &mut AppState) -> Vec<Effect> {
    if state.input.text.trim().is_empty() {
        return Vec::new();
    }
    if state.running {
        state.items.push(Item::Notice(
            "The agent is still working. Wait for it, or press Ctrl+C to cancel.".into(),
        ));
        return Vec::new();
    }
    let text = state.input.take();
    state.history.push(text.clone());
    state.history_at = None;
    state.scroll = 0;

    if !text.starts_with('/') {
        state.items.push(Item::User(text.clone()));
        state.running = true;
        return vec![Effect::Submit(text)];
    }
    state.items.push(Item::User(text.clone()));
    match commands::parse(&text) {
        Err(message) => state.items.push(Item::Notice(message)),
        // Three commands need nothing but the state.
        Ok(SlashCommand::Help) => state.items.push(Item::Notice(commands::HELP.into())),
        Ok(SlashCommand::Clear) => state.items.clear(),
        Ok(SlashCommand::Quit) => state.should_quit = true,
        Ok(command) => return vec![Effect::Command(command)],
    }
    Vec::new()
}

/// Up and Down walk through earlier inputs, but only while the input is a
/// single line, so they stay usable for nothing else.
fn history_step(state: &mut AppState, back: bool) {
    if state.input.text.contains('\n') || state.history.is_empty() {
        return;
    }
    let last = state.history.len() - 1;
    let next = match (state.history_at, back) {
        (None, true) => Some(last),
        (None, false) => None,
        (Some(at), true) => Some(at.saturating_sub(1)),
        (Some(at), false) if at < last => Some(at + 1),
        (Some(_), false) => None,
    };
    state.history_at = next;
    match next {
        Some(at) => {
            let entry = state.history[at].clone();
            state.input.set(&entry);
        }
        None => state.input.set(""),
    }
}

fn on_agent_event(state: &mut AppState, event: AgentEvent) {
    match event {
        AgentEvent::TextDelta { text } => match state.items.last_mut() {
            Some(Item::Assistant(so_far)) => so_far.push_str(&text),
            _ => state.items.push(Item::Assistant(text)),
        },
        AgentEvent::ToolStarted { id, name, input } => {
            state.items.push(Item::Tool(ToolCard {
                id,
                name,
                input,
                result: None,
            }));
        }
        AgentEvent::ToolFinished {
            id,
            status,
            content,
            is_error,
            ..
        } => {
            let card = state.items.iter_mut().rev().find_map(|item| match item {
                Item::Tool(card) if card.id == id => Some(card),
                _ => None,
            });
            if let Some(card) = card {
                card.result = Some(ToolResult {
                    status,
                    is_error,
                    content,
                });
            }
        }
        // The dialog itself arrives as `Msg::AskPermission`.
        AgentEvent::PermissionRequested { .. } => {}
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
            let what = if exit == HookExit::Refused {
                "objected"
            } else {
                "failed"
            };
            state
                .items
                .push(Item::Notice(format!("Hook `{command}` {what}: {message}")));
        }
        AgentEvent::Compacted {
            messages_replaced,
            tokens_before,
            tokens_after,
        } => {
            state.status.context_tokens = tokens_after;
            state.items.push(Item::Notice(format!(
                "Summarised {messages_replaced} older messages (context: about \
                 {tokens_before} tokens before, {tokens_after} after)."
            )));
        }
        AgentEvent::Warning { message } => {
            state
                .items
                .push(Item::Notice(format!("Warning: {message}")));
        }
        AgentEvent::TodosChanged { todos } => state.todos = todos,
        AgentEvent::TurnFinished {
            usage,
            context_tokens,
            ..
        } => {
            state.status.context_tokens = context_tokens;
            if let Some(usage) = usage {
                state.status.input_tokens += usage.input_tokens;
                state.status.output_tokens += usage.output_tokens;
            }
        }
        AgentEvent::RunFinished { outcome, .. } => {
            state.running = false;
            state.dialog = None;
            let notice = match outcome {
                Outcome::Finished => None,
                Outcome::MaxTurns => {
                    Some("Stopped: the turn limit (max_turns) was reached.".to_string())
                }
                Outcome::Error { message } => Some(format!("Error: {message}")),
                Outcome::Cancelled => Some("Cancelled.".to_string()),
            };
            state.items.extend(notice.map(Item::Notice));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> Msg {
        Msg::Key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn control(character: char) -> Msg {
        Msg::Key(KeyEvent::new(
            KeyCode::Char(character),
            KeyModifiers::CONTROL,
        ))
    }

    fn type_text(state: &mut AppState, text: &str) {
        for character in text.chars() {
            update(state, key(KeyCode::Char(character)));
        }
    }

    #[test]
    fn enter_submits_and_history_recalls() {
        let mut state = AppState::default();
        type_text(&mut state, "hello");
        update(&mut state, key(KeyCode::Left));
        update(&mut state, key(KeyCode::Backspace));
        assert_eq!(state.input.text, "helo");

        let effects = update(&mut state, key(KeyCode::Enter));
        assert_eq!(effects, [Effect::Submit("helo".to_string())]);
        assert!(state.running);
        assert_eq!(state.input.text, "");
        assert_eq!(state.items, [Item::User("helo".to_string())]);

        // While running, Enter does not send.
        type_text(&mut state, "more");
        assert!(update(&mut state, key(KeyCode::Enter)).is_empty());
        assert_eq!(state.input.text, "more");
        state.running = false;
        state.input.take();

        update(&mut state, key(KeyCode::Up));
        assert_eq!(state.input.text, "helo");
        update(&mut state, key(KeyCode::Down));
        assert_eq!(state.input.text, "");
    }

    #[test]
    fn ctrl_c_cancels_then_quits() {
        let mut state = AppState {
            running: true,
            ..AppState::default()
        };
        assert_eq!(update(&mut state, control('c')), [Effect::Cancel]);
        assert!(!state.should_quit);
        update(&mut state, control('c'));
        assert!(state.should_quit);

        // Not running: the first press only warns, and any other key disarms.
        let mut state = AppState::default();
        assert!(update(&mut state, control('c')).is_empty());
        update(&mut state, key(KeyCode::Char('x')));
        update(&mut state, control('c'));
        assert!(!state.should_quit);
        update(&mut state, control('c'));
        assert!(state.should_quit);
    }

    #[test]
    fn a_permission_dialog_takes_the_keys_until_answered() {
        let mut state = AppState::default();
        let request = PermissionRequest {
            tool: "shell".to_string(),
            input: serde_json::json!({ "command": "ls" }),
        };
        update(&mut state, Msg::AskPermission(request));

        assert!(update(&mut state, key(KeyCode::Char('x'))).is_empty());
        assert!(state.dialog.is_some());
        assert_eq!(state.input.text, "");

        let effects = update(&mut state, key(KeyCode::Char('s')));
        assert_eq!(
            effects,
            [Effect::ReplyPermission(PermissionReply::AllowSession)]
        );
        assert!(state.dialog.is_none());
    }

    #[test]
    fn commands_are_local_or_passed_on() {
        let mut state = AppState::default();
        type_text(&mut state, "/undo");
        let effects = update(&mut state, key(KeyCode::Enter));
        assert_eq!(effects, [Effect::Command(SlashCommand::Undo)]);
        assert!(!state.running);

        type_text(&mut state, "/nope");
        assert!(update(&mut state, key(KeyCode::Enter)).is_empty());
        assert!(matches!(state.items.last(), Some(Item::Notice(text)) if text.contains("/nope")));

        type_text(&mut state, "/clear");
        update(&mut state, key(KeyCode::Enter));
        assert!(state.items.is_empty());

        type_text(&mut state, "/quit");
        update(&mut state, key(KeyCode::Enter));
        assert!(state.should_quit);
    }
}
