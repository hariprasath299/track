# tack

A terminal coding agent written in Rust whose harness you customise through
TOML profiles and shell-command hooks. A harness is everything around the
model: the loop, the tools, the permission rules, the context management, and
the prompts.

**Status: built, and unverified against real models.** Everything in the
specification works when driven by a scripted fake model, and the two real
provider adapters pass their tests against a local mock server. No part of
tack has yet been run against a live model API. See `PROJECT-STATE.md` for
progress and `MASTER-PROMPT.md` for the full specification.

## Build and try

On Linux, building needs OpenSSL's development files (`libssl-dev` and
`pkg-config` on Debian and Ubuntu).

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

## Connecting a real model

**Both adapters are unverified against live APIs.** They were written from
the providers' documentation and have only ever talked to a local mock
server. Expect to find differences the first time you use one.

Put the settings in a profile (for example `.tack/profiles/default.toml`).
The key itself never goes in a profile, only the name of the environment
variable that holds it:

```toml
[model]
provider = "anthropic"            # Claude models, Anthropic's Messages API
model = "claude-opus-5-5"
api_key_env = "ANTHROPIC_API_KEY"
```

```toml
[model]
provider = "openai-compatible"    # OpenAI, or any server speaking its Chat Completions API
model = "<model name>"
base_url = "http://localhost:11434/v1"   # leave out for OpenAI itself
api_key_env = ""                  # a local server may need no key
```

tack keeps the key out of the commands it runs, out of what the model is
shown, and out of session files, logs, and error messages. A model call that
fails for a temporary reason (rate limit, overload, a dropped connection) is
retried a few times, unless part of the reply had already arrived.

## The full-screen interface

`tack` with no subcommand starts it (add `--script <FILE>` to use the
scripted model, and `--resume` to continue the folder's latest session).

```
/help              list the commands        /profile [name]   list or switch profiles
/compact           summarise older turns    /undo             put back changed files
/sessions          list saved sessions      /config           show the active profile
/clear             clear the screen         /quit             leave

Enter   send            Alt+Enter   new line         Up / Down   earlier inputs
Ctrl+T  task list       Ctrl+O      tool output      PgUp/PgDn   scroll
Ctrl+C  cancel the current turn; press twice to quit
```

When a tool call needs approval, a dialog shows the exact command or the
diff, and offers: allow once, allow for this session, or deny. When a
project's profile defines hooks or custom tools, tack shows them and asks
whether to trust the project before loading them.

## Profiles

A profile is a TOML file of settings: the model, the prompt, loop limits,
tools, permission rules, and hooks. The built-in one is
`profiles/default.toml`, which lists every setting. Layers are merged, later
ones winning: built-in, your user config folder, the project's
`.tack/profiles/`, then command-line flags.

```
tack init                      write a starter profile and example hooks into .tack/
tack config show --origin      the merged profile, and where each value came from
tack config validate           check it without running anything
tack profiles list
tack run "<prompt>" --profile <name>
```

## Sessions and metrics

Every run is saved as a session, so it can be continued later:

```
tack sessions list
tack run "<prompt>" --resume          continue this folder's latest session
tack run "<prompt>" --resume=<id>     continue a named one
```

Each run also adds one line to a metrics log (profile, turns, tool calls,
tokens, time, outcome), for comparing profiles. `tack run --output json`
prints that object, and `--output stream-json` prints every event as it
happens. Sessions and the metrics log live in tack's data folder, which the
environment variable `TACK_DATA_DIR` can move.

The built-in `plan` profile reads and searches but cannot change anything:
`tack run --profile plan "<prompt>"`.

## Web tools

`web_fetch` fetches a page and gives the model its text. It refuses
loopback, private, and link-local addresses (including names that resolve to
them, and redirects that lead to them) unless the profile sets
`web.allow_private_addresses = true`.

`web_search` exists once the profile names a search provider:

```toml
[web.search]
provider = "tavily"              # or "fake" for made-up results
api_key_env = "TAVILY_API_KEY"   # the name of the variable, never the key
```

**The Tavily adapter is unverified against the live API.** It was written
from Tavily's documentation and has only ever talked to a local mock server.

## Safety

File tools (`read`, `write`, `edit`, `glob`, `grep`) can only reach files
inside the folder tack was started in. Symlinks and `..` cannot lead out of
it.

**The shell tool is not confined.** A shell command can read, change, or
delete anything you can. This is why running one needs your approval by
default.

Hooks and custom tools defined by a project's own profile run commands. tack
does not load them until you trust the project: `tack run` lists them and
leaves them out unless you pass `--trust-project`.

## Tests

```
cargo test --workspace
cargo test -p tack-testkit -- --nocapture    # shows each scenario's result
```

## Licence

MIT OR Apache-2.0, at your option. See `LICENSE-MIT` and `LICENSE-APACHE`.
