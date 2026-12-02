//! The Anthropic adapter: Claude models through the Messages API, streamed.
//!
//! **Unverified against the live API.** This adapter was written from
//! Anthropic's documentation and has only ever talked to a local mock
//! server. `DECISIONS.md` lists the documentation it follows and the date it
//! was read.
//!
//! It does two translations. Outgoing, [`request_body`] turns the core's
//! [`ModelRequest`] into the JSON the Messages API expects. Incoming,
//! [`AnthropicStream`] turns the API's stream events into the core's
//! [`ModelEvent`]s.
//!
//! One thing is worth knowing before reading on. Claude's replies can
//! contain blocks that are not text and not tool calls, most often a
//! `thinking` block: a record of the model's reasoning, carrying a
//! signature. The API wants those blocks back, unchanged, with the rest of
//! the conversation. The adapter does not interpret them. It hands each one
//! to the core as an opaque block and writes it back out as it came.

use std::collections::HashMap;

use reqwest::Client;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};
use serde_json::{Value, json};
use tack_core::message::{ContentBlock, Message, Role};
use tack_core::model::{
    ModelEvent, ModelRequest, ModelStream, Provider, ProviderError, StopReason, Usage,
};
use tokio::sync::mpsc;

use crate::http::{self, Call, Translate};
use crate::sse::SseEvent;

/// Where the API lives unless the profile says otherwise.
const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
/// The API version this adapter was written for.
const API_VERSION: &str = "2026-10-21";
/// The name opaque blocks from this provider are stored under.
const PROVIDER: &str = "anthropic";

/// A provider that calls Anthropic's Messages API.
pub struct AnthropicProvider {
    client: Client,
    base_url: String,
    api_key: String,
}

impl AnthropicProvider {
    /// A provider that sends requests to `base_url` (empty for Anthropic's
    /// own address) with `api_key`.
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

impl Provider for AnthropicProvider {
    fn stream(&self, request: ModelRequest) -> ModelStream {
        let (sender, receiver) = mpsc::channel(64);
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert("anthropic-version", HeaderValue::from_static(API_VERSION));
        let call = HeaderValue::from_str(&self.api_key).map(|mut key| {
            // Keeps the key out of anything that prints headers for debugging.
            key.set_sensitive(true);
            headers.insert("x-api-key", key);
            Call {
                provider: "Anthropic",
                slug: PROVIDER,
                secret: self.api_key.clone(),
                url: format!("{}/v1/messages", self.base_url),
                headers,
                body: request_body(&request),
            }
        });
        let client = self.client.clone();
        tokio::spawn(async move {
            match call {
                Ok(call) => http::stream(&client, call, AnthropicStream::default(), sender).await,
                Err(_) => {
                    let error = ProviderError::fatal(
                        "The Anthropic API key contains characters that cannot be sent in a \
                         header. Check the environment variable named by `model.api_key_env`.",
                    );
                    let _ = sender.send(ModelEvent::Error(error)).await;
                }
            }
        });
        receiver
    }
}

/// The JSON body of a Messages API request.
fn request_body(request: &ModelRequest) -> Value {
    let mut body = json!({
        "model": request.settings.model,
        "max_tokens": request.settings.max_output_tokens,
        "stream": true,
        "system": request.system,
        "messages": messages(&request.messages),
        // Lets the API reuse its work on the unchanged start of the
        // conversation from one request to the next.
        "cache_control": { "type": "ephemeral" },
    });
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "input_schema": tool.input_schema,
                })
            })
            .collect();
        body["tools"] = Value::Array(tools);
    }
    body
}

/// The conversation in the API's format.
///
/// The API wants the two roles to take turns, while the core may hold two
/// user messages in a row (tool results, then a message from an `on_finish`
/// hook). Neighbouring messages of one role are therefore joined into one.
fn messages(messages: &[Message]) -> Vec<Value> {
    let mut out: Vec<(Role, Vec<Value>)> = Vec::new();
    for message in messages {
        let blocks: Vec<Value> = message.content.iter().filter_map(block).collect();
        if blocks.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some((role, content)) if *role == message.role => content.extend(blocks),
            _ => out.push((message.role, blocks)),
        }
    }
    out.into_iter()
        .map(|(role, content)| {
            let role = match role {
                Role::User => "user",
                Role::Assistant => "assistant",
            };
            json!({ "role": role, "content": content })
        })
        .collect()
}

/// One block in the API's format. `None` for a block another provider left.
fn block(block: &ContentBlock) -> Option<Value> {
    Some(match block {
        ContentBlock::Text { text } => json!({ "type": "text", "text": text }),
        ContentBlock::ToolUse { id, name, input } => {
            json!({ "type": "tool_use", "id": id, "name": name, "input": input })
        }
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => json!({
            "type": "tool_result",
            "tool_use_id": tool_use_id,
            "content": content,
            "is_error": is_error,
        }),
        ContentBlock::Opaque { provider, data } if provider == PROVIDER => data.clone(),
        ContentBlock::Opaque { .. } => return None,
    })
}

/// A content block of a reply while its pieces are arriving.
enum Open {
    Text,
    ToolUse {
        id: String,
    },
    /// Any other kind of block, kept as the API sent it.
    Opaque(Value),
}

/// The state of one reply's stream.
#[derive(Default)]
struct AnthropicStream {
    /// Blocks that have started and not yet stopped, by their index.
    open: HashMap<u64, Open>,
    usage: Usage,
    stop_reason: Option<StopReason>,
    /// True once `message_stop` has arrived.
    finished: bool,
}

impl Translate for AnthropicStream {
    fn on_event(&mut self, event: SseEvent) -> Vec<ModelEvent> {
        // An event that is not JSON is treated like an unknown event.
        let Ok(data) = serde_json::from_str::<Value>(&event.data) else {
            return Vec::new();
        };
        let index = data["index"].as_u64().unwrap_or(0);
        match data["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.count(&data["message"]["usage"]);
                Vec::new()
            }
            "content_block_start" => self.block_started(index, &data["content_block"]),
            "content_block_delta" => self.block_delta(index, &data["delta"]),
            "content_block_stop" => match self.open.remove(&index) {
                Some(Open::ToolUse { id }) => vec![ModelEvent::ToolUseEnd { id }],
                Some(Open::Opaque(data)) => vec![ModelEvent::Opaque {
                    provider: PROVIDER.to_string(),
                    data,
                }],
                Some(Open::Text) | None => Vec::new(),
            },
            "message_delta" => {
                self.count(&data["usage"]);
                self.stop_reason = match data["delta"]["stop_reason"].as_str() {
                    Some("tool_use") => Some(StopReason::ToolUse),
                    Some("max_tokens") => Some(StopReason::MaxTokens),
                    Some("refusal") => Some(StopReason::Refusal),
                    // `end_turn`, `stop_sequence`, `pause_turn`, and any
                    // reason added later: the model has stopped writing.
                    Some(_) => Some(StopReason::EndTurn),
                    None => self.stop_reason,
                };
                Vec::new()
            }
            "message_stop" => {
                self.finished = true;
                vec![
                    ModelEvent::Usage(self.usage),
                    ModelEvent::Stop(self.stop_reason.unwrap_or(StopReason::EndTurn)),
                ]
            }
            "error" => {
                let kind = data["error"]["type"].as_str().unwrap_or("error");
                let message = data["error"]["message"].as_str().unwrap_or_default();
                vec![ModelEvent::Error(ProviderError {
                    message: format!("Anthropic reported an error ({kind}): {message}"),
                    transient: matches!(
                        kind,
                        "overloaded_error" | "api_error" | "rate_limit_error" | "timeout_error"
                    ),
                    retry_after: None,
                })]
            }
            // `ping`, and event types added after this was written. The
            // API's documentation asks that unknown ones be ignored.
            _ => Vec::new(),
        }
    }

    fn on_end(&mut self) -> Vec<ModelEvent> {
        if self.finished {
            return Vec::new();
        }
        vec![ModelEvent::Error(ProviderError::transient(
            "The reply from Anthropic was cut off before it was complete.",
        ))]
    }
}

impl AnthropicStream {
    /// Takes the token counts from a `usage` object. The counts are running
    /// totals, so the latest value of each replaces the one before.
    fn count(&mut self, usage: &Value) {
        let number = |field: &str| usage[field].as_u64();
        if let Some(input) = number("input_tokens") {
            // Tokens read from or written to the cache are input too, and
            // are reported separately.
            self.usage.input_tokens = input
                + number("cache_creation_input_tokens").unwrap_or(0)
                + number("cache_read_input_tokens").unwrap_or(0);
        }
        if let Some(output) = number("output_tokens") {
            self.usage.output_tokens = output;
        }
    }

    fn block_started(&mut self, index: u64, block: &Value) -> Vec<ModelEvent> {
        match block["type"].as_str() {
            Some("text") => {
                self.open.insert(index, Open::Text);
                Vec::new()
            }
            Some("tool_use") => {
                let id = block["id"].as_str().unwrap_or_default().to_string();
                let name = block["name"].as_str().unwrap_or_default().to_string();
                self.open.insert(index, Open::ToolUse { id: id.clone() });
                vec![ModelEvent::ToolUseStart { id, name }]
            }
            _ => {
                self.open.insert(index, Open::Opaque(block.clone()));
                Vec::new()
            }
        }
    }

    fn block_delta(&mut self, index: u64, delta: &Value) -> Vec<ModelEvent> {
        let text = |field: &str| delta[field].as_str().unwrap_or_default();
        match (self.open.get_mut(&index), delta["type"].as_str()) {
            (Some(Open::Text), Some("text_delta")) => {
                vec![ModelEvent::TextDelta(text("text").to_string())]
            }
            (Some(Open::ToolUse { id }), Some("input_json_delta")) => {
                vec![ModelEvent::ToolInputDelta {
                    id: id.clone(),
                    json: text("partial_json").to_string(),
                }]
            }
            // A thinking block arrives as text pieces and then a signature.
            // Both go back into the block, so it can be returned whole.
            (Some(Open::Opaque(block)), Some("thinking_delta")) => {
                let so_far = block["thinking"].as_str().unwrap_or_default();
                block["thinking"] = Value::String(format!("{so_far}{}", text("thinking")));
                Vec::new()
            }
            (Some(Open::Opaque(block)), Some("signature_delta")) => {
                block["signature"] = Value::String(text("signature").to_string());
                Vec::new()
            }
            // A delta of an unknown type, or for a block that never started.
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use tack_core::model::{ModelSettings, ToolDefinition};

    use super::*;

    #[test]
    fn builds_the_documented_request() {
        let opaque = |provider: &str| ContentBlock::Opaque {
            provider: provider.to_string(),
            data: json!({ "type": "thinking", "thinking": "", "signature": "sig" }),
        };
        let request = ModelRequest {
            system: "Be brief.".to_string(),
            messages: vec![
                Message::user_text("Read a.txt"),
                Message {
                    role: Role::Assistant,
                    content: vec![
                        opaque("anthropic"),
                        opaque("someone-else"),
                        ContentBlock::ToolUse {
                            id: "toolu_1".to_string(),
                            name: "read".to_string(),
                            input: json!({ "path": "a.txt" }),
                        },
                    ],
                },
                Message {
                    role: Role::User,
                    content: vec![ContentBlock::ToolResult {
                        tool_use_id: "toolu_1".to_string(),
                        content: "hello".to_string(),
                        is_error: false,
                    }],
                },
                // A second user message in a row, as an `on_finish` hook adds.
                Message::user_text("Carry on."),
            ],
            tools: vec![ToolDefinition {
                name: "read".to_string(),
                description: "Read a file.".to_string(),
                input_schema: json!({ "type": "object" }),
            }],
            settings: ModelSettings {
                model: "claude-opus-5-5".to_string(),
                max_output_tokens: 4096,
            },
        };

        assert_eq!(
            request_body(&request),
            json!({
                "model": "claude-opus-5-5",
                "max_tokens": 4096,
                "stream": true,
                "system": "Be brief.",
                "cache_control": { "type": "ephemeral" },
                "tools": [{
                    "name": "read",
                    "description": "Read a file.",
                    "input_schema": { "type": "object" },
                }],
                "messages": [
                    { "role": "user", "content": [{ "type": "text", "text": "Read a.txt" }] },
                    { "role": "assistant", "content": [
                        // Its own opaque block goes back as it came. The
                        // other provider's is left out.
                        { "type": "thinking", "thinking": "", "signature": "sig" },
                        { "type": "tool_use", "id": "toolu_1", "name": "read", "input": { "path": "a.txt" } },
                    ] },
                    // The two user messages became one.
                    { "role": "user", "content": [
                        { "type": "tool_result", "tool_use_id": "toolu_1", "content": "hello", "is_error": false },
                        { "type": "text", "text": "Carry on." },
                    ] },
                ],
            })
        );
    }
}
