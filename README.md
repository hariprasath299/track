# tack

A terminal coding agent written in Rust whose harness you customise through
TOML profiles and shell-command hooks. A harness is everything around the
model: the loop, the tools, the permission rules, the context management, and
the prompts.

**Status: under construction.** Only the scaffold exists (Phase 0). `tack
--version` works; nothing else does yet. See `PROJECT-STATE.md` for progress
and `MASTER-PROMPT.md` for the full specification.

## Build

```
cargo build --workspace
cargo run -p tack-cli -- --version
```

## Licence

MIT OR Apache-2.0, at your option. See `LICENSE-MIT` and `LICENSE-APACHE`.
