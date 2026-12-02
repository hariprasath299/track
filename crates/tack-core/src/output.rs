//! Keeps tool output to a size the model's context can afford.
//!
//! This module exists because one `cat` of a large file or one noisy build
//! could otherwise fill the whole context window. Oversized output keeps its
//! head and its tail, where the useful parts usually are, with a marker in
//! between saying how much was left out.

use std::collections::VecDeque;

/// Collects bytes, keeping only the first and last halves of `max_bytes`.
///
/// It never holds more than `max_bytes`, so it can sit on the output of a
/// command that prints gigabytes.
#[derive(Debug)]
pub struct HeadTail {
    max_bytes: usize,
    head: Vec<u8>,
    tail: VecDeque<u8>,
    total: usize,
}

impl HeadTail {
    /// A collector that keeps at most `max_bytes`.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            head: Vec::new(),
            tail: VecDeque::new(),
            total: 0,
        }
    }

    /// Adds more output.
    pub fn push(&mut self, bytes: &[u8]) {
        self.total += bytes.len();
        let head_max = self.max_bytes / 2;
        let tail_max = self.max_bytes - head_max;

        let room = head_max.saturating_sub(self.head.len());
        let (for_head, rest) = bytes.split_at(room.min(bytes.len()));
        self.head.extend_from_slice(for_head);

        self.tail.extend(rest);
        let excess = self.tail.len().saturating_sub(tail_max);
        self.tail.drain(..excess);
    }

    /// The collected output as text. Bytes that are not valid UTF-8, including
    /// a character cut in half at the edge of the omitted part, become `�`.
    pub fn finish(self) -> String {
        let omitted = self.total - self.head.len() - self.tail.len();
        let tail: Vec<u8> = self.tail.into();
        let head = String::from_utf8_lossy(&self.head);
        let tail = String::from_utf8_lossy(&tail);
        if omitted == 0 {
            format!("{head}{tail}")
        } else {
            format!("{head}\n[... {omitted} bytes omitted ...]\n{tail}")
        }
    }
}

/// Shortens `text` to about `max_bytes`, keeping its head and tail.
pub fn cap(text: String, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    let mut collector = HeadTail::new(max_bytes);
    collector.push(text.as_bytes());
    collector.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_output_is_unchanged() {
        assert_eq!(cap("hello".to_string(), 5), "hello");
    }

    #[test]
    fn long_output_keeps_head_and_tail() {
        let mut collector = HeadTail::new(10);
        // Pushed in pieces, as a command's output arrives.
        collector.push(b"0123");
        collector.push(b"456789abcdefghij");
        collector.push(b"klmnopqrstuvwxyz");
        assert_eq!(
            collector.finish(),
            "01234\n[... 26 bytes omitted ...]\nvwxyz"
        );
    }
}
