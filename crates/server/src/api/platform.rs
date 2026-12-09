//! Platform administration: audited break-glass access grants and helpers.

use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use systemowl_database::repo::{auth as auth_repo, usage};
use systemowl_domain::OrgId;
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new().route("/platform/access-grants", post(create_grant))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct GrantRequest {
    #[schema(value_type = String)]
    pub organization_id: Uuid,
    /// Mandatory justification (e.g. support ticket reference).
    pub reason: String,
    #[serde(default = "one")]
    pub hours: i64,
}

fn one() -> i64 {
    1
}

/// Platform administrators have no tenant access by default. This creates a
/// short-lived, audited grant (read-only) recorded in both the platform and
/// the tenant's audit log, so the organization can see it.
async fn create_grant(State(s): State<AppState>, user: AuthUser, Json(r): Json<GrantRequest>) -> ApiResult<Json<serde_json::Value>> {
    if !user.is_platform_admin {
        return Err(ApiError::Forbidden);
    }
    if r.reason.trim().len() < 10 {
        return Err(ApiError::BadRequest("A specific reason (at least 10 characters) is required.".into()));
    }
    let hours = r.hours.clamp(1, 8);
    let mut tx = s.db.global_tx().await?;
    let id = auth_repo::create_platform_grant(&mut tx, user.user_id, r.organization_id, r.reason.trim(), hours).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    let mut atx = s.db.tenant_tx(OrgId(r.organization_id)).await?;
    usage::audit(
        &mut atx,
        usage::AuditEntry {
            org: Some(r.organization_id),
            actor_kind: "platform_admin",
            actor_user_id: Some(user.user_id),
            action: "platform.access_granted",
            target_type: Some("organization"),
            target_id: Some(r.organization_id.to_string()),
            metadata: json!({"reason": r.reason, "hours": hours, "grant_id": id}),
            ip: user.ip.as_deref(),
        },
    )
    .await?;
    atx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(json!({"ok": true, "grant_id": id, "expires_in_hours": hours})))
}
