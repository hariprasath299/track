# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 7 built locally, waiting on CI)

## Current phase
Phase 7: real provider adapters against the mock server

## Phase checklist
- [x] Phase 0: scaffold and CI
- [x] Phase 1: agent loop with the scripted model
- [x] Phase 2: tools and permissions
- [x] Phase 3: profiles, hooks, custom tools, trust
- [x] Phase 4: sessions, context, undo, plan mode, metrics
- [x] Phase 5: web tools
- [x] Phase 6: TUI
- [ ] Phase 7: provider adapters against the mock server
- [ ] Phase 8: hardening and documentation
- [ ] Phase 9: live API check (optional, only when the owner asks)

## In progress
Phase 7 is done locally on Windows. Its gate is waiting on CI. Next concrete
step: push and check the CI run (poll the API no more than once a minute).
When green, tick Phase 7 and start Phase 8: the README, `docs/PROFILES.md`,
`docs/HOOKS.md`, `docs/ARCHITECTURE.md`, `docs/CODE-TOUR.md`, a review of
every `unwrap` and user-visible error message, and the release build.

Phase 7 items:
- [x] Anthropic adapter and OpenAI-compatible adapter (`tack-providers`)
- [x] Retry with backoff in the core, and scenario 32
- [x] Key handling: read from the named environment variable, withheld from commands, redacted from results, session files, and errors
- [x] The nine adapter cases of section 5.13 for both adapters (`crates/tack-testkit/tests/provider_adapters.rs`), plus four more
- [x] The key test (`crates/tack-cli/tests/keys.rs`)
- [ ] CI green on Windows and Linux for these commits

## Scenario status
Passing (Windows and Linux, CI): 1 to 31, 33 to 40
Passing (Windows, local): 32
Failing: none
Not yet written: none

Scenarios 11 and 34 each have a Unix file and a Windows file. One extra file,
`x1-...`, is not one of the forty (see DECISIONS.md).

## Known gaps
- No skipped or ignored tests. Scenarios 11 and 34 have one file per platform (see DECISIONS.md), so each platform runs its own variant and prints `skip` for the other.
- **Open question for the owner:** an untrusted project's profile can still loosen permissions (for example `default = "allow"`). Section 5.2 only covers hooks and custom tools. See "a gap in the trust model" in DECISIONS.md.
- **The loop that drives a real terminal has never been run by a test** (`tack_tui::app::run`: raw mode, the key-reading thread, resizing). Everything it calls is tested without a terminal. Nobody has yet looked at the interface in a real terminal: the owner should try `tack --script crates/tack-cli/tests/fixtures/hello.toml` in a folder holding `notes.txt`.
- **Unverified against live APIs:** the Anthropic adapter and the OpenAI-compatible adapter. They follow the documentation listed in DECISIONS.md and are tested only against the mock server with fixtures written from that documentation. Likeliest places to be wrong: how Claude models react when thinking blocks are removed after compaction; whether every endpoint accepts the top-level `cache_control`; what local "compatible" servers really send.
- A model call that fails after part of the reply has arrived is not retried and ends the run.
- A refusal by the model ends the run with a message. Anthropic's server-side fallback to another model is not enabled.
- **Unverified against a live API:** the Tavily search adapter. It follows Tavily's documentation and is tested only against the mock server.
- `web_fetch` has never fetched a real page from the internet in a test: its tests use the mock server on the loopback address, with `allow_private_addresses` on. The address checks themselves are tested with it off.
- Building on Linux needs OpenSSL's development files (see "TLS for the HTTP client" in DECISIONS.md).
- The interface wraps text by counting characters, so wide characters (CJK, emoji) can overrun a line.
- A message typed while the agent is working is refused, not queued.
- Undo checkpoints and approvals "for this session" are kept in memory and are not restored when a session is resumed.
- Key redaction replaces exact matches of the key's value. A key that a command prints in another form (reversed, base64) is not caught; commands do not get the key variables in the first place.
- Dates and times (system prompt, session ids, `sessions list`) are in UTC.
- Ctrl+C in `tack run` is wired to cancellation but has no automated test. Cancellation itself is covered by scenario 34 and a unit test.
- Killing a process tree on Windows misses a grandchild whose parent has already exited (limit of `taskkill /T`, noted in `process.rs`).
- Shell output from Windows PowerShell 5 that is not UTF-8 is shown with replacement characters.
- The example hooks from `tack init` are Python scripts and are not run by any test. The starter profile is validated by a test.
- macOS is only built in CI, never tested. The Unix code paths are tested on Linux.
- CI status is read through the public GitHub REST API because the `gh` CLI is not installed locally. Unauthenticated, that API allows 60 requests an hour, so poll it sparingly (once a minute or slower).
- The local Linux lint from Windows (`cargo clippy --target x86_64-unknown-linux-gnu`) stopped working in Phase 5, because the OpenSSL bindings cannot be built for Linux on Windows. The Unix code paths are now checked only by CI.

## Last gate result
Phase 6, 2026-12-03. Passed: snapshot tests for the transcript, a tool card,
a diff, the permission dialog, the task panel, a narrow terminal, and each
slash command, plus the end-to-end session test. All scenarios still pass.

Snapshots (`crates/tack-tui/tests/snapshots/`): transcript;
tool-cards-collapsed and -expanded; diff; permission-dialog-command and
-diff; trust-dialog; task-panel and -hidden; narrow-terminal and -no-dialog;
slash-help, -clear, -profile, -compact, -undo, -sessions, -config (`/quit`
is asserted, not drawn); session-1 to session-4 (the end-to-end test).

Local (Windows 11, Rust 1.100.1):
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: clean
- `cargo test --workspace`: 91 passed, 0 failed, 0 ignored

CI, commit 8dd886b: https://github.com/hariprasath299/track/actions/runs/46932645041
- `test (windows-latest)`: success
- `test (ubuntu-latest)`: success
- `build-macos`: success

Earlier gates:
- Phase 5, 2026-12-03, commit 2a732e9: https://github.com/hariprasath299/track/actions/runs/46925672794 (all three jobs green)
- Phase 4, 2026-12-03, commit 3b34a81: https://github.com/hariprasath299/track/actions/runs/46922545117 (all three jobs green)
- Phase 3, 2026-12-03, commit ee22c8f: https://github.com/hariprasath299/track/actions/runs/46919507706 (all three jobs green)
- Phase 2, 2026-12-03, commit 090eac6: https://github.com/hariprasath299/track/actions/runs/46915037278 (all three jobs green)
- Phase 1, 2026-12-03, commit 0878255: https://github.com/hariprasath299/track/actions/runs/46910843713 (all three jobs green)
- Phase 0, 2026-12-03, commit fa79623: https://github.com/hariprasath299/track/actions/runs/46908449948 (all three jobs green)
