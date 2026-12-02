//! Context management: knowing how full the model's context window is, and
//! what to summarise when it fills up.
//!
//! A conversation grows with every turn, and a model can only read so much.
//! When the estimated size passes a threshold, the agent *compacts*: it asks
//! the model to summarise the older turns and replaces them with the summary,
//! keeping the most recent turns as they are. The loop that does this is in
//! [`crate::agent`]. This module holds the parts that need no model: the size
//! estimate, the choice of where to cut, and the text given to the model.

use std::fmt::Write as _;

use crate::message::{ContentBlock, Message, Role};

/// The system prompt for the model call that writes a summary.
pub const SUMMARY_SYSTEM_PROMPT: &str = "You are summarising the earlier part of a conversation \
between a user and a coding agent, so that the agent can carry on without it. Write a summary \
that keeps: what the user asked for, decisions made, files read or changed and what was learned \
from them, commands run and their results, and what remains to be done. Be specific about names \
and paths. Write only the summary.";

/// An estimate of the tokens in `chars` characters of text: one token per
/// four characters. Used until a provider reports real numbers.
pub fn estimate_tokens(chars: usize) -> u64 {
    (chars / 4) as u64
}

/// The number of characters a message contributes to the context.
pub fn message_chars(message: &Message) -> usize {
    message
        .content
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text } => text.len(),
            ContentBlock::ToolUse { name, input, .. } => name.len() + input.to_string().len(),
            ContentBlock::ToolResult { content, .. } => content.len(),
            ContentBlock::Opaque { data, .. } => data.to_string().len(),
        })
        .sum()
}

/// Where to cut a conversation for compaction: messages before the returned
/// index are summarised, the rest are kept. Returns 0 when there is nothing
/// worth summarising.
///
/// The kept part is the last `keep_recent_turns` turns, where a turn is a
/// reply from the model plus the tool results that follow it. The cut always
/// falls just before a reply, so a tool request (in the reply) and its result
/// (in the next message) are never separated.
pub fn split_point(messages: &[Message], keep_recent_turns: usize) -> usize {
    let replies: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == Role::Assistant)
        .map(|(index, _)| index)
        .collect();
    if keep_recent_turns == 0 {
        return messages.len();
    }
    // `older` is how many replies are not among the recent ones. The cut goes
    // before the first recent reply.
    match replies.len().checked_sub(keep_recent_turns) {
        Some(older) if older > 0 => replies[older],
        _ => 0,
    }
}

/// A conversation written out as plain text, for the model to summarise.
pub fn render(messages: &[Message]) -> String {
    let mut out = String::new();
    for message in messages {
        let role = match message.role {
            Role::User => "User",
            Role::Assistant => "Agent",
        };
        for block in &message.content {
            // Writing to a String cannot fail.
            let _ = match block {
                ContentBlock::Text { text } => writeln!(out, "{role}: {text}"),
                ContentBlock::ToolUse { name, input, .. } => {
                    writeln!(out, "Agent called the tool `{name}` with {input}")
                }
                ContentBlock::ToolResult {
                    content, is_error, ..
                } => {
                    let kind = if *is_error { "error" } else { "result" };
                    writeln!(out, "Tool {kind}: {content}")
                }
                // Only its provider can read it, so a summariser cannot.
                ContentBlock::Opaque { .. } => Ok(()),
            };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn user(text: &str) -> Message {
        Message::user_text(text)
    }

    fn reply_with_tool(id: &str) -> [Message; 2] {
        [
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::ToolUse {
                    id: id.to_string(),
                    name: "read".to_string(),
                    input: json!({ "path": "a.txt" }),
                }],
            },
            Message {
                role: Role::User,
                content: vec![ContentBlock::ToolResult {
                    tool_use_id: id.to_string(),
                    content: "contents".to_string(),
                    is_error: false,
                }],
            },
        ]
    }

    #[test]
    fn the_cut_falls_before_a_reply_and_keeps_pairs_together() {
        // user, (reply, result) x3
        let mut messages = vec![user("do the thing")];
        for id in ["a", "b", "c"] {
            messages.extend(reply_with_tool(id));
        }

        // Keep two turns: cut before the second reply (index 3).
        assert_eq!(split_point(&messages, 2), 3);
        assert_eq!(messages[3].role, Role::Assistant);
        // Keep one turn: cut before the third reply.
        assert_eq!(split_point(&messages, 1), 5);
        // Nothing older than what is kept.
        assert_eq!(split_point(&messages, 3), 0);
        assert_eq!(split_point(&messages, 9), 0);
        // Keep nothing: summarise it all.
        assert_eq!(split_point(&messages, 0), messages.len());
        assert_eq!(split_point(&[], 2), 0);
    }

    #[test]
    fn renders_and_measures_a_conversation() {
        let mut messages = vec![user("read it")];
        messages.extend(reply_with_tool("a"));
        assert_eq!(
            render(&messages),
            "User: read it\nAgent called the tool `read` with {\"path\":\"a.txt\"}\nTool result: contents\n"
        );
        assert_eq!(message_chars(&messages[0]), 7);
        assert_eq!(message_chars(&messages[2]), 8);
        assert_eq!(estimate_tokens(403), 100);
    }
}
