//! Tests the Tavily search adapter against the mock server.
//!
//! The adapter was written from Tavily's documentation and has never talked
//! to the real service. These tests check that it sends what the
//! documentation asks for and reads what the documentation shows.

use tack_core::tools::web_search::{SearchProvider, SearchResult, TavilySearch};
use tack_testkit::mock_http::{MockServer, Route};

/// A response in the shape the documentation shows, with fields tack ignores.
const RESPONSE: &str = r#"{
    "query": "who is Leo Messi?",
    "answer": null,
    "images": [],
    "results": [
        {
            "title": "Lionel Messi Facts | Britannica",
            "url": "https://www.britannica.com/facts/Lionel-Messi",
            "content": "Lionel Messi, an Argentine footballer.",
            "score": 0.81025416,
            "raw_content": null
        },
        {
            "title": "Second result",
            "url": "https://example.com/second",
            "content": "More text.",
            "score": 0.5
        }
    ],
    "response_time": "1.67"
}"#;

#[tokio::test]
async fn sends_the_documented_request_and_reads_the_results() {
    let server = MockServer::start(vec![Route::new(
        "POST",
        "/search",
        "application/json",
        RESPONSE,
    )])
    .await
    .unwrap();
    let adapter = TavilySearch::new(&server.url(), "tvly-test-key");

    let results = adapter.search("who is Leo Messi?", 2).await.unwrap();
    assert_eq!(
        results,
        [
            SearchResult {
                title: "Lionel Messi Facts | Britannica".to_string(),
                url: "https://www.britannica.com/facts/Lionel-Messi".to_string(),
                snippet: "Lionel Messi, an Argentine footballer.".to_string(),
            },
            SearchResult {
                title: "Second result".to_string(),
                url: "https://example.com/second".to_string(),
                snippet: "More text.".to_string(),
            },
        ]
    );

    let received = server.received();
    assert_eq!(received.len(), 1);
    let request = &received[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/search");
    assert_eq!(
        request.header("authorization"),
        Some("Bearer tvly-test-key")
    );
    assert_eq!(request.header("content-type"), Some("application/json"));
    let body: serde_json::Value = serde_json::from_str(&request.body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({ "query": "who is Leo Messi?", "max_results": 2 })
    );
}

#[tokio::test]
async fn reports_an_error_answer_without_the_key() {
    let unauthorized = r#"{"detail": {"error": "Unauthorized: missing or invalid API key."}}"#;
    let server = MockServer::start(vec![
        Route::new("POST", "/search", "application/json", unauthorized).with_status(401),
    ])
    .await
    .unwrap();
    let adapter = TavilySearch::new(&server.url(), "tvly-secret-key");

    let error = adapter.search("anything", 5).await.unwrap_err();
    assert!(error.contains("401"), "{error}");
    assert!(
        error.contains("Unauthorized: missing or invalid API key."),
        "{error}"
    );
    assert!(!error.contains("tvly-secret-key"), "{error}");
}

#[tokio::test]
async fn reports_an_answer_that_is_not_the_documented_shape() {
    let server = MockServer::start(vec![Route::new(
        "POST",
        "/search",
        "text/html",
        "<html>gateway error</html>",
    )])
    .await
    .unwrap();
    let adapter = TavilySearch::new(&server.url(), "tvly-test-key");

    let error = adapter.search("anything", 5).await.unwrap_err();
    assert!(error.contains("could not be read"), "{error}");
}
