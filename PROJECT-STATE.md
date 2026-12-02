# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 0 scaffold built locally)

## Current phase
Phase 0: scaffold and CI

## Phase checklist
- [ ] Phase 0: scaffold and CI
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
Phase 0 is done locally but its gate has NOT passed: CI has never run.

Blocked on the owner: the repository has no git remote and the `gh` CLI is not
installed, so nothing has been pushed to GitHub. Next concrete step: the owner
creates the GitHub repository and adds it as `origin` (or tells Claude Code to),
the work is pushed, and the CI run is checked. If all three jobs are green,
tick Phase 0, record the run link below, and start Phase 1.

Phase 0 items:
- [x] Cargo workspace and five crates, each compiling
- [x] crates.io names checked and recorded (`tack-core` is taken; see DECISIONS.md)
- [x] GitHub Actions workflow written (`.github/workflows/ci.yml`)
- [ ] GitHub Actions workflow seen green on Windows, Linux, and macOS
- [x] LICENSE-MIT, LICENSE-APACHE, README stub, DECISIONS.md, PROJECT-STATE.md, docs/ARCHITECTURE.md stub
- [x] CLAUDE.md

## Scenario status
Passing: none
Failing: none
Not yet written: 1 to 40

## Known gaps
- CI is unverified: the workflow file has never run on GitHub.
- `tack --version` is verified on Windows only (local). Linux and macOS are unverified until CI runs.
- No skipped or ignored tests.

## Last gate result
No gate has passed yet.

Phase 0 local check, 2026-12-03, Windows 11, Rust 1.100.1:
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: clean
- `cargo test --workspace`: 1 passed, 0 failed, 0 ignored
- `cargo run -p tack-cli -- --version`: prints `tack 0.1.0`
- CI run link: none (not pushed)
