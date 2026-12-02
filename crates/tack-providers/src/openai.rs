//! The OpenAI-compatible adapter: any server that speaks the Chat
//! Completions API, streamed. That is OpenAI itself and, with another base
//! URL in the profile, many local and third-party servers.
//!
//! **Unverified against a live API.** This adapter was written from
//! OpenAI's published API description and has only ever talked to a local
//! mock server. `DECISIONS.md` lists what it follows and the date it was
//! read. Servers that call themselves compatible differ in small ways, and
//! the places where this adapter tolerates differences are marked.
//!
//! It does two translations. Outgoing, [`request_body`] turns the core's
//! [`ModelRequest`] into the JSON the API expects. Incoming,
//! [`OpenAiStream`] turns the stream's chunks into the core's
//! [`ModelEvent`]s.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use reqwest::Client;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use serde_json::{Value, json};
use tack_core::message::{ContentBlock, Message, Role};
use tack_core::model::{
    ModelEvent, ModelRequest, ModelStream, Provider, ProviderError, StopReason, Usage,
};
use tokio::sync::mpsc;

use crate::http::{self, Call, Translate};
use crate::sse::SseEvent;

/// Where the API lives unless the profile says otherwise.
const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

/// A provider that calls a Chat Completions API.
pub struct OpenAiProvider {
    client: Client,
    base_url: String,
    api_key: String,
}

impl OpenAiProvider {
    /// A provider that sends requests to `base_url` (empty for OpenAI's own
    /// address) with `api_key`. An empty key sends no `Authorization` header,
    /// for local servers that want none.
    pub fn new(base_url: &str, api_key: String) -> reqwest::Result<Self> {
        let base_url = if base_url.is_empty() {
            DEFAULT_BASE_URL
        } else {
            base_url
        };
        Ok(Self {
            client: http::client()?,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
        })
    }
}

impl Provider for OpenAiProvider {
    fn stream(&self, request: ModelRequest) -> ModelStream {
        let (sender, receiver) = mpsc::channel(64);
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let call = HeaderValue::from_str(&format!("Bearer {}", self.api_key)).map(|mut key| {
            // Keeps the key out of anything that prints headers for debugging.
            key.set_sensitive(true);
            if !self.api_key.is_empty() {
                headers.insert(AUTHORIZATION, key);
            }
            Call {
                provider: "The model server",
                slug: "openai",
                secret: self.api_key.clone(),
                url: format!("{}/chat/completions", self.base_url),
                headers,
                body: request_body(&request),
            }
        });
        let client = self.client.clone();
        tokio::spawn(async move {
            match call {
                Ok(call) => http::stream(&client, call, OpenAiStream::default(), sender).await,
                Err(_) => {
                    let error = ProviderError::fatal(
                        "The API key contains characters that cannot be sent in a header. \
                         Check the environment variable named by `model.api_key_env`.",
                    );
                    let _ = sender.send(ModelEvent::Error(error)).await;
                }
            }
        });
        receiver
    }
}

/// The JSON body of a Chat Completions request.
fn request_body(request: &ModelRequest) -> Value {
    let mut messages = vec![json!({ "role": "system", "content": request.system })];
    messages.extend(request.messages.iter().flat_map(message));
    let mut body = json!({
        "model": request.settings.model,
        "messages": messages,
        "max_completion_tokens": request.settings.max_output_tokens,
        "stream": true,
        // Asks for one more chunk at the end, holding the token counts.
        "stream_options": { "include_usage": true },
    });
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.input_schema,
                    },
                })
            })
            .collect();
        body["tools"] = Value::Array(tools);
    }
    body
}

/// One of the core's messages as this API's messages. It can be several:
/// here every tool result is a message of its own, with the role `tool`.
fn message(message: &Message) -> Vec<Value> {
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    let mut out = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text: more } => {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(more);
            }
            ContentBlock::ToolUse { id, name, input } => tool_calls.push(json!({
                "id": id,
                "type": "function",
                // The arguments travel as JSON written out in a string.
                "function": { "name": name, "arguments": input.to_string() },
            })),
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                ..
            } => out.push(json!({
                "role": "tool",
                "tool_call_id": tool_use_id,
                "content": content,
            })),
            // Blocks only another provider understands are left out.
            ContentBlock::Opaque { .. } => {}
        }
    }

    match message.role {
        Role::Assistant if !tool_calls.is_empty() => out.push(json!({
            "role": "assistant",
            "content": if text.is_empty() { Value::Null } else { Value::String(text) },
            "tool_calls": tool_calls,
        })),
        Role::Assistant if !text.is_empty() => {
            out.push(json!({ "role": "assistant", "content": text }));
        }
        // Tool results (already in `out`) come before any text, because the
        // API wants them straight after the reply that asked for them.
        Role::User if !text.is_empty() => out.push(json!({ "role": "user", "content": text })),
        _ => {}
    }
    out
}

/// The state of one reply's stream.
#[derive(Default)]
struct OpenAiStream {
    /// The id of each tool call that has started, by its index in the reply.
    calls: BTreeMap<u64, String>,
    usage: Option<Usage>,
    stop_reason: Option<StopReason>,
    /// True once the closing events have been produced.
    finished: bool,
}

impl Translate for OpenAiStream {
    fn on_event(&mut self, event: SseEvent) -> Vec<ModelEvent> {
        if event.data.trim() == "[DONE]" {
            return self.finish();
        }
        // A chunk that is not JSON is treated like an unknown one.
        let Ok(chunk) = serde_json::from_str::<Value>(&event.data) else {
            return Vec::new();
        };
        if let Some(error) = chunk.get("error").filter(|error| !error.is_null()) {
            let message = error["message"].as_str().unwrap_or("no details were given");
            return vec![ModelEvent::Error(ProviderError::fatal(format!(
                "The model server reported an error: {message}"
            )))];
        }
        if let Some(usage) = chunk.get("usage").filter(|usage| usage.is_object()) {
            self.usage = Some(Usage {
                input_tokens: usage["prompt_tokens"].as_u64().unwrap_or(0),
                output_tokens: usage["completion_tokens"].as_u64().unwrap_or(0),
            });
        }

        // The last chunk, the one with the token counts, has no choices.
        let choice = &chunk["choices"][0];
        let delta = &choice["delta"];
        let mut events = Vec::new();
        if let Some(text) = delta["content"].as_str().filter(|text| !text.is_empty()) {
            events.push(ModelEvent::TextDelta(text.to_string()));
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            let index = call["index"].as_u64().unwrap_or(0);
            let function = &call["function"];
            // The first piece of a call names it. Some servers leave the id
            // out, so one is made up.
            let id = match self.calls.entry(index) {
                Entry::Occupied(known) => known.get().clone(),
                Entry::Vacant(new) => {
                    let id = match call["id"].as_str() {
                        Some(id) if !id.is_empty() => id.to_string(),
                        _ => format!("call_{index}"),
                    };
                    events.push(ModelEvent::ToolUseStart {
                        id: id.clone(),
                        name: function["name"].as_str().unwrap_or_default().to_string(),
                    });
                    new.insert(id).clone()
                }
            };
            let arguments = function["arguments"].as_str().unwrap_or_default();
            if !arguments.is_empty() {
                events.push(ModelEvent::ToolInputDelta {
                    id,
                    json: arguments.to_string(),
                });
            }
        }
        match choice["finish_reason"].as_str() {
            Some("tool_calls" | "function_call") => self.stop_reason = Some(StopReason::ToolUse),
            Some("length") => self.stop_reason = Some(StopReason::MaxTokens),
            Some("content_filter") => self.stop_reason = Some(StopReason::Refusal),
            // `stop`, and any reason added later.
            Some(_) => self.stop_reason = Some(StopReason::EndTurn),
            None => {}
        }
        events
    }

    fn on_end(&mut self) -> Vec<ModelEvent> {
        if self.finished {
            return Vec::new();
        }
        // Some servers close the stream without the `[DONE]` line. If the
        // model had already said why it stopped, the reply is complete.
        if self.stop_reason.is_some() {
            return self.finish();
        }
        vec![ModelEvent::Error(ProviderError::transient(
            "The reply from the model server was cut off before it was complete.",
        ))]
    }
}

impl OpenAiStream {
    /// The closing events of a reply: every tool call ends, then the token
    /// counts if there are any, then the stop.
    fn finish(&mut self) -> Vec<ModelEvent> {
        self.finished = true;
        let mut events: Vec<ModelEvent> = self
            .calls
            .values()
            .map(|id| ModelEvent::ToolUseEnd { id: id.clone() })
            .collect();
        events.extend(self.usage.map(ModelEvent::Usage));
        // A server that ends with `[DONE]` and no reason gets the benefit
        // of the doubt, unless it made tool calls.
        let fallback = if self.calls.is_empty() {
            StopReason::EndTurn
        } else {
            StopReason::ToolUse
        };
        events.push(ModelEvent::Stop(self.stop_reason.unwrap_or(fallback)));
        events
    }
}

#[cfg(test)]
mod tests {
    use tack_core::model::{ModelSettings, ToolDefinition};

    use super::*;

    #[test]
    fn builds_the_documented_request() {
        let request = ModelRequest {
            system: "Be brief.".to_string(),
            messages: vec![
                Message::user_text("Read a.txt"),
                Message {
                    role: Role::Assistant,
                    content: vec![
                        ContentBlock::Opaque {
                            provider: "anthropic".to_string(),
                            data: json!({ "type": "thinking" }),
                        },
                        ContentBlock::Text {
                            text: "Reading.".to_string(),
                        },
                        ContentBlock::ToolUse {
                            id: "call_1".to_string(),
                            name: "read".to_string(),
                            input: json!({ "path": "a.txt" }),
                        },
                    ],
                },
                Message {
                    role: Role::User,
                    content: vec![
                        ContentBlock::ToolResult {
                            tool_use_id: "call_1".to_string(),
                            content: "hello".to_string(),
                            is_error: false,
                        },
                        ContentBlock::Text {
                            text: "Carry on.".to_string(),
                        },
                    ],
                },
            ],
            tools: vec![ToolDefinition {
                name: "read".to_string(),
                description: "Read a file.".to_string(),
                input_schema: json!({ "type": "object" }),
            }],
            settings: ModelSettings {
                model: "gpt-test".to_string(),
                max_output_tokens: 4096,
            },
        };

        assert_eq!(
            request_body(&request),
            json!({
                "model": "gpt-test",
                "max_completion_tokens": 4096,
                "stream": true,
                "stream_options": { "include_usage": true },
                "tools": [{
                    "type": "function",
                    "function": {
                        "name": "read",
                        "description": "Read a file.",
                        "parameters": { "type": "object" },
                    },
                }],
                "messages": [
                    { "role": "system", "content": "Be brief." },
                    { "role": "user", "content": "Read a.txt" },
                    {
                        "role": "assistant",
                        "content": "Reading.",
                        "tool_calls": [{
                            "id": "call_1",
                            "type": "function",
                            "function": { "name": "read", "arguments": "{\"path\":\"a.txt\"}" },
                        }],
                    },
                    { "role": "tool", "tool_call_id": "call_1", "content": "hello" },
                    { "role": "user", "content": "Carry on." },
                ],
            })
        );
    }
}
