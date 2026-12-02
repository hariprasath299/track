# tack release notes

## v0.1.1 (2026-12-03)

A security fix and two improvements. **Live API behaviour is still
unverified.**

- **Security: an untrusted project can no longer loosen the permission
  rules.** Before, a repository holding `[permissions] default = "allow"` in
  its `.tack/` folder made tack run whatever the model asked for without
  asking you. Now a project's permission rules need your trust, like its
  hooks and custom tools. Until you give it, they can only make decisions
  stricter. If you have added rules to a project's own profile, the
  interface will ask you once to trust the project, and `tack run` needs
  `--trust-project`.
- The interface measures text in terminal columns, so Chinese, Japanese, and
  Korean text and emoji wrap correctly.
- `TACK_RECORD_STREAMS=<folder>` saves what a model provider really sends,
  with the key removed. `docs/LIVE-CHECK.md` is the procedure for the first
  run against a real model. That run has not been done: it needs an API key.

## v0.1.0 (2026-12-03)

The first release. **The build is complete, and live API behaviour is
unverified.**

Complete means: every one of the forty scenarios in `MASTER-PROMPT.md`
passes on Windows and Linux, and the release binary builds on Windows,
Linux, and macOS. The agent works end to end with scripted model responses.

It does not mean that tack has been proven with a real model. Real models
produce malformed tool calls and streaming behaviour that scripts only
approximate. No part of tack has been run against a live model or search
API:

- The Anthropic adapter and the OpenAI-compatible adapter were written from
  the providers' documentation and are tested only against a local mock
  server.
- The same is true of the Tavily search adapter.
- The loop that drives a real terminal has not been run by an automated
  test.

What is in it:

- A terminal coding agent with a full-screen interface (`tack`) and a
  one-shot mode (`tack run`).
- A harness you customise: layered TOML profiles, four hook points, and
  custom tools defined in profiles.
- Tools: `read`, `write`, `edit`, `glob`, `grep`, `shell`, `todo`,
  `web_fetch`, `web_search`.
- Safety: allow / ask / deny rules, file tools confined to the project,
  a trust prompt for commands a project defines, API keys kept out of
  commands, transcripts, and error messages.
- Context management, resumable sessions, undo checkpoints, a `plan`
  profile, and a metrics log.
- Three providers: scripted, Anthropic, and OpenAI-compatible.

Not in this version: subagents, MCP, operating-system sandboxing of shell
commands, embedded scripting, attachments, editor integration, auto-update,
and telemetry.

Known gaps are listed in `PROJECT-STATE.md`.
