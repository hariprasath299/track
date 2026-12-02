# tack architecture

tack is a terminal coding agent. Around the model sits a *harness*: the loop
that calls it, the tools it may use, the rules about what is allowed, the
management of its context, and the prompts. In tack the harness is built to
be changed by the person using it, through profile files and hooks.

This document explains how the code is organised and why. To read the code
itself in a sensible order, follow [CODE-TOUR.md](CODE-TOUR.md).

## The one rule

**`tack-core` knows nothing about terminals.**

The core exposes an agent. You give it the user's input, and it reports
everything that happens as a stream of `AgentEvent` values to a *front end*,
which is anything that implements one small trait:

```rust
pub trait Frontend: Send {
    fn on_event(&mut self, event: &AgentEvent);
    fn ask_permission<'a>(&'a mut self, request: &'a PermissionRequest)
        -> BoxFuture<'a, PermissionReply>;
}
```

There are three front ends: the full-screen interface, `tack run`, and the
tests. All three drive the same agent. Nothing in the core prints, reads a
key press, or knows what a screen is. This is what makes the whole agent
testable without a terminal and without a model.

## Crates

```
tack-cli ──────────┬──► tack-tui ──┐
  the `tack` binary │               ├──► tack-core
                    └──► tack-providers ┘
tack-testkit (tests only) ──► tack-core, tack-providers
```

| Crate | What it holds |
|---|---|
| `tack-core` | The agent: loop, tools, permissions, hooks, profiles, sessions, context management. No UI, no terminal I/O, no model-provider HTTP |
| `tack-providers` | The three model providers: scripted, Anthropic, OpenAI-compatible |
| `tack-tui` | The full-screen interface |
| `tack-cli` | The `tack` binary: argument parsing, `tack run`, and the profile and session commands |
| `tack-testkit` | Test support only: the scenario runner, a mock HTTP server, a helper program for hooks |

Dependencies point one way. The core depends on no other tack crate, so a
provider or a front end can be replaced without touching it.

## The conversation

Every provider has its own wire format. The core speaks one format of its
own (`message.rs`) and each provider adapter translates:

- `Message { role, content: Vec<ContentBlock> }`
- `ContentBlock` is `Text`, `ToolUse { id, name, input }`, `ToolResult {
  tool_use_id, content, is_error }`, or `Opaque { provider, data }`.

`Opaque` holds something a provider sent that only it understands and wants
back unchanged, such as the signed record of a model's reasoning. The core
keeps it in place and never looks inside.

A provider (`model.rs`) is one method: it takes a `ModelRequest` (system
prompt, messages, tool definitions, model settings) and returns a channel of
`ModelEvent` values: text arriving, a tool call starting, pieces of its
input, token counts, and finally a stop or an error.

## The loop

`Agent::run` in `agent.rs` takes one user input and repeats:

1. Build the request: system prompt, conversation, tool definitions.
2. If the conversation is close to the context limit, compact it first.
3. Call the provider and pass text to the front end as it arrives. A call
   that fails for a temporary reason before anything arrived is retried.
4. If the model asked for tools, run each through the tool pipeline, add the
   results to the conversation, and go to 1.
5. If the model stopped without asking for tools, run the `on_finish` hooks.
   If one objects, add its message and go to 1.

It ends in one of four ways, each a distinct `Outcome` and a distinct exit
code of `tack run`: finished (0), error (1), turn limit reached (2),
cancelled (3).

A *turn* is one model call plus the tools that reply asked for.

## The tool pipeline

Every tool call goes through the same steps, in `pipeline.rs`. The order is
part of the design:

1. **Validate** the input against the tool's JSON schema. Invalid input
   becomes an error result for the model. It never ends the run.
2. **Decide permission**: allow, ask, or deny, from the profile's rules. A
   denial is returned to the model.
3. **Run `pre_tool` hooks.** One that objects blocks the call, and its
   reason goes to the model.
4. **Ask the front end**, if the decision was "ask". `tack run` answers
   "deny".
5. **Take a checkpoint**, if the tool changes a file, so the change can be
   undone.
6. **Execute.** The output is stripped of API keys and cut to a size limit.
7. **Run `post_tool` hooks** and attach what they say to the result.

Whatever happens, the model gets a result for every call it made. That
invariant (a request is never left without its result) is kept everywhere:
on cancellation, past the per-turn limit, on compaction, and when a
half-written session is resumed.

## Tools

A tool (`tool.rs`) has a name, a description written for the model, a JSON
schema for its input, and an async `run`. Built-in tools are one file each in
`tools/`. A custom tool from a profile (`tools/custom.rs`) is the same trait
wrapped around a command.

Tools share a `ToolContext`: the workspace, the shell settings, which files
the model has seen, the task list. The agent owns it and lends it to one
tool at a time, so no tool needs a lock.

Two safety properties live below the permission rules and cannot be switched
off by a profile:

- **Workspace confinement** (`workspace.rs`). File tools resolve every path
  to its real location, following symlinks, and refuse anything outside the
  project folder.
- **Address checks** (`net.rs`). `web_fetch` refuses addresses inside the
  local network, checking the address actually connected to: at the URL, at
  name resolution, and at each redirect. (A profile can allow these, for a
  user who wants to fetch from localhost.)

The shell tool is deliberately not confined. A shell command can do anything
the user can, which is why it asks by default.

Running a command (`process.rs`) is shared by the shell tool, custom tools,
and hooks. It guarantees three things: no terminal input, bounded output,
and that a timeout or a cancellation kills the command *and everything it
started*.

## Profiles, hooks, and trust

A `Profile` (`profile/mod.rs`) holds every setting. `profile/load.rs` builds
one from layers (built-in, user, project, flags), merging tables key by key.
Every struct rejects unknown keys, and each layer is checked on its own
first so that an error can name the file.

Hooks (`hooks.rs`) are commands run at four points. A hook gets JSON on
standard input and answers with its exit code. The loop and the pipeline
decide what an answer means at each point.

A project's hooks, custom tools, and permission rules come from a repository
the user may have just cloned. `profile/trust.rs` keeps a record of which
projects, with exactly which definitions, the user has agreed to. Until
then the hooks and custom tools are left out of the loaded profile, and the
permission rules are kept apart (`Profile::project_restrictions`) and can
only make a decision stricter.

## Sessions, context, and undo

- **Sessions** (`session.rs`). The conversation is appended to a JSON-lines
  file as it happens, so a killed process loses at most one line. Loading
  replays the file. A cut-off last line is ignored.
- **Context** (`context.rs`, and `Agent::compact`). The size of the
  conversation is estimated, from the provider's own counts when it gives
  them. Near the limit, the older turns are summarised by the model and
  replaced, cutting only just before a reply so that tool requests keep
  their results.
- **Undo** (`undo.rs`). Before a file tool changes a file, its content is
  saved, grouped by user input. Undo restores a group. What shell commands
  did is not tracked, and the user is told so.

The conversation is only ever added to, and the system prompt is fixed for a
session. Providers reuse work on an unchanged beginning, and some reject a
replay whose earlier text changed. The three places that rewrite history
(compaction, switching profile, resuming) remove `Opaque` blocks first.

## Providers

- **Scripted** (`scripted.rs`) replays replies from a TOML file and can
  check what it was sent. Every scenario uses it.
- **Anthropic** (`anthropic.rs`) and **OpenAI-compatible** (`openai.rs`)
  share an event-stream parser (`sse.rs`) and the HTTP code (`http.rs`).
  Each supplies a request builder and a translator from its stream events to
  `ModelEvent`s.

Both real adapters are written from documentation and tested against a mock
server. They are unverified against live APIs.

## The full-screen interface

`tack-tui` is three layers that meet in one direction:

1. `state.rs`: what the screen shows, as plain data.
2. `update.rs`: one function, `update(state, message) -> effects`. It is the
   only code that changes the state, and it does no I/O. A message is a key
   press or something the agent reported. An effect is something the runtime
   must do, such as starting a run.
3. `view.rs`: draws a state and reads nothing else.

The agent runs in a background task (`worker.rs`), which is where the TUI
implements the core's `Frontend` trait by forwarding everything over a
channel. `app.rs` carries out effects and holds the loop for a real
terminal.

Because of this split, the interface is tested by feeding messages to
`update`, drawing the result on an in-memory screen, and comparing the text
with a saved file.

## How it is tested

| Kind | Where | What it shows |
|---|---|---|
| Scenarios | `scenarios/*.toml`, run by `tack-testkit` | Forty behaviours of the whole agent, each a file: a profile, starting files, a prompt, the scripted replies, and what must be true afterwards |
| Unit tests | Beside the code | The parts with logic of their own: schema checking, path resolution, permission rules, profile merging, the stream parser |
| Adapter tests | `tack-testkit/tests/provider_adapters.rs` | Each adapter against the mock server, for nine documented situations |
| Snapshot tests | `tack-tui/tests/` | The screen for a given state, and one whole session driven by key presses |
| Binary tests | `tack-cli/tests/` | What only the real program does: arguments, exit codes, files written, and that an API key never leaks |

No test contacts a real model or search service, and none needs an API key.

## What is not in version 1

Subagents, MCP, operating-system sandboxing of shell commands, an embedded
scripting language, image or file attachments, editor integration,
auto-update, and telemetry.

## Where decisions are recorded

`MASTER-PROMPT.md` is the specification. `DECISIONS.md` records every choice
made where the specification was silent, with the reason. `PROJECT-STATE.md`
says what is done and what is known not to work.
