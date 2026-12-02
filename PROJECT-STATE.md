# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 6 built locally, waiting on CI)

## Current phase
Phase 6: TUI

## Phase checklist
- [x] Phase 0: scaffold and CI
- [x] Phase 1: agent loop with the scripted model
- [x] Phase 2: tools and permissions
- [x] Phase 3: profiles, hooks, custom tools, trust
- [x] Phase 4: sessions, context, undo, plan mode, metrics
- [x] Phase 5: web tools
- [ ] Phase 6: TUI
- [ ] Phase 7: provider adapters against the mock server
- [ ] Phase 8: hardening and documentation
- [ ] Phase 9: live API check (optional, only when the owner asks)

## In progress
Phase 6 is done locally on Windows. Its gate is waiting on CI. Next concrete
step: push and check the CI run (poll the API no more than once a minute).
When green, tick Phase 6 and start Phase 7: read the current Anthropic
Messages and OpenAI Chat Completions streaming docs, record the URLs and the
date, and extend the mock server to serve event streams.

Phase 6 items:
- [x] State, pure update function, and rendering from state (`tack-tui`)
- [x] Transcript, tool cards, diff view, permission dialog, trust dialog, task panel, status bar
- [x] Slash commands: /help, /profile, /compact, /undo, /sessions, /config, /clear, /quit
- [x] Ctrl+C cancels then quits; narrow terminals; nothing relies on colour alone
- [x] `tack` starts the interface; `tack --resume[=id]`
- [x] Snapshot tests for every item in the gate, and one end-to-end session
- [ ] CI green on Windows and Linux for these commits

Gate snapshots (`crates/tack-tui/tests/snapshots/`): transcript; tool-cards-collapsed
and -expanded; diff; permission-dialog-command and -diff; task-panel and
-hidden; narrow-terminal and -no-dialog; slash-help, -clear, -profile,
-compact, -undo, -sessions, -config (`/quit` is asserted, not drawn);
trust-dialog; session-1 to session-4 (the end-to-end test).

## Scenario status
Passing (Windows and Linux, CI): 1 to 31, 33 to 40
Failing: none
Not yet written: 32 (a transient provider error is retried; Phase 7)

Scenarios 11 and 34 each have a Unix file and a Windows file. One extra file,
`x1-...`, is not one of the forty (see DECISIONS.md).

## Known gaps
- No skipped or ignored tests. Scenarios 11 and 34 have one file per platform (see DECISIONS.md), so each platform runs its own variant and prints `skip` for the other.
- **Open question for the owner:** an untrusted project's profile can still loosen permissions (for example `default = "allow"`). Section 5.2 only covers hooks and custom tools. See "a gap in the trust model" in DECISIONS.md.
- **The loop that drives a real terminal has never been run by a test** (`tack_tui::app::run`: raw mode, the key-reading thread, resizing). Everything it calls is tested without a terminal. Nobody has yet looked at the interface in a real terminal: the owner should try `tack --script crates/tack-cli/tests/fixtures/hello.toml` in a folder holding `notes.txt`.
- `tack run` has only the scripted provider (real providers arrive in Phase 7). A profile naming a real provider is accepted by `config validate` but `tack run` refuses it.
- **Unverified against a live API:** the Tavily search adapter. It follows Tavily's documentation and is tested only against the mock server.
- `web_fetch` has never fetched a real page from the internet in a test: its tests use the mock server on the loopback address, with `allow_private_addresses` on. The address checks themselves are tested with it off.
- Building on Linux needs OpenSSL's development files (see "TLS for the HTTP client" in DECISIONS.md).
- The interface wraps text by counting characters, so wide characters (CJK, emoji) can overrun a line.
- A message typed while the agent is working is refused, not queued.
- Undo checkpoints and approvals "for this session" are kept in memory and are not restored when a session is resumed.
- Nothing checks yet that API keys stay out of transcripts and logs. No key is read anywhere until Phase 7, which has that test in its gate.
- Dates and times (system prompt, session ids, `sessions list`) are in UTC.
- Provider errors are never retried (Phase 7).
- Ctrl+C in `tack run` is wired to cancellation but has no automated test. Cancellation itself is covered by scenario 34 and a unit test.
- Killing a process tree on Windows misses a grandchild whose parent has already exited (limit of `taskkill /T`, noted in `process.rs`).
- Shell output from Windows PowerShell 5 that is not UTF-8 is shown with replacement characters.
- The example hooks from `tack init` are Python scripts and are not run by any test. The starter profile is validated by a test.
- macOS is only built in CI, never tested. The Unix code paths are tested on Linux.
- CI status is read through the public GitHub REST API because the `gh` CLI is not installed locally. Unauthenticated, that API allows 60 requests an hour, so poll it sparingly (once a minute or slower).
- The local Linux lint from Windows (`cargo clippy --target x86_64-unknown-linux-gnu`) stopped working in Phase 5, because the OpenSSL bindings cannot be built for Linux on Windows. The Unix code paths are now checked only by CI.

## Last gate result
Phase 5, 2026-12-03. Passed: scenarios 35 to 37 (and all earlier ones still pass).

Local (Windows 11, Rust 1.100.1):
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: clean
- `cargo test --workspace`: 68 passed, 0 failed, 0 ignored
- `cargo test -p tack-testkit -- --nocapture`: 40 scenario files pass, 2 are the Unix variants of 11 and 34

CI, commit 2a732e9: https://github.com/hariprasath299/track/actions/runs/46925672794
- `test (windows-latest)`: success
- `test (ubuntu-latest)`: success (the first Linux build with the HTTP client; the runner already had OpenSSL's development files)
- `build-macos`: success

Earlier gates:
- Phase 4, 2026-12-03, commit 3b34a81: https://github.com/hariprasath299/track/actions/runs/46922545117 (all three jobs green)
- Phase 3, 2026-12-03, commit ee22c8f: https://github.com/hariprasath299/track/actions/runs/46919507706 (all three jobs green)
- Phase 2, 2026-12-03, commit 090eac6: https://github.com/hariprasath299/track/actions/runs/46915037278 (all three jobs green)
- Phase 1, 2026-12-03, commit 0878255: https://github.com/hariprasath299/track/actions/runs/46910843713 (all three jobs green)
- Phase 0, 2026-12-03, commit fa79623: https://github.com/hariprasath299/track/actions/runs/46908449948 (all three jobs green)
