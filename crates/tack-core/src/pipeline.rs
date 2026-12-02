//! The tool pipeline: every step between "the model asked for a tool" and
//! "here is the result".
//!
//! This module exists so the order of those steps is written down in one
//! place. The order is part of the specification (`MASTER-PROMPT.md`, section
//! 4). Whatever happens, the pipeline produces a [`ToolOutput`] for the model.
//! A bad tool call never ends the run.

use serde_json::Value;

use crate::agent::Agent;
use crate::cancel::CancelToken;
use crate::event::{AgentEvent, Frontend, PermissionReply, PermissionRequest, ToolStatus};
use crate::hooks::{self, HookExit, HookPoint, HookToolResult};
use crate::output;
use crate::permission::{Action, session_key};
use crate::profile::OnError;
use crate::schema;
use crate::tool::{Effects, ToolOutput};

/// One tool call requested by the model.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    /// Identifier chosen by the provider.
    pub id: String,
    /// Name of the tool the model asked for.
    pub name: String,
    /// The input. An empty object when `input_error` is set.
    pub input: Value,
    /// Set when the model's input was not valid JSON: the parser's message.
    pub input_error: Option<String>,
}

impl Agent {
    /// Runs one tool call through the pipeline. Returns how far it got and
    /// what to tell the model.
    pub(crate) async fn handle_tool_call(
        &mut self,
        call: &ToolCall,
        frontend: &mut dyn Frontend,
        cancel: &CancelToken,
    ) -> (ToolStatus, ToolOutput) {
        let name = &call.name;
        let invalid = |message: String| (ToolStatus::Invalid, ToolOutput::error(message));
        let denied = |message: String| (ToolStatus::Denied, ToolOutput::error(message));
        let blocked = |message: String| (ToolStatus::Blocked, ToolOutput::error(message));
        let cancelled = || {
            let message = "The user cancelled before the tool finished.";
            (ToolStatus::Cancelled, ToolOutput::error(message))
        };

        // Before step 1: there must be a tool, and input to check.
        let Some(tool) = self.tools.get(name) else {
            let available = match self.tools.names() {
                names if names.is_empty() => "No tools are available.".to_string(),
                names => format!("Available tools: {}.", names.join(", ")),
            };
            return invalid(format!("There is no tool named `{name}`. {available}"));
        };
        if let Some(reason) = &call.input_error {
            return invalid(format!(
                "The input for `{name}` was not valid JSON ({reason}). Call the tool again \
                 with valid JSON."
            ));
        }

        // Step 1: validate the input against the tool's schema.
        if let Err(violation) = schema::validate(&tool.input_schema(), &call.input) {
            return invalid(format!("Invalid input for `{name}`: {violation}."));
        }

        // Step 2: compute the permission decision. An approval the user gave
        // "for this session" turns `ask` into `allow`.
        let permissions = &self.profile.permissions;
        let mut decision = permissions.decide(name, &call.input, &self.context.workspace);
        // Rules from a project the user has not trusted can make the
        // decision stricter, and never looser.
        if let Some(restrictions) = &self.profile.project_restrictions {
            let theirs = restrictions.decide(name, &call.input, &self.context.workspace);
            decision = decision.max(theirs);
        }
        let grant = session_key(name, &call.input);
        if decision == Action::Ask && self.session_grants.contains(&grant) {
            decision = Action::Allow;
        }
        if decision == Action::Deny {
            return denied(format!(
                "Permission denied: a rule in the profile forbids this call to `{name}`. Do \
                 not retry it. Find another way or tell the user."
            ));
        }

        // Step 3: run `pre_tool` hooks, in file order. The first one that
        // objects, or that fails while the profile says a failure blocks,
        // stops the call.
        let pre_tool = &self.profile.hooks.pre_tool;
        for hook in pre_tool.iter().filter(|hook| hooks::applies(hook, name)) {
            let mut input = self.hook_input(HookPoint::PreTool);
            input.tool_name = Some(name);
            input.tool_input = Some(&call.input);
            let Some(run) = hooks::run(hook, &input, cancel).await else {
                return cancelled();
            };
            frontend.on_event(&run.event(HookPoint::PreTool, hook));
            match run.exit {
                HookExit::Passed => {}
                HookExit::Refused => {
                    return blocked(format!(
                        "A pre_tool hook blocked this call to `{name}`: {}",
                        run.stderr.trim()
                    ));
                }
                HookExit::Failed if hook.on_error == OnError::Block => {
                    return blocked(format!(
                        "This call to `{name}` was blocked because a pre_tool hook that checks \
                         it failed ({}). The hook is part of the user's setup. Do not retry; \
                         tell the user.",
                        run.failure
                    ));
                }
                // `on_error = "continue"`: the event above is the warning.
                HookExit::Failed => {}
            }
        }

        // Step 4: if the decision was `ask`, ask the front end.
        if decision == Action::Ask {
            frontend.on_event(&AgentEvent::PermissionRequested {
                id: call.id.clone(),
                name: name.clone(),
                input: call.input.clone(),
            });
            let request = PermissionRequest {
                tool: name.clone(),
                input: call.input.clone(),
            };
            let reply = tokio::select! {
                biased;
                () = cancel.cancelled() => return cancelled(),
                reply = frontend.ask_permission(&request) => reply,
            };
            match reply {
                PermissionReply::AllowOnce => {}
                PermissionReply::AllowSession => {
                    self.session_grants.insert(grant);
                }
                PermissionReply::Deny => {
                    return denied(format!(
                        "Permission denied: this call to `{name}` needed the user's approval \
                         and did not get it. Do not retry it. Find another way or tell the user."
                    ));
                }
            }
        }

        // Step 5: take a checkpoint if the tool changes a file, so the change
        // can be undone. A path that cannot be resolved is outside the
        // workspace; the tool will refuse it, so there is nothing to save.
        match tool.effects(&call.input) {
            Effects::File(path) => {
                if let Ok(resolved) = self.context.workspace.resolve(&path) {
                    self.undo.save(&resolved);
                }
            }
            Effects::Untracked => self.undo.note_untracked_command(),
            Effects::None => {}
        }

        // Step 6: execute. Tools that can run for long (the shell) enforce
        // their own timeout, because they must also kill what they started.
        // Cancellation drops the tool's future, which does the same.
        let mut output = tokio::select! {
            biased;
            () = cancel.cancelled() => return cancelled(),
            output = tool.run(call.input.clone(), &mut self.context) => output,
        };
        // A key must not reach the model, the screen, or the session file,
        // however it got into the output.
        output.content = self.context.secrets.redact(&output.content);
        let max_bytes = self.profile.context.tool_output_max_bytes;
        output.content = output::cap(output.content, max_bytes);

        // Step 7: run `post_tool` hooks and attach what they say to the
        // result. A hook that fails is reported and otherwise ignored.
        let post_tool = &self.profile.hooks.post_tool;
        for hook in post_tool.iter().filter(|hook| hooks::applies(hook, name)) {
            let run = {
                let mut input = self.hook_input(HookPoint::PostTool);
                input.tool_name = Some(name);
                input.tool_input = Some(&call.input);
                input.tool_result = Some(HookToolResult {
                    content: &output.content,
                    is_error: output.is_error,
                });
                hooks::run(hook, &input, cancel).await
            };
            // Cancelled: the tool itself did run, so its result stands.
            let Some(run) = run else { break };
            frontend.on_event(&run.event(HookPoint::PostTool, hook));
            let (label, text) = match run.exit {
                HookExit::Passed => ("feedback", run.stdout.trim()),
                HookExit::Refused => ("error", run.stderr.trim()),
                HookExit::Failed => continue,
            };
            if !text.is_empty() {
                output
                    .content
                    .push_str(&format!("\n\n[post_tool hook {label}]\n{text}"));
            }
        }

        (ToolStatus::Ran, output)
    }
}
