# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 8 built locally, waiting on CI)

## Current phase
Phase 8: hardening and documentation

## Phase checklist
- [x] Phase 0: scaffold and CI
- [x] Phase 1: agent loop with the scripted model
- [x] Phase 2: tools and permissions
- [x] Phase 3: profiles, hooks, custom tools, trust
- [x] Phase 4: sessions, context, undo, plan mode, metrics
- [x] Phase 5: web tools
- [x] Phase 6: TUI
- [x] Phase 7: provider adapters against the mock server
- [ ] Phase 8: hardening and documentation
- [ ] Phase 9: live API check (optional, only when the owner asks)

## In progress
Phase 8 is done locally on Windows. Its gate is waiting on CI. Next concrete
step: push and check the CI run, which now also builds the release binary on
all three systems. When green: tick Phase 8, commit, tag `v0.1.0` with
`RELEASE-NOTES.md` as its message, and push the tag.

Phase 8 items:
- [x] README: what tack is, install, quickstart with the scripted provider, connecting a real provider, the shell warning, the "unverified" notice
- [x] `docs/PROFILES.md` and `docs/HOOKS.md` (three worked examples)
- [x] `docs/ARCHITECTURE.md` and `docs/CODE-TOUR.md`
- [x] Review of every `unwrap`, every error message a user can see, every skipped test (see "what the Phase 8 review changed" in DECISIONS.md)
- [x] Release build added to CI for Windows, Linux, and macOS
- [ ] CI green
- [ ] Tag `v0.1.0`

## Scenario status
Passing (Windows and Linux, CI): 1 to 40
Failing: none
Not yet written: none

Scenarios 11 and 34 each have a Unix file and a Windows file. One extra file,
`x1-...`, is not one of the forty (see DECISIONS.md).

## Known gaps

### Never run against the real thing
- **The Anthropic adapter and the OpenAI-compatible adapter are unverified against live APIs.** They follow the documentation listed in DECISIONS.md and are tested only against the mock server, with fixtures written from that documentation. Likeliest places to be wrong: how Claude models react when thinking blocks are removed after compaction or a profile switch; whether every endpoint accepts the top-level `cache_control`; what local "compatible" servers really send.
- **The Tavily search adapter is unverified against the live API**, for the same reason.
- **The loop that drives a real terminal has never been run by a test** (`tack_tui::app::run`: raw mode, the key-reading thread, resizing). Everything it calls is tested without a terminal. Nobody has yet looked at the interface in a real terminal. To try it: the quickstart in the README.
- `web_fetch` has never fetched a real page from the internet in a test. Its tests use the mock server on the loopback address, with `allow_private_addresses` on. The address checks are tested with it off.
- macOS is only built in CI (debug and release), never tested. The Unix code paths are tested on Linux.
- The example hooks written by `tack init` and shown in `docs/HOOKS.md` are Python scripts. They were run by hand with sample input on 2026-12-03, and no automated test runs them. The hook protocol itself is tested with the helper program.
- Ctrl+C in `tack run` is wired to cancellation but has no automated test. Cancellation itself is covered by scenario 34 and a unit test.

### Open question for the owner
- An untrusted project's profile can still loosen permissions (for example `default = "allow"`). Section 5.2 only puts hooks and custom tools behind trust. See "a gap in the trust model" in DECISIONS.md. The README and `docs/PROFILES.md` warn about it.

### Limits of what was built
- A model call that fails after part of the reply has arrived is not retried and ends the run.
- A refusal by the model ends the run with a message. Anthropic's server-side fallback to another model is not enabled.
- The system prompt is fixed when a session's first request is made, so the date in it does not change during a long session, and a changed `AGENTS.md` is picked up only by a new session or a profile switch.
- Not restored when a session is resumed: undo checkpoints, approvals given "for this session", and the record of which files the model has read (it must read a file again before editing it).
- `--trust-project` trusts for one run and records nothing. Only the full-screen interface's trust dialog records trust.
- A message typed in the interface while the agent is working is refused, not queued.
- The interface wraps text by counting characters, so wide characters (CJK, emoji) can overrun a line. Ctrl+O opens or closes all tool cards at once, not one.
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
- One scenario file, `x1-...`, is not one of the forty.

### Working on this repository
- CI status is read through the public GitHub REST API because the `gh` CLI is not installed locally. Unauthenticated, that API allows 60 requests an hour, so poll it no more than once a minute.
- The Linux code paths cannot be linted from Windows since Phase 5, because the OpenSSL bindings cannot be built for Linux there. They are checked only by CI.
- No GitHub release object exists for `v0.1.0`, only the tag. Creating one needs an authenticated client.

## Last gate result
Phase 7, 2026-12-03. Passed:
- every adapter case of section 5.13 for both adapters (`crates/tack-testkit/tests/provider_adapters.rs`, 13 tests);
- scenario 32;
- the key test (`crates/tack-cli/tests/keys.rs`).

Local (Windows 11, Rust 1.100.1):
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: clean
- `cargo test --workspace`: 121 passed, 0 failed, 0 ignored

CI, commit 305352d: https://github.com/hariprasath299/track/actions/runs/46934082312
- `test (windows-latest)`: success
- `test (ubuntu-latest)`: success
- `build-macos`: success

Earlier gates:
- Phase 6, 2026-12-03, commit 8dd886b: https://github.com/hariprasath299/track/actions/runs/46932645041 (all three jobs green)
- Phase 5, 2026-12-03, commit 2a732e9: https://github.com/hariprasath299/track/actions/runs/46925672794 (all three jobs green)
- Phase 4, 2026-12-03, commit 3b34a81: https://github.com/hariprasath299/track/actions/runs/46922545117 (all three jobs green)
- Phase 3, 2026-12-03, commit ee22c8f: https://github.com/hariprasath299/track/actions/runs/46919507706 (all three jobs green)
- Phase 2, 2026-12-03, commit 090eac6: https://github.com/hariprasath299/track/actions/runs/46915037278 (all three jobs green)
- Phase 1, 2026-12-03, commit 0878255: https://github.com/hariprasath299/track/actions/runs/46910843713 (all three jobs green)
- Phase 0, 2026-12-03, commit fa79623: https://github.com/hariprasath299/track/actions/runs/46908449948 (all three jobs green)
