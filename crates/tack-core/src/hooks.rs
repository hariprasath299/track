//! Hooks: commands a profile attaches to four points in the agent's work.
//!
//! This module exists so a user can change what the agent does at those
//! points without touching tack's code. A hook is any program. It gets one
//! JSON object on standard input describing what is happening, and answers
//! through its exit code:
//!
//! | Point | Exit 0 | Exit 2 | Anything else, or a timeout |
//! |---|---|---|---|
//! | `session_start` | stdout is added to the model's context | as "anything else" | warn, continue |
//! | `pre_tool` | the tool may run | the tool is blocked; stderr tells the model why | per `on_error` (default: block) |
//! | `post_tool` | stdout is added to the tool result | stderr is added as an error note | warn, continue |
//! | `on_finish` | the agent finishes | stderr is sent to the model, which carries on | warn, finish |
//!
//! This module runs a hook and classifies its exit. What each exit *means* at
//! each point is decided where the hook is called: `pre_tool` and `post_tool`
//! in [`crate::pipeline`], the other two in [`crate::agent`].

use std::path::Path;
use std::time::Duration;

use globset::Glob;
use serde::Serialize;
use serde_json::Value;
use tokio::process::Command;

use crate::cancel::CancelToken;
use crate::event::AgentEvent;
use crate::process;
use crate::profile::Hook;

/// The size limit for each of a hook's output streams, in bytes.
const MAX_OUTPUT_BYTES: usize = 30_000;

/// One of the four points where hooks run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HookPoint {
    /// Once, before the first model call of a session.
    SessionStart,
    /// Before a tool runs.
    PreTool,
    /// After a tool ran.
    PostTool,
    /// When the model stops without asking for tools.
    OnFinish,
}

/// The JSON object a hook receives on standard input.
#[derive(Debug, Clone, Serialize)]
pub struct HookInput<'a> {
    /// Which point this is.
    pub event: HookPoint,
    /// Identifier of the session.
    pub session_id: &'a str,
    /// The workspace folder.
    pub workspace: &'a Path,
    /// Name of the active profile.
    pub profile: &'a str,
    /// The tool's name. Tool hooks only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<&'a str>,
    /// The tool's input. Tool hooks only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_input: Option<&'a Value>,
    /// The tool's result. `post_tool` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_result: Option<HookToolResult<'a>>,
    /// Environment variables holding API keys. The hook does not inherit
    /// them, and they are not part of the JSON it is sent.
    #[serde(skip)]
    pub secret_variables: &'a [String],
}

/// A tool's result as shown to a `post_tool` hook.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct HookToolResult<'a> {
    /// The tool's output.
    pub content: &'a str,
    /// True when the output describes a failure.
    pub is_error: bool,
}

/// How a hook answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HookExit {
    /// Exit code 0.
    Passed,
    /// Exit code 2: the hook objects.
    Refused,
    /// Any other exit code, a timeout, or the hook could not be started.
    Failed,
}

/// What a hook did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookRun {
    /// How it answered.
    pub exit: HookExit,
    /// Its standard output.
    pub stdout: String,
    /// Its standard error.
    pub stderr: String,
    /// For [`HookExit::Failed`]: what went wrong, for the user.
    pub failure: String,
}

impl HookRun {
    /// The event that reports this run to the front end.
    pub fn event(&self, point: HookPoint, hook: &Hook) -> AgentEvent {
        let message = match self.exit {
            HookExit::Passed => String::new(),
            HookExit::Refused => self.stderr.trim().to_string(),
            HookExit::Failed => self.failure.clone(),
        };
        AgentEvent::HookRan {
            point,
            command: hook.command.join(" "),
            exit: self.exit.clone(),
            message,
        }
    }
}

/// True if a tool hook applies to the tool `name`.
pub fn applies(hook: &Hook, name: &str) -> bool {
    // Profile validation rejects invalid patterns before any hook runs. A
    // pattern that is invalid anyway applies to every tool, so a guard is
    // never skipped by mistake.
    Glob::new(&hook.tool_match).map_or(true, |glob| glob.compile_matcher().is_match(name))
}

/// Runs a hook with `input` on its standard input and the workspace as its
/// working directory. Returns `None` if the user cancelled while it ran; the
/// hook and everything it started are then killed, as they are on a timeout.
pub async fn run(hook: &Hook, input: &HookInput<'_>, cancel: &CancelToken) -> Option<HookRun> {
    let failed = |failure: String, stdout: String, stderr: String| HookRun {
        exit: HookExit::Failed,
        stdout,
        stderr,
        failure,
    };
    let Some((program, arguments)) = hook.command.split_first() else {
        return Some(failed(
            "the hook has no command".into(),
            String::new(),
            String::new(),
        ));
    };
    // The input holds only strings, numbers and booleans, so writing it as
    // JSON cannot fail. If it somehow did, the hook would get an empty object.
    let json = serde_json::to_string(input).unwrap_or_else(|_| "{}".to_string());

    let mut command = Command::new(program);
    command.args(arguments).current_dir(input.workspace);
    let options = process::Options {
        timeout: Duration::from_secs(hook.timeout_secs),
        max_output_bytes: MAX_OUTPUT_BYTES,
        stdin: Some(&json),
        split_stderr: true,
        remove_env: input.secret_variables,
    };
    let finished = tokio::select! {
        biased;
        () = cancel.cancelled() => return None,
        finished = process::run(command, options) => finished,
    };

    Some(match finished {
        Err(error) => failed(
            format!("the hook `{program}` could not be started: {error}"),
            String::new(),
            String::new(),
        ),
        Ok(done) if done.timed_out => failed(
            format!("the hook timed out after {} seconds", hook.timeout_secs),
            done.output,
            done.stderr,
        ),
        Ok(done) => {
            let exit = match done.exit_code {
                Some(0) => HookExit::Passed,
                Some(2) => HookExit::Refused,
                _ => HookExit::Failed,
            };
            let failure = match done.exit_code {
                Some(0 | 2) => String::new(),
                Some(code) => format!("the hook exited with code {code}"),
                None => "the hook was killed by a signal".to_string(),
            };
            HookRun {
                exit,
                stdout: done.output,
                stderr: done.stderr,
                failure,
            }
        }
    })
}
