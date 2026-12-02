//! `tack-providers`: the model providers.
//!
//! This crate exists to keep provider HTTP and wire formats out of the core.
//! Each provider implements `tack_core::model::Provider`, translating between
//! the core conversation format and one API.
//!
//! Only [`scripted`] exists so far. The Anthropic and OpenAI-compatible
//! adapters arrive in Phase 7.

#![forbid(unsafe_code)]

pub mod scripted;
