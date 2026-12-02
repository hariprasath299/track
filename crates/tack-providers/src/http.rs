//! What the two real providers have in common: sending a request, turning a
//! bad HTTP answer into an error, and reading an event stream.
//!
//! Each adapter supplies only what differs: the request it builds, and a
//! [`Translate`] that turns that provider's stream events into the core's
//! [`ModelEvent`]s.
//!
//! # Recording what a provider really sends
//!
//! The adapters were written from documentation. To find out what a real
//! service sends, set the environment variable `TACK_RECORD_STREAMS` to a
//! folder. Every response body is then also saved there, one file per
//! request, with the API key replaced by `[redacted]`. Those files can
//! replace the fixtures in `tack-testkit/fixtures/providers/`. Nothing is
//! recorded unless the variable is set.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::{Client, StatusCode};
use serde_json::Value;
use tack_core::model::{ModelEvent, ProviderError};
use tack_core::net::error_chain;
use tokio::sync::mpsc;

use crate::sse::{SseEvent, SseParser};

/// How long to wait for a connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// The environment variable that turns on recording of response bodies.
const RECORD_VARIABLE: &str = "TACK_RECORD_STREAMS";

/// How long a stream may stay silent before it is given up. Providers send
/// keep-alive events, so a silence this long means the connection is dead.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(300);

/// Turns one provider's stream events into model events.
pub(crate) trait Translate: Send {
    /// One event arrived.
    fn on_event(&mut self, event: SseEvent) -> Vec<ModelEvent>;

    /// The stream closed. Returns what is still owed: nothing if the reply
    /// had already finished, an error if it was cut off.
    fn on_end(&mut self) -> Vec<ModelEvent>;
}

/// One request to a provider.
pub(crate) struct Call {
    /// The provider's name, for error messages.
    pub provider: &'static str,
    /// A short name for files recorded from this provider.
    pub slug: &'static str,
    /// The API key, so that it can be removed from anything recorded.
    pub secret: String,
    /// Where to send it.
    pub url: String,
    /// The headers, including the one that carries the key.
    pub headers: HeaderMap,
    /// The JSON body.
    pub body: Value,
}

/// The HTTP client both adapters use.
pub(crate) fn client() -> reqwest::Result<Client> {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(SILENCE_TIMEOUT)
        .build()
}

/// Sends `call` and forwards the reply to `sender` as model events. Always
/// ends with a `Stop` or an `Error`, unless the receiver has gone away.
pub(crate) async fn stream(
    client: &Client,
    call: Call,
    mut translator: impl Translate,
    sender: mpsc::Sender<ModelEvent>,
) {
    let provider = call.provider;
    let fail = |error: ProviderError| ModelEvent::Error(error);
    let mut recording = Recording::start(call.slug, call.secret);

    let response = client
        .post(&call.url)
        .headers(call.headers)
        .body(call.body.to_string())
        .send()
        .await;
    let mut response = match response {
        Ok(response) => response,
        Err(error) => {
            // Could not connect, or the connection broke: worth another try.
            let message = format!(
                "Cannot reach {provider} at {}: {}.",
                call.url,
                error_chain(&error)
            );
            let _ = sender.send(fail(ProviderError::transient(message))).await;
            return;
        }
    };

    let status = response.status();
    if !status.is_success() {
        let retry_after = retry_after(response.headers());
        let body = response.text().await.unwrap_or_default();
        recording.status = Some(status.as_u16());
        recording.push(body.as_bytes());
        let error = error_for_status(provider, status, retry_after, &body);
        let _ = sender.send(fail(error)).await;
        return;
    }

    let mut parser = SseParser::new();
    loop {
        // Read the next piece of the body. `closed` is true once no more
        // can come: the server finished, or the connection broke.
        let (events, closed): (Vec<ModelEvent>, bool) = match response.chunk().await {
            Ok(Some(bytes)) => {
                recording.push(&bytes);
                let complete = parser.push(&bytes);
                let events = complete
                    .into_iter()
                    .flat_map(|event| translator.on_event(event))
                    .collect();
                (events, false)
            }
            Ok(None) => (translator.on_end(), true),
            Err(error) => {
                let message = format!(
                    "The connection to {provider} was lost part-way through the reply: {}.",
                    error_chain(&error)
                );
                (vec![fail(ProviderError::transient(message))], true)
            }
        };
        for event in events {
            let last = matches!(event, ModelEvent::Stop(_) | ModelEvent::Error(_));
            // A send fails when the agent has stopped listening.
            if sender.send(event).await.is_err() || last {
                return;
            }
        }
        if closed {
            return;
        }
    }
}

/// A response body being saved for later study. It is written when the
/// request is over, however it ended. If recording is off, this does nothing.
struct Recording {
    /// The folder to write into. `None` when recording is off.
    folder: Option<PathBuf>,
    slug: &'static str,
    /// The HTTP status, for an answer that was not a success.
    status: Option<u16>,
    secret: String,
    bytes: Vec<u8>,
}

impl Recording {
    fn start(slug: &'static str, secret: String) -> Self {
        Self {
            folder: std::env::var_os(RECORD_VARIABLE).map(PathBuf::from),
            slug,
            status: None,
            secret,
            bytes: Vec::new(),
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        if self.folder.is_some() {
            self.bytes.extend_from_slice(bytes);
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        /// Numbers the recordings of one process, so their names differ.
        static COUNTER: AtomicUsize = AtomicUsize::new(1);

        let Some(folder) = &self.folder else {
            return;
        };
        let mut text = String::from_utf8_lossy(&self.bytes).into_owned();
        if !self.secret.is_empty() {
            text = text.replace(&self.secret, "[redacted]");
        }
        let number = COUNTER.fetch_add(1, Ordering::SeqCst);
        let time = tack_core::time::compact(tack_core::time::now());
        let name = match self.status {
            Some(status) => format!("{}-{time}-{number}-status-{status}.txt", self.slug),
            None => format!("{}-{time}-{number}.sse", self.slug),
        };
        // Recording is a convenience for whoever asked for it. If the folder
        // cannot be written, the model call must not fail because of that.
        let _ = std::fs::create_dir_all(folder);
        let _ = std::fs::write(folder.join(name), text);
    }
}

/// The wait a `Retry-After` header asks for, when it gives seconds.
fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds: f64 = headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    (seconds.is_finite() && seconds >= 0.0).then(|| Duration::from_secs_f64(seconds))
}

/// The error for an HTTP answer that is not a success.
fn error_for_status(
    provider: &str,
    status: StatusCode,
    retry_after: Option<Duration>,
    body: &str,
) -> ProviderError {
    // Both providers answer errors with {"error": {"message": "..."}}.
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|json| json["error"]["message"].as_str().map(String::from))
        .unwrap_or_else(|| body.chars().take(300).collect());
    let hint = match status.as_u16() {
        401 | 403 => " Check the API key in the environment variable named by `model.api_key_env`.",
        404 => " Check `model.model` and `model.base_url` in the profile.",
        _ => "",
    };
    ProviderError {
        message: format!("{provider} answered {}: {detail}{hint}", status.as_u16()),
        // Too many requests, a timeout, a conflict, or the service itself
        // failing: the same request may succeed later. Anything else in the
        // 400s is a problem with the request and will fail again.
        transient: matches!(status.as_u16(), 408 | 409 | 429 | 500..=599),
        retry_after,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_http_errors() {
        let error = |status: u16, body: &str| {
            error_for_status("Example", StatusCode::from_u16(status).unwrap(), None, body)
        };

        let busy = error(
            529,
            r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        );
        assert!(busy.transient);
        assert_eq!(busy.message, "Example answered 529: Overloaded");

        let limited = error(429, r#"{"error":{"message":"Slow down"}}"#);
        assert!(limited.transient);

        let bad_key = error(401, r#"{"error":{"message":"invalid x-api-key"}}"#);
        assert!(!bad_key.transient);
        assert!(bad_key.message.contains("invalid x-api-key"));
        assert!(bad_key.message.contains("model.api_key_env"));

        // Not JSON: the start of the body is shown.
        let gateway = error(502, "<html>Bad Gateway</html>");
        assert!(gateway.transient);
        assert!(gateway.message.contains("<html>Bad Gateway</html>"));

        let bad_request = error(400, r#"{"error":{"message":"max_tokens: required"}}"#);
        assert!(!bad_request.transient);
    }

    #[test]
    fn reads_retry_after_in_seconds() {
        let headers = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(RETRY_AFTER, value.parse().unwrap());
            headers
        };
        assert_eq!(retry_after(&headers("7")), Some(Duration::from_secs(7)));
        assert_eq!(
            retry_after(&headers("1.5")),
            Some(Duration::from_millis(1500))
        );
        // A date, which the header also allows, is not understood.
        assert_eq!(retry_after(&headers("Wed, 21 Oct 2026 07:28:00 GMT")), None);
        assert_eq!(retry_after(&HeaderMap::new()), None);
    }
}
