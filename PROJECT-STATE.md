# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 0 gate passed, Phase 1 starting)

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
Phase 1 has not been started. Next concrete step: core types in `tack-core`
(`Message`, `ContentBlock`, `ModelRequest`, `ModelEvent`, `AgentEvent`).

## Scenario status
Passing: none
Failing: none
Not yet written: 1 to 40

## Known gaps
- No skipped or ignored tests.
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
