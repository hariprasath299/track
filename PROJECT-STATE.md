# tack: project state

Last updated: 2026-12-03 by session 1 (Phase 3 built locally, waiting on CI)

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
Phase 3 is done locally on Windows. Its gate is waiting on CI. Next concrete
step: push, check the CI run, fix anything Linux shows, and when green tick
Phase 3 and start Phase 4 (session transcripts first).

Phase 3 items:
- [x] Layered loading (built-in, user, project, flags), `extends`, validation
- [x] `tack config show [--origin]`, `tack config validate`, `tack init`, `tack profiles list`
- [x] Four hook points
- [x] Custom tools
- [x] Workspace trust (headless: `--trust-project` or the trust store)
- [x] `AGENTS.md` loading
- [x] Built-in `default` profile (`profiles/default.toml`)
- [ ] CI green on Windows and Linux for these commits

## Scenario status
Passing (Windows, local): 1 to 23, 29, 30, 31, 33, 34, 38, 40
Failing: none
Not yet written: 24 to 28, 32, 35, 36, 37, 39

Scenarios 11 and 34 each have a Unix file and a Windows file. One extra file,
`x1-...`, is not one of the forty (see DECISIONS.md).

## Known gaps
- No skipped or ignored tests. Scenarios 11 and 34 have one file per platform (see DECISIONS.md), so each platform runs its own variant and prints `skip` for the other.
- **Open question for the owner:** an untrusted project's profile can still loosen permissions (for example `default = "allow"`). Section 5.2 only covers hooks and custom tools. See "a gap in the trust model" in DECISIONS.md.
- Nothing asks the user whether to trust a project yet, and nothing records the answer: that is the TUI's job (Phase 6). Until then only `--trust-project` loads a project's commands.
- `tack run` has only the scripted provider (real providers arrive in Phase 7). A profile naming a real provider is accepted by `config validate` but `tack run` refuses it.
- `[web]` settings are parsed but do nothing until Phase 5. `[context]` settings other than `tool_output_max_bytes` do nothing until Phase 4.
- Provider errors are never retried (Phase 7).
- Ctrl+C in `tack run` is wired to cancellation but has no automated test. Cancellation itself is covered by scenario 34 and a unit test.
- Killing a process tree on Windows misses a grandchild whose parent has already exited (limit of `taskkill /T`, noted in `process.rs`).
- Shell output from Windows PowerShell 5 that is not UTF-8 is shown with replacement characters.
- The example hooks from `tack init` are Python scripts and are not run by any test. The starter profile is validated by a test.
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
