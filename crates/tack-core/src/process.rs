//! Runs an external command with a time limit, and kills everything it
//! started when the limit passes or the caller gives up.
//!
//! This module exists because the shell tool, custom tools, and hooks all
//! need the same three guarantees: the command cannot read from the terminal,
//! its output cannot grow without bound, and it cannot outlive its timeout or
//! a cancellation, even if it has started other processes.

use std::io::Read as _;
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

/// What a command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// Standard output and standard error, interleaved as they were written,
    /// shortened to the size limit.
    pub output: String,
    /// The exit code. `None` when the command was killed.
    pub exit_code: Option<i32>,
    /// True when the command ran out of time and was killed.
    pub timed_out: bool,
}

/// Runs `command` to completion or until `timeout` passes.
///
/// The command gets no input. On timeout the command and every process it
/// started are killed. The same happens if the returned future is dropped
/// before it finishes, which is how cancellation reaches a running command.
pub async fn run(
    mut command: Command,
    timeout: Duration,
    max_output_bytes: usize,
) -> std::io::Result<Finished> {
    // One pipe for both streams keeps the output in the order it was written.
    let (mut reader, writer) = std::io::pipe()?;
    command
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    // On Unix the command leads its own process group, so the whole group can
    // be killed at once.
    #[cfg(unix)]
    command.process_group(0);

    let mut child = command.spawn()?;
    // `command` still holds the write end of the pipe. Until it is dropped
    // the reader below would never see the end of the output.
    drop(command);
    let mut kill_on_drop = KillTreeOnDrop(child.id());

    // Reading a pipe blocks, so it gets a plain thread. (Not tokio's blocking
    // pool: the runtime waits for that pool on shutdown, and this thread can
    // be stuck for as long as a leftover background process lives.)
    let collected = Arc::new(Mutex::new(HeadTail::new(max_output_bytes)));
    let sink = Arc::clone(&collected);
    let (reader_done, mut output_ended) = oneshot::channel::<()>();
    std::thread::spawn(move || {
        let _reader_done = reader_done;
        let mut chunk = [0u8; 8192];
        while let Ok(count @ 1..) = reader.read(&mut chunk) {
            lock(&sink).push(&chunk[..count]);
        }
    });

    let (exit_code, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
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

    let _ = tokio::time::timeout(OUTPUT_GRACE, &mut output_ended).await;
    let output = std::mem::replace(&mut *lock(&collected), HeadTail::new(0)).finish();
    Ok(Finished {
        output,
        exit_code,
        timed_out,
    })
}

/// Locks the output collector. A poisoned lock only means the reader thread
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
