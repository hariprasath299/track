//! The `shell` tool: run a command in the platform's shell.
//!
//! Unlike the file tools, this tool is **not confined to the workspace**. A
//! shell command can read, change, or delete anything the user can. That is
//! why the default permission for it is `ask`.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::process::Command;

use super::parse_input;
use crate::process;
use crate::tool::{BoxFuture, Effects, Tool, ToolContext, ToolOutput};

/// The `shell` setting of a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellChoice {
    /// On Windows `pwsh` if installed, otherwise `powershell`. Elsewhere
    /// `bash` if installed, otherwise `sh`.
    #[default]
    Auto,
    /// GNU bash.
    Bash,
    /// The POSIX shell.
    Sh,
    /// PowerShell 7 or later.
    Pwsh,
    /// Windows PowerShell 5.
    Powershell,
    /// The Windows command prompt.
    Cmd,
}

impl ShellChoice {
    /// The program to run, with `auto` settled for this machine.
    pub fn program(self) -> &'static str {
        match self {
            Self::Auto if cfg!(windows) && on_path("pwsh") => "pwsh",
            Self::Auto if cfg!(windows) => "powershell",
            Self::Auto if on_path("bash") => "bash",
            Self::Auto | Self::Sh => "sh",
            Self::Bash => "bash",
            Self::Pwsh => "pwsh",
            Self::Powershell => "powershell",
            Self::Cmd => "cmd",
        }
    }
}

/// True if a program of this name is in a folder listed in `PATH`.
fn on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|folder| {
        folder.join(program).is_file() || folder.join(format!("{program}.exe")).is_file()
    })
}

/// The `[tools.shell]` table of a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShellSettings {
    /// Which shell runs the commands.
    pub shell: ShellChoice,
    /// The longest a command may run, in seconds.
    pub timeout_secs: u64,
}

impl Default for ShellSettings {
    fn default() -> Self {
        Self {
            shell: ShellChoice::Auto,
            timeout_secs: 120,
        }
    }
}

/// Bytes of the output limit kept free for the truncation marker and the
/// status line.
const STATUS_ROOM: usize = 256;

#[derive(Deserialize)]
struct Input {
    command: String,
    timeout_secs: Option<u64>,
}

/// The `shell` tool.
pub struct ShellTool;

impl Tool for ShellTool {
    fn name(&self) -> &str {
        "shell"
    }

    fn description(&self) -> &str {
        "Run a command in the shell named in the environment block, with the workspace as \
         the working directory. Returns standard output and standard error together, then \
         the exit code. The command cannot read input, so never start anything interactive. \
         A command that runs past its timeout is killed along with every process it started."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The command line, in the syntax of the shell in use."
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Seconds to allow. Cannot exceed the limit set by the profile."
                }
            },
            "required": ["command"],
            "additionalProperties": false
        })
    }

    fn effects(&self, _input: &Value) -> Effects {
        Effects::Untracked
    }

    fn run<'a>(&'a self, input: Value, context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move { shell(input, context).await.into() })
    }
}

async fn shell(input: Value, context: &mut ToolContext) -> Result<String, String> {
    let Input {
        command,
        timeout_secs,
    } = parse_input(input)?;
    let limit = context.shell.timeout_secs;
    let seconds = timeout_secs.map_or(limit, |asked| asked.min(limit));

    let program = context.shell_program;
    let mut process = shell_command(program, &command);
    process.current_dir(context.workspace.root());
    let secret_variables = &context.secrets.variables;
    run_and_report(process, seconds, context.max_output_bytes, secret_variables)
        .await
        .map_err(|error| format!("Cannot start the shell `{program}`: {error}."))?
}

/// Runs a command and describes what it did, for the model: the combined
/// output, then the exit code. `Err` in the inner result means the command
/// failed or timed out. The outer error means it could not be started.
///
/// Shared with custom tools, which report the same way.
pub(crate) async fn run_and_report(
    command: Command,
    timeout_secs: u64,
    max_output_bytes: usize,
    secret_variables: &[String],
) -> std::io::Result<Result<String, String>> {
    let options = process::Options {
        timeout: Duration::from_secs(timeout_secs),
        // Leave room for the "bytes omitted" marker and the status line
        // added below, so the pipeline's own size cap does not cut the
        // output again.
        max_output_bytes: max_output_bytes.saturating_sub(STATUS_ROOM),
        stdin: None,
        split_stderr: false,
        remove_env: secret_variables,
    };
    let finished = process::run(command, options).await?;

    // PowerShell ends lines with `\r\n`. The model reads `\n` everywhere.
    let mut text = finished.output.replace("\r\n", "\n");
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    if finished.timed_out {
        return Ok(Err(format!(
            "{text}The command timed out after {timeout_secs} seconds and was killed, along \
             with every process it started."
        )));
    }
    Ok(match finished.exit_code {
        Some(0) => Ok(format!("{text}Exit code: 0")),
        Some(code) => Err(format!("{text}Exit code: {code}")),
        None => Err(format!("{text}The command was killed by a signal.")),
    })
}

/// The command that makes `program` run the command line `script`.
fn shell_command(program: &str, script: &str) -> Command {
    let mut command = Command::new(program);
    match program {
        "pwsh" | "powershell" => {
            command.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                script,
            ]);
        }
        "cmd" => {
            command.arg("/C");
            // `cmd` has its own quoting rules, so it must get the command
            // line exactly as written, not re-quoted by the standard library.
            #[cfg(windows)]
            command.raw_arg(script);
            #[cfg(not(windows))]
            command.arg(script);
        }
        _ => {
            command.args(["-c", script]);
        }
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::Sandbox;

    // These commands mean the same in bash, sh, and both PowerShells.

    #[tokio::test]
    async fn reports_output_and_exit_code() {
        let mut sandbox = Sandbox::new(&[]);

        let ok = sandbox
            .run(&ShellTool, json!({ "command": "echo hello" }))
            .await;
        assert_eq!(ok.content, "hello\nExit code: 0");
        assert!(!ok.is_error);

        let failed = sandbox
            .run(&ShellTool, json!({ "command": "exit 3" }))
            .await;
        assert_eq!(failed.content, "Exit code: 3");
        assert!(failed.is_error);
    }

    #[tokio::test]
    async fn runs_in_the_workspace_and_captures_standard_error() {
        let mut sandbox = Sandbox::new(&[("marker.txt", "")]);

        let listing = sandbox.run(&ShellTool, json!({ "command": "ls" })).await;
        assert!(
            listing.content.contains("marker.txt"),
            "{}",
            listing.content
        );

        let missing = sandbox
            .run(&ShellTool, json!({ "command": "ls no-such-folder" }))
            .await;
        assert!(missing.is_error);
        assert!(
            missing.content.contains("no-such-folder"),
            "{}",
            missing.content
        );
    }

    #[tokio::test]
    async fn times_out() {
        let mut sandbox = Sandbox::new(&[]);
        let started = std::time::Instant::now();
        let slow = sandbox
            .run(
                &ShellTool,
                json!({ "command": "sleep 30", "timeout_secs": 1 }),
            )
            .await;
        assert!(slow.is_error);
        assert!(slow.content.contains("timed out after 1 seconds"));
        assert!(started.elapsed() < Duration::from_secs(15));
    }
}
