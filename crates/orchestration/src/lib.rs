//! Real-time conversational orchestration for SystemOwl Voice.
//!
//! - [`engine`]: turn management, streaming, interruption, cancellation.
//! - [`tools`]: tool registry and the deterministic policy engine.
//! - [`desk`]: the backend interface implemented by the server.
//! - [`summary`]: structured post-call summaries.

pub mod context;
pub mod desk;
pub mod engine;
pub mod prompt;
pub mod summary;
pub mod tools;

pub use context::{AgentConfig, CallState, CallerIdentity};
pub use desk::ServiceDesk;
pub use engine::{CallOutcome, Engine, EngineConfig, EngineInput, EngineOutput, SessionEnd, Speaker};
