//! The `web_fetch` tool: fetch a web page and give the model its text.
//!
//! The page is fetched with the guarded client of [`crate::net`], which
//! refuses addresses inside the user's network unless the profile allows
//! them. HTML is turned into plain readable text, because raw HTML wastes the
//! model's context on markup.

use std::time::Duration;

use reqwest::Url;
use reqwest::header::CONTENT_TYPE;
use serde::Deserialize;
use serde_json::{Value, json};

use super::parse_input;
use crate::net;
use crate::tool::{BoxFuture, Tool, ToolContext, ToolOutput};

/// The longest a fetch may take, redirects included.
const TIMEOUT: Duration = Duration::from_secs(30);
/// At most this much of a response body is read.
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
/// The line width HTML is laid out to.
const TEXT_WIDTH: usize = 100;

#[derive(Deserialize)]
struct Input {
    url: String,
}

/// The `web_fetch` tool.
pub struct WebFetchTool {
    /// Whether loopback, private, and link-local addresses may be fetched.
    allow_private: bool,
}

impl WebFetchTool {
    /// The tool, set up from the profile's `web.allow_private_addresses`.
    pub fn new(allow_private: bool) -> Self {
        Self { allow_private }
    }
}

impl Tool for WebFetchTool {
    fn name(&self) -> &str {
        "web_fetch"
    }

    fn description(&self) -> &str {
        "Fetch a web page by URL (http or https) and return its content as text. HTML is \
         converted to readable text. Use it to read documentation or a page the user named. \
         Addresses inside the local network are refused."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "The full URL, starting with http:// or https://."
                }
            },
            "required": ["url"],
            "additionalProperties": false
        })
    }

    fn run<'a>(&'a self, input: Value, _context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move { self.fetch(input).await.into() })
    }
}

impl WebFetchTool {
    async fn fetch(&self, input: Value) -> Result<String, String> {
        let Input { url } = parse_input(input)?;
        let cannot_fetch = |reason: String| format!("Cannot fetch `{url}`: {reason}.");

        let parsed = Url::parse(&url).map_err(|error| cannot_fetch(error.to_string()))?;
        net::check_url(&parsed, self.allow_private).map_err(cannot_fetch)?;
        let client = net::guarded_client(self.allow_private, TIMEOUT)
            .map_err(|error| cannot_fetch(net::error_chain(&error)))?;

        let mut response = client
            .get(parsed)
            .send()
            .await
            .map_err(|error| cannot_fetch(net::error_chain(&error)))?;
        let status = response.status();
        if !status.is_success() {
            return Err(cannot_fetch(format!("the server answered {status}")));
        }
        let final_url = response.url().to_string();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let is_html = content_type.contains("html");
        let is_text = content_type.is_empty()
            || content_type.starts_with("text/")
            || ["json", "xml", "javascript"]
                .iter()
                .any(|kind| content_type.contains(kind));
        if !is_html && !is_text {
            return Err(cannot_fetch(format!(
                "its content type is `{content_type}`, which is not text"
            )));
        }

        // Read in pieces, so an endless or huge response stops at the limit.
        let mut body = Vec::new();
        let mut truncated = false;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| cannot_fetch(net::error_chain(&error)))?
        {
            let room = MAX_BODY_BYTES - body.len();
            if chunk.len() > room {
                body.extend_from_slice(&chunk[..room]);
                truncated = true;
                break;
            }
            body.extend_from_slice(&chunk);
        }

        let text = if is_html {
            html2text::from_read(body.as_slice(), TEXT_WIDTH)
                .map_err(|error| cannot_fetch(format!("its HTML could not be read: {error}")))?
        } else {
            String::from_utf8_lossy(&body).into_owned()
        };
        let note = if truncated {
            format!("\n[the page was cut off after {MAX_BODY_BYTES} bytes]")
        } else {
            String::new()
        };
        Ok(format!("Content of {final_url}:\n\n{}{note}", text.trim()))
    }
}
