//! PostgreSQL persistence for SystemOwl Voice.
//!
//! # Tenant isolation
//! Tenant tables have forced row-level security keyed on the
//! transaction-local setting `app.org_id`. All tenant access goes through
//! [`Db::tenant_tx`]. A small number of reviewed privileged paths (inbound
//! phone-number routing, retention jobs, authentication bootstrap) use
//! [`Db::system_tx`], which requires a reason string that is logged.
//!
//! Settings are applied with `set_config(..., true)` (transaction-local), so
//! they never leak across pooled connections.

pub mod crypto;
pub mod repo;
pub mod tokens;

use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{Postgres, Transaction};
use std::time::Duration;
use systemowl_domain::OrgId;

pub use sqlx;

pub type Tx = Transaction<'static, Postgres>;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("record not found")]
    NotFound,
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("invalid data: {0}")]
    Invalid(String),
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("crypto error: {0}")]
    Crypto(String),
}

impl DbError {
    /// Map unique-violation errors to `Conflict`.
    pub fn from_sqlx(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(d) = &e
            && d.code().as_deref() == Some("23505")
        {
            return DbError::Conflict(d.constraint().unwrap_or("unique").to_string());
        }
        if matches!(e, sqlx::Error::RowNotFound) {
            return DbError::NotFound;
        }
        DbError::Sqlx(e)
    }
}

pub type DbResult<T> = Result<T, DbError>;

#[derive(Clone)]
pub struct Db {
    pool: PgPool,
}

#[derive(Debug, Clone, Copy)]
pub struct RoleSafety {
    pub superuser: bool,
    pub bypass_rls: bool,
}

impl RoleSafety {
    pub fn rls_effective(&self) -> bool {
        !self.superuser && !self.bypass_rls
    }
}

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

impl Db {
    pub async fn connect(url: &str, max_connections: u32) -> DbResult<Self> {
        let pool = PgPoolOptions::new().max_connections(max_connections).acquire_timeout(Duration::from_secs(10)).connect(url).await?;
        Ok(Self { pool })
    }

    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn migrate(&self) -> DbResult<()> {
        MIGRATOR.run(&self.pool).await?;
        Ok(())
    }

    pub async fn ping(&self) -> DbResult<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Whether row-level security actually applies to the connected role.
    pub async fn role_safety(&self) -> DbResult<RoleSafety> {
        let (superuser, bypass_rls): (bool, bool) =
            sqlx::query_as("SELECT rolsuper, rolbypassrls FROM pg_roles WHERE rolname = current_user").fetch_one(&self.pool).await?;
        Ok(RoleSafety { superuser, bypass_rls })
    }

    /// Begin a transaction scoped to a single organization.
    pub async fn tenant_tx(&self, org: OrgId) -> DbResult<Tx> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT set_config('app.org_id', $1, true), set_config('app.privileged', '', true)")
            .bind(org.0.to_string())
            .execute(&mut *tx)
            .await?;
        Ok(tx)
    }

    /// Begin a privileged transaction that can see all tenants. Only for
    /// reviewed call sites; `reason` is logged for audit.
    pub async fn system_tx(&self, reason: &'static str) -> DbResult<Tx> {
        tracing::debug!(reason, "privileged database transaction");
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT set_config('app.privileged', 'on', true), set_config('app.org_id', '', true)").execute(&mut *tx).await?;
        Ok(tx)
    }

    /// A transaction for global (non-tenant) tables such as users and sessions.
    pub async fn global_tx(&self) -> DbResult<Tx> {
        Ok(self.pool.begin().await?)
    }
}
