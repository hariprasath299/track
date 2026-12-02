# tack: master prompt

**For the owner (Harry).** Put this file in the root of an empty git repository as `MASTER-PROMPT.md`. Open Claude Code in that folder and send:

> Read MASTER-PROMPT.md in full, then follow its session start protocol.

Use the same message at the start of every later session. Everything below is addressed to Claude Code.

---

## 1. Mission

Build `tack`: a terminal coding agent written in Rust whose harness is customisable by the user through profiles and hooks. A harness is everything around the model: the loop, the tools, the permission rules, the context management, and the prompts.

You are building the whole product, phase by phase, until the scenario suite in section 7 passes in CI on Windows and Linux. No real model API and no real search API is called at any point in phases 0 to 8. A scripted fake model drives every test.

The owner will study this codebase after it is built in order to learn how it works. Readability and clear documentation are requirements, on the same level as passing tests.

### What "customisable harness" means here

A user changes how the agent behaves by editing TOML profile files and attaching shell-command hooks. No scripting language is embedded and no recompilation is needed. Switching harness designs is switching profiles.

### Not in version 1

Do not build these. If one seems necessary, record why in `DECISIONS.md` and continue without it.

- Subagents
- MCP client or server
- Operating-system sandboxing of shell commands
- Embedded scripting (Lua, Rhai, WASM)
- Benchmark runner integration
- Image or file attachments in prompts
- Editor or IDE integration
- Auto-update, telemetry, or any network call the user did not ask for

---

## 2. Standing rules

These apply in every session and every phase.

### Session start protocol

1. Read this file in full.
2. If `PROJECT-STATE.md` does not exist, you are at Phase 0. Create it from the template in section 9.
3. If it exists, read it, then run `git status` and `git log --oneline -15`, and run the test suite. Trust the repository over the state file if they disagree, and correct the state file.
4. Continue from the first unfinished item of the current phase.

### Phase discipline

- Work on one phase at a time, in order. Do not start a phase until the previous phase's gate has passed.
- A gate passes only when every item in the gate list is true, verified by running the commands, not by reasoning about them.
- When a gate passes: update `PROJECT-STATE.md`, commit, then continue to the next phase. If the owner asked you to stop at gates, stop and report instead.
- Update `PROJECT-STATE.md` at every commit, so a session that ends without warning loses nothing.

### Honesty about test results

- Never delete, weaken, or skip a test to make a gate pass. If a test is wrong, fix the test and record why in `DECISIONS.md`.
- `#[ignore]` and platform-conditional skips are allowed only with a reason recorded in `PROJECT-STATE.md` under "Known gaps".
- Report failures and unfinished items plainly in the state file. Do not describe a phase as complete while any gate item is false.

### No live APIs

- Tests never contact a real model provider or search provider. Building and testing requires no API key.
- Provider adapters are tested only against a local mock HTTP server.
- Mark everything that depends on unverified API behaviour as "unverified against live API" in code comments and in the README.

### Facts you must look up, not remember

- Before adding a dependency, check its current version and API on crates.io and docs.rs. Use the latest stable release. Do not write calls from memory of an older version.
- Before writing each provider adapter, read the provider's current official API documentation for streaming and tool use. Record the documentation URLs and the date you read them in `DECISIONS.md`.

### Code quality

- `cargo fmt --check` clean, and `cargo clippy --workspace --all-targets -- -D warnings` clean.
- `#![forbid(unsafe_code)]` in every crate. If a platform need makes this impossible, isolate it in one small module and record it in `DECISIONS.md`.
- No `unwrap()`, `expect()`, or `panic!` outside tests, except where a comment explains why failure is impossible.
- Errors are typed (`thiserror`) in library crates. The binary may use `anyhow` at the top level.
- Every public item has a doc comment. Every module starts with a comment saying what it is for and why it exists.
- Keep the dependency list short. Prefer a well-known crate over writing something subtle yourself, and prefer writing something trivial yourself over adding a crate.

### Cross-platform rules

- Build paths with `std::path`. Never hard-code a separator.
- Tests use temporary directories and never assume bash, a Unix path, or LF line endings.
- Anything that spawns a process must work on Windows (PowerShell) and Unix (bash or sh).
- When a test truly cannot run on one platform, skip it there with a recorded reason.

### Decisions

When this document is silent or ambiguous, choose the simplest option that fits the architecture in section 4, record it in `DECISIONS.md` (date, decision, reason), and continue. Ask the owner only when a choice would be expensive to reverse.

### Commits

Small commits with clear messages in the form `phase N: what changed`. The repository is public, so the history should read as a sensible build log.

---

## 3. Product summary

| Area | Decision |
|---|---|
| Name | Command is `tack`. The crate name `tack` is already taken on crates.io, so packages use a `tack-` prefix (see Phase 0) |
| Licence | MIT OR Apache-2.0 |
| Platforms | Windows, Linux, macOS |
| Interfaces | Full-screen TUI, and a headless one-shot mode |
| Providers | Anthropic, OpenAI-compatible, and a scripted fake |
| Customisation | Layered named TOML profiles, four hook points, custom tools defined in profiles |
| Tools | read, write, edit, glob, grep, shell, todo, web_fetch, web_search, plus custom tools |
| Safety | Allow / ask / deny rules, file tools confined to the workspace, trust prompt for project-supplied commands |
| Context | Summarise older turns near a limit, trim large tool output, resumable sessions |
| Extras | Undo checkpoints, and plan mode as a built-in profile |

---

## 4. Architecture

### Workspace layout

```
tack/
  Cargo.toml                 workspace
  crates/
    tack-core/               library: no UI, no terminal I/O, no model-provider HTTP
    tack-providers/          scripted, anthropic, openai-compatible
    tack-tui/                ratatui front end
    tack-cli/                binary named `tack`: argument parsing, headless mode
    tack-testkit/            scenario runner, mock HTTP server helpers (dev only)
  profiles/                  built-in profiles, embedded at compile time
  scenarios/                 the scenario suite (section 7)
  docs/
```

### Stack

`tokio` for async, `clap` for arguments, `serde` and `toml` for data, `reqwest` for HTTP (in `tack-providers` and the web tools only), `ratatui` and `crossterm` for the TUI, `thiserror` for library errors. Anything else needs a line in `DECISIONS.md`.

### The one rule that shapes everything

`tack-core` knows nothing about terminals. It exposes an agent that takes user input and emits a stream of `AgentEvent` values. Front ends consume events and answer requests (for example a permission request) through a trait. The TUI and headless mode are two implementations of that trait. Tests are a third.

### Core types

Define one internal conversation format. Provider adapters translate to and from it.

- `Message { role, content: Vec<ContentBlock> }`
- `ContentBlock`: `Text`, `ToolUse { id, name, input }`, `ToolResult { tool_use_id, content, is_error }`
- `ModelRequest`: system prompt, messages, tool definitions, model settings
- `ModelEvent` (streamed): text delta, tool-use start, tool-input delta, tool-use end, usage, stop with reason, error
- `AgentEvent`: everything a front end needs to render or log (text deltas, tool call started and finished, permission requested, hook ran, compaction happened, turn finished, run finished with outcome)

### Provider trait

One async trait that takes a `ModelRequest` and returns a stream of `ModelEvent`. All three providers implement it. The core handles retry with backoff for transient errors, and cancellation.

### Agent loop

1. Build the request: system prompt, environment block, project instructions, conversation, tool definitions.
2. If the context estimate is over the compaction threshold, compact first (section 5.6).
3. Call the provider and stream events to the front end.
4. If the model requested tools, run each in order through the tool pipeline below, append the results, and go to 1.
5. If the model stopped without requesting tools, run `on_finish` hooks. If a hook sends the agent back, append its message and go to 1.
6. Stop on: normal finish, `max_turns` reached, fatal error, or cancellation. Each is a distinct outcome.

### Tool pipeline (the order is part of the spec)

1. Validate the input against the tool's JSON schema. Invalid input becomes an error result for the model. It never crashes the run.
2. Compute the permission decision (section 5.3). If `deny`, return a denial result to the model.
3. Run `pre_tool` hooks. If one blocks, return its reason to the model.
4. If the decision was `ask`, ask the front end. Headless mode answers "deny".
5. Take a checkpoint if the tool changes files (section 5.8).
6. Execute, with a timeout and an output size cap.
7. Run `post_tool` hooks and attach any feedback to the result.

### Environment block

The system prompt always includes: operating system, which shell the shell tool uses, workspace path, current date, and whether the folder is a git repository. Models write wrong commands when they do not know the shell.

---

## 5. Feature specifications

### 5.1 Profiles

A profile is a TOML file with a name. The active profile defaults to `default` and is chosen with `--profile <name>`.

**Layers, lowest to highest priority:**

1. Built-in profile of that name, embedded in the binary
2. User profile: `<user config dir>/tack/profiles/<name>.toml` (find the directory with a crate such as `directories`)
3. Project profile: `<workspace>/.tack/profiles/<name>.toml`
4. Command-line flags

**Merge rules:** tables merge key by key, and scalars and arrays replace. A profile may set `extends = "<other>"` to start from another profile; resolve that first, and reject cycles.

**Validation:** unknown keys are an error that names the key and the file. Missing required values produce an error that says what to add.

**Commands:** `tack config show` prints the merged result and, with `--origin`, which layer each value came from. `tack config validate` checks without running. `tack init` writes a commented starter profile and example hooks into `.tack/`.

**Project instructions:** if `AGENTS.md` exists in the workspace root and the profile allows it, its content is added to the system prompt.

**Reference shape.** Treat this as the starting schema and adjust names only with a recorded reason.

```toml
name = "default"
description = "General coding profile"
# extends = "base"

[model]
provider = "scripted"            # scripted | anthropic | openai-compatible
model = ""                       # required for real providers
base_url = ""                    # optional override
api_key_env = ""                 # name of the environment variable holding the key
max_output_tokens = 8192

[prompt]
system_file = ""                 # optional path; otherwise the built-in prompt
append = ""                      # extra text added after the system prompt
load_agents_md = true

[loop]
max_turns = 50
max_tool_calls_per_turn = 16
max_finish_retries = 3

[context]
window_tokens = 200000
compact_at = 0.80                # fraction of the window
keep_recent_turns = 6
tool_output_max_bytes = 30000

[tools]
enabled = ["read", "write", "edit", "glob", "grep", "shell", "todo", "web_fetch"]

[tools.shell]
shell = "auto"                   # auto | bash | sh | pwsh | powershell | cmd
timeout_secs = 120

[[tools.custom]]
name = "run_tests"
description = "Run the project's tests, optionally filtered by name."
command = ["cargo", "test", "{filter}"]   # argv template, never passed through a shell
timeout_secs = 600
[tools.custom.params.filter]
type = "string"
description = "Substring of test names to run"
required = false

[permissions]
default = "ask"                  # allow | ask | deny

[[permissions.rules]]
tool = "read"
action = "allow"

[[permissions.rules]]
tool = "shell"
command = "git status*"
action = "allow"

[[permissions.rules]]
tool = "write"
path = "src/**"
action = "allow"

[[hooks.pre_tool]]
match = "shell"                  # glob on tool name
command = ["python", "hooks/check_command.py"]
timeout_secs = 10
on_error = "block"               # block | continue

[web]
allow_private_addresses = false

[web.search]
provider = "none"                # none | fake | <one real adapter>
api_key_env = ""
```

### 5.2 Workspace trust

Project profiles can define hooks and custom tools, which run commands. A cloned repository must not be able to run commands just because `tack` was started in it.

- The first time a project profile containing hooks or custom tools is loaded, show exactly what commands it defines and ask the user to trust the project.
- Store the decision in the user config directory, keyed by the workspace path and a hash of the relevant config. A changed config asks again.
- Untrusted: load the profile without its hooks and custom tools, and say so.
- Headless mode never prompts. It treats the project as untrusted unless `--trust-project` is passed.

### 5.3 Permissions

- Each rule has a `tool`, an `action`, and optionally a `path` glob (file tools) or a `command` glob (shell).
- Collect every rule that matches. Precedence is `deny`, then `ask`, then `allow`. If nothing matches, use `default`.
- **Workspace confinement is separate from rules and cannot be switched off by a profile.** File tools resolve the real path (following symlinks) and refuse anything outside the workspace root.
- The shell tool is not confined. A shell command can touch anything the user can. This is why the default for shell is `ask`. Say this plainly in the README.
- In the TUI, an `ask` prompt offers: allow once, allow for this session, deny. It shows the exact command or the diff.
- Custom tools go through the same rules under their own names.

### 5.4 Hooks

A hook is a command (argv array) run with the workspace as its working directory. It receives one JSON object on stdin and answers through its exit code and output.

**Input JSON:** event name, session id, workspace path, profile name, and for tool events the tool name and input, plus the result for `post_tool`.

| Hook point | Exit 0 | Exit 2 | Other exit code or timeout |
|---|---|---|---|
| `session_start` | stdout is added to the context | same as other | warn, continue |
| `pre_tool` | proceed | block the tool; stderr is the reason given to the model | follow `on_error` (default `block`) |
| `post_tool` | stdout, if any, is attached to the tool result as feedback | stderr is attached as an error note | warn, continue |
| `on_finish` | the agent finishes | stderr is sent to the model and the loop continues | warn, finish |

- `on_finish` can send the agent back at most `max_finish_retries` times, then the run finishes with a warning.
- Hooks for the same point run in file order. `match` is a glob on the tool name.
- Every hook has a timeout. A timed-out hook's process tree is killed.

### 5.5 Tools

Every tool has a name, a description written for the model, a JSON schema for its input, and an async `run`. Tool output is capped at `tool_output_max_bytes`, keeping the head and tail with a marker in between.

| Tool | Behaviour |
|---|---|
| `read` | Read a text file with line numbers; optional offset and limit; refuses binary files; size cap |
| `write` | Create or overwrite a file; creates parent folders |
| `edit` | Replace `old_string` with `new_string`. The match must be unique unless `replace_all` is set. The file must have been read in this session and be unchanged on disk since, otherwise return an error telling the model to read it again |
| `glob` | Find files by pattern; respects `.gitignore`; sorted; capped |
| `grep` | Regex search in files, in-process (no external binary); respects `.gitignore`; optional context lines; capped |
| `shell` | Run a command in the platform shell; combined stdout and stderr; exit code; no interactive input; a timeout kills the whole process tree |
| `todo` | Replace the session's task list; the TUI shows it |
| `web_fetch` | GET an http or https URL; limited redirects; HTML converted to readable text; size and time caps; refuses loopback, private, and link-local addresses unless the profile allows them |
| `web_search` | Query through a `SearchProvider` trait; returns titles, URLs, snippets |
| custom | Run the profile's argv template. Each `{param}` is substituted as one whole argument. Nothing passes through a shell, so a parameter value can never add extra arguments or commands |

**Shell selection when `shell = "auto"`:** on Windows use `pwsh` if present, otherwise `powershell`; on Unix use `bash` if present, otherwise `sh`.

**Web search providers:** `none` (tool disabled), `fake` (fixed results, for tests), and exactly one real adapter. Choose a provider with a documented JSON API, read its current documentation first, record the choice in `DECISIONS.md`, and test it only against the mock server.

### 5.6 Context management

- Estimate tokens as characters divided by four until a provider reports real usage, then prefer the reported numbers.
- When the estimate reaches `compact_at × window_tokens`, summarise everything except the most recent `keep_recent_turns` turns with one model call, and replace those older turns with a single summary message.
- Never separate a tool request from its result. Never drop the system prompt, project instructions, or the task list.
- Record each compaction in the transcript. `/compact` triggers it manually.

### 5.7 Sessions

- Each session is an append-only JSONL transcript in the user data directory, grouped by workspace. Flush after every event.
- Loading must tolerate a truncated final line (the process may have been killed mid-write): ignore it and warn.
- `tack --resume [id]` continues a session; with no id, the most recent for this workspace. `tack sessions list` lists them.
- API keys and anything read from a key environment variable are never written to transcripts or logs.

### 5.8 Undo checkpoints

- Before `write` or `edit` changes a file, save its previous content, or the fact that it did not exist.
- `/undo` restores every file changed since the last user message. Repeated `/undo` steps further back.
- Undo does not reverse shell commands. The UI says so when the turn being undone ran any.

### 5.9 Plan mode

`plan` is a built-in profile: `write`, `edit`, and `shell` are denied, and the prompt asks the agent to investigate and propose a plan. `/profile <name>` switches profile between turns, so a user can plan and then switch to `default` to act. It demonstrates the profile system and needs no special code path.

### 5.10 Metrics

Append one JSON line per run to a metrics log: session id, profile name and a hash of the merged profile, provider and model, turns, tool calls by tool name, denials, hook blocks, compactions, reported input and output tokens, wall time, outcome. Headless `--output json` prints the same object at the end.

### 5.11 Command line

```
tack                              start the TUI in the current folder
tack run "<prompt>"               headless: run once, print the result, exit
    --profile <name>   --resume [id]   --max-turns <n>
    --output text|json|stream-json     --trust-project
tack init
tack config show [--origin] | validate
tack profiles list
tack sessions list
```

Headless exit codes: 0 finished, 1 error, 2 stopped at `max_turns`, 3 cancelled. Document them.

### 5.12 TUI

Built with `ratatui` and `crossterm`.

- **Layout:** scrollable transcript; multi-line input with history; status bar (profile, model, context used, tokens, workspace); a task list panel that can be toggled.
- **Transcript:** streamed text; a card per tool call with collapsed output that can be expanded; a diff view for edits.
- **Permission dialog:** shows the command or diff, with allow once, allow for session, deny.
- **Slash commands:** `/help`, `/profile`, `/compact`, `/undo`, `/sessions`, `/config`, `/clear`, `/quit`.
- **Keys:** Ctrl+C cancels the current turn, and a second press quits. Handle terminal resize.
- **Accessibility:** never rely on colour alone to convey meaning.
- **Testability:** keep UI state in a pure update function (`state + event -> state`) and render from state. Test with ratatui's test backend and snapshot assertions, driven by scripted event sequences.

### 5.13 Providers

- **Scripted:** replays a script of responses (text, tool calls, errors, usage, delays) and can assert on the request it receives. Used by every scenario.
- **Anthropic:** Messages API with streaming and tool use.
- **OpenAI-compatible:** Chat Completions with streaming and tool calls, with a configurable base URL so it also reaches local and third-party servers.

Adapter tests replay recorded-shape streams from the mock server, including: a normal text reply, one tool call, several tool calls in one reply, tool arguments that are invalid JSON, a stream cut off mid-event, an unknown event type (must be ignored), a rate-limit response with a retry delay, a server error, and a stop caused by the output token limit.

These fixtures are written from documentation, so they may be wrong. Keep them in one folder with a README that says so.

---

## 6. Phases and gates

Every gate also requires: formatting clean, clippy clean with warnings denied, all tests passing locally, CI green on Windows and Linux, `PROJECT-STATE.md` updated, work committed.

### Phase 0: scaffold and CI

- Cargo workspace and the five crates, each compiling.
- Check crates.io for the package names. `tack` is taken; use `tack-cli` for the binary package (binary name `tack`) and confirm the other `tack-*` names are free. Record the result. Do not publish anything.
- GitHub Actions: test on `windows-latest` and `ubuntu-latest`; build on `macos-latest`.
- `LICENSE-MIT`, `LICENSE-APACHE`, a README stub, `DECISIONS.md`, `PROJECT-STATE.md`, `docs/ARCHITECTURE.md` stub.
- `CLAUDE.md` containing only: "Read MASTER-PROMPT.md and PROJECT-STATE.md before doing anything, and follow the session start protocol."

**Gate:** `tack --version` runs on all three platforms in CI.

### Phase 1: agent loop with the scripted model

- Core types, provider trait, scripted provider, agent loop, event stream, cancellation, `max_turns`.
- Headless `tack run` using the scripted provider.
- `tack-testkit`: the scenario file format and runner (section 7).
- One trivial test-only tool so the loop can be exercised before real tools exist.

**Gate:** scenarios 1, 29, 30, 31, 33.

### Phase 2: tools and permissions

- All file tools, `shell`, `todo`; schema validation; output capping; workspace confinement; permission rules; headless `ask` behaviour.

**Gate:** scenarios 2 to 15, 34, 40.

### Phase 3: profiles, hooks, custom tools, trust

- Layered loading, `extends`, validation, `config show`, `init`; four hook points; custom tools; workspace trust; `AGENTS.md` loading; built-in `default` profile.

**Gate:** scenarios 16 to 23, 38.

### Phase 4: sessions, context, undo, plan mode, metrics

**Gate:** scenarios 24 to 28, 39.

### Phase 5: web tools

- `web_fetch`, `web_search` with `none`, `fake`, and one real adapter tested against the mock server.

**Gate:** scenarios 35 to 37.

### Phase 6: TUI

- Everything in 5.12, on top of the existing core with no changes to core behaviour. If the TUI needs something from the core, add an event; do not add UI knowledge to the core.

**Gate:** snapshot tests for the transcript, a tool card, a diff, the permission dialog, the task panel, a narrow terminal, and each slash command; plus one end-to-end test that drives the TUI state through a full scripted session.

### Phase 7: real provider adapters against the mock server

- Anthropic and OpenAI-compatible adapters, retry and backoff, key handling and redaction.

**Gate:** every adapter case listed in 5.13 passes for both adapters; scenario 32; a test proving a key never appears in a transcript, log, or error message.

### Phase 8: hardening and documentation

- README: what tack is, install, a five-minute quickstart using the scripted provider, how to connect a real provider, the shell-is-not-confined warning, and the "unverified against live API" notice.
- `docs/PROFILES.md` (full reference), `docs/HOOKS.md` (protocol plus three worked examples: block a dangerous command, run a linter after edits, refuse to finish while tests fail).
- `docs/ARCHITECTURE.md` (final) and `docs/CODE-TOUR.md`: a reading order for someone learning the codebase, following one user prompt from keypress to finished turn.
- Review every `unwrap`, every error message a user can see, and every skipped test.
- Release build on all three platforms.

**Gate:** the full scenario suite (1 to 40) and all other tests pass in CI on Windows and Linux; the macOS build passes; "Known gaps" in the state file is accurate. Tag `v0.1.0`. State in the release notes that the build is complete and live API behaviour is unverified.

### Phase 9: live API check (optional, deferred)

**Do not start this phase unless the owner explicitly asks.** It is not part of "complete". When asked:

1. The owner sets a key in an environment variable and a profile with a real provider and a low-cost model.
2. Set a small `max_turns` and `max_output_tokens` as a cost guard.
3. Run a short manual checklist: plain answer, one file read, one edit with approval, one shell command, one denied action, a long session that compacts, cancel mid-turn.
4. Save the real response streams (keys removed) as new fixtures, fix every difference from the documentation-based fixtures, and remove the "unverified" notices for that provider.

---

## 7. Scenario suite

A scenario is a file in `scenarios/` that describes: an inline profile, the starting files in a temporary workspace, the user prompt, the scripted model responses, and expectations (final files, event sequence, outcome, exit code, text sent to the model, metrics). The runner executes it headless against the real core. Scenarios run on every platform unless marked otherwise with a reason.

**Loop**

1. Plain text answer with no tools
29. `max_turns` stops the run with the right outcome and exit code
30. Tool input that fails schema validation becomes an error result and the run continues
31. A request for an unknown tool becomes an error result and the run continues
32. A transient provider error is retried and the run succeeds
33. A fatal provider error ends the run cleanly with a clear message
34. Cancellation during a running tool kills the tool and ends the turn
40. Several tool calls in one model reply run in order

**File tools and confinement**

2. Read a file
3. Write a new file
4. Edit with a unique match
5. Edit with a non-unique match fails, and the model recovers with a longer match
6. Edit of a file not read in this session is rejected
7. A path with `..` that leaves the workspace is refused
8. A symlink pointing outside the workspace is refused

**Shell**

9. Command succeeds
10. Non-zero exit code is reported to the model
11. Timeout kills the process tree
12. Very large output is truncated with head and tail kept

**Permissions**

13. A deny rule blocks a tool and the model is told
14. `ask` in headless mode is denied
15. An allow rule with a command pattern permits a matching command and not a near miss

**Hooks**

16. `pre_tool` blocks a tool with a reason
17. `post_tool` feedback reaches the model
18. `on_finish` sends the agent back once, then allows the finish
19. `on_finish` retry cap is enforced
20. A `pre_tool` hook that crashes or times out blocks by default

**Profiles and custom tools**

21. A custom tool runs with a substituted parameter, and a parameter containing spaces and shell metacharacters arrives as one argument
22. Layer precedence: built-in, user, project, flag
23. An unknown config key is a clear error
38. Hooks and custom tools from an untrusted project do not run

**Context, sessions, undo**

24. Compaction triggers at the threshold and keeps tool request and result pairs together
25. A resumed session continues with its history
26. A transcript with a truncated last line still loads
27. Undo restores an edited file and removes a created one
28. The `plan` profile denies writes

**Web**

35. `web_fetch` reads a page from the local mock server
36. `web_fetch` refuses a private address by default
37. `web_search` returns results from the fake provider

**Metrics**

39. The metrics line has correct counts for a run with tool calls, a denial, and a hook block

---

## 8. Definition of complete

The build is complete when the Phase 8 gate passes. That means the agent works end to end with scripted model responses. It does not mean it has been proven with a real model: real models produce malformed tool calls and streaming behaviour that scripts only approximate. Say exactly this in the README.

---

## 9. PROJECT-STATE.md template

```markdown
# tack: project state

Last updated: <date> by <session note>

## Current phase
Phase <n>: <name>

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
<what is half done, and the next concrete step>

## Scenario status
Passing: <numbers>
Failing: <numbers and why>
Not yet written: <numbers>

## Known gaps
<skipped tests with reasons, platform differences, anything unverified>

## Last gate result
<phase, date, commands run, CI run link>
```
