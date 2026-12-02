"""Example on_finish hook: do not let the agent finish while tests fail.

tack runs this when the model stops without asking for a tool. The exit code
is the answer:

    0  the agent finishes
    2  what was written to standard error is sent to the model, and the agent
       carries on (at most `max_finish_retries` times per prompt)
    anything else counts as the hook failing: tack warns and finishes

Change TEST_COMMAND to whatever runs your project's tests.
"""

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
