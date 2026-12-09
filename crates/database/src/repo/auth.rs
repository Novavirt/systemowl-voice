//! Users, sessions, email tokens, and invitations (global tables).

use super::Conn;
use crate::{DbError, DbResult};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UserRow {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub password_hash: String,
    pub email_verified_at: Option<DateTime<Utc>>,
    pub is_platform_admin: bool,
    pub failed_login_count: i32,
    pub locked_until: Option<DateTime<Utc>>,
    pub disabled_at: Option<DateTime<Utc>>,
}

pub async fn create_user(c: &mut Conn, email: &str, name: &str, password_hash: &str) -> DbResult<UserRow> {
    sqlx::query_as::<_, UserRow>(
        "INSERT INTO users (id, email, display_name, password_hash) VALUES ($1, $2, $3, $4)
         RETURNING id, email, display_name, password_hash, email_verified_at, is_platform_admin,
                   failed_login_count, locked_until, disabled_at",
    )
    .bind(Uuid::now_v7())
    .bind(email.trim())
    .bind(name.trim())
    .bind(password_hash)
    .fetch_one(c)
    .await
    .map_err(DbError::from_sqlx)
}

const USER_COLS: &str =
    "id, email, display_name, password_hash, email_verified_at, is_platform_admin, failed_login_count, locked_until, disabled_at";

pub async fn user_by_email(c: &mut Conn, email: &str) -> DbResult<Option<UserRow>> {
    Ok(sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(format!("SELECT {USER_COLS} FROM users WHERE lower(email) = lower($1)")))
        .bind(email.trim())
        .fetch_optional(c)
        .await?)
}

pub async fn user_by_id(c: &mut Conn, id: Uuid) -> DbResult<Option<UserRow>> {
    Ok(sqlx::query_as::<_, UserRow>(sqlx::AssertSqlSafe(format!("SELECT {USER_COLS} FROM users WHERE id = $1")))
        .bind(id)
        .fetch_optional(c)
        .await?)
}

/// Record a failed login; lock the account for 15 minutes after 10 failures.
pub async fn record_login_failure(c: &mut Conn, id: Uuid) -> DbResult<()> {
    sqlx::query(
        "UPDATE users SET failed_login_count = failed_login_count + 1,
            locked_until = CASE WHEN failed_login_count + 1 >= 10 THEN now() + interval '15 minutes' ELSE locked_until END
         WHERE id = $1",
    )
    .bind(id)
    .execute(c)
    .await?;
    Ok(())
}

pub async fn record_login_success(c: &mut Conn, id: Uuid) -> DbResult<()> {
    sqlx::query("UPDATE users SET failed_login_count = 0, locked_until = NULL WHERE id = $1").bind(id).execute(c).await?;
    Ok(())
}

pub async fn set_password(c: &mut Conn, id: Uuid, hash: &str) -> DbResult<()> {
    sqlx::query("UPDATE users SET password_hash = $2, updated_at = now(), failed_login_count = 0, locked_until = NULL WHERE id = $1")
        .bind(id)
        .bind(hash)
        .execute(c)
        .await?;
    Ok(())
}

pub async fn mark_email_verified(c: &mut Conn, id: Uuid) -> DbResult<()> {
    sqlx::query("UPDATE users SET email_verified_at = coalesce(email_verified_at, now()) WHERE id = $1").bind(id).execute(c).await?;
    Ok(())
}

pub async fn set_platform_admin(c: &mut Conn, id: Uuid, admin: bool) -> DbResult<()> {
    sqlx::query("UPDATE users SET is_platform_admin = $2 WHERE id = $1").bind(id).bind(admin).execute(c).await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SessionRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub csrf_token: String,
    pub expires_at: DateTime<Utc>,
    pub email: String,
    pub display_name: String,
    pub is_platform_admin: bool,
    pub email_verified_at: Option<DateTime<Utc>>,
}

pub async fn create_session(
    c: &mut Conn,
    user_id: Uuid,
    token_hash: &str,
    csrf: &str,
    ttl: Duration,
    ip: Option<&str>,
    user_agent: Option<&str>,
) -> DbResult<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO sessions (id, user_id, token_hash, csrf_token, expires_at, ip, user_agent)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(user_id)
    .bind(token_hash)
    .bind(csrf)
    .bind(Utc::now() + ttl)
    .bind(ip)
    .bind(user_agent.map(|u| u.chars().take(300).collect::<String>()))
    .execute(c)
    .await?;
    Ok(id)
}

/// Look up a live session; extends `last_seen_at`.
pub async fn session_by_token_hash(c: &mut Conn, token_hash: &str) -> DbResult<Option<SessionRow>> {
    Ok(sqlx::query_as::<_, SessionRow>(
        "UPDATE sessions s SET last_seen_at = now()
         FROM users u
         WHERE s.token_hash = $1 AND s.user_id = u.id AND s.revoked_at IS NULL
           AND s.expires_at > now() AND u.disabled_at IS NULL
         RETURNING s.id, s.user_id, s.csrf_token, s.expires_at, u.email, u.display_name,
                   u.is_platform_admin, u.email_verified_at",
    )
    .bind(token_hash)
    .fetch_optional(c)
    .await?)
}

pub async fn revoke_session(c: &mut Conn, user_id: Uuid, session_id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("UPDATE sessions SET revoked_at = now() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL")
        .bind(session_id)
        .bind(user_id)
        .execute(c)
        .await?
        .rows_affected()
        > 0)
}

pub async fn revoke_all_sessions(c: &mut Conn, user_id: Uuid, except: Option<Uuid>) -> DbResult<u64> {
    Ok(sqlx::query("UPDATE sessions SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL AND ($2::uuid IS NULL OR id <> $2)")
        .bind(user_id)
        .bind(except)
        .execute(c)
        .await?
        .rows_affected())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct SessionInfo {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

pub async fn list_sessions(c: &mut Conn, user_id: Uuid) -> DbResult<Vec<SessionInfo>> {
    Ok(sqlx::query_as::<_, SessionInfo>(
        "SELECT id, ip, user_agent, created_at, last_seen_at, expires_at FROM sessions
         WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now() ORDER BY last_seen_at DESC",
    )
    .bind(user_id)
    .fetch_all(c)
    .await?)
}

pub async fn create_email_token(c: &mut Conn, user_id: Uuid, purpose: &str, token_hash: &str, ttl: Duration) -> DbResult<()> {
    // Invalidate earlier unused tokens for the same purpose.
    sqlx::query("UPDATE email_tokens SET used_at = now() WHERE user_id = $1 AND purpose = $2 AND used_at IS NULL")
        .bind(user_id)
        .bind(purpose)
        .execute(&mut *c)
        .await?;
    sqlx::query("INSERT INTO email_tokens (id, user_id, purpose, token_hash, expires_at) VALUES ($1, $2, $3, $4, $5)")
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(purpose)
        .bind(token_hash)
        .bind(Utc::now() + ttl)
        .execute(c)
        .await?;
    Ok(())
}

/// Consume a valid token, returning its user. Single use.
pub async fn consume_email_token(c: &mut Conn, purpose: &str, token_hash: &str) -> DbResult<Option<Uuid>> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "UPDATE email_tokens SET used_at = now()
         WHERE token_hash = $1 AND purpose = $2 AND used_at IS NULL AND expires_at > now()
         RETURNING user_id",
    )
    .bind(token_hash)
    .bind(purpose)
    .fetch_optional(c)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct InvitationRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = String)]
    pub organization_id: Uuid,
    pub email: String,
    pub role: String,
    pub expires_at: DateTime<Utc>,
    pub accepted_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

pub async fn create_invitation(
    c: &mut Conn,
    org: Uuid,
    email: &str,
    role: &str,
    token_hash: &str,
    invited_by: Uuid,
) -> DbResult<InvitationRow> {
    Ok(sqlx::query_as::<_, InvitationRow>(
        "INSERT INTO invitations (id, organization_id, email, role, token_hash, invited_by, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, now() + interval '7 days')
         RETURNING id, organization_id, email, role, expires_at, accepted_at, created_at",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(email.trim())
    .bind(role)
    .bind(token_hash)
    .bind(invited_by)
    .fetch_one(c)
    .await?)
}

pub async fn list_invitations(c: &mut Conn, org: Uuid) -> DbResult<Vec<InvitationRow>> {
    Ok(sqlx::query_as::<_, InvitationRow>(
        "SELECT id, organization_id, email, role, expires_at, accepted_at, created_at FROM invitations
         WHERE organization_id = $1 AND revoked_at IS NULL ORDER BY created_at DESC",
    )
    .bind(org)
    .fetch_all(c)
    .await?)
}

/// Accept an invitation for the user whose email matches. Returns (org, role).
pub async fn accept_invitation(c: &mut Conn, token_hash: &str, user_id: Uuid, user_email: &str) -> DbResult<Option<(Uuid, String)>> {
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "UPDATE invitations SET accepted_at = now()
         WHERE token_hash = $1 AND accepted_at IS NULL AND revoked_at IS NULL AND expires_at > now()
           AND lower(email) = lower($2)
         RETURNING organization_id, role",
    )
    .bind(token_hash)
    .bind(user_email)
    .fetch_optional(&mut *c)
    .await?;
    if let Some((org, role)) = &row {
        sqlx::query(
            "INSERT INTO organization_memberships (id, organization_id, user_id, role) VALUES ($1, $2, $3, $4)
             ON CONFLICT (organization_id, user_id) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(user_id)
        .bind(role)
        .execute(c)
        .await?;
    }
    Ok(row)
}

pub async fn revoke_invitation(c: &mut Conn, org: Uuid, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("UPDATE invitations SET revoked_at = now() WHERE id = $1 AND organization_id = $2 AND accepted_at IS NULL")
        .bind(id)
        .bind(org)
        .execute(c)
        .await?
        .rows_affected()
        > 0)
}

/// Active break-glass grant for a platform administrator.
pub async fn has_platform_grant(c: &mut Conn, user_id: Uuid, org: Uuid) -> DbResult<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM platform_access_grants WHERE user_id = $1 AND organization_id = $2 AND expires_at > now())",
    )
    .bind(user_id)
    .bind(org)
    .fetch_one(c)
    .await?)
}

pub async fn create_platform_grant(c: &mut Conn, user_id: Uuid, org: Uuid, reason: &str, hours: i64) -> DbResult<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO platform_access_grants (id, user_id, organization_id, reason, approved_by, expires_at)
         VALUES ($1, $2, $3, $4, $2, now() + make_interval(hours => $5))",
    )
    .bind(id)
    .bind(user_id)
    .bind(org)
    .bind(reason)
    .bind(hours as i32)
    .execute(c)
    .await?;
    Ok(id)
}

/// Mirror the code-defined role→permission matrix into reference tables.
pub async fn sync_role_permissions(c: &mut Conn) -> DbResult<()> {
    use systemowl_domain::roles::Role;
    sqlx::query("DELETE FROM role_permissions").execute(&mut *c).await?;
    for r in Role::ALL {
        for p in r.permissions() {
            let key = serde_json::to_value(p).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
            sqlx::query("INSERT INTO role_permissions (role_key, permission_key) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(r.as_str())
                .bind(key)
                .execute(&mut *c)
                .await?;
        }
    }
    Ok(())
}
