# Hooks

A hook is a command of yours that tack runs at a fixed point in the agent's
work. It is how you change what the agent does without changing tack: check a
command before it runs, look at a file after it was edited, decide whether
the agent may stop.

A hook is any program in any language. tack hands it one JSON object on
standard input, and the hook answers with its exit code and what it prints.

- [The four points](#the-four-points)
- [Defining a hook](#defining-a-hook)
- [What a hook receives](#what-a-hook-receives)
- [How a hook answers](#how-a-hook-answers)
- [Rules worth knowing](#rules-worth-knowing)
- [Example 1: block a dangerous command](#example-1-block-a-dangerous-command)
- [Example 2: run a linter after edits](#example-2-run-a-linter-after-edits)
- [Example 3: refuse to finish while tests fail](#example-3-refuse-to-finish-while-tests-fail)
- [Trying a hook by hand](#trying-a-hook-by-hand)

## The four points

| Point | When it runs | What it is for |
|---|---|---|
| `session_start` | Once, before the first model call of a session | Give the model facts: the current branch, open tickets, house rules |
| `pre_tool` | Before a tool runs | Stop a tool call, with a reason |
| `post_tool` | After a tool ran | Tell the model something about what it just did |
| `on_finish` | When the model stops without asking for a tool | Send the agent back to work if it is not really done |

## Defining a hook

Hooks are defined in a profile ([PROFILES.md](PROFILES.md)), in a list per
point:

```toml
[[hooks.pre_tool]]
match = "shell"
command = ["python", ".tack/hooks/check_command.py"]
timeout_secs = 10
on_error = "block"
```

| Key | Default | Meaning |
|---|---|---|
| `command` | (required) | The program and its arguments, as a list. Run directly, never through a shell |
| `match` | `"*"` | For `pre_tool` and `post_tool`: a pattern on the tool's name. `shell`, `web_*`, `{edit,write}` |
| `timeout_secs` | `30` | The longest the hook may run. After that it is killed, with everything it started |
| `on_error` | `"block"` | For `pre_tool` only: what happens to the tool if the hook fails. `block` or `continue` |

The hook runs with the project folder as its working directory, so a path
like `.tack/hooks/check_command.py` is relative to the project.

Several hooks at one point run in the order they are written.

## What a hook receives

One JSON object on standard input:

```json
{
  "event": "post_tool",
  "session_id": "20261203-014852-1a2c",
  "workspace": "/home/you/project",
  "profile": "default",
  "tool_name": "edit",
  "tool_input": { "path": "src/main.py", "old_string": "x = 1", "new_string": "x = 2" },
  "tool_result": { "content": "Edited `src/main.py`: replaced 1 place.", "is_error": false }
}
```

| Field | Present for | Meaning |
|---|---|---|
| `event` | all | `session_start`, `pre_tool`, `post_tool`, or `on_finish` |
| `session_id` | all | The session's identifier |
| `workspace` | all | The project folder |
| `profile` | all | The name of the active profile |
| `tool_name` | `pre_tool`, `post_tool` | The tool being called |
| `tool_input` | `pre_tool`, `post_tool` | The input the model gave the tool. Its fields depend on the tool: `command` for `shell`, `path` for the file tools, and so on |
| `tool_result` | `post_tool` | What the tool returned: `content` (text) and `is_error` |

## How a hook answers

With its exit code. What it means depends on the point:

| Point | Exit 0 | Exit 2 | Any other exit code, or a timeout |
|---|---|---|---|
| `session_start` | What the hook printed (standard output) is added to the model's context | The same as "any other" | You are warned, and the session carries on |
| `pre_tool` | The tool may run | The tool is blocked. What the hook wrote to standard error is given to the model as the reason | The tool is blocked, unless the hook has `on_error = "continue"` |
| `post_tool` | What the hook printed, if anything, is added to the tool's result as feedback | What the hook wrote to standard error is added to the tool's result as an error note | You are warned, and the run carries on |
| `on_finish` | The agent finishes | What the hook wrote to standard error is sent to the model, and the agent carries on | You are warned, and the agent finishes |

In short: **0 means fine, 2 means "I object, and here is why", and anything
else means the hook itself is broken.**

## Rules worth knowing

- **A broken `pre_tool` hook blocks.** A guard that crashed has not checked
  anything, so the safe default is that the tool does not run. Set `on_error
  = "continue"` on a hook whose failure should not stop work.
- **`on_finish` cannot loop forever.** It may send the agent back at most
  `loop.max_finish_retries` times (3 by default) for one message of yours.
  After that the agent finishes anyway, with a warning.
- `pre_tool` hooks run after the permission rules and before you are asked
  to approve. A call a rule denies never reaches a hook.
- `post_tool` hooks run only if the tool itself ran.
- What `session_start` hooks print becomes part of the system prompt for the
  whole session.
- A hook's output is cut to 30 000 bytes per stream.
- Hooks do not inherit the environment variables your profile names as
  holding API keys.
- **Hooks in a project's profile need your trust** before tack loads them,
  because a cloned repository must not run commands on its own. The
  full-screen interface asks; `tack run` needs `--trust-project`. See
  [PROFILES.md](PROFILES.md#trust).

The examples below are written in Python because it reads the same on every
system. Use whatever you like.

## Example 1: block a dangerous command

Stop the agent from running shell commands you never want run, and tell it
why so that it tries something else.

`.tack/profiles/default.toml`:

```toml
[[hooks.pre_tool]]
match = "shell"
command = ["python", ".tack/hooks/check_command.py"]
timeout_secs = 10
```

`.tack/hooks/check_command.py`:

```python
import json
import sys

BLOCKED = ["rm -rf", "git push --force", "git reset --hard", "mkfs", "shutdown"]

call = json.load(sys.stdin)
command = call.get("tool_input", {}).get("command", "")

for pattern in BLOCKED:
    if pattern in command:
        print(f"This command contains `{pattern}`, which this project does not allow.", file=sys.stderr)
        sys.exit(2)

sys.exit(0)
```

When the model asks for `rm -rf build`, the hook exits with 2. The command
does not run, and the model is told:

```
A pre_tool hook blocked this call to `shell`: This command contains `rm -rf`, which this project does not allow.
```

If the script has a bug and crashes, the command is blocked too. That is
`on_error = "block"`, the default.

## Example 2: run a linter after edits

Check every file the agent writes or edits, and show the model what the
check found, so it fixes its own mistakes in the next turn.

`.tack/profiles/default.toml`:

```toml
[[hooks.post_tool]]
match = "{edit,write}"
command = ["python", ".tack/hooks/lint_after_edit.py"]
timeout_secs = 60
```

`.tack/hooks/lint_after_edit.py`:

```python
import json
import subprocess
import sys

call = json.load(sys.stdin)
path = call.get("tool_input", {}).get("path", "")

# Only look at files the tool really changed, and only at Python files.
if call.get("tool_result", {}).get("is_error") or not path.endswith(".py"):
    sys.exit(0)

# Replace this with your linter: ["ruff", "check", path], ["eslint", path], ...
check = subprocess.run([sys.executable, "-m", "py_compile", path], capture_output=True, text=True)
if check.returncode == 0:
    sys.exit(0)

print(f"{path} does not compile:\n{check.stderr.strip()}", file=sys.stderr)
sys.exit(2)
```

When the check fails, the hook exits with 2 and the model sees its message
attached to the result of its own edit:

```
Edited `app.py`: replaced 1 place.

[post_tool hook error]
app.py does not compile:
File "app.py", line 3
    def broken(:
               ^
SyntaxError: invalid syntax
```

To pass something on without calling it an error, print it to standard
output and exit with 0. It then appears under `[post_tool hook feedback]`.

## Example 3: refuse to finish while tests fail

Do not let the agent say "done" while the tests are red.

`.tack/profiles/default.toml`:

```toml
[[hooks.on_finish]]
command = ["python", ".tack/hooks/tests_must_pass.py"]
timeout_secs = 600
```

`.tack/hooks/tests_must_pass.py`:

```python
import subprocess
import sys

TEST_COMMAND = ["cargo", "test", "--quiet"]

result = subprocess.run(TEST_COMMAND, capture_output=True, text=True)
if result.returncode == 0:
    sys.exit(0)

# Keep the message short: the end of the output is where failures are listed.
output = (result.stdout + result.stderr)[-3000:]
print(f"The tests fail. Fix them before finishing.\n{output}", file=sys.stderr)
sys.exit(2)
```

When the model stops and the tests fail, the hook exits with 2. Its message
is sent to the model as if you had typed it, and the agent goes back to
work. When the tests pass, the hook exits with 0 and the agent finishes.

After `max_finish_retries` returns the agent finishes regardless, with a
warning, so a test that cannot be fixed does not trap it.

`tack init` writes this script and the one from example 1 into
`.tack/hooks/` for you.

## Trying a hook by hand

A hook is just a program, so it can be tested without tack: give it the JSON
and look at the exit code.

```
echo '{"event":"pre_tool","tool_name":"shell","tool_input":{"command":"rm -rf build"}}' | python .tack/hooks/check_command.py
echo "exit code: $?"
```

In PowerShell the exit code is `$LASTEXITCODE`.

Inside tack, a hook that objects or fails is shown to you: as a line in the
transcript of the full-screen interface, and as a `[hook]` line on standard
error with `tack run`.
