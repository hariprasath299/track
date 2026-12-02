//! `tack-providers`: the model providers.
//!
//! This crate exists to keep provider HTTP and wire formats out of the core.
//! Each provider translates between the core conversation format and one API:
//! a scripted fake (used by every test), Anthropic, and OpenAI-compatible.
//!
//! Nothing is implemented yet (Phase 0 is the scaffold only).

#![forbid(unsafe_code)]
