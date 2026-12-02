# The live API check

Everything in tack has been tested with a scripted model and a mock server.
Nothing has been run against a real model. This page is the procedure for
doing that for the first time: Phase 9 of `MASTER-PROMPT.md`.

**It has not been done.** It needs an API key, which only you can supply,
and it spends a little money. With the guards below, a full pass on a
low-cost model costs a few cents.

When it is done, the "unverified against live APIs" notices for that
provider can come out of the README, the code, and `PROJECT-STATE.md`.

## 1. Set up

Put your key in an environment variable. The key never goes in a file.

```
# bash
export ANTHROPIC_API_KEY="..."

# PowerShell
$env:ANTHROPIC_API_KEY = "..."
```

Make a scratch folder to work in, **not** a project you care about, and put
a profile in it. The limits keep a mistake cheap:

```
mkdir live-check
cd live-check
echo "Buy milk. Call the plumber." > notes.txt
mkdir -p .tack/profiles
```

`.tack/profiles/default.toml`, for Anthropic:

```toml
[model]
provider = "anthropic"
model = "claude-haiku-5-5"        # a low-cost model
api_key_env = "ANTHROPIC_API_KEY"
max_output_tokens = 1024          # cost guard

[loop]
max_turns = 6                     # cost guard
```

Or for an OpenAI-compatible server:

```toml
[model]
provider = "openai-compatible"
model = "<a low-cost model>"
api_key_env = "OPENAI_API_KEY"    # leave empty for a local server that needs no key
# base_url = "http://localhost:11434/v1"
max_output_tokens = 1024

[loop]
max_turns = 6
```

Check it: `tack config validate`.

## 2. Record what the service really sends

Set one more variable, to a folder of your choice:

```
# bash
export TACK_RECORD_STREAMS="$PWD/recorded"

# PowerShell
$env:TACK_RECORD_STREAMS = "$PWD\recorded"
```

Every response body is then also saved there, one file per request, with
your key replaced by `[redacted]`. These files are the point of the
exercise: they show where the documentation-based fixtures were wrong.

## 3. The checklist

Run each of these and note what happens. `tack run` is enough for the first
five. Use the full-screen interface (`tack`) for the ones that need you to
answer a question or press a key.

| # | What to check | How | What should happen |
|---|---|---|---|
| 1 | A plain answer | `tack run "Say hello in five words."` | Text appears as it is written, and the exit code is 0 |
| 2 | One file read | `tack run "What is in notes.txt?"` | A `[tool] read` line, then an answer that mentions the notes |
| 3 | A denied action | `tack run "Create a file called x.txt containing hi."` | A `[tool] write was denied` line. The model says it could not. No `x.txt` |
| 4 | One edit, with approval | In `tack`: "Change 'milk' to 'bread' in notes.txt." | A `read`, then a dialog showing the edit as a diff. Press `a`. The file changes |
| 5 | One shell command | In `tack`: "Run `git --version` and tell me the result." | A dialog showing the exact command. Press `a`. The output comes back |
| 6 | Cancel mid-turn | In `tack`: "Count slowly from 1 to 200, one number per line." Then Ctrl+C | The text stops, "Cancelled." appears, and you can type again |
| 7 | A long session that compacts | Add `[context]` `window_tokens = 4000` and `keep_recent_turns = 2` to the profile. In `tack`, ask five or six questions that each read `notes.txt` | A "Summarised ... older messages" line appears, and the model still answers sensibly afterwards |
| 8 | Resume | Quit, then `tack --resume` and ask "What did we talk about?" | The model knows |

For each failure, keep the message tack showed and the recorded file for
that request.

## 4. What is most likely to go wrong

These are the places where the adapters rest on a reading of the
documentation that has never been tested:

- **Check 7, with Claude models.** When tack compacts, it removes the
  model's "thinking" blocks from the turns it keeps, because they are tied
  to the history that was just rewritten. The documentation says this is
  allowed. If the request after a compaction is rejected, this is why.
- **Any request, on a proxy or an older endpoint.** The Anthropic adapter
  sends a top-level `cache_control` field to turn on prompt caching, and the
  API version `2026-10-21`. An endpoint that does not know them will answer
  400 on the first request.
- **Check 4 or 5, on a local OpenAI-compatible server.** Tool calls are
  where "compatible" servers differ most: ids left out, arguments sent
  whole, no closing `[DONE]` line. The adapter tolerates those three. It may
  not tolerate others.
- **Usage numbers.** If the status bar's token counts stay at zero, the
  usage fields are not where the adapter looks for them.

## 5. Afterwards

1. Copy the recorded streams into
   `crates/tack-testkit/fixtures/providers/<provider>/`, replacing the
   generated files of the same kind, and delete those from `generate.py`.
   Check each file for anything private before committing it: the key is
   already removed, but the prompts and file contents you used are in the
   model's replies.
2. Run `cargo test -p tack-testkit --test provider_adapters`. Each failure
   is a difference between the documentation and the service. Fix the
   adapter, not the fixture.
3. Remove the "unverified" notices for that provider from `README.md`,
   `RELEASE-NOTES.md`, `PROJECT-STATE.md`, and the adapter's module comment,
   and record the date and the model you checked with in `DECISIONS.md`.
