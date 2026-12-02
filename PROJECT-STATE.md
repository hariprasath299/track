# tack: project state

Last updated: 2026-12-03 by session 1 (v0.1.1 tagged; Phase 9 is blocked on an API key)

## Current phase
Complete. Phases 0 to 8 are done. `v0.1.0` is tagged, and `v0.1.1` follows it
(see RELEASE-NOTES.md).

Phase 9 (the live API check) has NOT been run. The owner has asked for it,
but it needs an API key that is not set (see "In progress").

## Phase checklist
- [x] Phase 0: scaffold and CI
- [x] Phase 1: agent loop with the scripted model
- [x] Phase 2: tools and permissions
- [x] Phase 3: profiles, hooks, custom tools, trust
- [x] Phase 4: sessions, context, undo, plan mode, metrics
- [x] Phase 5: web tools
- [x] Phase 6: TUI
- [x] Phase 7: provider adapters against the mock server
- [x] Phase 8: hardening and documentation
- [ ] Phase 9: live API check (optional, only when the owner asks)

## In progress
Nothing. `v0.1.1` is tagged: after `v0.1.0` the owner asked for every fix
worth making, and those are in it (see RELEASE-NOTES.md and DECISIONS.md).

Next concrete step: Phase 9, the live API check. The owner has asked for the
next step, so it may be started. **It is blocked on an API key**: none is set
on this machine (checked 2026-12-03: no Anthropic, OpenAI, or other model
key in the environment, and no local model server installed). Everything
that can be prepared without a key is done: `TACK_RECORD_STREAMS` records
what a provider sends, and `docs/LIVE-CHECK.md` is the procedure. When a key
is set, start there.

## Scenario status
Passing (Windows and Linux, CI): 1 to 40
Failing: none
Not yet written: none

Scenarios 11 and 34 each have a Unix file and a Windows file. Two extra
files, `x1-...` and `x2-...`, are not among the forty (see DECISIONS.md).

## Known gaps

### Never run against the real thing
- **The Anthropic adapter and the OpenAI-compatible adapter are unverified against live APIs.** They follow the documentation listed in DECISIONS.md and are tested only against the mock server, with fixtures written from that documentation. Likeliest places to be wrong: how Claude models react when thinking blocks are removed after compaction or a profile switch; whether every endpoint accepts the top-level `cache_control`; what local "compatible" servers really send.
- **The Tavily search adapter is unverified against the live API**, for the same reason.
- **The loop that drives a real terminal has never been run by a test** (`tack_tui::app::run`: raw mode, the key-reading thread, resizing). Everything it calls is tested without a terminal. Nobody has yet looked at the interface in a real terminal. To try it: the quickstart in the README.
- `web_fetch` has never fetched a real page from the internet in a test. Its tests use the mock server on the loopback address, with `allow_private_addresses` on. The address checks are tested with it off.
- macOS is only built in CI (debug and release), never tested. The Unix code paths are tested on Linux.
- The example hooks written by `tack init` and shown in `docs/HOOKS.md` are Python scripts. They were run by hand with sample input on 2026-12-03, and no automated test runs them. The hook protocol itself is tested with the helper program.
- Ctrl+C in `tack run` is wired to cancellation but has no automated test. Cancellation itself is covered by scenario 34 and a unit test.

### Limits of what was built
- A model call that fails after part of the reply has arrived is not retried and ends the run.
- A refusal by the model ends the run with a message. Anthropic's server-side fallback to another model is not enabled.
- The system prompt is fixed when a session's first request is made, so the date in it does not change during a long session, and a changed `AGENTS.md` is picked up only by a new session or a profile switch.
- Not restored when a session is resumed: undo checkpoints, approvals given "for this session", and the record of which files the model has read (it must read a file again before editing it).
- `--trust-project` trusts for one run and records nothing. Only the full-screen interface's trust dialog records trust.
- A message typed in the interface while the agent is working is refused, not queued.
- Ctrl+O opens or closes all tool cards at once, not one.
- A permission rule the user adds to their own project's profile waits for trust like any other project rule: one answer in the interface, or `--trust-project` with `tack run`.
- Permission rules: a `command` pattern ending in `*` also matches whatever a shell lets follow (`git status*` matches `git status; rm -rf .`), and a `path` rule covers only the tool it names. Both are documented.
- File tools check a path and then use it. A symlink swapped in between is not caught (noted in `workspace.rs`). The shell tool is not confined at all, by design.
- Key redaction replaces exact matches of the key's value. A key printed in another form (reversed, base64) is not caught; commands tack starts do not get the key variables in the first place.
- Killing a process tree on Windows misses a grandchild whose parent has already exited (a limit of `taskkill /T`, noted in `process.rs`).
- File tools, `glob`, and `grep` do blocking I/O on the async thread (noted in `tools/mod.rs`).
- Shell output from Windows PowerShell 5 that is not UTF-8 is shown with replacement characters.
- Dates and times (system prompt, session ids, `sessions list`) are in UTC.
- Building on Linux needs OpenSSL's development files (see "TLS for the HTTP client" in DECISIONS.md).
- The crate name `tack-core` is taken on crates.io, so nothing can be published without renaming it.

### Tests
- No test is skipped or marked `#[ignore]`. Scenarios 11 and 34 have one file per platform (see DECISIONS.md), so each platform runs its own variant and prints `skip` for the other.
- Two scenario files, `x1-...` and `x2-...`, are not among the forty.

### Working on this repository
- CI status is read through the public GitHub REST API because the `gh` CLI is not installed locally. Unauthenticated, that API allows 60 requests an hour, so poll it no more than once a minute.
- The Linux code paths cannot be linted from Windows since Phase 5, because the OpenSSL bindings cannot be built for Linux there. They are checked only by CI.
- No GitHub release objects exist, only the tags. Creating one needs an authenticated client.
- The message of the `v0.1.0` tag lost its two heading lines, which git removed as comments. The text is whole in RELEASE-NOTES.md.

## Last gate result
v0.1.1, 2026-12-03. Passed. Not a phase gate: the same checks, run for the
changes made after `v0.1.0`.

Local (Windows 11, Rust 1.100.1): format clean, clippy clean, 123 tests
passed, 0 failed, 0 ignored, release build succeeds.

CI, commit d4b77fe: https://github.com/hariprasath299/track/actions/runs/46936555254
(all three jobs green). The tagged commit is the one after it, and changes
only this file.

### The Phase 8 gate
Phase 8, 2026-12-03. Passed. This is the final gate.
- The full scenario suite (1 to 40) and all other tests pass in CI on Windows and Linux.
- The macOS build passes, debug and release.
- The release binary builds and answers `--version` on all three systems.
- "Known gaps" above was rewritten for this gate.
- Tagged `v0.1.0`. The tag's message is `RELEASE-NOTES.md`, which states that the build is complete and that live API behaviour is unverified.

Local (Windows 11, Rust 1.100.1):
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: clean
- `cargo test --workspace`: 122 passed, 0 failed, 0 ignored

CI, commit 12ec24c: https://github.com/hariprasath299/track/actions/runs/46934702843
- `test (windows-latest)`: success (format, clippy, tests, release build)
- `test (ubuntu-latest)`: success (format, clippy, tests, release build)
- `build-macos`: success (debug build, release build)

The tagged commit is the one after 12ec24c. It changes only this file.

Earlier gates:
- Phase 7, 2026-12-03, commit 305352d: https://github.com/hariprasath299/track/actions/runs/46934082312 (all three jobs green)
- Phase 6, 2026-12-03, commit 8dd886b: https://github.com/hariprasath299/track/actions/runs/46932645041 (all three jobs green)
- Phase 5, 2026-12-03, commit 2a732e9: https://github.com/hariprasath299/track/actions/runs/46925672794 (all three jobs green)
- Phase 4, 2026-12-03, commit 3b34a81: https://github.com/hariprasath299/track/actions/runs/46922545117 (all three jobs green)
- Phase 3, 2026-12-03, commit ee22c8f: https://github.com/hariprasath299/track/actions/runs/46919507706 (all three jobs green)
- Phase 2, 2026-12-03, commit 090eac6: https://github.com/hariprasath299/track/actions/runs/46915037278 (all three jobs green)
- Phase 1, 2026-12-03, commit 0878255: https://github.com/hariprasath299/track/actions/runs/46910843713 (all three jobs green)
- Phase 0, 2026-12-03, commit fa79623: https://github.com/hariprasath299/track/actions/runs/46908449948 (all three jobs green)
