# tack

A terminal coding agent, written in Rust, whose harness you customise.

A harness is everything around the model: the loop that calls it, the tools
it may use, the rules about what is allowed, the management of its context,
and the prompts. In tack you change all of that by editing TOML *profiles*
and attaching *hooks* (commands of your own). There is no scripting language
to learn and nothing to recompile. Switching harness designs is switching
profiles.

## Status: complete, and unproven with real models

The build is complete: every scenario in the specification passes on Windows
and Linux. **That means the agent works end to end with scripted model
responses. It does not mean it has been proven with a real model: real
models produce malformed tool calls and streaming behaviour that scripts
only approximate.**

In particular, the two adapters for real model providers (Anthropic and
OpenAI-compatible) and the Tavily search adapter are **unverified against
live APIs**. They were written from the providers' documentation and are
tested only against a local mock server. Expect to find differences the
first time you connect one.

`PROJECT-STATE.md` lists what is known not to work.

## Install

You need a [Rust toolchain](https://rustup.rs). On Linux you also need
OpenSSL's development files (`libssl-dev` and `pkg-config` on Debian and
Ubuntu).

```
git clone https://github.com/hariprasath299/track
cd track
cargo install --path crates/tack-cli
```

That builds a program called `tack` and puts it where Cargo keeps programs
(`~/.cargo/bin`).

## Five-minute quickstart

This uses the *scripted* provider: a fake model that replays replies from a
file. No API key, no network, no cost. It shows the whole agent at work.

Make a small project to try it in (the path to `quickstart.toml` is wherever
you cloned the repository):

```
mkdir demo
cd demo
echo "Buy milk. Call the plumber." > notes.txt
```

**1. Run one prompt without the interface:**

```
tack run "Summarise my notes" --script ../track/examples/quickstart.toml
```

You will see the model's text, a line for each tool it calls, and one
refusal:

```
I'll look at the notes first.
[tool] read {"path":"notes.txt"}
Now I'll save a summary next to them.
[tool] write {"content":"A summary of the notes would go here.\n","path":"summary.txt"}
[permission] write needs approval, and headless mode cannot ask
[tool] write was denied: Permission denied: this call to `write` needed the user's approval and did not get it. ...
That is everything I was scripted to do.
```

Reading was allowed. Writing needs your approval, and `tack run` has nobody
to ask, so it refused. Nothing was written.

**2. Now the full-screen interface:**

```
tack --script ../track/examples/quickstart.toml
```

Type anything and press Enter. This time a dialog shows exactly what the
agent wants to write and asks you: press `a` to allow it once. Then try
`/undo` (the file is removed again), `/help`, and Ctrl+C twice to leave.

**3. Change the harness:**

```
tack init
```

This writes a commented profile to `.tack/profiles/default.toml`, with
example hooks beside it. Open the profile, find the commented-out rule for
`edit`, and add a rule of your own that allows writing:

```toml
[[permissions.rules]]
tool = "write"
action = "allow"
```

Now run step 1 again with `--trust-project` on the end:

```
tack run "Summarise my notes" --script ../track/examples/quickstart.toml --trust-project
```

The write goes through, and `summary.txt` appears. You have changed how the
agent behaves without touching its code.

Why the extra flag? The rule you added lets the agent do more without
asking, and it lives in the project. tack does not let a project loosen its
own rules until you say you trust it, because the next project you clone
might try the same. In the full-screen interface you are asked once instead.

```
tack config show --origin     # every setting, and which file it came from
tack sessions list            # every run so far was saved
```

## Connecting a real model

**Both adapters are unverified against live APIs** (see Status).

Put the settings in a profile, for example `.tack/profiles/default.toml`.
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

Then run `tack`. A model call that fails for a temporary reason (a rate
limit, an overloaded service, a dropped connection) is retried a few times,
unless part of the reply had already arrived.

## The full-screen interface

`tack` with no subcommand starts it. `tack --resume` continues the folder's
latest session.

```
/help              list the commands        /profile [name]   list or switch profiles
/compact           summarise older turns    /undo             put back changed files
/sessions          list saved sessions      /config           show the active profile
/clear             clear the screen         /quit             leave

Enter   send            Alt+Enter   new line         Up / Down   earlier inputs
Ctrl+T  task list       Ctrl+O      tool output      PgUp/PgDn   scroll
Ctrl+C  cancel the current turn; press twice to quit
```

## Profiles

A profile holds every setting: the model, the prompt, loop limits, tools,
permission rules, hooks. Profiles are layered, later ones winning: built-in,
your user config folder, the project's `.tack/profiles/`, then command-line
flags. A file only needs the settings it changes.

```
tack init                      write a starter profile and example hooks into .tack/
tack config show --origin      the merged profile, and where each value came from
tack config validate           check it without running anything
tack profiles list
tack --profile plan            the built-in profile that looks but cannot change anything
```

**[docs/PROFILES.md](docs/PROFILES.md) is the full reference.**

## Hooks

A hook is a command of yours that tack runs at one of four points: when a
session starts, before a tool, after a tool, and when the agent wants to
stop. It gets JSON on standard input and answers with its exit code. With
hooks you can block a dangerous command, run a linter after every edit, or
refuse to let the agent finish while the tests fail.

**[docs/HOOKS.md](docs/HOOKS.md) has the protocol and those three examples.**

## Sessions and metrics

Every run is saved as a session, so it can be continued:

```
tack sessions list
tack --resume                         continue this folder's latest session
tack --resume=<id>                    continue a named one
tack run "<prompt>" --resume          the same, without the interface
```

Each run also adds one line to a metrics log: the profile and a hash of its
settings, the model, turns, tool calls, denials, tokens, time, and how it
ended. Run one task under two profiles and compare the lines. `tack run
--output json` prints that object, and `--output stream-json` prints every
event as it happens.

Sessions and the metrics log (`metrics.jsonl`) live in tack's data folder:
`~/.local/share/tack` on Linux, `~/Library/Application Support/tack` on
macOS, `%APPDATA%\tack` on Windows. The environment variable
`TACK_DATA_DIR` moves it, and `TACK_CONFIG_DIR` moves the folder that holds
your user profiles.

## Web tools

`web_fetch` fetches a page and gives the model its text. `web_search` exists
once a profile names a search provider:

```toml
[web.search]
provider = "tavily"              # or "fake" for made-up results
api_key_env = "TAVILY_API_KEY"
```

The Tavily adapter is unverified against the live API.

## Safety

- **The shell tool is not confined.** A shell command the agent runs can
  read, change, or delete anything you can. This is why running one needs
  your approval by default. Be careful with rules that allow shell commands:
  a pattern like `git status*` also matches `git status; rm -rf .`.
- **File tools are confined.** `read`, `write`, `edit`, `glob`, and `grep`
  can only reach files inside the folder tack was started in. Symlinks and
  `..` cannot lead out of it, and a profile cannot switch this off.
- **A project needs your trust to run commands or loosen the rules.** Hooks
  and custom tools defined by a project's own profile are not loaded, and
  its permission rules can only make things stricter, until you agree: the
  interface shows what the project defines and asks, and `tack run` leaves
  it out unless you pass `--trust-project`. A repository you have just
  cloned cannot make tack run anything, or let the agent run anything
  unasked.
- **`web_fetch` stays out of your network.** It refuses loopback, private,
  and link-local addresses, names that resolve to them, and redirects that
  lead to them, unless a profile allows it.
- **API keys stay out of sight.** tack reads a key from the environment
  variable you name. It keeps that variable away from the commands it runs,
  and replaces the key with `[redacted]` in tool results, session files, and
  error messages.
- **Undo covers files, not commands.** `/undo` puts back files the agent
  changed with `write` and `edit`. It cannot reverse what a shell command
  did, and says so.

## Exit codes of `tack run`

| Code | Meaning |
|---|---|
| 0 | The agent finished |
| 1 | An error |
| 2 | Stopped at the turn limit (`max_turns`) |
| 3 | Cancelled (Ctrl+C) |

## Understanding the code

tack was built to be read.

- [docs/CODE-TOUR.md](docs/CODE-TOUR.md) follows one message from your key
  press to the finished turn, file by file. Start here.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how the code is
  organised and why.
- [docs/LIVE-CHECK.md](docs/LIVE-CHECK.md) is the procedure for the first
  run against a real model, which has not been done.
- `DECISIONS.md` records every choice made where the specification was
  silent. `MASTER-PROMPT.md` is the specification. `PROJECT-STATE.md` says
  what is done and what is known not to work.

## Tests

```
cargo test --workspace
cargo test -p tack-testkit --test scenarios -- --nocapture    # each scenario's result
```

No test contacts a real model or search service, and none needs an API key.

## Licence

MIT OR Apache-2.0, at your option. See `LICENSE-MIT` and `LICENSE-APACHE`.
