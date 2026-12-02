"""Generates the provider stream fixtures in this folder.

They are written from the providers' documentation, not recorded from the
real services. See README.md.
"""
import json
import os
import sys

# Writes next to itself: run `python generate.py` in this folder.
base = os.path.dirname(os.path.abspath(__file__))


def write(path, text):
    full = base + "/" + path
    os.makedirs(os.path.dirname(full), exist_ok=True)
    open(full, "w", encoding="utf-8", newline="\n").write(text)


# ------------------------------------------------------------------ Anthropic
def a(name, data):
    """One Anthropic event: a named event whose data repeats the type."""
    return f"event: {name}\ndata: {json.dumps(dict(type=name, **data), separators=(',', ':'))}\n\n"


def a_start(input_tokens=25):
    return a("message_start", {"message": {
        "id": "msg_01", "type": "message", "role": "assistant", "model": "claude-test",
        "content": [], "stop_reason": None, "stop_sequence": None,
        "usage": {"input_tokens": input_tokens, "output_tokens": 1}}})


def a_text(index, pieces):
    out = a("content_block_start", {"index": index, "content_block": {"type": "text", "text": ""}})
    for piece in pieces:
        out += a("content_block_delta", {"index": index, "delta": {"type": "text_delta", "text": piece}})
    return out + a("content_block_stop", {"index": index})


def a_tool(index, tool_id, name, pieces):
    out = a("content_block_start", {"index": index, "content_block": {
        "type": "tool_use", "id": tool_id, "name": name, "input": {}}})
    for piece in pieces:
        out += a("content_block_delta", {"index": index, "delta": {
            "type": "input_json_delta", "partial_json": piece}})
    return out + a("content_block_stop", {"index": index})


def a_end(stop_reason, output_tokens):
    return (a("message_delta", {"delta": {"stop_reason": stop_reason, "stop_sequence": None},
                                "usage": {"output_tokens": output_tokens}})
            + a("message_stop", {}))


PING = "event: ping\ndata: {\"type\": \"ping\"}\n\n"

write("anthropic/text.sse",
      a_start() + PING + a_text(0, ["Hello", ", ", "world."]) + a_end("end_turn", 12))

write("anthropic/one-tool-call.sse",
      a_start(472) + a_text(0, ["Let me look."])
      + a_tool(1, "toolu_01A", "read", ["", "{\"path\":", " \"notes", ".txt\"}"])
      + a_end("tool_use", 89))

write("anthropic/several-tool-calls.sse",
      a_start(500)
      + a_tool(0, "toolu_01A", "read", ["{\"path\": \"a.txt\"}"])
      + a_tool(1, "toolu_01B", "read", ["{\"path\":", " \"b.txt\"}"])
      + a_tool(2, "toolu_01C", "glob", ["{\"pattern\": \"*.rs\"}"])
      + a_end("tool_use", 140))

# The model stops writing in the middle of the JSON.
write("anthropic/invalid-json-arguments.sse",
      a_start(472) + a_tool(0, "toolu_01A", "read", ["{\"path\": \"notes", ".txt"]) + a_end("tool_use", 60))

# A thinking block (pieces, then a signature), an event type and a delta type
# that this adapter has never heard of, and a comment line.
write("anthropic/unknown-event.sse",
      a_start()
      + a("content_block_start", {"index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}})
      + a("content_block_delta", {"index": 0, "delta": {"type": "thinking_delta", "thinking": "The user "}})
      + a("content_block_delta", {"index": 0, "delta": {"type": "thinking_delta", "thinking": "said hello."}})
      + a("content_block_delta", {"index": 0, "delta": {"type": "signature_delta", "signature": "EqQBCgIYAhIM"}})
      + a("content_block_stop", {"index": 0})
      + ": keep-alive\n\n"
      + a("some_future_event", {"detail": {"anything": [1, 2, 3]}})
      + a("content_block_start", {"index": 1, "content_block": {"type": "text", "text": ""}})
      + a("content_block_delta", {"index": 1, "delta": {"type": "some_future_delta", "value": 1}})
      + a("content_block_delta", {"index": 1, "delta": {"type": "text_delta", "text": "Hello."}})
      + a("content_block_stop", {"index": 1})
      + a_end("end_turn", 30))

write("anthropic/max-tokens.sse",
      a_start() + a_text(0, ["This answer is longer than the lim"]) + a_end("max_tokens", 8192))

write("anthropic/rate-limit.json", json.dumps({
    "type": "error",
    "error": {"type": "rate_limit_error", "message": "This request would exceed your organization's rate limit."},
    "request_id": "req_011CSHoEeqs5C35K2UUqR7Fy"}, indent=2) + "\n")

write("anthropic/server-error.json", json.dumps({
    "type": "error",
    "error": {"type": "api_error", "message": "Internal server error"},
    "request_id": "req_011CSHoEeqs5C35K2UUqR7Fz"}, indent=2) + "\n")

# An error that arrives inside a stream that started normally.
write("anthropic/overloaded-in-stream.sse",
      a_start() + "event: error\ndata: {\"type\": \"error\", \"error\": {\"type\": \"overloaded_error\", \"message\": \"Overloaded\"}}\n\n")


# --------------------------------------------------------------------- OpenAI
def o(delta=None, finish_reason=None, usage=None, choices=True):
    chunk = {"id": "chatcmpl-01", "object": "chat.completion.chunk", "created": 1700000000,
             "model": "gpt-test", "usage": usage}
    chunk["choices"] = [{"index": 0, "delta": delta or {}, "finish_reason": finish_reason}] if choices else []
    return f"data: {json.dumps(chunk, separators=(',', ':'))}\n\n"


def o_usage(prompt, completion):
    return o(choices=False, usage={"prompt_tokens": prompt, "completion_tokens": completion,
                                   "total_tokens": prompt + completion})


def o_call(index, call_id, name):
    return o({"tool_calls": [{"index": index, "id": call_id, "type": "function",
                              "function": {"name": name, "arguments": ""}}]})


def o_args(index, piece):
    return o({"tool_calls": [{"index": index, "function": {"arguments": piece}}]})


DONE = "data: [DONE]\n\n"
ROLE = o({"role": "assistant", "content": ""})

write("openai/text.sse",
      ROLE + o({"content": "Hello"}) + o({"content": ", "}) + o({"content": "world."})
      + o(finish_reason="stop") + o_usage(25, 12) + DONE)

write("openai/one-tool-call.sse",
      ROLE + o({"content": "Let me look."})
      + o_call(0, "call_abc", "read") + o_args(0, "{\"path\":") + o_args(0, " \"notes") + o_args(0, ".txt\"}")
      + o(finish_reason="tool_calls") + o_usage(472, 89) + DONE)

# The pieces of the three calls arrive interleaved, each tagged with an index.
write("openai/several-tool-calls.sse",
      ROLE
      + o_call(0, "call_a", "read") + o_call(1, "call_b", "read")
      + o_args(0, "{\"path\": \"a.txt\"}")
      + o_call(2, "call_c", "glob")
      + o_args(1, "{\"path\":") + o_args(2, "{\"pattern\": \"*.rs\"}") + o_args(1, " \"b.txt\"}")
      + o(finish_reason="tool_calls") + o_usage(500, 140) + DONE)

write("openai/invalid-json-arguments.sse",
      ROLE + o_call(0, "call_abc", "read") + o_args(0, "{\"path\": \"notes") + o_args(0, ".txt")
      + o(finish_reason="tool_calls") + o_usage(472, 60) + DONE)

# A chunk of an unknown kind, a comment line, a delta with a field this
# adapter has never heard of, and a named event.
write("openai/unknown-event.sse",
      ROLE
      + "data: {\"object\":\"some.future.object\",\"detail\":{\"anything\":[1,2,3]}}\n\n"
      + ": keep-alive\n\n"
      + o({"some_future_field": {"value": 1}})
      + "event: some_future_event\ndata: {\"note\":\"ignore me\"}\n\n"
      + o({"content": "Hello."})
      + o(finish_reason="stop") + o_usage(25, 30) + DONE)

write("openai/max-tokens.sse",
      ROLE + o({"content": "This answer is longer than the lim"})
      + o(finish_reason="length") + o_usage(25, 8192) + DONE)

write("openai/rate-limit.json", json.dumps({"error": {
    "message": "Rate limit reached for requests. Please try again in 20s.",
    "type": "rate_limit_error", "param": None, "code": "rate_limit_exceeded"}}, indent=2) + "\n")

write("openai/server-error.json", json.dumps({"error": {
    "message": "The server had an error while processing your request.",
    "type": "server_error", "param": None, "code": None}}, indent=2) + "\n")

# A server that closes the stream after the reason and never sends [DONE].
write("openai/no-done-line.sse",
      ROLE + o({"content": "Hello."}) + o(finish_reason="stop"))

write("README.md", '''# Provider stream fixtures

These files are what the tests in `crates/tack-testkit/tests/provider_adapters.rs`
make the mock HTTP server send, standing in for Anthropic's and OpenAI's
servers.

**They were written from the providers' documentation, not recorded from the
real services, so they may be wrong.** A fixture can only prove that an
adapter handles what its author believed the provider sends. Until real
streams have replaced these files (Phase 9 of `MASTER-PROMPT.md`), both
adapters are unverified against live APIs.

They are generated by `generate.py` in this folder (`python generate.py`)
and not edited by hand. The documentation they
follow, and the date it was read, are recorded in `DECISIONS.md`.

| File | What it stands for |
|---|---|
| `text.sse` | A plain text reply |
| `one-tool-call.sse` | Text, then one tool call whose input arrives in pieces |
| `several-tool-calls.sse` | Three tool calls in one reply |
| `invalid-json-arguments.sse` | A tool call whose input is not valid JSON |
| `unknown-event.sse` | Events and fields the adapter does not know, which it must ignore. The Anthropic one also holds a `thinking` block |
| `max-tokens.sse` | A reply stopped by the output token limit |
| `rate-limit.json` | The body of a 429 answer (the test adds a `Retry-After` header) |
| `server-error.json` | The body of a 500 answer |
| `anthropic/overloaded-in-stream.sse` | An error event inside a stream that had started normally |
| `openai/no-done-line.sse` | A stream that ends without the closing `[DONE]` line |

"A stream cut off mid-event" has no file of its own: the test sends the first
part of `text.sse` and closes the connection.
''')
print("fixtures written")
