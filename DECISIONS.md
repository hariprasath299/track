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
