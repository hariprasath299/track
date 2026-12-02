//! A parser for server-sent events, the format both real providers stream in.
//!
//! A stream is a sequence of events separated by blank lines. Each event is a
//! few `field: value` lines, of which tack needs two: `event` (a name, which
//! Anthropic sets and OpenAI does not) and `data` (the payload, JSON in
//! practice).
//!
//! Bytes arrive from the network in pieces of any size, so the parser keeps
//! what it has not yet been able to finish. An event counts only once its
//! blank line has arrived. That is what lets the adapters tell a reply that
//! finished from one that was cut off in the middle of an event.

/// One event from a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// The `event:` field. Empty if the event had none.
    pub name: String,
    /// The `data:` field. Several `data:` lines are joined with newlines.
    pub data: String,
}

/// Turns the bytes of a stream into events.
#[derive(Debug, Default)]
pub struct SseParser {
    /// Bytes received that do not yet make a complete event.
    pending: Vec<u8>,
}

impl SseParser {
    /// A parser at the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next piece of the stream and returns the events it
    /// completes, in order.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        // An event ends at a blank line: two line endings in a row.
        while let Some((end, separator)) = find_blank_line(&self.pending) {
            let block: Vec<u8> = self.pending.drain(..end + separator).collect();
            let text = String::from_utf8_lossy(&block[..end]);
            events.extend(parse_event(&text));
        }
        events
    }
}

/// The position of the first blank line, and how many bytes it takes.
fn find_blank_line(bytes: &[u8]) -> Option<(usize, usize)> {
    let position = |needle: &[u8]| {
        bytes
            .windows(needle.len())
            .position(|window| window == needle)
            .map(|at| (at, needle.len()))
    };
    // Whichever comes first: lines may end in `\n` or in `\r\n`.
    [position(b"\n\n"), position(b"\r\n\r\n")]
        .into_iter()
        .flatten()
        .min_by_key(|(at, _)| *at)
}

/// Parses the lines of one event. `None` if it has neither a name nor data,
/// as with a comment line sent to keep a connection open.
fn parse_event(block: &str) -> Option<SseEvent> {
    let mut name = String::new();
    let mut data: Vec<&str> = Vec::new();
    for line in block.lines() {
        // A line starting with a colon is a comment.
        let Some((field, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => name = value.to_string(),
            "data" => data.push(value),
            _ => {}
        }
    }
    if name.is_empty() && data.is_empty() {
        return None;
    }
    Some(SseEvent {
        name,
        data: data.join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str, data: &str) -> SseEvent {
        SseEvent {
            name: name.to_string(),
            data: data.to_string(),
        }
    }

    #[test]
    fn parses_events_however_the_bytes_are_split() {
        let stream = "event: first\ndata: {\"a\":1}\n\n: a comment\n\ndata: plain\r\n\r\nevent: multi\ndata: one\ndata: two\n\n";
        let expected = [
            event("first", "{\"a\":1}"),
            event("", "plain"),
            event("multi", "one\ntwo"),
        ];

        // All at once.
        assert_eq!(SseParser::new().push(stream.as_bytes()), expected);

        // One byte at a time, which also splits every line ending.
        let mut parser = SseParser::new();
        let mut events = Vec::new();
        for byte in stream.as_bytes() {
            events.extend(parser.push(&[*byte]));
        }
        assert_eq!(events, expected);
    }

    #[test]
    fn an_event_without_its_blank_line_is_not_reported() {
        let mut parser = SseParser::new();
        assert_eq!(parser.push(b"event: half\ndata: {\"a\":"), []);
        // The rest arrives.
        assert_eq!(parser.push(b"1}\n\n"), [event("half", "{\"a\":1}")]);
    }

    #[test]
    fn a_character_split_across_pieces_survives() {
        let stream = "data: caf\u{e9}\n\n".as_bytes();
        let (first, second) = stream.split_at(10); // in the middle of the é
        let mut parser = SseParser::new();
        assert_eq!(parser.push(first), []);
        assert_eq!(parser.push(second), [event("", "caf\u{e9}")]);
    }
}
