//! Core domain types, deterministic policies, and provider traits for SystemOwl Voice.
//!
//! This crate performs no I/O. Everything here is unit-testable without a
//! network, database, or telephony provider.

pub mod agent;
pub mod ai;
pub mod escalation;
pub mod hours;
pub mod ids;
pub mod integrations;
pub mod redact;
pub mod roles;
pub mod secret;
pub mod verification;

pub use ids::*;
pub use secret::Secret;
