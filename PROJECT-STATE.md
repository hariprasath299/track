# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 1 gate passed, Phase 2 starting)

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
Phase 2 has not been started. Next concrete step: a tool context (workspace
root) and the `read` tool with workspace confinement, then scenario 2.

## Scenario status
Passing: 1, 29, 30, 31, 33
Failing: none
Not yet written: 2 to 28, 32, 34 to 40

## Known gaps
- No skipped or ignored tests.
- `tack run` has no tools and only the scripted provider (tools arrive in Phase 2, real providers in Phase 7).
- The system prompt has no environment block yet (Phase 2), and provider errors are never retried (Phase 7). See DECISIONS.md.
- Cancellation is covered by a unit test in `tack-core`, not yet by a scenario (scenario 34 is in the Phase 2 gate). Ctrl+C in `tack run` is wired up but has no automated test.
- CI status is read through the public GitHub REST API because the `gh` CLI is not installed locally.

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
