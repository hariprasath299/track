"""Example pre_tool hook: block shell commands that look dangerous.

tack runs this before every tool call the hook matches, and passes a JSON
object on standard input, for example:

    {"event": "pre_tool", "session_id": "...", "workspace": "...",
     "profile": "default", "tool_name": "shell",
     "tool_input": {"command": "rm -rf build"}}

The exit code is the answer:

    0  the tool may run
    2  the tool is blocked, and what was written to standard error is given
       to the model as the reason
    anything else counts as the hook failing, which also blocks the tool
    unless the profile sets on_error = "continue"
"""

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
