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

## 2026-12-03: where a profile's defaults come from (Phase 3)

**Decision:** the default of every setting is defined once, in code
(`Default` for each section in `tack-core::profile`). `profiles/default.toml`
repeats every one of them, as a reference, and adds the built-in permission
rules; a test fails if the file and the code disagree. A profile that is not
named `default` and does not say `extends = "default"` starts from the code
defaults, so it has no permission rules of its own.

**Reason:** each layer file is checked by parsing it as a whole profile, which
needs every setting to be optional. One source of defaults avoids a second
list that can drift.

## 2026-12-03: how layers and `extends` combine (Phase 3)

**Decision:** for a profile name, the built-in, user, and project files of
that name are merged in that order. If any of them sets `extends`, the
highest layer that does decides the parent. The parent is loaded the same way
(with all its own layers) and used as the starting point. Command-line flags
are applied last, to the requested profile only. Arrays are replaced whole,
so a project file that sets `permissions.rules` replaces the built-in rules.

**Reason:** section 5.1 gives the merge rule and says to resolve `extends`
first, without saying how it meets the layers. The starter profile written by
`tack init` repeats the built-in rules because of the array rule.

## 2026-12-03: unknown keys are reported per file (Phase 3)

**Decision:** every layer file is parsed on its own before merging, with
unknown keys rejected, so the error names the file. The wording is the TOML
library's: ``unknown field `max_turn`, expected one of `max_turns`, ...``,
with the line and column.

**Reason:** after merging, the file a key came from is no longer known.

## 2026-12-03: the scripted provider's script is a profile value (Phase 3)

**Decision:** `[model] script = "<file>"` was added to the reference schema.
`--script <FILE>` sets `model.provider = "scripted"` and `model.script` as a
flag layer.

**Reason:** follow-up to the Phase 1 decision. A profile that selects the
scripted provider needs to be able to say what it replays.

## 2026-12-03: workspace trust (Phase 3)

**Decision:** the "relevant config" of section 5.2 is the `hooks` table and
the `tools.custom` list of every project profile file used (including ones
reached through `extends`). They are written out as TOML and hashed with
SHA-256. Trust is recorded in `trusted.toml` in the user config folder as
(workspace path, hash). When a project is not trusted the profile is loaded a
second time with those parts removed from project files. `--trust-project`
trusts for one run and records nothing. `tack config validate` checks the
project's commands too, without running anything. Asking the user and
recording the answer belongs to the TUI (Phase 6); the store's `remember`
function exists and is tested.

**Reason:** the hash must be cryptographic, or a hostile change could be
crafted to keep a trusted hash, hence the `sha2` crate. Commands from the
user's own profile and the built-in ones are always loaded.

## 2026-12-03: a gap in the trust model, for the owner (Phase 3)

**Decision:** built as specified, and recorded here as an open question.
Section 5.2 protects against a cloned project *running commands on its own*.
It does not cover a project profile that loosens permissions, for example
`[permissions] default = "allow"`. With such a file an untrusted project
makes tack run shell commands the model asks for without asking the user,
and the model reads files from that same project.

**Reason:** extending trust to permissions changes the specification, which
is the owner's call. The simplest fix would be to ignore `permissions` from
an untrusted project file (or to let it only tighten).

## 2026-12-03: hook details (Phase 3)

**Decision:**
- Defaults: `match = "*"`, `timeout_secs = 30`, `on_error = "block"`.
  `on_error` only has meaning for `pre_tool`.
- `session_start` hooks run before the first model call of a session. What
  they print goes into the system prompt, so it survives compaction.
- `pre_tool` hooks run after the permission rules and before the user is
  asked, as section 4 orders them. They do not run for a call that a rule
  denied or whose input was invalid.
- `post_tool` hooks run only if the tool itself ran. Their text is appended
  to the result under `[post_tool hook feedback]` or `[post_tool hook error]`.
  They do not change whether the result counts as an error.
- `on_finish`: the first hook that exits with 2 sends the agent back, with
  its standard error as a user message. After `max_finish_retries` such
  returns in one run, the run finishes with a `Warning` event.
- Every hook run produces a `HookRan` event. A front end shows the ones that
  did not pass.
- A hook's standard output and standard error are each limited to 30 000
  bytes. Cancelling kills a running hook like a timeout does.

**Reason:** section 5.4 fixes the exit codes and leaves these open.

## 2026-12-03: custom tool details (Phase 3)

**Decision:** `{param}` may appear anywhere inside an argument. An argument
that mentions a parameter the model left out is dropped whole. A `{word}` in
a command that is not a parameter is a validation error, which means a
literal `{word}` cannot be written in a custom tool command. The result is
reported like a shell command's (output, then the exit code). Custom tools
are always available once defined; `tools.enabled` lists built-in tools only.

**Reason:** dropping the argument keeps an optional `{filter}` from becoming
an empty argument. Rejecting unknown placeholders catches typos.

## 2026-12-03: smaller profile choices (Phase 3)

**Decision:**
- `prompt.system_file`: a relative path is relative to the workspace.
- `loop.max_tool_calls_per_turn`: calls past the limit in one reply are not
  run and get an error result telling the model to ask again.
- `[web]` is parsed now and used from Phase 5. Until `web_fetch` exists,
  `tools.enabled` defaults to the seven tools that do.
- The user config folder is the platform's config directory (through the
  `directories` crate) plus `tack`. The environment variable
  `TACK_CONFIG_DIR` overrides it; the tests of the binary depend on that.
- Session ids are the time in milliseconds plus the process id, until
  Phase 4 decides what transcripts need.
- `tack profiles list` was built now, with the rest of the profile commands.
- The example hooks written by `tack init` are Python scripts.

**Reason:** each is the simplest reading of a point the master prompt leaves
open.

## 2026-12-03: scenario runner changes (Phase 3)

**Decision:** a scenario's `[profile]` table is now written to
`.tack/profiles/default.toml` in the temporary workspace and loaded by the
real profile loader, over the built-in `default` profile, with
`[user_profile]` and `[flags]` as the other layers. Hooks and custom tools in
scenarios run `tack-test-helper`, a small program in `tack-testkit`, written
as `{helper}`. `expect.error_contains` became a list, so scenario 33 changed
from a string to a one-item list. One file outside the forty,
`x1-session-start-and-project-instructions.toml`, covers `session_start`,
`AGENTS.md`, and `prompt.append`.

**Reason:** scenarios now exercise the same loading path as `tack run`. No
program that can exit with a chosen code, sleep, and echo its input exists on
every platform, and hooks are run without a shell.

## 2026-12-03: what a session file holds (Phase 4)

**Decision:** a transcript is JSON lines with four kinds of entry:
`session_started` (id, workspace, profile, start time), `message` (one
conversation message), `compaction` (how many leading messages were replaced,
and the summary), and `todos` (the task list after it changed). Loading
replays them in order. Not saved, and so not restored: which files the model
has read (it must read a file again before editing it), undo checkpoints, and
approvals given "for this session". The events a front end sees are not
written to the transcript.

**Reason:** these four are what is needed to rebuild the conversation that is
sent to the model. Requiring a fresh read after a resume is the safe side of
the `edit` rule, since files may have changed between processes.

## 2026-12-03: damaged session files (Phase 4)

**Decision:** an incomplete *last* line is ignored with a warning, as section
5.7 asks. When such a session is resumed, the incomplete line is cut off the
file before anything is appended. A line that cannot be parsed anywhere else
is an error and the session does not load. If the file ends with the model
asking for tools and no results, resuming adds (and records) an error result
for each, saying the session ended before the tool finished.

**Reason:** appending after a half-written line would glue two entries into
one bad line in the middle of the file. Skipping a bad middle line could
separate a tool request from its result, which providers reject. Cutting the
half line is the one place tack shortens a transcript.

## 2026-12-03: where sessions and metrics are stored (Phase 4)

**Decision:** tack's data folder is the platform's data directory plus
`tack`, or the folder named by the environment variable `TACK_DATA_DIR`.
Sessions are in `sessions/<key>/<id>.jsonl`, where `<key>` is the first 16
hexadecimal digits of the SHA-256 of the workspace path. A session id is the
UTC start time plus the process id, for example `20261203-014852-1a2c`, so
ids sort by age. The metrics log is `metrics.jsonl` in the data folder.

**Reason:** "grouped by workspace" needs a folder name, and a path cannot be
one. A readable, sortable id needs no extra crate.

## 2026-12-03: compaction details (Phase 4)

**Decision:**
- The size is checked before every model call. Before the provider has
  reported usage it is (system prompt + conversation) characters / 4.
  Afterwards it is the last reply's reported input plus output tokens, plus
  characters / 4 of the messages added since.
- The conversation is cut just before a reply from the model, so that the
  last `keep_recent_turns` replies and everything after them are kept. A cut
  there can never fall between a tool request and its result. If there are
  not more replies than `keep_recent_turns`, nothing is compacted, even over
  the threshold.
- The older messages are written out as plain text and sent in one request
  with no tools and a fixed summarising prompt. The reply replaces them as a
  user message starting `[Summary of the earlier part of this conversation]`.
- The system prompt, the project instructions, and the task list are not in
  the conversation at all: they are rebuilt into the system prompt for every
  request, so compaction cannot drop them. The task list was added to the
  system prompt for this reason.
- The summary call is not a turn (`max_turns` and the `turns` metric ignore
  it) and its tokens are not added to the metrics. If it fails, the run ends
  with an error.

**Reason:** section 5.6 states the goals and leaves the mechanics open.
Sending the old turns as text avoids provider rules about tool blocks in a
request that defines no tools.

## 2026-12-03: undo details (Phase 4)

**Decision:** checkpoints are kept in memory, grouped by user input. Before
`write` or `edit` runs, the file's content (or its absence) is saved, once
per file per group. An undo restores the newest group that changed any file,
skipping groups that changed none. It does not change the conversation: the
model finds out when it next reads or edits the file. A tool declares what it
changes through `Tool::effects`; the shell tool and custom tools declare
"untracked", which the undo report passes on so a front end can say that
those effects were not undone.

**Reason:** section 5.8 asks for file restoration only. Leaving the
conversation alone keeps the transcript append-only.

## 2026-12-03: plan mode and switching profiles (Phase 4)

**Decision:** `profiles/plan.toml` extends `default`, denies `write`, `edit`,
and `shell` by rule, and appends a paragraph to the prompt. The three tools
stay in the list the model sees. `Agent::set_profile` swaps the profile
between runs, keeping the conversation and forgetting approvals given "for
this session".

**Reason:** section 5.9 says the tools are denied, and that no special code
path is needed. Approvals were given under the old profile's rules.

## 2026-12-03: metrics details (Phase 4)

**Decision:** the agent counts its own events and puts the result in the
final `RunFinished` event. The front end appends it to the metrics log.
`tool_calls` counts every call the model asked for, whether or not it ran.
`tack run --output json` prints the same object with one more field, `text`,
holding the model's text. `--output stream-json` prints every event as a JSON
line and nothing on standard error.

**Reason:** counting from the events a front end receives means the numbers
cannot disagree with what was shown. Without `text`, JSON mode would have no
way to return the answer.

## 2026-12-03: `--resume` takes its id with an equals sign (Phase 4)

**Decision:** `tack run "prompt" --resume` resumes the latest session and
`--resume=ID` a named one. `--resume ID` (with a space) is not accepted.

**Reason:** the id is optional, and the prompt is a bare argument. With a
space, `tack run --resume "fix the bug"` would take the prompt as the id.

## 2026-12-03: scenario runner changes (Phase 4)

**Decision:** every scenario run is now saved to a session file. New keys:
`resume_prompt` (run again in a new agent that resumes the session),
`transcript` (an earlier session's file to resume), `undo`, `flags.profile`,
and `expect.metrics`. Script steps gained `expect_request_excludes`. Scenario
17 expected the hook input to contain `"session_id":"scenario"`, a constant
of the old runner; it now expects `"session_id":"2`, the start of a real id.

**Reason:** scenarios 24 to 28 and 39 need them. Proving that compaction
removed the old turns needs a way to say what a request must not contain.

## 2026-12-03: how `web_fetch` refuses private addresses (Phase 5)

**Decision:** the check is made on the address that is actually connected
to, in three places. A URL holding an IP address is checked before the
request. A host name is checked by a custom DNS resolver given to the HTTP
client, which rejects the whole answer if any address in it is not public. A
redirect is checked before it is followed, and at most five are followed.
"Not public" means loopback, private, link-local, unspecified, broadcast,
multicast, documentation ranges, `0.0.0.0/8`, `100.64.0.0/10`, IPv6 unique
local, and IPv4 addresses written inside IPv6. Only `http` and `https` are
fetched. `web.allow_private_addresses = true` turns the address checks off.
The system proxy settings are not used.

**Reason:** checking only the text of the URL is not enough: a public name
can resolve to `127.0.0.1`, and a public page can redirect to a private
address. A proxy would resolve names itself, out of reach of the check.

## 2026-12-03: other `web_fetch` limits (Phase 5)

**Decision:** 30 seconds per fetch including redirects; at most 2 MB of the
body is read and the rest is dropped with a note; HTML is laid out as text
100 columns wide by the `html2text` crate; other `text/*`, JSON, and XML
bodies are returned as they are; anything else is refused by content type.
The pipeline's output cap then applies as for any tool.

**Reason:** section 5.5 asks for "size and time caps" without numbers.

## 2026-12-03: TLS for the HTTP client (Phase 5)

**Decision:** `reqwest` is built with `default-features = false` and the
`native-tls` feature: the operating system's TLS (SChannel on Windows, Secure
Transport on macOS, OpenSSL on Linux).

**Reason:** the default, rustls with aws-lc, compiles a large C library and
needs more build tools. The cost of this choice: building tack on Linux needs
OpenSSL's development files (`libssl-dev` and `pkg-config` on Debian and
Ubuntu). It also ended the local Linux lint from Windows, because the OpenSSL
bindings cannot be built for Linux there. Linux is now checked only in CI.

## 2026-12-03: the real search adapter is Tavily (Phase 5)

**Decision:** the one real `web_search` adapter talks to Tavily's search
API: `POST <base>/search` with `Authorization: Bearer <key>` and the JSON
body `{"query": ..., "max_results": ...}`. It reads `results[].title`,
`results[].url`, and `results[].content`, and for an error status
`detail.error`. The key is read from the environment variable named by
`web.search.api_key_env` when a search is made. `[web.search] base_url` was
added to the profile schema so the adapter can be pointed at the mock server.
**Unverified against the live API.**

Documentation read on 2026-12-03:
https://docs.tavily.com/documentation/api-reference/endpoint/search

**Reason:** a documented JSON API with a small request and response. The
owner's own tooling already uses Tavily. It is tested only against the mock
server (`crates/tack-testkit/tests/web_search_adapter.rs`), including that an
error message does not contain the key.

## 2026-12-03: when the web tools exist (Phase 5)

**Decision:** `tools.enabled` now defaults to all nine built-in tools. The
reference profile in section 5.1 lists eight, without `web_search`.
`web_search` is offered to the model only if it is listed *and*
`web.search.provider` is not `none`, which is the default. Neither web tool
is among the rules that allow without asking.

**Reason:** "none (tool disabled)" in section 5.5 makes the provider the
switch. Listing the tool by default means a user turns search on by naming a
provider, and nothing else.

## 2026-12-03: the mock HTTP server (Phase 5)

**Decision:** `tack-testkit::mock_http` is a small hand-written HTTP/1.1
server on tokio: canned routes matched by method and path, one request per
connection, every request recorded. Scenarios declare pages with `[[http]]`
and refer to the server as `{server}`.

**Reason:** Phase 7 needs responses a ready-made mock crate cannot give
easily, such as a stream cut off in the middle of an event. A hundred lines
that tack controls will be extended then.

## 2026-12-03: how the TUI is put together (Phase 6)

**Decision:** `tack-tui` has three layers. `state` is plain data. `update`
is one function, `update(&mut AppState, Msg) -> Vec<Effect>`: it changes the
state and returns the things the runtime must do (start a run, cancel,
answer a permission request, run a slash command). It does no I/O. `view`
draws a state and reads nothing else. Around them, `worker` runs the agent
in a background task and implements the core's `Frontend` trait by sending
everything over a channel, and `app` carries out the effects and holds the
loop for a real terminal. Terminal events are read on a plain thread and
sent into the same loop.

**Reason:** section 5.12 asks for a pure update function and rendering from
state. Returning effects keeps "what should happen" testable without making
it happen. The agent needs its own task so the screen stays live while it
works.

## 2026-12-03: what the core gained for the TUI (Phase 6)

**Decision:** two additions to events, and three small functions.
`AgentEvent::TodosChanged` carries the task list when the `todo` tool
replaces it. `AgentEvent::TurnFinished` carries `context_tokens`, the
estimated context size. `Agent::set_provider`, `Agent::session_id`, and
`Agent::context_usage` let a front end switch model with the profile and
fill its status bar. No UI knowledge went into the core.

**Reason:** section 6 says that if the TUI needs something from the core, it
gets an event.

## 2026-12-03: TUI behaviour the master prompt leaves open (Phase 6)

**Decision:**
- Keys: Enter sends; Alt+Enter or Ctrl+J starts a new line; Up and Down walk
  through earlier inputs while the input is one line; PgUp and PgDn scroll;
  Ctrl+T shows or hides the task panel; Ctrl+O shows or hides the output of
  *all* tool cards at once. In the permission dialog: `a` allow once, `s`
  allow for this session, `d` or Esc deny. In the trust dialog: `t` trust,
  `n` or Esc not now.
- Ctrl+C while the agent works cancels the turn, and a second press quits.
  While idle, the first press only says "press again to quit".
- A message typed while the agent is working is not sent and not queued.
- A failed, denied, or blocked tool call shows the first two lines of its
  reason even when cards are collapsed.
- `/clear` clears the screen. The conversation is kept.
- `/sessions` lists sessions. Continuing one is done with `tack --resume`.
- `/profile <name>` loads the profile, builds the provider it names, and
  forgets approvals given "for this session".
- The trust question is asked once at startup. "Trust" records the project
  in the trust store and reloads the profile with its commands. "Not now"
  records nothing, so the question comes back next time.
- The status bar shows the folder's name, not its path, and the context as
  a percentage of the size at which it is compacted. Facts are dropped from
  the right when the bar is too narrow.
- Below 70 columns the task panel is not drawn (the status bar still counts
  the tasks) and dialogs take the full width.

**Reason:** each is the simplest behaviour that meets section 5.12.

## 2026-12-03: how the TUI is tested (Phase 6)

**Decision:** snapshots are plain text files in
`crates/tack-tui/tests/snapshots/`, compared by a small helper. A screen is
drawn on ratatui's test backend and only its characters are kept, without
colours. Session ids, times, and two token estimates are replaced by
placeholders before comparing. `TACK_UPDATE_SNAPSHOTS=1` rewrites the files.
Slash commands that need an agent, and the end-to-end session, run a real
agent with the scripted provider in temporary folders and feed key presses
to `App`, with no terminal.

**Reason:** a comparison helper is twenty lines, against the `insta` crate
and its tooling. Keeping only characters means every snapshot also shows
that the screen is understandable without colour. **Not tested:** the loop
that drives a real terminal (`app::run`: raw mode, the reader thread,
resizing). It has never been run by an automated test.

## 2026-12-03: ratatui without its default features (Phase 6)

**Decision:** `ratatui` is built with only its `crossterm` feature, and
crossterm is used through ratatui's re-export, not as a dependency of its
own. Text is wrapped by tack's own function, which counts characters.

**Reason:** the default features add a calendar widget and macros that tack
does not use. One crossterm version cannot drift from the one ratatui was
built for. Counting characters makes wide characters (CJK, emoji) overrun a
line; noted in the code with the fix.

## 2026-12-03: provider documentation read (Phase 7)

Read on 2026-12-03, before writing the adapters.

Anthropic:
- Streaming, fetched directly: https://platform.claude.com/docs/en/build-with-claude/streaming
  (event types, the tool-use and thinking stream examples, error events,
  error recovery).
- The API reference bundled with Claude Code (its `claude-api` skill, which
  says its model table was cached on 2026-11-03): required headers, API
  version `2026-10-21` and what it rejects, error codes and which are
  retryable, and the rules for replaying thinking blocks ("preserved
  thinking"). The pages it summarises are
  https://platform.claude.com/docs/en/api/errors,
  https://platform.claude.com/docs/en/api/migration-2026-10-21, and
  https://platform.claude.com/docs/en/build-with-claude/preserved-thinking/prefix-checks.
  Those three were read through that summary, not fetched.

OpenAI:
- The published API description, fetched directly:
  https://github.com/openai/openai-openapi (`openapi.yaml`, branch `master`).
  Schemas read: `CreateChatCompletionStreamResponse`,
  `ChatCompletionStreamResponseDelta`, `ChatCompletionMessageToolCallChunk`,
  `ChatCompletionStreamOptions`, and the request's token limit fields.

**Both adapters are unverified against live APIs.** They are tested only
against the mock server, with fixtures written from this documentation
(`crates/tack-testkit/fixtures/providers/`).

## 2026-12-03: retrying a failed model call (Phase 7)

**Decision:** `ModelEvent::Error` now carries a `ProviderError`: a message,
whether the failure is temporary, and how long the provider asked to wait.
The loop retries a temporary failure up to 4 times, waiting what the provider
asked or else 1, 2, 4, 8 seconds, never more than 60. It retries **only if no
part of the reply had arrived**. Each retry is announced with a `Warning`
event. A wait can be cancelled.

**Reason:** once text has been shown, asking again would show a second answer
after half of the first. Resuming a half-finished reply is possible on some
models and is left for later. Temporary means: HTTP 408, 409, 429, and 500
and above; a connection that could not be made or broke; a stream that ended
before its closing event; and Anthropic's `overloaded_error`, `api_error`,
`rate_limit_error`, and `timeout_error` events.

## 2026-12-03: opaque blocks, and a conversation that is only added to (Phase 7)

**Decision:** the conversation format gained a fourth kind of block,
`ContentBlock::Opaque { provider, data }`, beside the three of section 4. It
holds something a provider sent that only that provider understands and wants
back unchanged. The Anthropic adapter uses it for `thinking` blocks (and any
block type it does not know). Other providers skip such blocks.

Because Anthropic ties a thinking block to everything before it in the
request (the system prompt, the tools, the earlier messages) and rejects a
replay in which any of that changed, three things follow:

- The system prompt is built once per session and reused. The date in it is
  the date the session started.
- **The task list is no longer in the system prompt** (it was put there in
  Phase 4). It reaches the model through the `todo` tool's own calls and
  results, and when turns are compacted the current list is appended to the
  summary, so it is still never lost.
- Where tack does rewrite earlier messages, it first removes every opaque
  block: at compaction, when the profile is switched, and when a session is
  resumed. This is the recovery Anthropic documents for a rewritten history.

**Reason:** without the fourth block type the adapter would have to drop
thinking blocks, and current Claude models expect them back. An unchanged
start of the conversation is also what lets a provider reuse its cache.

## 2026-12-03: what the Anthropic adapter sends (Phase 7)

**Decision:** `POST <base>/v1/messages` with `x-api-key`, `anthropic-version:
2026-10-21`, and a body of `model`, `max_tokens`, `stream: true`, `system`,
`messages`, `tools`, and a top-level `cache_control: {"type": "ephemeral"}`
(prompt caching). Neighbouring messages of one role are joined, because the
API wants the roles to alternate. Not sent: `temperature` and the other
sampling settings (that API version rejects them), `thinking` and `effort`
(each model's default applies), beta headers of any kind. Token counts
include tokens read from and written to the cache.

Stop reasons: `tool_use`, `max_tokens`, and `refusal` map to their own
variants; everything else is an ordinary end of turn. A refusal ends the run
with a message saying the model declined. Anthropic's server-side fallback
to another model on a refusal is **not** enabled, because it needs a beta
header that other models and endpoints may reject; it would be a profile
setting if wanted.

**Reason:** the smallest request that the documentation says every current
model accepts. Prompt caching is included because an agent resends its whole
conversation every turn, and without caching that costs several times more.

## 2026-12-03: what the OpenAI-compatible adapter sends and tolerates (Phase 7)

**Decision:** `POST <base>/chat/completions` with `Authorization: Bearer
<key>` and a body of `model`, `messages`, `tools`, `max_completion_tokens`,
`stream: true`, and `stream_options: {"include_usage": true}`. Tool results
are separate messages with the role `tool`, placed before any user text. The
adapter tolerates: a tool call with no id (one is made up), a stream that
ends without `[DONE]` once a finish reason was given, and chunks or fields it
does not know. `content_filter` maps to a refusal. If the profile's
`model.api_key_env` is empty, no `Authorization` header is sent, and profile
validation allows that for this provider only.

**Reason:** `max_completion_tokens` is the field the current description
documents (`max_tokens` is the older name). Local servers often need no key.

## 2026-12-03: keeping API keys out of what tack writes and shows (Phase 7)

**Decision:** the keys are the values of the environment variables a profile
names (`model.api_key_env`, `web.search.api_key_env`). Two defences:

1. Commands tack starts (the shell tool, custom tools, hooks) do not inherit
   those variables.
2. The key's value is replaced by `[redacted]` in every tool result (so
   neither the model, the screen, nor the session file gets it), in every
   line written to a session file, in error messages, and in warnings.

Values shorter than 8 characters are not treated as keys. The model's own
text is not searched, since the model is never given the key.

**Reason:** section 5.7 asks that keys never reach transcripts or logs. A
model can be told by a file it reads to print a variable, so withholding the
variable matters as much as redacting. The test
`crates/tack-cli/tests/keys.rs` runs the real binary and tries three ways to
leak a key.

## 2026-12-03: mock server and fixtures (Phase 7)

**Decision:** the mock server now uses routes with the same method and path
in order, one per request (to script "fail, then succeed"), and can close a
connection part-way through a body. The provider fixtures are generated by
`crates/tack-testkit/fixtures/providers/generate.py`, which needs Python only
when the fixtures are changed.

**Reason:** a generator keeps eighteen hand-escaped stream files consistent.
The tests read the generated files, so building and testing need no Python.

## 2026-12-03: what the Phase 8 review changed (Phase 8)

**Decision:**
- **Error messages are complete on their own.** Several error types printed
  their underlying cause in their own message and also exposed it as the
  error's `source`. Printed with its chain, such an error showed the cause
  twice (an unknown profile key printed the whole TOML error two times). The
  field is now called `cause` and is not a `source`.
- `unwrap`, `expect`, `panic!`: outside tests there is one, the `expect` on
  the constant placeholder pattern in `tack-core/src/profile/mod.rs`, with a
  comment saying why it cannot fail.
- Skipped tests: there are none, and no test is marked `#[ignore]`.
  Scenarios 11 and 34 have one file per platform, and every platform runs
  its own.
- Usage text says `tack`, not `tack.exe`.
- The documentation was checked against the program: every profile example
  in `docs/PROFILES.md` is accepted by `tack config validate`, the three
  hook scripts in `docs/HOOKS.md` were run with sample input, every file and
  function `docs/CODE-TOUR.md` names exists, and the README quickstart is a
  test (`the_readme_quickstart_works_as_described`).
- CI builds the release binary on Windows, Linux, and macOS and runs
  `tack --version` from it.

**Reason:** the items of section 6, Phase 8.

## 2026-12-03: the release (Phase 8)

**Decision:** version 0.1.0 is an annotated git tag, `v0.1.0`, whose message
is the release notes in `RELEASE-NOTES.md`. No GitHub release object was
created, because that needs an authenticated client and none is set up.
Nothing is published to crates.io (the names `tack` and `tack-core` are
taken there).

**Reason:** section 6 asks for the tag and for release notes saying that the
build is complete and that live API behaviour is unverified.

## 2026-12-03: an untrusted project cannot loosen permissions (v0.1.1)

**Decision:** this closes the question recorded under "a gap in the trust
model" (Phase 3). The owner asked for the fix. A project profile's
`[permissions]` table now needs trust, like its hooks and custom tools. It is
shown in the trust prompt, and it is part of what the trust hash covers.
While the project is not trusted, the rules in force are those of the other
layers (built-in and user), and the project's own rules are kept beside them
in `Profile::project_restrictions`. Every decision is the stricter of the
two. So an untrusted project can add a `deny`, and cannot turn an `ask` into
an `allow`.

This goes beyond section 5.2 of the master prompt, which names only hooks
and custom tools.

**Reason:** before this, a cloned repository holding `[permissions] default
= "allow"` made tack run whatever shell command the model asked for, and the
model reads that same repository's files. "Stricter only" rather than
"ignored" lets a project still protect its own files from the agent.

A project whose rules leave the merged `[permissions]` table exactly as it
was (the file `tack init` writes repeats the built-in rules) asks for
nothing, and is not shown or asked about.

**Cost:** a rule a user adds to their own project's profile also waits for
trust: one answer in the interface, or `--trust-project` with `tack run`.
Twenty-six scenarios whose inline profile loosens permissions gained `[flags]
trust_project = true`; what each proves is unchanged. The extra scenario
`x2-untrusted-project-permissions.toml` covers the new rule.

## 2026-12-03: text is measured in terminal columns (v0.1.1)

**Decision:** the interface wraps text, places the cursor, and fits the
status bar by display width, using the `unicode-width` crate.

**Reason:** it counted characters, so Chinese, Japanese, and Korean text and
most emoji, which take two columns each, overran their lines. The crate was
already in the build as a dependency of `ratatui`.

## 2026-12-03: recording response bodies, for the live check (v0.1.1)

**Decision:** if the environment variable `TACK_RECORD_STREAMS` names a
folder, each provider adapter also saves every response body there, with the
API key replaced by `[redacted]`. Nothing is recorded otherwise.
`docs/LIVE-CHECK.md` is the procedure for Phase 9.

**Reason:** Phase 9 asks for real response streams to replace the fixtures
written from documentation. Phase 9 itself was not run: it needs an API key,
and none is set on the machine tack was built on.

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
| 2026-12-03 | `sha2` | 0.11.3 | `tack-core` | Hash of a project's commands for workspace trust. **Not in the section 4 stack**: must be a cryptographic hash |
| 2026-12-03 | `directories` | 6.0.0 | `tack-cli` | Finds the user config folder (suggested by section 5.1) |
| 2026-12-03 | `reqwest` (feature `native-tls`, no defaults) | 0.13.5 | `tack-core` | HTTP for the web tools (in the section 4 stack) |
| 2026-12-03 | `html2text` | 0.17.4 | `tack-core` | Turns fetched HTML into readable text. **Not in the stack**: parsing real-world HTML is subtle |
| 2026-12-03 | `ratatui` (feature `crossterm`, no defaults) | 0.30.2 | `tack-tui` | The terminal interface (in the section 4 stack). Brings crossterm 0.29 |
| 2026-12-03 | `unicode-width` | 0.2.3 | `tack-tui` | Display width of text. **Not in the stack**: already a dependency of `ratatui` |
