//! `tack-testkit`: test support, never shipped in the binary.
//!
//! This crate exists so the scenario suite and the provider adapter tests share
//! one runner and one mock HTTP server instead of each test building its own.
//!
//! Nothing is implemented yet (Phase 0 is the scaffold only).

#![forbid(unsafe_code)]
