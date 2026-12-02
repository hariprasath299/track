# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 1 built locally, waiting on CI)

## Current phase
Phase 1: agent loop with the scripted model

## Phase checklist
- [x] Phase 0: scaffold and CI
- [ ] Phase 1: agent loop with the scripted model
- [ ] Phase 2: tools and permissions
- [ ] Phase 3: profiles, hooks, custom tools, trust
- [ ] Phase 4: sessions, context, undo, plan mode, metrics
- [ ] Phase 5: web tools
- [ ] Phase 6: TUI
- [ ] Phase 7: provider adapters against the mock server
- [ ] Phase 8: hardening and documentation
- [ ] Phase 9: live API check (optional, only when the owner asks)

## In progress
Phase 1 is done locally. Its gate is waiting on CI for the Phase 1 commits.
Next concrete step: push, check the CI run, and if green tick Phase 1 and
start Phase 2 (file tools first: `read`, `write`, `edit`).

Phase 1 items:
- [x] Core types, provider trait, agent loop, event stream, cancellation, `max_turns` (`tack-core`)
- [x] Scripted provider (`tack-providers`)
- [x] Headless `tack run` with `--script` and `--max-turns` (`tack-cli`)
- [x] Scenario file format and runner (`tack-testkit`)
- [x] Test-only `echo` tool (`tack-testkit`)
- [ ] CI green on Windows and Linux for these commits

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
Phase 0, 2026-12-03. Passed.

Local (Windows 11, Rust 1.100.1):
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: clean
- `cargo test --workspace`: 1 passed, 0 failed, 0 ignored
- `cargo run -p tack-cli -- --version`: prints `tack 0.1.0`

CI, commit fa79623: https://github.com/hariprasath299/track/actions/runs/46908449948
- `test (windows-latest)`: success
- `test (ubuntu-latest)`: success
- `build-macos`: success, including the `tack --version` step
