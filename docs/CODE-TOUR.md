# A tour of the code

This is a reading order for someone who wants to understand how tack works.
It follows one message of yours from the moment you press Enter in the
full-screen interface to the moment the turn is finished.

Every module starts with a comment saying what it is for. Read that comment
first each time. [ARCHITECTURE.md](ARCHITECTURE.md) gives the overall shape;
this tour walks through it.

The example: you are in a project, you start `tack`, and you type
**"Rename the function in util.py"**. The model reads the file, then edits
it. Editing needs your approval.

Paths are relative to `crates/`.

## 0. Before you type: starting up

**`tack-cli/src/main.rs`** `main` parses the command line with `clap`. With
no subcommand it calls `tui::run`.

**`tack-cli/src/tui.rs`** `run` gathers what the interface needs:

- the profile, from `tack_core::profile::load`
  (**`tack-core/src/profile/load.rs`**: read the module comment and `load`
  to see how the layers are merged);
- a `Workspace` for the current folder (**`tack-core/src/workspace.rs`**);
- a session file to record into (**`tack-core/src/session.rs`**,
  `Store::create`);
- a model provider (`provider` in **`tack-cli/src/headless.rs`**);
- and from these an `Agent` (`Agent::new` in **`tack-core/src/agent.rs`**).

It hands all of it to **`tack-tui/src/app.rs`** `run`, which starts a
background task for the agent (**`tack-tui/src/worker.rs`** `spawn`) and
enters the loop: draw the screen, wait for a key or for news from the agent,
repeat.

## 1. The key press

Each key reaches `App::on_key` in **`tack-tui/src/app.rs`**, which does two
things: it calls `update`, and it carries out what `update` returns.

**`tack-tui/src/update.rs`** is the heart of the interface. `update` takes
the state and a message and changes the state. It does nothing else: no
drawing, no files, no agent. Follow a letter key through `on_key`: it is
inserted into `state.input`. The types are in **`tack-tui/src/state.rs`**.

Now follow Enter into `on_enter`. The text is moved from the input into the
transcript as an `Item::User`, `state.running` becomes true, and the function
returns `Effect::Submit(text)`.

Back in `App::perform`, that effect becomes a `Command::Run` sent down a
channel to the worker. On the next trip round the loop,
**`tack-tui/src/view.rs`** `render` draws the new state: your message in the
transcript, and "Working..." on the input box.

## 2. The agent takes over

**`tack-tui/src/worker.rs`**: the worker receives `Command::Run` and calls
`agent.run(prompt, frontend, cancel)`. The `frontend` here is a
`ChannelFrontend`, defined at the bottom of that file. It is the TUI's
implementation of the core's one interface to the outside world: everything
the agent reports is sent back up a channel.

From here on, the code is in `tack-core` and knows nothing about the screen.

**`tack-core/src/agent.rs`** `Agent::run`:

1. On the first run of a session, `run_session_start_hooks`.
2. `push_message` adds your text to the conversation. It also writes it to
   the session file (`record`).
3. `run_turns` is the loop.

Before reading `run_turns`, look at the types it works with:
**`tack-core/src/message.rs`** (the conversation),
**`tack-core/src/model.rs`** (what goes to a provider and what comes back),
and **`tack-core/src/event.rs`** (what a front end is told).

## 3. The first model call

In `run_turns`, one trip round the loop is one turn:

- `request` builds the `ModelRequest`. The system prompt comes from
  `system_prompt`, which is put together once per session by
  `build_system_prompt` (the environment block is
  **`tack-core/src/environment.rs`**).
- `reply` calls `stream_reply`, and retries it if the provider reports a
  temporary failure.
- `stream_reply` calls `self.provider.stream(request)` and reads events from
  the channel it returns.

What the provider does depends on the profile:

- **`tack-providers/src/scripted.rs`** replays a script. It is the simplest
  provider and the one to read first.
- **`tack-providers/src/anthropic.rs`** builds an HTTP request
  (`request_body`), and **`tack-providers/src/http.rs`** `stream` sends it
  and reads the reply through the parser in
  **`tack-providers/src/sse.rs`**. `AnthropicStream::on_event` turns each
  stream event into `ModelEvent`s. **`openai.rs`** has the same shape.

Back in `stream_reply`: each `TextDelta` is forwarded to the front end at
once (that is the streaming you see), and the reply is collected. In our
example the model says "I'll read the file." and asks for the `read` tool.
`split_reply` turns the collected reply into two things: the assistant's
message for the conversation, and a list of `ToolCall`s.

On the screen: each text piece travels worker → channel → `App::on_worker`
→ `update` (`on_agent_event`, the `TextDelta` arm), which appends it to an
`Item::Assistant`.

## 4. A tool call that is allowed: `read`

For each tool call, `run_turns` reports `ToolStarted`, calls
`handle_tool_call`, and reports `ToolFinished`.

**`tack-core/src/pipeline.rs`** `handle_tool_call` is the tool pipeline.
Read it top to bottom; the steps are numbered in comments.

1. The input is checked against the tool's schema
   (**`tack-core/src/schema.rs`** `validate`).
2. `Permissions::decide` (**`tack-core/src/permission.rs`**) collects the
   rules that match. The built-in profile allows `read`, so the decision is
   `Allow`.
3. `pre_tool` hooks would run here (**`tack-core/src/hooks.rs`** `run`).
4. Nothing to ask.
5. `read` changes no file, so no checkpoint.
6. `tool.run(...)`. The tool is **`tack-core/src/tools/read.rs`**: look at
   `read`. It resolves the path through `workspace.resolve`, which is where
   a path outside the project would be refused, reads the file, remembers a
   hash of what the model saw (`context.files_seen`), and returns the
   numbered lines. Back in the pipeline the output is stripped of API keys
   (**`tack-core/src/secrets.rs`**) and cut to size
   (**`tack-core/src/output.rs`**).
7. `post_tool` hooks would run here.

The result goes into the conversation as a `ToolResult`, the turn ends with
`TurnFinished`, and the loop goes round again.

## 5. A tool call that needs approval: `edit`

The second model call returns a request for `edit`. Follow
`handle_tool_call` again:

- Step 2: no rule matches `edit`, so the profile's default applies: `Ask`.
- Step 4: the pipeline reports `PermissionRequested` and then calls
  `frontend.ask_permission(...)` and waits.

That call lands in `ChannelFrontend::ask_permission`
(**`tack-tui/src/worker.rs`**), which sends the request up the channel
together with a one-shot channel for the answer, and waits on it.

In the interface: `App::on_worker` keeps the one-shot sender and passes
`Msg::AskPermission` to `update`, which sets `state.dialog`. `view.rs`
`render_dialog` draws the dialog, using `call_details` to show the edit as a
diff.

You press `a`. In `update.rs` `on_key`, an open dialog takes the key:
the dialog closes and `Effect::ReplyPermission(AllowOnce)` is returned.
`App::perform` sends the answer through the one-shot channel. The agent,
still waiting in step 4, continues.

- Step 5: `edit` declares that it changes a file (`Tool::effects`), so
  `UndoStack::save` (**`tack-core/src/undo.rs`**) keeps the file's current
  content.
- Step 6: **`tack-core/src/tools/edit.rs`**. Look at the two checks at the
  top of `edit`: the file must have been read in this session, and must not
  have changed on disk since. That is what `files_seen` was for.

## 6. Finishing

The third model call returns text and no tool call. In `run_turns` the
model has stopped, so `run_finish_hooks` runs the `on_finish` hooks. With
none objecting, the loop returns `Outcome::Finished`.

Back in `Agent::run`, the outcome and the run's numbers are reported in one
last event, `RunFinished`. The numbers were counted on the way by a small
wrapper around the front end, `Counting`, defined near the bottom of
`agent.rs`, using **`tack-core/src/metrics.rs`**.

In the interface, `update` sets `state.running` to false, and
`App::on_worker` appends the numbers to the metrics log. The input box says
"Message" again.

## 7. What you have not seen yet

Each of these is one module, with a comment at the top that explains it:

| If you wonder about | Read |
|---|---|
| What happens when the conversation gets too long | `tack-core/src/context.rs`, then `Agent::compact` |
| How a session is saved and resumed | `tack-core/src/session.rs` |
| How a shell command is run, timed out, and killed with its children | `tack-core/src/process.rs`, then `tools/shell.rs` |
| How a profile's custom tool runs without a shell | `tack-core/src/tools/custom.rs` |
| What a hook is given and how its answer is read | `tack-core/src/hooks.rs` |
| Why a cloned project's hooks do not run | `tack-core/src/profile/trust.rs` |
| How `web_fetch` avoids being sent into your network | `tack-core/src/net.rs` |
| How `tack run` does all of the above without a screen | `tack-cli/src/headless.rs` |

## 8. Reading the tests

Tests are the quickest way to see what a piece of code promises.

- **`scenarios/`**: start with `01-plain-text.toml`, then
  `05-edit-non-unique-match.toml`. Each file is a small story: the files in
  a project, what the user says, what the scripted model replies, and what
  must be true at the end. The format is described at the top of
  `tack-testkit/src/lib.rs`.
- **`tack-tui/tests/snapshots/`**: open any `.txt` file to see a screen.
  `tack-tui/tests/session.rs` drives a whole session by pressing keys.
- **`tack-testkit/tests/provider_adapters.rs`**: each test sends a stream
  from `tack-testkit/fixtures/providers/` and checks what the adapter makes
  of it.

To watch any of this happen, run the quickstart in the README, or run one
test with its output shown:

```
cargo test -p tack-testkit --test scenarios -- --nocapture
```
