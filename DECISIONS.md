# Decisions

Choices made where `MASTER-PROMPT.md` is silent or ambiguous. Newest last.

## 2026-12-03: crate names (Phase 0)

Checked crates.io on 2026-12-03 through `https://crates.io/api/v1/crates/<name>`.

| Name | Result |
|---|---|
| `tack` | taken |
| `tack-core` | **taken** (v0.0.2, created 2026-08-05, github.com/shrimp-software/tack-rs, an unrelated project) |
| `tack-providers` | free |
| `tack-tui` | free |
| `tack-cli` | free |
| `tack-testkit` | free |

**Decision:** keep the names from section 4, including `tack-core`, and set
`publish = false` for the whole workspace.

**Reason:** nothing is published in version 1, and a path dependency never
resolves to crates.io, so the clash has no effect on the build. Renaming a
crate later is a mechanical change. Before any future publish, `tack-core`
must be renamed (`tack-agent`, `tack-engine`, `tack-harness`, and
`tack-kernel` were free on the same date). Note also that the other project
uses the same `tack-` prefix, which the owner may want to weigh before
publishing.

## 2026-12-03: toolchain and edition (Phase 0)

**Decision:** Rust edition 2024, resolver 3, stable toolchain (1.100.1 at the
time of writing). No minimum supported Rust version is declared.

**Reason:** latest stable, nothing to be compatible with yet.

## 2026-12-03: CI setup (Phase 0)

**Decision:** install Rust with the `rustup` already on GitHub's runners
instead of a third-party toolchain action. `actions/checkout@v7` (latest
release v7.0.1 on 2026-12-03). All steps run in bash so a failing command
fails the step on Windows too. No build cache.

**Reason:** fewest moving parts. Add `Swatinem/rust-cache` when CI time
becomes a nuisance.

## 2026-12-03: licence copyright holder (Phase 0)

**Decision:** `LICENSE-MIT` names "The tack contributors". `LICENSE-APACHE` is
the unmodified text from apache.org.

**Reason:** the master prompt does not name a holder. One line to change.

## 2026-12-03: line endings (Phase 0)

**Decision:** `.gitattributes` sets `* text=auto eol=lf`.

**Reason:** Git for Windows defaults to converting text files to CRLF on
checkout. Scenario files, stream fixtures, and UI snapshots are compared byte
for byte, so they must be the same on every platform. This governs files in
the repository only. Tests still must not assume LF in files that tools or
commands create at run time.

## Dependency log

Versions checked on crates.io on the date given.

| Date | Crate | Version | Used by | Why |
|---|---|---|---|---|
| 2026-12-03 | `clap` (feature `derive`) | 4.6.10 | `tack-cli` | Argument parsing (in the section 4 stack) |
