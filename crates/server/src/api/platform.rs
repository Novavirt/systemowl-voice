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

/// SSRF guard for administrator-configurable outbound URLs: HTTPS only, no
/// IP-literal private/loopback/link-local hosts, no localhost names.
pub fn validate_outbound_url(raw: &str) -> Result<(), String> {
    let u = url::Url::parse(raw).map_err(|_| "Invalid URL.".to_string())?;
    if u.scheme() != "https" {
        return Err("Endpoint URLs must use https.".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("Credentials in URLs are not allowed.".into());
    }
    match u.host() {
        Some(url::Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            if d == "localhost" || d.ends_with(".localhost") || d.ends_with(".internal") || d.ends_with(".local") || !d.contains('.') {
                return Err("Endpoint host is not allowed.".into());
            }
        }
        Some(url::Host::Ipv4(ip)) => {
            if ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])
            {
                return Err("Private and loopback addresses are not allowed.".into());
            }
        }
        Some(url::Host::Ipv6(ip)) => {
            let seg = ip.segments();
            if ip.is_loopback()
                || ip.is_unspecified()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || ip.to_ipv4_mapped().is_some()
            {
                return Err("Private and loopback addresses are not allowed.".into());
            }
        }
        None => return Err("URL must include a host.".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate_outbound_url as v;
    #[test]
    fn ssrf_guard() {
        assert!(v("https://api.anthropic.com").is_ok());
        for bad in [
            "http://api.example.com",
            "https://localhost/x",
            "https://127.0.0.1/",
            "https://10.0.0.5/",
            "https://169.254.169.254/latest/meta-data",
            "https://192.168.1.1/",
            "https://[::1]/",
            "https://[fd00::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://user:pw@example.com/",
            "https://metadata.internal/",
            "https://intranet/",
            "https://100.64.0.1/",
        ] {
            assert!(v(bad).is_err(), "{bad}");
        }
    }
}
