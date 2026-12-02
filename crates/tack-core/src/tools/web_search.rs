//! The `web_search` tool: search the web through a search provider.
//!
//! What "search the web" means is supplied by a [`SearchProvider`]. Three
//! exist: none (the tool is then not offered at all), [`FakeSearch`] (fixed
//! results, for tests and for trying tack without an account), and
//! [`TavilySearch`], the one real adapter.
//!
//! **The Tavily adapter is unverified against the live API.** It was written
//! from Tavily's documentation and is tested only against a local mock
//! server. See `DECISIONS.md` for the documentation it follows.

use std::fmt::Write as _;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::parse_input;
use crate::net;
use crate::profile::WebSearchSection;
use crate::tool::{BoxFuture, Tool, ToolContext, ToolOutput};

/// How many results are asked for when the model does not say.
const DEFAULT_RESULTS: usize = 5;
/// The most results one search returns.
const MAX_RESULTS: usize = 10;
/// The longest a search may take.
const TIMEOUT: Duration = Duration::from_secs(30);
/// Where Tavily's API lives unless the profile says otherwise.
const TAVILY_URL: &str = "https://api.tavily.com";

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    /// The page's title.
    pub title: String,
    /// The page's address.
    pub url: String,
    /// A short extract of the page.
    pub snippet: String,
}

/// Something that can search the web.
pub trait SearchProvider: Send + Sync {
    /// Searches for `query` and returns at most `max_results` results. The
    /// error is a message for the model.
    fn search<'a>(
        &'a self,
        query: &'a str,
        max_results: usize,
    ) -> BoxFuture<'a, Result<Vec<SearchResult>, String>>;
}

/// The provider a profile's `[web.search]` table asks for. `None` for the
/// provider `none`, and for a name that is not known (profile validation
/// reports those).
pub fn provider_from(settings: &WebSearchSection) -> Option<Box<dyn SearchProvider>> {
    match settings.provider.as_str() {
        "fake" => Some(Box::new(FakeSearch)),
        "tavily" => {
            let base_url = if settings.base_url.is_empty() {
                TAVILY_URL
            } else {
                &settings.base_url
            };
            Some(Box::new(TavilySearch {
                base_url: base_url.trim_end_matches('/').to_string(),
                key: Key::Environment(settings.api_key_env.clone()),
            }))
        }
        _ => None,
    }
}

/// A provider that makes up its results. They name the query, so a test can
/// see that the query arrived.
#[derive(Debug)]
pub struct FakeSearch;

impl SearchProvider for FakeSearch {
    fn search<'a>(
        &'a self,
        query: &'a str,
        max_results: usize,
    ) -> BoxFuture<'a, Result<Vec<SearchResult>, String>> {
        Box::pin(async move {
            let results = (1..=3)
                .map(|number| SearchResult {
                    title: format!("Fake result {number} for \"{query}\""),
                    url: format!("https://example.com/result-{number}"),
                    snippet: format!("This is fake search result number {number}."),
                })
                .take(max_results)
                .collect();
            Ok(results)
        })
    }
}

/// Where an API key comes from.
#[derive(Debug)]
enum Key {
    /// Read from this environment variable when a search is made.
    Environment(String),
    /// Given directly. Used by tests, which cannot set environment variables.
    Given(String),
}

/// Tavily's search API (`POST /search`). Unverified against the live API.
#[derive(Debug)]
pub struct TavilySearch {
    base_url: String,
    key: Key,
}

impl TavilySearch {
    /// An adapter that talks to `base_url` with `api_key`.
    pub fn new(base_url: &str, api_key: &str) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            key: Key::Given(api_key.to_string()),
        }
    }
}

/// The parts of Tavily's response that tack uses.
#[derive(Deserialize)]
struct TavilyResponse {
    #[serde(default)]
    results: Vec<TavilyResult>,
}

#[derive(Deserialize)]
struct TavilyResult {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    content: String,
}

impl SearchProvider for TavilySearch {
    fn search<'a>(
        &'a self,
        query: &'a str,
        max_results: usize,
    ) -> BoxFuture<'a, Result<Vec<SearchResult>, String>> {
        Box::pin(async move {
            let key = match &self.key {
                Key::Given(key) => key.clone(),
                Key::Environment(variable) => std::env::var(variable).map_err(|_| {
                    format!(
                        "The search API key is missing: the environment variable `{variable}` \
                         is not set. Tell the user"
                    )
                })?,
            };
            let failed = |reason: String| format!("The search failed: {reason}");

            // This endpoint is the user's own choice, so the plain client is
            // used, not the guarded one.
            let client = reqwest::Client::builder()
                .timeout(TIMEOUT)
                .build()
                .map_err(|error| failed(net::error_chain(&error)))?;
            let body = json!({ "query": query, "max_results": max_results }).to_string();
            let response = client
                .post(format!("{}/search", self.base_url))
                .bearer_auth(key)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body)
                .send()
                .await
                .map_err(|error| failed(net::error_chain(&error)))?;

            let status = response.status();
            let text = response
                .text()
                .await
                .map_err(|error| failed(net::error_chain(&error)))?;
            if !status.is_success() {
                // Errors look like {"detail": {"error": "..."}}.
                let detail = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|json| json["detail"]["error"].as_str().map(String::from))
                    .unwrap_or_default();
                return Err(failed(format!(
                    "the search service answered {status}. {detail}"
                )));
            }
            let parsed: TavilyResponse = serde_json::from_str(&text)
                .map_err(|error| failed(format!("the answer could not be read: {error}")))?;
            Ok(parsed
                .results
                .into_iter()
                .map(|result| SearchResult {
                    title: result.title,
                    url: result.url,
                    snippet: result.content,
                })
                .collect())
        })
    }
}

#[derive(Deserialize)]
struct Input {
    query: String,
    max_results: Option<usize>,
}

/// The `web_search` tool.
pub struct WebSearchTool {
    provider: Box<dyn SearchProvider>,
}

impl WebSearchTool {
    /// The tool, searching through `provider`.
    pub fn new(provider: Box<dyn SearchProvider>) -> Self {
        Self { provider }
    }
}

impl Tool for WebSearchTool {
    fn name(&self) -> &str {
        "web_search"
    }

    fn description(&self) -> &str {
        "Search the web. Returns a numbered list of results, each with a title, a URL, and a \
         short extract. To read a result in full, pass its URL to web_fetch."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "What to search for." },
                "max_results": {
                    "type": "integer",
                    "description": "How many results to return (default 5, at most 10)."
                }
            },
            "required": ["query"],
            "additionalProperties": false
        })
    }

    fn run<'a>(&'a self, input: Value, _context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move { self.search(input).await.into() })
    }
}

impl WebSearchTool {
    async fn search(&self, input: Value) -> Result<String, String> {
        let Input { query, max_results } = parse_input(input)?;
        let wanted = max_results.unwrap_or(DEFAULT_RESULTS).clamp(1, MAX_RESULTS);
        let results = self.provider.search(&query, wanted).await?;
        if results.is_empty() {
            return Ok(format!("No results for `{query}`."));
        }
        let mut out = String::new();
        for (index, result) in results.iter().take(wanted).enumerate() {
            // Writing to a String cannot fail.
            let _ = writeln!(
                out,
                "{}. {}\n   {}\n   {}",
                index + 1,
                result.title,
                result.url,
                result.snippet.trim()
            );
        }
        Ok(out.trim_end().to_string())
    }
}
