# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 2 gate passed, Phase 3 starting)

## Current phase
Phase 3: profiles, hooks, custom tools, trust

## Phase checklist
- [x] Phase 0: scaffold and CI
- [x] Phase 1: agent loop with the scripted model
- [x] Phase 2: tools and permissions
- [ ] Phase 3: profiles, hooks, custom tools, trust
- [ ] Phase 4: sessions, context, undo, plan mode, metrics
- [ ] Phase 5: web tools
- [ ] Phase 6: TUI
- [ ] Phase 7: provider adapters against the mock server
- [ ] Phase 8: hardening and documentation
- [ ] Phase 9: live API check (optional, only when the owner asks)

## In progress
Phase 3 has not been started. Next concrete step: the `Profile` type in
`tack-core` with layered loading (built-in, user, project, flags), `extends`,
and unknown-key errors, then scenarios 22 and 23.

## Scenario status
Passing (Windows and Linux, CI): 1 to 15, 29, 30, 31, 33, 34, 40
Failing: none
Not yet written: 16 to 28, 32, 35 to 39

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
Phase 2, 2026-12-03. Passed: scenarios 2 to 15, 34, 40 (and 1, 29, 30, 31, 33 still pass).

Local (Windows 11, Rust 1.100.1):
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: clean (also clean for `--target x86_64-unknown-linux-gnu`)
- `cargo test --workspace`: 32 passed, 0 failed, 0 ignored
- `cargo test -p tack-testkit -- --nocapture`: 21 scenario files pass, 2 are the Unix variants of 11 and 34

CI, commit 090eac6: https://github.com/hariprasath299/track/actions/runs/46915037278
- `test (windows-latest)`: success
- `test (ubuntu-latest)`: success (first run of the Unix variants of scenarios 11 and 34)
- `build-macos`: success

Earlier gates:
- Phase 1, 2026-12-03, commit 0878255: https://github.com/hariprasath299/track/actions/runs/46910843713 (all three jobs green)
- Phase 0, 2026-12-03, commit fa79623: https://github.com/hariprasath299/track/actions/runs/46908449948 (all three jobs green)
