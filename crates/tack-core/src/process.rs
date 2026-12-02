//! Runs an external command with a time limit, and kills everything it
//! started when the limit passes or the caller gives up.
//!
//! This module exists because the shell tool, custom tools, and hooks all
//! need the same three guarantees: the command cannot read from the terminal,
//! its output cannot grow without bound, and it cannot outlive its timeout or
//! a cancellation, even if it has started other processes.

use std::io::{PipeWriter, Read as _, Write as _};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::oneshot;

use crate::output::HeadTail;

/// How long to keep reading output after the command itself has exited. A
/// background process the command left behind can hold the output open
/// forever; after this long tack stops listening to it.
const OUTPUT_GRACE: Duration = Duration::from_secs(1);

/// How to run a command.
#[derive(Debug, Clone, Copy)]
pub struct Options<'a> {
    /// The longest the command may run.
    pub timeout: Duration,
    /// The size limit for each captured stream.
    pub max_output_bytes: usize,
    /// Text to feed to the command's standard input. `None` gives it no input.
    pub stdin: Option<&'a str>,
    /// False: standard error is mixed into `output` in the order written.
    /// True: it is captured on its own, in `stderr`.
    pub split_stderr: bool,
    /// Environment variables the command must not inherit: the ones that
    /// hold API keys (see [`crate::secrets`]).
    pub remove_env: &'a [String],
}

/// What a command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// Standard output, shortened to the size limit. Includes standard error
    /// unless `split_stderr` was set.
    pub output: String,
    /// Standard error when `split_stderr` was set, otherwise empty.
    pub stderr: String,
    /// The exit code. `None` when the command was killed.
    pub exit_code: Option<i32>,
    /// True when the command ran out of time and was killed.
    pub timed_out: bool,
}

/// Runs `command` to completion or until the timeout passes.
///
/// On timeout the command and every process it started are killed. The same
/// happens if the returned future is dropped before it finishes, which is how
/// cancellation reaches a running command.
pub async fn run(mut command: Command, options: Options<'_>) -> std::io::Result<Finished> {
    // Without `split_stderr`, one pipe for both streams keeps the output in
    // the order it was written.
    let (stdout_writer, stdout) = Capture::start(options.max_output_bytes)?;
    let stderr = if options.split_stderr {
        let (stderr_writer, stderr) = Capture::start(options.max_output_bytes)?;
        command.stderr(stderr_writer);
        Some(stderr)
    } else {
        command.stderr(stdout_writer.try_clone()?);
        None
    };
    command.stdout(stdout_writer);

    let input = match options.stdin {
        Some(text) => {
            let (reader, writer) = std::io::pipe()?;
            command.stdin(reader);
            Some((writer, text.to_string()))
        }
        None => {
            command.stdin(Stdio::null());
            None
        }
    };

    for variable in options.remove_env {
        command.env_remove(variable);
    }

    // On Unix the command leads its own process group, so the whole group can
    // be killed at once.
    #[cfg(unix)]
    command.process_group(0);

    let mut child = command.spawn()?;
    // `command` still holds its ends of the pipes. Until it is dropped the
    // readers would never see the end of the output.
    drop(command);
    let mut kill_on_drop = KillTreeOnDrop(child.id());

    if let Some((mut writer, text)) = input {
        // On its own thread, so a command that never reads its input cannot
        // block tack. A failed write means the command exited or closed its
        // input early, which is its right.
        std::thread::spawn(move || {
            let _ = writer.write_all(text.as_bytes());
        });
    }

    let (exit_code, timed_out) = match tokio::time::timeout(options.timeout, child.wait()).await {
        Ok(status) => {
            let status = status?;
            kill_on_drop.0 = None;
            (status.code(), false)
        }
        Err(_) => {
            drop(kill_on_drop);
            // Collect the killed process so it does not linger as a zombie.
            let _ = child.wait().await;
            (None, true)
        }
    };

    let output = stdout.finish().await;
    let stderr = match stderr {
        Some(stderr) => stderr.finish().await,
        None => String::new(),
    };
    Ok(Finished {
        output,
        stderr,
        exit_code,
        timed_out,
    })
}

/// One output stream being read in the background.
struct Capture {
    collected: Arc<Mutex<HeadTail>>,
    ended: oneshot::Receiver<()>,
}

impl Capture {
    /// Starts reading. Returns the end of the pipe to give to the command.
    fn start(max_bytes: usize) -> std::io::Result<(PipeWriter, Self)> {
        let (mut reader, writer) = std::io::pipe()?;
        let collected = Arc::new(Mutex::new(HeadTail::new(max_bytes)));
        let sink = Arc::clone(&collected);
        let (reader_done, ended) = oneshot::channel::<()>();
        // Reading a pipe blocks, so it gets a plain thread. (Not tokio's
        // blocking pool: the runtime waits for that pool on shutdown, and
        // this thread can be stuck for as long as a leftover background
        // process lives.)
        std::thread::spawn(move || {
            let _reader_done = reader_done;
            let mut chunk = [0u8; 8192];
            while let Ok(count @ 1..) = reader.read(&mut chunk) {
                lock(&sink).push(&chunk[..count]);
            }
        });
        Ok((writer, Self { collected, ended }))
    }

    /// What was read. Call after the command has exited.
    async fn finish(mut self) -> String {
        let _ = tokio::time::timeout(OUTPUT_GRACE, &mut self.ended).await;
        std::mem::replace(&mut *lock(&self.collected), HeadTail::new(0)).finish()
    }
}

/// Locks an output collector. A poisoned lock only means the reader thread
/// panicked; what it collected before that is still worth returning.
fn lock(collector: &Mutex<HeadTail>) -> MutexGuard<'_, HeadTail> {
    collector.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Kills a process tree when dropped, unless the process id was taken out.
struct KillTreeOnDrop(Option<u32>);

impl Drop for KillTreeOnDrop {
    fn drop(&mut self) {
        if let Some(pid) = self.0.take() {
            kill_tree(pid);
        }
    }
}

/// Kills a process and everything it started.
// ponytail: this shells out to the platform's own kill command and waits for
// it (a few milliseconds), because doing it directly needs `unsafe` system
// calls. On Windows `taskkill /T` follows parent links, so a grandchild whose
// parent has already exited is missed. If that matters, switch to Job Objects
// (for example through the `process-wrap` crate).
fn kill_tree(pid: u32) {
    #[cfg(windows)]
    let mut killer = {
        let mut killer = std::process::Command::new("taskkill");
        killer.args(["/PID", &pid.to_string(), "/T", "/F"]);
        killer
    };
    // A negative id means "the process group led by this process".
    #[cfg(not(windows))]
    let mut killer = {
        let mut killer = std::process::Command::new("kill");
        killer.args(["-9", &format!("-{pid}")]);
        killer
    };
    // If the kill command cannot run there is nothing further to try.
    let _ = killer
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}
