# tack

A terminal coding agent written in Rust whose harness you customise through
TOML profiles and shell-command hooks. A harness is everything around the
model: the loop, the tools, the permission rules, the context management, and
the prompts.

**Status: under construction.** The agent loop, the built-in tools (`read`,
`write`, `edit`, `glob`, `grep`, `shell`, `todo`), and permission rules work,
driven by a scripted fake model. There are no profiles, no hooks, no TUI, and
no real model providers yet. See `PROJECT-STATE.md` for progress and
`MASTER-PROMPT.md` for the full specification.

## Build and try

```
cargo build --workspace
cargo run -p tack-cli -- run "hello" --script crates/tack-cli/tests/fixtures/hello.toml
```

`--script` replays model replies from a TOML file, so no API key is needed.
The script format is documented in `crates/tack-providers/src/scripted.rs`.
The example script reads `notes.txt` in the current folder (create one first)
and then tries to write a file, which is refused: `tack run` cannot ask for
approval, so it denies everything that needs it.

Exit codes of `tack run`: 0 finished, 1 error, 2 stopped at the turn limit,
3 cancelled.

## Safety

File tools (`read`, `write`, `edit`, `glob`, `grep`) can only reach files
inside the folder tack was started in. Symlinks and `..` cannot lead out of
it.

**The shell tool is not confined.** A shell command can read, change, or
delete anything you can. This is why running one needs your approval by
default.

## Tests

```
cargo test --workspace
cargo test -p tack-testkit -- --nocapture    # shows each scenario's result
```

## Licence

MIT OR Apache-2.0, at your option. See `LICENSE-MIT` and `LICENSE-APACHE`.
