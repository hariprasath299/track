# Profiles

A profile is a TOML file holding every setting that shapes how tack behaves:
which model it calls, what the prompt says, how long the loop may run, which
tools exist, which tool calls are allowed, and which hooks run. Changing the
harness means editing a profile. Trying another harness means switching
profiles.

- [Where profiles live](#where-profiles-live)
- [How layers combine](#how-layers-combine)
- [Commands](#commands)
- [Reference](#reference)
- [Trust](#trust)
- [Built-in profiles](#built-in-profiles)
- [Examples](#examples)

## Where profiles live

A profile has a name. The one used is `default`, unless you pass
`--profile <name>` or type `/profile <name>` in the full-screen interface.

For a given name, tack looks in three places:

| Layer | Location |
|---|---|
| Built-in | Inside the tack binary. There are two: `default` and `plan` |
| User | `<config folder>/tack/profiles/<name>.toml` |
| Project | `<project>/.tack/profiles/<name>.toml` |

The config folder is the usual one for your system: `~/.config` on Linux,
`~/Library/Application Support` on macOS, `%APPDATA%` on Windows. Set the
environment variable `TACK_CONFIG_DIR` to use another folder in place of
`<config folder>/tack`.

`tack profiles list` shows every name that can be loaded and the layers that
define it.

## How layers combine

The layers are merged in this order, each overriding the one before:

1. built-in
2. user
3. project
4. command-line flags (`--max-turns`, `--script`)

**Tables merge key by key. Everything else is replaced whole**, and that
includes lists. A project file that sets only `loop.max_turns` leaves every
other setting as the lower layers had it. A project file that sets
`permissions.rules` replaces the whole list of rules, including the built-in
ones, so repeat the rules you want to keep.

A layer only needs the settings it changes. A setting no layer mentions has
the default shown in the reference below.

### `extends`

A profile can start from another one:

```toml
extends = "default"
```

tack then loads the named profile first, with all of its own layers, and
merges this profile on top. If several layers of one profile set `extends`,
the highest layer wins. Profiles that extend each other in a circle are an
error.

A profile that is not called `default` and does not extend it starts from the
plain defaults, which have **no permission rules**: everything asks. Most
profiles of your own will want `extends = "default"`.

### Mistakes are errors

An unknown key is an error that names the key, the file, and the line:

```
error: the profile file .tack/profiles/default.toml is not valid: TOML parse error at line 2, column 1
  |
2 | max_turn = 5
  | ^^^^^^^^
unknown field `max_turn`, expected one of `max_turns`, `max_tool_calls_per_turn`, `max_finish_retries`
```

A missing value that is needed (for example a model name for a real
provider) is an error that says what to add.

## Commands

```
tack init                         write a commented starter profile and example hooks into .tack/
tack config show                  print the merged profile
tack config show --origin         one setting per line, with the layer it came from
tack config validate              check the profile, hooks and custom tools included, without running anything
tack profiles list                the profiles that can be loaded
```

`config show` and `config validate` take `--profile <name>`.

## Reference

The values shown are the defaults.

### Top level

```toml
name = "default"                 # set by tack to the name the profile was loaded under
description = ""                 # one line saying what the profile is for
# extends = "default"            # another profile to start from
```

### `[model]`

```toml
[model]
provider = "scripted"            # scripted | anthropic | openai-compatible
model = ""                       # the model's name; required for a real provider
base_url = ""                    # the provider's address; empty means its usual one
api_key_env = ""                 # NAME of the environment variable that holds the key
max_output_tokens = 8192         # upper limit on one reply
script = ""                      # scripted provider only: the TOML file of replies
```

- `scripted` replays replies from a file and calls nothing. `--script <FILE>`
  on the command line sets both `provider` and `script`.
- `anthropic` needs `model` and `api_key_env`.
- `openai-compatible` needs `model`. Leave `api_key_env` empty for a server
  that wants no key.
- The key itself never goes in a profile. tack reads it from the variable
  when it starts, keeps it away from the commands it runs, and replaces it
  with `[redacted]` in tool results, session files, and error messages.

Both real providers are unverified against live APIs. See the README.

### `[prompt]`

```toml
[prompt]
system_file = ""                 # a file whose content replaces the built-in system prompt
append = ""                      # text added after the system prompt
load_agents_md = true            # add AGENTS.md from the project's root, if there is one
```

A relative `system_file` is relative to the project folder.

The system prompt tack sends is, in order: the prompt (built-in, or
`system_file`), `append`, a short block about the machine (operating system,
shell, project folder, date, whether it is a git repository), the content of
`AGENTS.md`, and anything `session_start` hooks printed. It is put together
once, when a session's first request is made, and then stays the same for the
session.

### `[loop]`

```toml
[loop]
max_turns = 50                   # model calls allowed per message you send
max_tool_calls_per_turn = 16     # tool calls run from one reply
max_finish_retries = 3           # times an on_finish hook may send the agent back
```

A turn is one model call plus the tools that reply asked for. When
`max_turns` is used up and the model still wants to continue, the run stops
(`tack run` exits with code 2). Tool calls past `max_tool_calls_per_turn` in
one reply are not run; the model is told to ask again.

### `[context]`

```toml
[context]
window_tokens = 200000           # the size of the model's context window
compact_at = 0.80                # fraction of the window at which older turns are summarised
keep_recent_turns = 6            # turns left as they are when that happens
tool_output_max_bytes = 30000    # the most one tool result may hold
```

When the estimated size of the conversation reaches `compact_at ×
window_tokens`, tack asks the model to summarise everything except the last
`keep_recent_turns` turns and puts the summary in their place. A tool request
is never separated from its result. A tool result longer than
`tool_output_max_bytes` keeps its beginning and its end, with a note in the
middle saying how much was left out.

### `[tools]`

```toml
[tools]
enabled = ["read", "write", "edit", "glob", "grep", "shell", "todo", "web_fetch", "web_search"]

[tools.shell]
shell = "auto"                   # auto | bash | sh | pwsh | powershell | cmd
timeout_secs = 120               # the longest a command may run
```

`enabled` lists the built-in tools the model is given. `web_search` is in the
list but only exists once `[web.search]` names a provider.

With `shell = "auto"`, tack uses `pwsh` on Windows if it is installed and
`powershell` otherwise, and on other systems `bash` if it is installed and
`sh` otherwise. A command that runs past `timeout_secs` is killed together
with every process it started.

| Tool | What it does |
|---|---|
| `read` | Reads a text file, with line numbers. Up to 2000 lines at a time, files up to 5 MB, no binary files |
| `write` | Creates a file or replaces its whole content |
| `edit` | Replaces one piece of text with another. The file must have been read first, and must not have changed since |
| `glob` | Finds files by name pattern. Skips what `.gitignore` excludes |
| `grep` | Searches file contents with a regular expression. Skips what `.gitignore` excludes |
| `shell` | Runs a command line in the shell above |
| `todo` | Keeps the agent's task list |
| `web_fetch` | Fetches a web page as text |
| `web_search` | Searches the web through the provider in `[web.search]` |

The file tools can only reach files inside the project folder, whatever the
permission rules say. **The shell tool is not confined**: a shell command can
touch anything you can.

#### `[[tools.custom]]`

A custom tool is a command the model can call by name.

```toml
[[tools.custom]]
name = "run_tests"
description = "Run the project's tests, optionally only those whose name contains a text."
command = ["cargo", "test", "{filter}"]
timeout_secs = 600               # default 120

[tools.custom.params.filter]
type = "string"                  # string | integer | number | boolean
description = "Only run tests whose name contains this"
required = false                 # default false
```

- `command` is the program and its arguments, as a list. It is run directly,
  **never through a shell**.
- `{filter}` is replaced by the value the model gives for the parameter
  `filter`. The value stays inside that one argument whatever it contains:
  spaces, quotes, `;`, `&&`, `$(...)`. A value cannot add arguments or
  commands.
- If the model leaves an optional parameter out, every argument that
  mentions it is dropped. Above, a call without `filter` runs `cargo test`.
- A `{word}` that is not one of the tool's parameters is an error.
- The command runs in the project folder, and its output and exit code are
  returned as for the shell tool.

A custom tool goes through the permission rules under its own name. With the
default rules that means it asks, so add a rule if it should just run:

```toml
[[permissions.rules]]
tool = "run_tests"
action = "allow"
```

### `[permissions]`

```toml
[permissions]
default = "ask"                  # allow | ask | deny: what happens when no rule matches

[[permissions.rules]]
tool = "read"                    # the tool's exact name
action = "allow"                 # allow | ask | deny
# path = "src/**"                # optional: only calls whose file matches this pattern
# command = "git status*"        # optional: only calls whose command matches this pattern
```

Every rule that matches a call is collected, and **the strictest wins**:
`deny`, then `ask`, then `allow`. The order of the rules does not matter. If
no rule matches, `default` applies.

- `path` is compared with the file a call names, relative to the project
  folder, with `/` between parts. `*` stays inside one folder and `**`
  crosses folders. A rule with `path` only matches calls that name a file.
- `command` is compared with the command line of a shell call. `*` matches
  anything. A rule with `command` only matches calls that have a command.
- A rule whose pattern is not valid denies its tool, and `tack config
  validate` reports it.

What `ask` means depends on where tack runs. The full-screen interface shows
the exact command or the change and offers: allow once, allow for this
session, deny. `tack run` has nobody to ask and denies.

Two things to know before writing rules:

- **A `command` pattern ending in `*` allows whatever a shell lets follow.**
  `git status*` also matches `git status; rm -rf .`.
- A `path` rule covers the tool it names and no other. Denying `read` on
  `secrets/**` does not stop `grep` from searching those files, or the shell
  from printing them.

The built-in `default` profile allows `read`, `glob`, `grep`, and `todo`,
and asks for everything else.

### `[hooks]`

```toml
[[hooks.pre_tool]]               # also: session_start, post_tool, on_finish
match = "shell"                  # a pattern on the tool's name; default "*"
command = ["python", ".tack/hooks/check_command.py"]
timeout_secs = 10                # default 30
on_error = "block"               # block | continue; pre_tool only; default "block"
```

A hook is a command tack runs at one of four points. [HOOKS.md](HOOKS.md)
describes what a hook receives, what its exit code means, and gives three
worked examples.

### `[web]`

```toml
[web]
allow_private_addresses = false  # let web_fetch reach loopback and private addresses

[web.search]
provider = "none"                # none | fake | tavily
api_key_env = ""                 # NAME of the environment variable that holds the key
base_url = ""                    # the search service's address; empty means its usual one
```

`web_fetch` refuses loopback, private, and link-local addresses, names that
resolve to them, and redirects that lead to them, unless
`allow_private_addresses` is `true`.

With `provider = "none"` there is no `web_search` tool. `fake` returns
made-up results, for trying things out. `tavily` uses Tavily's search API and
needs `api_key_env`; it is unverified against the live service.

## Trust

A project's profile can do two things that you would not want a repository
you have just cloned to do on its own:

- define **hooks and custom tools**, which run commands on your machine;
- set **permission rules**, which decide what the agent may do without
  asking you.

So when a **project** profile contains either, tack holds it back until you
have agreed. While a project is not trusted:

- its hooks and custom tools are not loaded;
- its permission rules can only make a decision stricter. If the project
  says `allow` where your own rules say `ask`, it stays `ask`. If the project
  says `deny`, it is `deny`. An untrusted project can protect its files from
  the agent. It cannot open your machine to it.

How you agree:

- The full-screen interface shows exactly what the project defines and asks.
  If you say yes, the answer is remembered for that project and exactly
  those definitions. If they change, you are asked again.
- `tack run` never asks. It prints what the project defines and carries on
  without it. Pass `--trust-project` to put it into effect for that run.

Your own user profile is always in full effect, and so is the rest of a
project's profile (the model, the prompt, loop limits, and so on).

Rules that only repeat the ones already in force, like those in the file
`tack init` writes, change nothing and need no trust. But a permission rule
you add to a project's profile yourself does wait for your trust. That is one extra key press in the interface, the
first time, and `--trust-project` with `tack run`.

## Built-in profiles

**`default`** is [profiles/default.toml](../profiles/default.toml). It lists
every setting with its default value, so it can be read as a second
reference.

**`plan`** is [profiles/plan.toml](../profiles/plan.toml). It is the default
profile with `write`, `edit`, and `shell` denied and a line added to the
prompt asking the agent to investigate and propose a plan. Use it with
`tack --profile plan`, or switch to it with `/profile plan` and back with
`/profile default`. It needs no special code in tack: the file is all there
is to it.

## Examples

**Let the agent edit freely under `src/`, and run the tests without asking.**
`.tack/profiles/default.toml`:

```toml
[permissions]
default = "ask"

[[permissions.rules]]
tool = "read"
action = "allow"

[[permissions.rules]]
tool = "glob"
action = "allow"

[[permissions.rules]]
tool = "grep"
action = "allow"

[[permissions.rules]]
tool = "todo"
action = "allow"

[[permissions.rules]]
tool = "edit"
path = "src/**"
action = "allow"

[[permissions.rules]]
tool = "write"
path = "src/**"
action = "allow"

[[permissions.rules]]
tool = "shell"
command = "cargo test*"
action = "allow"
```

**A careful profile of your own, for unfamiliar projects.**
`<config folder>/tack/profiles/careful.toml`:

```toml
extends = "default"
description = "Short runs, small tool results, nothing without asking"

[loop]
max_turns = 15

[context]
tool_output_max_bytes = 8000

[permissions]
default = "ask"                  # and no rules: even reading asks
rules = []
```

Use it with `tack --profile careful`.

**Compare two harness designs.** Every run adds a line to the metrics log
with the profile's name and a hash of its merged settings, the number of
turns, the tools called, the tokens used, the time taken, and how it ended.
Run the same task under two profiles and compare the lines. The log is
`metrics.jsonl` in tack's data folder (see the README).
