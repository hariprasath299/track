//! A small HTTP server for tests, listening on the local machine.
//!
//! Anything in tack that talks HTTP (the web tools now, the model providers
//! later) is tested against this server and never against the real internet.
//! A test gives it a list of [`Route`]s. It answers each request with the
//! route that matches the method and path, or with 404, and it records every
//! request so the test can check what was sent.
//!
//! Several routes may share a method and path. They are then used in order,
//! one per request, and the last one keeps answering once the others are
//! used up. That is how a test scripts "fail the first time, then succeed".
//!
//! It is deliberately minimal: HTTP/1.1, one request per connection, bodies
//! sized by `Content-Length`. That is all the clients under test need.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// A canned answer to requests with one method and path.
#[derive(Debug, Clone)]
pub struct Route {
    /// The request method, for example `GET`.
    pub method: String,
    /// The request path, without the query string.
    pub path: String,
    /// The status code to answer with.
    pub status: u16,
    /// Extra response headers. `Content-Length` and `Connection` are added.
    pub headers: Vec<(String, String)>,
    /// The response body.
    pub body: Vec<u8>,
    /// If set, only this many bytes of the body are sent before the
    /// connection is closed, although the headers promise all of it. To the
    /// client this is a connection lost part-way through the reply.
    pub cut_off_after: Option<usize>,
}

impl Route {
    /// A `200` answer to `method path` with a body of the given content type.
    pub fn new(method: &str, path: &str, content_type: &str, body: &str) -> Self {
        Self {
            method: method.to_string(),
            path: path.to_string(),
            status: 200,
            headers: vec![("Content-Type".to_string(), content_type.to_string())],
            body: body.as_bytes().to_vec(),
            cut_off_after: None,
        }
    }

    /// The same route answering with another status code.
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    /// The same route, closing the connection after `bytes` bytes of body.
    pub fn cut_off_after(mut self, bytes: usize) -> Self {
        self.cut_off_after = Some(bytes);
        self
    }

    /// The same route with one more response header.
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

/// A request the server received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    /// The method.
    pub method: String,
    /// The path, including any query string.
    pub target: String,
    /// The headers, with names in lower case.
    pub headers: Vec<(String, String)>,
    /// The body, as text.
    pub body: String,
}

impl Received {
    /// The value of a header, by lower-case name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A running server. It stops when dropped.
#[derive(Debug)]
pub struct MockServer {
    address: SocketAddr,
    received: Arc<Mutex<Vec<Received>>>,
    task: JoinHandle<()>,
}

impl MockServer {
    /// Starts a server on a free port of the loopback address.
    pub async fn start(routes: Vec<Route>) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = listener.local_addr()?;
        let received = Arc::new(Mutex::new(Vec::new()));
        let used = Arc::new(Mutex::new(vec![false; routes.len()]));
        let routes = Arc::new(routes);
        let log = Arc::clone(&received);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let routes = Arc::clone(&routes);
                let used = Arc::clone(&used);
                let log = Arc::clone(&log);
                tokio::spawn(async move {
                    // A client that hangs up early is not the server's problem.
                    let _ = serve(stream, &routes, &used, &log).await;
                });
            }
        });
        Ok(Self {
            address,
            received,
            task,
        })
    }

    /// The server's address as a URL without a trailing slash, for example
    /// `http://127.0.0.1:49152`.
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Every request received so far, in order.
    pub fn received(&self) -> Vec<Received> {
        self.received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Reads one request, records it, and writes the matching route's answer.
async fn serve(
    mut stream: TcpStream,
    routes: &[Route],
    used: &Mutex<Vec<bool>>,
    log: &Mutex<Vec<Received>>,
) -> std::io::Result<()> {
    // Read until the blank line that ends the headers.
    let mut bytes = Vec::new();
    let head_end = loop {
        if let Some(position) = find(&bytes, b"\r\n\r\n") {
            break position;
        }
        let mut chunk = [0u8; 4096];
        let count = stream.read(&mut chunk).await?;
        if count == 0 {
            return Ok(());
        }
        bytes.extend_from_slice(&chunk[..count]);
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut request_line = lines.next().unwrap_or_default().split_whitespace();
    let method = request_line.next().unwrap_or_default().to_string();
    let target = request_line.next().unwrap_or_default().to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();

    // Read the rest of the body, if the headers announce one.
    let body_length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = bytes[head_end + 4..].to_vec();
    while body.len() < body_length {
        let mut chunk = [0u8; 4096];
        let count = stream.read(&mut chunk).await?;
        if count == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..count]);
    }

    let path = target.split('?').next().unwrap_or_default();
    // The first matching route not yet used, or else the last matching one.
    let route = {
        let mut used = used.lock().unwrap_or_else(PoisonError::into_inner);
        let matching: Vec<usize> = (0..routes.len())
            .filter(|&index| routes[index].method == method && routes[index].path == path)
            .collect();
        let chosen = matching
            .iter()
            .copied()
            .find(|&index| !used[index])
            .or(matching.last().copied());
        if let Some(index) = chosen {
            used[index] = true;
        }
        chosen.map(|index| &routes[index])
    };
    log.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Received {
            method,
            target: target.clone(),
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        });

    let (status, extra_headers, body): (u16, &[(String, String)], &[u8]) = match route {
        Some(route) => (route.status, &route.headers, &route.body),
        None => (404, &[], b"no such route"),
    };
    let sent = route
        .and_then(|route| route.cut_off_after)
        .map_or(body.len(), |bytes| bytes.min(body.len()));
    let mut response = format!("HTTP/1.1 {status} Mock\r\n");
    for (name, value) in extra_headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    stream.write_all(response.as_bytes()).await?;
    stream.write_all(&body[..sent]).await?;
    stream.shutdown().await
}

/// The position of `needle` in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
