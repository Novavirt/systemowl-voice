//! Repository functions. Each takes an executor (usually `&mut *tx` from
//! [`crate::Db::tenant_tx`]) so callers control transaction boundaries.

pub mod agents;
pub mod auth;
pub mod calls;
pub mod directory;
pub mod knowledge;
pub mod orgs;
pub mod policies;
pub mod telephony;
pub mod tickets;
pub mod usage;

pub use sqlx::PgConnection as Conn;
