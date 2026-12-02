//! Tests the Anthropic and OpenAI-compatible adapters against the mock
//! server, with the fixtures in `fixtures/providers/`.
//!
//! The fixtures were written from the providers' documentation, not recorded
//! from the real services. These tests prove that the adapters handle what
//! the documentation describes. They cannot prove that the services behave
//! as documented.
//!
//! Each case of section 5.13 of `MASTER-PROMPT.md` is one test, run for both
//! adapters.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tack_core::agent::Agent;
use tack_core::cancel::CancelToken;
use tack_core::event::Outcome;
use tack_core::message::Message;
use tack_core::model::{
    ModelEvent, ModelRequest, ModelSettings, Provider, ProviderError, StopReason, ToolDefinition,
    Usage,
};
use tack_core::profile::Profile;
use tack_core::workspace::Workspace;
use tack_providers::anthropic::AnthropicProvider;
use tack_providers::openai::OpenAiProvider;
use tack_testkit::Recorder;
use tack_testkit::mock_http::{MockServer, Route};

const KEY: &str = "test-key-0123456789";

/// One of the two adapters, and what differs between them in these tests.
#[derive(Clone, Copy)]
struct Adapter {
    /// The folder of its fixtures.
    name: &'static str,
    /// The path it posts to.
    path: &'static str,
    /// The ids its fixtures give to tool calls.
    tool_ids: [&'static str; 3],
}

const ANTHROPIC: Adapter = Adapter {
    name: "anthropic",
    path: "/v1/messages",
    tool_ids: ["toolu_01A", "toolu_01B", "toolu_01C"],
};
const OPENAI: Adapter = Adapter {
    name: "openai",
    path: "/chat/completions",
    tool_ids: ["call_abc", "call_b", "call_c"],
};
const BOTH: [Adapter; 2] = [ANTHROPIC, OPENAI];

impl Adapter {
    fn provider(self, base_url: &str) -> Box<dyn Provider> {
        match self.name {
            "anthropic" => Box::new(AnthropicProvider::new(base_url, KEY.to_string()).unwrap()),
            _ => Box::new(OpenAiProvider::new(base_url, KEY.to_string()).unwrap()),
        }
    }

    fn fixture(self, file: &str) -> String {
        let path: PathBuf = [
            env!("CARGO_MANIFEST_DIR"),
            "fixtures",
            "providers",
            self.name,
            file,
        ]
        .iter()
        .collect();
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
    }

    /// A route that answers this adapter's request with a stream.
    fn stream(self, file: &str) -> Route {
        Route::new("POST", self.path, "text/event-stream", &self.fixture(file))
    }

    /// A route that answers with an error status and a JSON body.
    fn error(self, status: u16, file: &str) -> Route {
        Route::new("POST", self.path, "application/json", &self.fixture(file)).with_status(status)
    }

    /// Sends one request to a server with these routes, and returns the
    /// reply in summary together with the server.
    async fn reply(self, routes: Vec<Route>) -> (Vec<Part>, MockServer) {
        let server = MockServer::start(routes).await.unwrap();
        let mut stream = self.provider(&server.url()).stream(request());
        let mut events = Vec::new();
        while let Some(event) = stream.recv().await {
            events.push(event);
        }
        (summarise(events), server)
    }
}

fn request() -> ModelRequest {
    ModelRequest {
        system: "Be brief.".to_string(),
        messages: vec![Message::user_text("Hello")],
        tools: vec![ToolDefinition {
            name: "read".to_string(),
            description: "Read a file.".to_string(),
            input_schema: json!({ "type": "object", "properties": { "path": { "type": "string" } } }),
        }],
        settings: ModelSettings {
            model: "test-model".to_string(),
            max_output_tokens: 1024,
        },
    }
}

/// A reply in summary: what arrived, in order, with the pieces joined. How a
/// provider happens to split text and tool input into pieces is its own
/// business, so the tests compare the joined result.
#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    /// A tool call: id, name, and the input as the JSON text that arrived.
    Tool(String, String, String),
    Opaque(Value),
    Usage(u64, u64),
    Stop(StopReason),
    Error(ProviderError),
}

fn summarise(events: Vec<ModelEvent>) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut ended = Vec::new();
    for event in events {
        match event {
            ModelEvent::TextDelta(text) => match parts.last_mut() {
                Some(Part::Text(so_far)) => so_far.push_str(&text),
                _ => parts.push(Part::Text(text)),
            },
            ModelEvent::ToolUseStart { id, name } => {
                parts.push(Part::Tool(id, name, String::new()));
            }
            ModelEvent::ToolInputDelta { id, json } => {
                let call = parts.iter_mut().find_map(|part| match part {
                    Part::Tool(call_id, _, input) if *call_id == id => Some(input),
                    _ => None,
                });
                call.expect("input for a tool call that never started")
                    .push_str(&json);
            }
            ModelEvent::ToolUseEnd { id } => ended.push(id),
            ModelEvent::Opaque { data, .. } => parts.push(Part::Opaque(data)),
            ModelEvent::Usage(Usage {
                input_tokens,
                output_tokens,
            }) => parts.push(Part::Usage(input_tokens, output_tokens)),
            ModelEvent::Stop(reason) => parts.push(Part::Stop(reason)),
            ModelEvent::Error(error) => parts.push(Part::Error(error)),
        }
    }
    // Every tool call that started was also declared complete.
    let started: Vec<&String> = parts
        .iter()
        .filter_map(|part| match part {
            Part::Tool(id, ..) => Some(id),
            _ => None,
        })
        .collect();
    if parts.iter().any(|part| matches!(part, Part::Stop(_))) {
        assert_eq!(started.len(), ended.len(), "tool calls started and ended");
    }
    parts
}

fn tool(id: &str, name: &str, input: &str) -> Part {
    Part::Tool(id.to_string(), name.to_string(), input.to_string())
}

#[tokio::test]
async fn a_normal_text_reply() {
    for adapter in BOTH {
        let (parts, server) = adapter.reply(vec![adapter.stream("text.sse")]).await;
        assert_eq!(
            parts,
            [
                Part::Text("Hello, world.".to_string()),
                Part::Usage(25, 12),
                Part::Stop(StopReason::EndTurn),
            ],
            "{}",
            adapter.name
        );

        // The request is the one the documentation asks for.
        let received = server.received();
        assert_eq!(received.len(), 1);
        let sent = &received[0];
        assert_eq!(
            (sent.method.as_str(), sent.target.as_str()),
            ("POST", adapter.path)
        );
        assert_eq!(sent.header("content-type"), Some("application/json"));
        let body: Value = serde_json::from_str(&sent.body).unwrap();
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["stream"], true);
        if adapter.name == "anthropic" {
            assert_eq!(sent.header("x-api-key"), Some(KEY));
            assert_eq!(sent.header("anthropic-version"), Some("2026-10-21"));
            assert_eq!(body["max_tokens"], 1024);
            assert_eq!(body["system"], "Be brief.");
            assert_eq!(body["tools"][0]["name"], "read");
        } else {
            assert_eq!(
                sent.header("authorization"),
                Some("Bearer test-key-0123456789")
            );
            assert_eq!(body["max_completion_tokens"], 1024);
            assert_eq!(
                body["messages"][0],
                json!({ "role": "system", "content": "Be brief." })
            );
            assert_eq!(body["tools"][0]["function"]["name"], "read");
        }
    }
}

#[tokio::test]
async fn one_tool_call() {
    for adapter in BOTH {
        let (parts, _server) = adapter
            .reply(vec![adapter.stream("one-tool-call.sse")])
            .await;
        assert_eq!(
            parts,
            [
                Part::Text("Let me look.".to_string()),
                tool(adapter.tool_ids[0], "read", r#"{"path": "notes.txt"}"#),
                Part::Usage(472, 89),
                Part::Stop(StopReason::ToolUse),
            ],
            "{}",
            adapter.name
        );
    }
}

#[tokio::test]
async fn several_tool_calls_in_one_reply() {
    for adapter in BOTH {
        let (parts, _server) = adapter
            .reply(vec![adapter.stream("several-tool-calls.sse")])
            .await;
        // In the order the model started them, each with its own input,
        // although the OpenAI fixture sends their pieces interleaved.
        let first_id = if adapter.name == "anthropic" {
            "toolu_01A"
        } else {
            "call_a"
        };
        assert_eq!(
            parts,
            [
                tool(first_id, "read", r#"{"path": "a.txt"}"#),
                tool(adapter.tool_ids[1], "read", r#"{"path": "b.txt"}"#),
                tool(adapter.tool_ids[2], "glob", r#"{"pattern": "*.rs"}"#),
                Part::Usage(500, 140),
                Part::Stop(StopReason::ToolUse),
            ],
            "{}",
            adapter.name
        );
    }
}

#[tokio::test]
async fn tool_arguments_that_are_not_valid_json() {
    for adapter in BOTH {
        // The adapter passes on what arrived. Judging it is the core's job.
        let (parts, _server) = adapter
            .reply(vec![adapter.stream("invalid-json-arguments.sse")])
            .await;
        assert_eq!(
            parts,
            [
                tool(adapter.tool_ids[0], "read", r#"{"path": "notes.txt"#),
                Part::Usage(472, 60),
                Part::Stop(StopReason::ToolUse),
            ],
            "{}",
            adapter.name
        );

        // And the core, given that reply by a real adapter, tells the model
        // and carries on: the second request holds the error result.
        let server = MockServer::start(vec![
            adapter.stream("invalid-json-arguments.sse"),
            adapter.stream("text.sse"),
        ])
        .await
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut agent = Agent::new(
            adapter.provider(&server.url()),
            Profile::default(),
            Workspace::new(dir.path()).unwrap(),
            "test".to_string(),
        )
        .unwrap();
        let mut recorder = Recorder::default();
        let outcome = agent
            .run("Read the notes", &mut recorder, &CancelToken::new())
            .await;
        assert_eq!(outcome, Outcome::Finished, "{}", adapter.name);
        let received = server.received();
        assert_eq!(received.len(), 2);
        assert!(
            received[1].body.contains("was not valid JSON"),
            "{}: {}",
            adapter.name,
            received[1].body
        );
    }
}

#[tokio::test]
async fn a_stream_cut_off_mid_event() {
    for adapter in BOTH {
        // Everything up to the middle of the event that carries "world.".
        let whole = adapter.fixture("text.sse");
        let cut = whole.find("world.").unwrap();
        let route = adapter.stream("text.sse").cut_off_after(cut);
        let (parts, _server) = adapter.reply(vec![route]).await;

        // What arrived whole is passed on, then a temporary error.
        assert_eq!(parts.len(), 2, "{}: {parts:?}", adapter.name);
        assert_eq!(parts[0], Part::Text("Hello, ".to_string()));
        match &parts[1] {
            Part::Error(error) => {
                assert!(error.transient, "{}: {error:?}", adapter.name);
                assert!(
                    error.message.contains("part-way through") || error.message.contains("cut off"),
                    "{}: {error:?}",
                    adapter.name
                );
            }
            other => panic!("{}: expected an error, got {other:?}", adapter.name),
        }
    }
}

#[tokio::test]
async fn an_unknown_event_type_is_ignored() {
    let (parts, _server) = ANTHROPIC
        .reply(vec![ANTHROPIC.stream("unknown-event.sse")])
        .await;
    assert_eq!(
        parts,
        [
            // The thinking block, put back together from its pieces, ready
            // to be sent back as it is.
            Part::Opaque(json!({
                "type": "thinking",
                "thinking": "The user said hello.",
                "signature": "EqQBCgIYAhIM",
            })),
            Part::Text("Hello.".to_string()),
            Part::Usage(25, 30),
            Part::Stop(StopReason::EndTurn),
        ]
    );

    let (parts, _server) = OPENAI.reply(vec![OPENAI.stream("unknown-event.sse")]).await;
    assert_eq!(
        parts,
        [
            Part::Text("Hello.".to_string()),
            Part::Usage(25, 30),
            Part::Stop(StopReason::EndTurn),
        ]
    );
}

#[tokio::test]
async fn a_rate_limit_response_with_a_retry_delay() {
    for adapter in BOTH {
        let route = adapter
            .error(429, "rate-limit.json")
            .with_header("Retry-After", "7");
        let (parts, _server) = adapter.reply(vec![route]).await;
        match &parts[..] {
            [Part::Error(error)] => {
                assert!(error.transient, "{}", adapter.name);
                assert_eq!(error.retry_after, Some(Duration::from_secs(7)));
                assert!(error.message.contains("429"), "{}", error.message);
                assert!(
                    error.message.to_lowercase().contains("rate limit"),
                    "{}",
                    error.message
                );
            }
            other => panic!("{}: expected one error, got {other:?}", adapter.name),
        }
    }
}

#[tokio::test]
async fn a_server_error() {
    for adapter in BOTH {
        let (parts, _server) = adapter
            .reply(vec![adapter.error(500, "server-error.json")])
            .await;
        match &parts[..] {
            [Part::Error(error)] => {
                assert!(error.transient, "{}", adapter.name);
                assert_eq!(error.retry_after, None);
                assert!(error.message.contains("500"), "{}", error.message);
            }
            other => panic!("{}: expected one error, got {other:?}", adapter.name),
        }
    }
}

#[tokio::test]
async fn a_stop_caused_by_the_output_token_limit() {
    for adapter in BOTH {
        let (parts, _server) = adapter.reply(vec![adapter.stream("max-tokens.sse")]).await;
        assert_eq!(
            parts,
            [
                Part::Text("This answer is longer than the lim".to_string()),
                Part::Usage(25, 8192),
                Part::Stop(StopReason::MaxTokens),
            ],
            "{}",
            adapter.name
        );
    }
}

// Beyond the nine cases.

#[tokio::test]
async fn a_rejected_key_is_a_lasting_error() {
    for adapter in BOTH {
        // A server rude enough to quote the key back.
        let body = format!(r#"{{"error": {{"message": "invalid key {KEY}"}}}}"#);
        let route = Route::new("POST", adapter.path, "application/json", &body).with_status(401);
        let (parts, _server) = adapter.reply(vec![route]).await;
        match &parts[..] {
            [Part::Error(error)] => {
                assert!(!error.transient, "{}", adapter.name);
                assert!(error.message.contains("401"));
                assert!(error.message.contains("model.api_key_env"));
                // The adapter reports what the server said. Removing the key
                // from it is the core's job, tested where the core is used.
            }
            other => panic!("{}: expected one error, got {other:?}", adapter.name),
        }
    }
}

#[tokio::test]
async fn anthropic_error_inside_a_stream_is_temporary() {
    let (parts, _server) = ANTHROPIC
        .reply(vec![ANTHROPIC.stream("overloaded-in-stream.sse")])
        .await;
    match &parts[..] {
        [Part::Error(error)] => {
            assert!(error.transient);
            assert!(
                error.message.contains("overloaded_error"),
                "{}",
                error.message
            );
        }
        other => panic!("expected one error, got {other:?}"),
    }
}

#[tokio::test]
async fn openai_stream_without_the_done_line_still_completes() {
    let (parts, _server) = OPENAI.reply(vec![OPENAI.stream("no-done-line.sse")]).await;
    assert_eq!(
        parts,
        [
            Part::Text("Hello.".to_string()),
            Part::Stop(StopReason::EndTurn)
        ]
    );
}

#[tokio::test]
async fn a_server_that_cannot_be_reached_is_a_temporary_error() {
    for adapter in BOTH {
        // A port nothing listens on.
        let mut stream = adapter.provider("http://127.0.0.1:9").stream(request());
        match stream.recv().await {
            Some(ModelEvent::Error(error)) => {
                assert!(error.transient, "{}", adapter.name);
                assert!(error.message.contains("Cannot reach"), "{}", error.message);
            }
            other => panic!("{}: expected an error, got {other:?}", adapter.name),
        }
    }
}
