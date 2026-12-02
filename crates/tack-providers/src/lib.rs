//! `tack-providers`: the model providers.
//!
//! This crate exists to keep provider HTTP and wire formats out of the core.
//! Each provider implements `tack_core::model::Provider`, translating between
//! the core conversation format and one API:
//!
//! - [`scripted`]: a fake that replays replies from a script. Every test
//!   uses it, and so can a person trying tack without an API key.
//! - [`anthropic`]: Claude models through Anthropic's Messages API.
//! - [`openai`]: any server that speaks the OpenAI Chat Completions API.
//!
//! **The two real adapters are unverified against live APIs.** They were
//! written from the providers' documentation and are tested only against a
//! local mock server.
//!
//! Reading order: `scripted` (the simplest provider), then `sse` (the stream
//! format), `http` (what the real adapters share), and `anthropic` or
//! `openai`.

#![forbid(unsafe_code)]

pub mod anthropic;
mod http;
pub mod openai;
pub mod scripted;
pub mod sse;
