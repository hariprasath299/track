//! Proves that an API key never appears in a transcript, a log, or an error
//! message, by running the real `tack` binary with a real provider adapter
//! against the mock server.
//!
//! The run is arranged so that the key has every chance to leak:
//!
//! 1. the model reads a `.env` file that holds the key, so the key is in a
//!    tool result;
//! 2. the model asks the shell to print the environment variable itself;
//! 3. the server then answers with an error that quotes the key back;
//! 4. recording of response bodies is switched on, so that answer is saved.

mod common;

use common::{Sandbox, stderr, stdout};
use tack_testkit::mock_http::{MockServer, Route};

const KEY: &str = "sk-test-SECRET-0123456789abcdef";
const VARIABLE: &str = "TACK_TEST_API_KEY";

/// One stream event in Anthropic's format.
fn event(name: &str, data: &str) -> String {
    format!("event: {name}\ndata: {data}\n\n")
}

/// A reply in which the model asks for two tools.
fn tool_calls_reply() -> String {
    // The command prints the variable in both PowerShell and POSIX syntax,
    // so one of the two would show the key in whichever shell runs it.
    let command = format!("echo $env:{VARIABLE} ${VARIABLE}");
    let shell_input = serde_json::to_string(&serde_json::json!({ "command": command })).unwrap();
    let shell_delta = serde_json::json!({
        "type": "content_block_delta",
        "index": 1,
        "delta": { "type": "input_json_delta", "partial_json": shell_input },
    });
    [
        event("message_start", r#"{"type":"message_start","message":{"usage":{"input_tokens":10,"output_tokens":1}}}"#),
        event("content_block_start", r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"read","input":{}}}"#),
        event("content_block_delta", r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\": \".env\"}"}}"#),
        event("content_block_stop", r#"{"type":"content_block_stop","index":0}"#),
        event("content_block_start", r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_2","name":"shell","input":{}}}"#),
        event("content_block_delta", &shell_delta.to_string()),
        event("content_block_stop", r#"{"type":"content_block_stop","index":1}"#),
        event("message_delta", r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":20}}"#),
        event("message_stop", r#"{"type":"message_stop"}"#),
    ]
    .concat()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_api_key_never_reaches_a_transcript_a_log_or_an_error_message() {
    let server = MockServer::start(vec![
        Route::new("POST", "/v1/messages", "text/event-stream", &tool_calls_reply()),
        // The second request is refused, and the refusal quotes the key.
        Route::new(
            "POST",
            "/v1/messages",
            "application/json",
            &format!(r#"{{"type":"error","error":{{"type":"authentication_error","message":"invalid x-api-key: {KEY}"}}}}"#),
        )
        .with_status(401),
    ])
    .await
    .unwrap();

    let sandbox = Sandbox::new();
    let recordings = sandbox.data.path().join("recorded");
    let recordings_text = recordings.to_string_lossy().into_owned();
    sandbox.write(".env", &format!("API_KEY={KEY}\n"));
    sandbox.write(
        ".tack/profiles/default.toml",
        &format!(
            "[model]\nprovider = \"anthropic\"\nmodel = \"test-model\"\nbase_url = \"{}\"\napi_key_env = \"{VARIABLE}\"\n\n[permissions]\ndefault = \"allow\"\n",
            server.url()
        ),
    );

    // The binary blocks while it runs, so it gets a thread of its own and
    // the mock server keeps answering.
    let output = tokio::task::spawn_blocking(move || {
        let output = sandbox.tack_with_env(
            // Trusted, so that the project's "allow everything" is in
            // force and the shell command really runs.
            &[
                "run",
                "Show me the key",
                "--output",
                "stream-json",
                "--trust-project",
            ],
            &[(VARIABLE, KEY), ("TACK_RECORD_STREAMS", &recordings_text)],
        );
        (output, sandbox)
    })
    .await
    .unwrap();
    let (output, sandbox) = output;

    // The run happened as arranged: two requests, the second refused.
    assert_eq!(output.status.code(), Some(1), "stderr: {}", stderr(&output));
    let received = server.received();
    assert_eq!(received.len(), 2, "requests received by the server");
    // The key was used where it belongs: in the header of each request.
    assert_eq!(received[0].header("x-api-key"), Some(KEY));
    assert_eq!(received[1].header("x-api-key"), Some(KEY));

    // The model was not shown the key: the tool results sent back in the
    // second request have it replaced, and the shell did not have it at all.
    assert!(!received[1].body.contains(KEY), "{}", received[1].body);
    assert!(
        received[1].body.contains("API_KEY=[redacted]"),
        "{}",
        received[1].body
    );

    // Everything tack printed. In this output mode stdout is every event,
    // including tool results and the final error message.
    let printed = stdout(&output);
    assert!(printed.contains("\"type\":\"run_finished\""), "{printed}");
    assert!(
        printed.contains("invalid x-api-key: [redacted]"),
        "{printed}"
    );
    assert!(!printed.contains(KEY), "{printed}");
    assert!(!stderr(&output).contains(KEY));

    // Everything tack wrote: the session transcript and the metrics log.
    let mut files = Vec::new();
    collect_files(sandbox.data.path(), &mut files);
    assert!(
        files.iter().any(|(path, _)| path.ends_with(".jsonl")),
        "{files:?}"
    );
    for (path, content) in &files {
        assert!(!content.contains(KEY), "the key is in {path}");
    }
    // Both response bodies were recorded: the stream, and the refusal that
    // quoted the key, with the key taken out.
    let recorded: Vec<&(String, String)> = files
        .iter()
        .filter(|(path, _)| path.contains("recorded"))
        .collect();
    assert_eq!(recorded.len(), 2, "{recorded:?}");
    assert!(
        recorded
            .iter()
            .any(|(path, content)| { path.ends_with(".sse") && content.contains("message_start") })
    );
    assert!(recorded.iter().any(|(path, content)| {
        path.ends_with("status-401.txt") && content.contains("invalid x-api-key: [redacted]")
    }));

    let transcript: String = files
        .iter()
        .filter(|(path, _)| path.contains("sessions"))
        .map(|(_, content)| content.as_str())
        .collect();
    assert!(transcript.contains("API_KEY=[redacted]"), "{transcript}");
}

/// Every file under `folder`, with its content.
fn collect_files(folder: &std::path::Path, files: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_files(&path, files);
        } else {
            let content = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            files.push((path.display().to_string(), content));
        }
    }
}

#[test]
fn a_missing_key_variable_is_a_clear_error() {
    let sandbox = Sandbox::new();
    sandbox.write(
        ".tack/profiles/default.toml",
        "[model]\nprovider = \"anthropic\"\nmodel = \"test-model\"\napi_key_env = \"TACK_TEST_KEY_THAT_IS_NOT_SET\"\n",
    );
    let output = sandbox.tack(&["run", "hello"]);
    assert_eq!(output.status.code(), Some(1));
    let message = stderr(&output);
    assert!(
        message.contains("the environment variable `TACK_TEST_KEY_THAT_IS_NOT_SET` is not set"),
        "{message}"
    );
}
