//! Authentication (sessions, passwords) and authorization extractors.
//!
//! - Sessions use an opaque random token in an `HttpOnly`, `SameSite=Strict`
//!   cookie; only the SHA-256 of the token is stored.
//! - Every state-changing request authenticated by cookie must carry the
//!   session's CSRF token in `X-CSRF-Token` (defence in depth beside SameSite).
//! - Organization access is derived from membership, never from client input.
//!   Platform administrators need an active, audited access grant.

pub mod password;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{FromRequestParts, RawPathParams};
use axum::http::{Method, request::Parts};
use axum_extra::extract::CookieJar;
use std::net::SocketAddr;
use systemowl_database::repo::{auth as auth_repo, orgs, usage};
use systemowl_database::tokens::hash_token;
use systemowl_domain::OrgId;
use systemowl_domain::roles::{Permission, Role};
use uuid::Uuid;

pub const SESSION_COOKIE: &str = "so_session";
pub const CSRF_HEADER: &str = "x-csrf-token";

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub is_platform_admin: bool,
    pub email_verified: bool,
    pub csrf_token: String,
    pub ip: Option<String>,
}

pub fn client_ip(parts: &Parts, trust_proxy: bool) -> Option<String> {
    if trust_proxy
        && let Some(v) = parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok())
        && let Some(first) = v.split(',').next()
    {
        let ip = first.trim();
        if ip.parse::<std::net::IpAddr>().is_ok() {
            return Some(ip.to_string());
        }
    }
    parts.extensions.get::<axum::extract::ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_string())
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(SESSION_COOKIE).map(|c| c.value().to_string()).ok_or(ApiError::Unauthorized)?;
        let mut tx = state.db.global_tx().await?;
        let s = auth_repo::session_by_token_hash(&mut tx, &hash_token(&token)).await?.ok_or(ApiError::Unauthorized)?;
        tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;

        if !matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS) {
            let provided = parts.headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
            if !constant_time_eq(provided.as_bytes(), s.csrf_token.as_bytes()) {
                return Err(ApiError::Forbidden);
            }
        }
        Ok(AuthUser {
            user_id: s.user_id,
            session_id: s.id,
            email: s.email,
            display_name: s.display_name,
            is_platform_admin: s.is_platform_admin,
            email_verified: s.email_verified_at.is_some(),
            csrf_token: s.csrf_token,
            ip: client_ip(parts, state.cfg.trust_proxy),
        })
    }
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// An authenticated user acting within one organization.
#[derive(Debug, Clone)]
pub struct OrgCtx {
    pub user: AuthUser,
    pub org: OrgId,
    pub role: Role,
    /// Access via a platform break-glass grant (audited).
    pub via_grant: bool,
}

impl OrgCtx {
    pub fn require(&self, p: Permission) -> ApiResult<()> {
        let allowed = self.role.has(p) || (self.via_grant && p == Permission::TranscriptsRead);
        if allowed { Ok(()) } else { Err(ApiError::Forbidden) }
    }

    pub fn can(&self, p: Permission) -> bool {
        self.require(p).is_ok()
    }

    pub fn org_uuid(&self) -> Uuid {
        self.org.0
    }
}

impl FromRequestParts<AppState> for OrgCtx {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        let params = RawPathParams::from_request_parts(parts, state).await.map_err(|_| ApiError::NotFound)?;
        let org_id: Uuid = params.iter().find(|(k, _)| *k == "org_id").and_then(|(_, v)| v.parse().ok()).ok_or(ApiError::NotFound)?;

        let mut tx = state.db.global_tx().await?;
        if let Some(role) = orgs::membership_role(&mut tx, user.user_id, org_id).await? {
            let role: Role = role.parse().map_err(ApiError::Internal)?;
            return Ok(OrgCtx { user, org: OrgId(org_id), role, via_grant: false });
        }
        if user.is_platform_admin && auth_repo::has_platform_grant(&mut tx, user.user_id, org_id).await? {
            drop(tx);
            // Every request made under a grant is audited.
            let mut atx = state.db.tenant_tx(OrgId(org_id)).await?;
            usage::audit(
                &mut atx,
                usage::AuditEntry {
                    org: Some(org_id),
                    actor_kind: "platform_admin",
                    actor_user_id: Some(user.user_id),
                    action: "platform.grant_access",
                    target_type: Some("request"),
                    target_id: Some(format!("{} {}", parts.method, parts.uri.path())),
                    metadata: serde_json::json!({}),
                    ip: user.ip.as_deref(),
                },
            )
            .await?;
            atx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
            return Ok(OrgCtx { user, org: OrgId(org_id), role: Role::ReadOnlyAuditor, via_grant: true });
        }
        // Not a member: indistinguishable from a missing organization.
        Err(ApiError::NotFound)
    }
}

/// Write an audit log entry for an organization action.
pub async fn audit(
    state: &AppState,
    ctx: &OrgCtx,
    action: &str,
    target_type: &str,
    target_id: impl ToString,
    metadata: serde_json::Value,
) -> ApiResult<()> {
    let mut tx = state.db.tenant_tx(ctx.org).await?;
    usage::audit(
        &mut tx,
        usage::AuditEntry {
            org: Some(ctx.org.0),
            actor_kind: if ctx.via_grant { "platform_admin" } else { "user" },
            actor_user_id: Some(ctx.user.user_id),
            action,
            target_type: Some(target_type),
            target_id: Some(target_id.to_string()),
            metadata,
            ip: ctx.user.ip.as_deref(),
        },
    )
    .await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(())
}
