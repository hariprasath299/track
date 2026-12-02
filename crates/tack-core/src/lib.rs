//! `tack-core`: the agent loop, tools, permissions, and context management.
//!
//! This crate exists so that everything the agent *does* is separate from how
//! it is shown. It has no UI, no terminal I/O, and no model-provider HTTP: it
//! takes user input and emits a stream of events that a front end consumes.
//!
//! Nothing is implemented yet (Phase 0 is the scaffold only).

#![forbid(unsafe_code)]
