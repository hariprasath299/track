//! `tack-tui`: the full-screen terminal front end.
//!
//! This crate exists so that all terminal knowledge lives outside the core.
//! It is built in three layers that only meet in one direction:
//!
//! 1. [`state`]: what the screen shows, as plain data.
//! 2. [`update`]: the only code that changes the state. It takes a message
//!    (a key press, an event from the agent) and returns the effects the
//!    runtime must carry out. It does no I/O.
//! 3. [`view`]: draws a state. It reads nothing else.
//!
//! Around them: [`worker`] runs the agent in a background task and is where
//! the core's front-end trait is implemented, and [`app`] connects the three
//! layers to the worker and to the real terminal.
//!
//! Reading order: `state`, `update`, `view`, `commands` (the slash
//! commands), `worker`, `app`.

#![forbid(unsafe_code)]

pub mod app;
pub mod commands;
pub mod state;
pub mod update;
pub mod view;
pub mod worker;
