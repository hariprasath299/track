//! `tack-core`: the agent loop, tools, permissions, and context management.
//!
//! This crate exists so that everything the agent *does* is separate from how
//! it is shown. It has no UI, no terminal I/O, and no model-provider HTTP: it
//! takes user input and emits a stream of events that a front end consumes.
//!
//! Reading order: [`message`] (the conversation format), [`model`] (what goes
//! to and comes from a provider), [`event`] (what a front end sees), [`tool`]
//! and [`pipeline`] (how a tool call is handled), then [`agent`] (the loop that
//! ties them together).

#![forbid(unsafe_code)]

pub mod agent;
pub mod cancel;
pub mod event;
pub mod message;
pub mod model;
pub mod pipeline;
pub mod schema;
pub mod tool;
