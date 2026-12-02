# tack

A terminal coding agent written in Rust whose harness you customise through
TOML profiles and shell-command hooks. A harness is everything around the
model: the loop, the tools, the permission rules, the context management, and
the prompts.

**Status: under construction.** The agent loop works with a scripted fake
model. There are no real tools, no profiles, no TUI, and no real model
providers yet. See `PROJECT-STATE.md` for progress and `MASTER-PROMPT.md` for
the full specification.

## Build and try

```
cargo build --workspace
cargo run -p tack-cli -- run "hello" --script crates/tack-cli/tests/fixtures/hello.toml
```

`--script` replays model replies from a TOML file, so no API key is needed.
The script format is documented in `crates/tack-providers/src/scripted.rs`.

Exit codes of `tack run`: 0 finished, 1 error, 2 stopped at the turn limit,
3 cancelled.

## Tests

```
cargo test --workspace
cargo test -p tack-testkit -- --nocapture    # shows each scenario's result
```

## Licence

MIT OR Apache-2.0, at your option. See `LICENSE-MIT` and `LICENSE-APACHE`.
