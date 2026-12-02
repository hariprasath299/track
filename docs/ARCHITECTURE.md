# tack architecture

Stub. The final version is written in Phase 8. Until then, section 4 of
`MASTER-PROMPT.md` is the reference.

## Workspace

| Crate | Purpose |
|---|---|
| `tack-core` | The agent: loop, tools, permissions, context. No UI, no terminal I/O, no provider HTTP |
| `tack-providers` | Scripted, Anthropic, and OpenAI-compatible model providers |
| `tack-tui` | Full-screen terminal front end (ratatui) |
| `tack-cli` | The `tack` binary: argument parsing and headless mode |
| `tack-testkit` | Scenario runner and mock HTTP helpers (dev only) |

## The one rule

`tack-core` knows nothing about terminals. It takes user input and emits a
stream of `AgentEvent` values. Front ends consume events and answer requests
through a trait. The TUI, headless mode, and the tests are three
implementations of that trait.
