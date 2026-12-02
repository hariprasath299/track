# Decisions

Choices made where `MASTER-PROMPT.md` is silent or ambiguous. Newest last.

## 2026-12-03: crate names (Phase 0)

Checked crates.io on 2026-12-03 through `https://crates.io/api/v1/crates/<name>`.

| Name | Result |
|---|---|
| `tack` | taken |
| `tack-core` | **taken** (v0.0.2, created 2026-08-05, github.com/shrimp-software/tack-rs, an unrelated project) |
| `tack-providers` | free |
| `tack-tui` | free |
| `tack-cli` | free |
| `tack-testkit` | free |

**Decision:** keep the names from section 4, including `tack-core`, and set
`publish = false` for the whole workspace.

**Reason:** nothing is published in version 1, and a path dependency never
resolves to crates.io, so the clash has no effect on the build. Renaming a
crate later is a mechanical change. Before any future publish, `tack-core`
must be renamed (`tack-agent`, `tack-engine`, `tack-harness`, and
`tack-kernel` were free on the same date). Note also that the other project
uses the same `tack-` prefix, which the owner may want to weigh before
publishing.

## 2026-12-03: toolchain and edition (Phase 0)

**Decision:** Rust edition 2024, resolver 3, stable toolchain (1.100.1 at the
time of writing). No minimum supported Rust version is declared.

**Reason:** latest stable, nothing to be compatible with yet.

## 2026-12-03: CI setup (Phase 0)

**Decision:** install Rust with the `rustup` already on GitHub's runners
instead of a third-party toolchain action. `actions/checkout@v7` (latest
release v7.0.1 on 2026-12-03). All steps run in bash so a failing command
fails the step on Windows too. No build cache.

**Reason:** fewest moving parts. Add `Swatinem/rust-cache` when CI time
becomes a nuisance.

## 2026-12-03: licence copyright holder (Phase 0)

**Decision:** `LICENSE-MIT` names "The tack contributors". `LICENSE-APACHE` is
the unmodified text from apache.org.

**Reason:** the master prompt does not name a holder. One line to change.

## 2026-12-03: line endings (Phase 0)

**Decision:** `.gitattributes` sets `* text=auto eol=lf`.

**Reason:** Git for Windows defaults to converting text files to CRLF on
checkout. Scenario files, stream fixtures, and UI snapshots are compared byte
for byte, so they must be the same on every platform. This governs files in
the repository only. Tests still must not assume LF in files that tools or
commands create at run time.

## 2026-12-03: provider trait returns a channel (Phase 1)

**Decision:** `Provider::stream` is a plain method that returns
`tokio::sync::mpsc::Receiver<ModelEvent>`. The stream ends after `Stop` or
`Error`. Dropping the receiver abandons the call. Failures arrive as
`ModelEvent::Error`, not as a `Result`.

**Reason:** section 4 asks for "one async trait that returns a stream". On
Rust 1.100.1 a trait with an `async fn` still cannot be used as `dyn Trait`
(checked by compiling one), and the `Stream` trait needs `futures-core` plus a
helper crate to poll it. A channel is a stream of events with no extra crates.

## 2026-12-03: async tool methods use a boxed future (Phase 1)

**Decision:** `Tool::run` returns `BoxFuture<'_, ToolOutput>`, a one-line type
alias in `tack-core`. Implementations write `Box::pin(async move { ... })`.
The `async-trait` crate is not used.

**Reason:** same `dyn` limitation as above. The alias is trivial, and it shows
plainly what `async-trait` would generate.

## 2026-12-03: own JSON schema check (Phase 1)

**Decision:** `tack-core::schema` checks tool input itself. It supports
`type`, `properties`, `required`, `additionalProperties: false`, `items`, and
`enum`, and ignores every other keyword.

**Reason:** tack's tool schemas and custom tool parameters use only these.
The `jsonschema` crate would add a large dependency tree for features no tool
needs. Upgrade path is noted in the module.

## 2026-12-03: own cancellation token (Phase 1)

**Decision:** `tack-core::cancel::CancelToken` wraps a `tokio::sync::watch`
channel holding one boolean, instead of `tokio_util::sync::CancellationToken`.

**Reason:** about fifteen lines, against a new crate outside the stack.

## 2026-12-03: what a turn is (Phase 1)

**Decision:** a turn is one model call plus the tools that reply asked for.
`max_turns` counts turns within one run (one user input). The limit is checked
before each model call: a run that finishes on its last allowed turn ends as
`finished`, and a run that would need one more ends as `max_turns`.

**Reason:** the master prompt uses "turn" without defining it. This is the
reading that makes `max_turns` a bound on model calls, which is what costs
money.

## 2026-12-03: tool input that is not valid JSON (Phase 1)

**Decision:** the tool request is kept in the conversation with an empty
object as its input, and the model gets an error result quoting the parser's
message.

**Reason:** providers require the input to be an object when the conversation
is sent back, and a request must never be separated from its result.

## 2026-12-03: `tack run --script <FILE>` (Phase 1)

**Decision:** a `--script` flag, not listed in section 5.11, selects the
scripted provider and names the TOML file of replies. Without it `tack run`
exits with an error, because no other provider exists yet.

**Reason:** the scripted provider needs its replies from somewhere and
profiles do not exist until Phase 3. To be revisited then: the script path
will probably also become a profile value.

## 2026-12-03: how scenarios are run (Phase 1)

**Decision:** the scenario runner calls the core as a library with a recording
front end. It does not start the `tack` binary. The expected exit code is
compared with `Outcome::exit_code()`, the same function the binary uses. One
test (`scenario_suite`) runs every file in `scenarios/` and lists failures.
The test-only `echo` tool lives in `tack-testkit`, so the binary never has it.
Separate tests in `tack-cli` run the real binary for arguments, printing, and
exit codes.

**Reason:** in-process runs are fast and can inspect events and the requests
sent to the model. "Text sent to the model" is checked by the scripted
provider itself (`expect_request_contains`), against a plain-text rendering of
the request so expectations need no JSON escaping.

## 2026-12-03: deferred within the phase plan (Phase 1)

**Decision:** the environment block of the system prompt is built in Phase 2
(it reports the shell and the workspace, which arrive with the shell tool).
Retry with backoff is built in Phase 7 (its scenario, 32, is in that gate).
Until then every provider error ends the run.

**Reason:** neither is in the Phase 1 list or gate, and both depend on things
that do not exist yet.

## 2026-12-03: tools get their shared state as `&mut ToolContext` (Phase 2)

**Decision:** `Tool::run` takes `&mut ToolContext`, which holds the workspace,
the shell settings, the output limit, the files the model has seen, and the
task list. The agent owns it and lends it to one tool at a time.

**Reason:** tools run one after another, so plain mutable access works and no
state needs a lock. All session state that tools touch is visible in one
struct.

## 2026-12-03: how confinement resolves a path (Phase 2)

**Decision:** `Workspace::resolve` joins the path onto the root, removes `.`
and `..` textually, resolves symlinks on the longest part that exists, appends
the part that does not exist yet, and requires the result to be inside the
resolved root. Tools do all I/O on the returned path.

**Reason:** a file about to be created cannot be resolved by the operating
system, so only its existing ancestors can. Removing `..` textually first is
safe because the checked path is the path that gets opened. Not covered: a
symlink swapped in between the check and the I/O (noted in the code).

## 2026-12-03: how `edit` knows a file was read (Phase 2)

**Decision:** `read`, `write`, and `edit` record a hash of the content the
model saw or wrote. `edit` refuses a file with no record, or whose content on
disk hashes differently. A partial read (`offset`, `limit`) counts as a read.
`write` does not require a prior read, as section 5.5 states that rule only
for `edit`.

**Reason:** a content hash catches every change. Modification times miss
changes made within the clock's resolution.

## 2026-12-03: `edit` and Windows line endings (Phase 2)

**Decision:** if a file contains `\r\n`, `edit` matches and replaces as if it
used `\n`, then writes it back with `\r\n`.

**Reason:** `read` shows lines without their endings, so a model writes `\n`
in `old_string`. Without this, no multi-line edit would ever match a Windows
file. A file mixing both endings comes out all `\r\n`.

## 2026-12-03: running commands and killing process trees (Phase 2)

**Decision:** `tack-core::process` runs a command with stdout and stderr on
one `std::io::pipe`, read by a plain thread into a head-and-tail buffer. On
timeout, or when the future is dropped (cancellation), the tree is killed by
running `taskkill /PID <pid> /T /F` on Windows and `kill -9 -<pgid>` on Unix,
where the command was started as the leader of its own process group. After
the command exits, tack listens for more output for at most one second.

**Reason:** killing a tree directly needs `unsafe` system calls (Job Objects,
`killpg`), which section 2 forbids outside an isolated module, or a crate such
as `process-wrap`. The platform kill commands do the same job in a few lines.
Known limit, noted in the code: on Windows a grandchild whose parent has
already exited is not found by `taskkill /T`. The one-second limit exists
because a background process left behind by a command keeps the pipe open.

## 2026-12-03: no general tool timeout in the pipeline (Phase 2)

**Decision:** step 6 of the pipeline applies the output size cap to every
tool but no timeout. The shell tool enforces its own
(`tools.shell.timeout_secs`; the model may ask for less, never more).

**Reason:** only tools that start processes or use the network can run long,
and they must clean up when their time is up, which a generic wrapper cannot
do. File tools finish in milliseconds.

## 2026-12-03: shell tool result format (Phase 2)

**Decision:** the result is the combined output with `\r\n` turned into
`\n`, then `Exit code: N`. A non-zero exit code or a timeout marks the result
as an error.

**Reason:** PowerShell ends lines with `\r\n`; the model should see the same
text on every platform.

## 2026-12-03: how permission rules match (Phase 2)

**Decision:** a rule's `tool` is an exact name. `path` is a glob on the
call's `path` input after confinement resolves it, relative to the workspace
with `/` separators, where `*` stays within a folder. `command` is a glob on
the call's `command` input, where `*` matches anything. A rule with `path` or
`command` does not match a call lacking that input. A rule whose pattern is
not a valid glob counts as `deny` for its tool. "Allow for this session" is
remembered per tool, and for calls with a `command` per exact command.

**Reason:** section 5.3 gives the precedence but not the matching details.
Reading `path` and `command` from the input by name means custom tools need
no extra code. An invalid pattern must not silently drop a `deny` rule.
Limits to document in Phase 8: `git status*` also matches `git status; rm -rf
.`, and a `path` rule on `read` does not stop `grep` from reading that file.

## 2026-12-03: permission events and tool status (Phase 2)

**Decision:** `AgentEvent::ToolFinished` carries a `status` (`ran`, `invalid`,
`denied`, `cancelled`). When a call needs approval the core emits
`PermissionRequested` and then calls `Frontend::ask_permission`. A rule that
denies emits no `PermissionRequested`.

**Reason:** metrics (Phase 4) must count denials, and a front end should be
able to tell "the tool failed" from "the tool never ran".

## 2026-12-03: limits of the search and read tools (Phase 2)

**Decision:** `read` refuses files over 5 MB and returns 2000 lines unless
told otherwise; `glob` returns at most 1000 paths; `grep` stops after 500
matching lines. `glob` and `grep` list dotfiles, skip `.git`, apply
`.gitignore` even outside a git repository, and do not follow symlinks.

**Reason:** section 5.5 says "capped" without numbers. Not following symlinks
keeps searches inside the workspace.

## 2026-12-03: the date in the environment block is UTC (Phase 2)

**Decision:** the date is computed from the system clock in UTC by a small
function in `tack-core::environment`, and labelled "(UTC)".

**Reason:** a local date needs time zone data, which means a date crate. The
model needs the date to the day, not the hour.

## 2026-12-03: scenarios that need platform shell syntax (Phase 2)

**Decision:** scenarios 11 and 34 each exist as two files, marked `platform =
"unix"` and `platform = "windows"`. The runner prints `skip` for the file
written for the other platform. Every platform runs one variant, so no
scenario is skipped anywhere.

**Reason:** proving that a process tree was killed needs a command that
starts a child, and bash and PowerShell have no common syntax for one. All
other shell scenarios use commands that mean the same in both (`echo`,
`exit`).

## 2026-12-03: scenario 8 uses a junction on Windows (Phase 2)

**Decision:** on Windows the runner creates the link with `mklink /J`.

**Reason:** creating a symlink on Windows needs a privilege ordinary accounts
lack, which would force the scenario to be skipped on developer machines. A
junction is resolved the same way, so the confinement code is tested equally.

## 2026-12-03: Phase 1 scenarios edited (Phase 2)

**Decision:** scenarios 29, 30, and 31 gained `[profile.permissions] default
= "allow"`, and scenario 31 now expects the unknown-tool message to begin
`Available tools: read, write, edit,` instead of listing only `echo`.

**Reason:** the tests were right for Phase 1 and became wrong when Phase 2
changed the surroundings: tool calls now pass a permission check whose
default is `ask`, and the registry now holds the built-in tools. What each
scenario proves is unchanged.

## 2026-12-03: defaults until profiles exist (Phase 2)

**Decision:** `tack run` allows `read`, `glob`, `grep`, and `todo` and asks
for everything else (which headless mode denies). This is hard-coded in
`tack-cli` and will be replaced by the built-in `default` profile in Phase 3.
The task list has no event of its own yet; one will be added when the TUI
needs it (Phase 6).

**Reason:** without any allowed tool `tack run` could do nothing at all.

## Dependency log

Versions checked on crates.io on the date given.

| Date | Crate | Version | Used by | Why |
|---|---|---|---|---|
| 2026-12-03 | `clap` (feature `derive`) | 4.6.10 | `tack-cli` | Argument parsing (in the section 4 stack) |
| 2026-12-03 | `tokio` | 1.54.1 | all but `tack-tui` | Async runtime, channels, timers, Ctrl+C (in the stack) |
| 2026-12-03 | `serde` (feature `derive`) | 1.0.229 | core, providers, testkit | Data formats (in the stack) |
| 2026-12-03 | `serde_json` | 1.0.154 | core, providers, testkit | Tool inputs and schemas are JSON values. **Not in the section 4 stack**: needed because the model API speaks JSON |
| 2026-12-03 | `toml` | 1.2.3 | providers, testkit | Script and scenario files (in the stack) |
| 2026-12-03 | `thiserror` | 2.0.21 | core, providers, testkit | Typed library errors (in the stack) |
| 2026-12-03 | `anyhow` | 1.0.105 | `tack-cli` | Top-level errors in the binary (allowed by section 2) |
| 2026-12-03 | `ignore` | 0.4.35 | `tack-core` | Walks files honouring `.gitignore` for `glob` and `grep`. **Not in the section 4 stack**: gitignore rules are subtle and this is ripgrep's implementation |
| 2026-12-03 | `globset` | 0.4.22 | `tack-core` | Glob matching for `glob`, `grep`, and permission rules. **Not in the stack**: already a dependency of `ignore` |
| 2026-12-03 | `regex` | 1.13.2 | `tack-core` | The `grep` tool. **Not in the stack**: the standard regex crate |
| 2026-12-03 | `tempfile` | 3.27.0 | testkit, and tests of core and cli | Temporary workspaces. **Not in the stack**: never part of the `tack` binary |
