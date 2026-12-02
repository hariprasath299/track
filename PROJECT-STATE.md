# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 2 built locally, waiting on CI)

## Current phase
Phase 2: tools and permissions

## Phase checklist
- [x] Phase 0: scaffold and CI
- [x] Phase 1: agent loop with the scripted model
- [ ] Phase 2: tools and permissions
- [ ] Phase 3: profiles, hooks, custom tools, trust
- [ ] Phase 4: sessions, context, undo, plan mode, metrics
- [ ] Phase 5: web tools
- [ ] Phase 6: TUI
- [ ] Phase 7: provider adapters against the mock server
- [ ] Phase 8: hardening and documentation
- [ ] Phase 9: live API check (optional, only when the owner asks)

## In progress
Phase 2 is done locally on Windows. Its gate is waiting on CI, which is the
first time the Phase 2 code runs on Linux. Next concrete step: push, check
the CI run, fix anything Linux shows, and when green tick Phase 2 and start
Phase 3 (profile loading first).

Phase 2 items:
- [x] File tools: `read`, `write`, `edit`, `glob`, `grep`
- [x] `shell` (timeout kills the process tree) and `todo`
- [x] Schema validation (Phase 1) and output capping
- [x] Workspace confinement
- [x] Permission rules and headless `ask` behaviour
- [x] Environment block in the system prompt (deferred from Phase 1)
- [ ] CI green on Windows and Linux for these commits

## Scenario status
Passing (Windows, local): 1 to 15, 29, 30, 31, 33, 34, 40
Failing: none
Not yet written: 16 to 28, 32, 35 to 39

Scenarios 11 and 34 each have a Unix file and a Windows file. Only the
Windows files have run so far; the Unix files first run in CI.

## Known gaps
- No skipped or ignored tests. Scenarios 11 and 34 have one file per platform (see DECISIONS.md), so each platform runs its own variant and prints `skip` for the other.
- `tack run` has only the scripted provider (real providers arrive in Phase 7), and its permissions are hard-coded until profiles exist (Phase 3).
- Provider errors are never retried (Phase 7).
- Ctrl+C in `tack run` is wired to cancellation but has no automated test. Cancellation itself is covered by scenario 34 and a unit test.
- Killing a process tree on Windows misses a grandchild whose parent has already exited (limit of `taskkill /T`, noted in `process.rs`).
- Shell output from Windows PowerShell 5 that is not UTF-8 is shown with replacement characters.
- macOS is only built in CI, never tested. The Unix code paths are tested on Linux.
- CI status is read through the public GitHub REST API because the `gh` CLI is not installed locally.
- Local Linux check: `cargo clippy --workspace --all-targets --target x86_64-unknown-linux-gnu -- -D warnings` (needs `rustup target add x86_64-unknown-linux-gnu`). It lints the Unix code paths without running them.

## Last gate result
Phase 1, 2026-12-03. Passed: scenarios 1, 29, 30, 31, 33.

Local (Windows 11, Rust 1.100.1):
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: clean
- `cargo test --workspace`: 13 passed, 0 failed, 0 ignored
- `cargo test -p tack-testkit -- --nocapture`: 5 of 5 scenarios pass

CI, commit 0878255: https://github.com/hariprasath299/track/actions/runs/46910843713
- `test (windows-latest)`: success
- `test (ubuntu-latest)`: success
- `build-macos`: success

Earlier gates:
- Phase 0, 2026-12-03, commit fa79623: https://github.com/hariprasath299/track/actions/runs/46908449948 (all three jobs green)
