//! `tack-core`: the agent loop, tools, permissions, and context management.
//!
//! This crate exists so that everything the agent *does* is separate from how
//! it is shown. It has no UI, no terminal I/O, and no model-provider HTTP: it
//! takes user input and emits a stream of events that a front end consumes.
//!
//! Reading order: [`message`] (the conversation format), [`model`] (what goes
//! to and comes from a provider), [`event`] (what a front end sees), [`tool`]
//! and [`pipeline`] (how a tool call is handled), then [`agent`] (the loop that
//! ties them together). After that: [`tools`] (the built-in tools),
//! [`workspace`] (confinement), and [`permission`] (allow, ask, deny).

#![forbid(unsafe_code)]

pub mod agent;
pub mod cancel;
pub mod context;
pub mod environment;
pub mod event;
pub mod hooks;
pub mod message;
pub mod metrics;
pub mod model;
pub mod net;
pub mod output;
pub mod permission;
pub mod pipeline;
pub mod process;
pub mod profile;
pub mod schema;
pub mod secrets;
pub mod session;
pub mod time;
pub mod tool;
pub mod tools;
pub mod undo;
pub mod workspace;
