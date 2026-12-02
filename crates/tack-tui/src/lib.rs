//! `tack-tui`: the full-screen terminal front end.
//!
//! This crate exists so that all terminal knowledge lives outside the core. It
//! renders the core event stream and answers its requests (for example a
//! permission prompt).
//!
//! Nothing is implemented yet (Phase 0 is the scaffold only).

#![forbid(unsafe_code)]
