//! Organization settings, members, invitations, dashboard, usage, audit logs.

use super::commit;
use crate::auth::{OrgCtx, audit};
use crate::error::{ApiError, ApiResult};
use crate::mail::Email;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, patch};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::json;
use systemowl_database::repo::{auth as auth_repo, orgs, usage};
use systemowl_database::tokens::{hash_token, random_token};
use systemowl_domain::roles::{Permission, Role};
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(get_org).patch(update_org))
        .route("/dashboard", get(dashboard))
        .route("/members", get(members))
        .route("/members/{user_id}", patch(update_member).delete(remove_member))
        .route("/invitations", get(invitations).post(invite))
        .route("/invitations/{id}", delete(revoke_invitation))
        .route("/usage", get(usage_summary))
        .route("/usage/daily", get(usage_daily))
        .route("/audit-logs", get(audit_logs))
}

async fn get_org(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let o = orgs::get_org(&mut tx, ctx.org_uuid()).await?.ok_or(ApiError::NotFound)?;
    Ok(Json(json!({
        "organization": o,
        "role": ctx.role,
        "permissions": ctx.role.permissions(),
        "via_platform_grant": ctx.via_grant,
    })))
}

async fn update_org(State(s): State<AppState>, ctx: OrgCtx, Json(u): Json<orgs::OrgSettingsUpdate>) -> ApiResult<Json<orgs::OrgRow>> {
    ctx.require(Permission::OrgManage)?;
    if let Some(m) = &u.ticketing_mode
        && !matches!(m.as_str(), "local" | "external")
    {
        return Err(ApiError::BadRequest("ticketing_mode must be local or external".into()));
    }
    if let Some(m) = &u.rmm_mode
        && !matches!(m.as_str(), "none" | "demo" | "external")
    {
        return Err(ApiError::BadRequest("rmm_mode must be none, demo, or external".into()));
    }
    if let Some(n) = &u.transcript_notice
        && (n.trim().is_empty() || n.len() > 300)
    {
        return Err(ApiError::BadRequest("The transcription notice must be 1–300 characters.".into()));
    }
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let o = orgs::update_org(&mut tx, ctx.org_uuid(), &u).await?;
    commit(tx).await?;
    audit(&s, &ctx, "organization.updated", "organization", ctx.org, json!({})).await?;
    Ok(Json(o))
}

async fn dashboard(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<usage::DashboardMetrics>> {
    ctx.require(Permission::CallsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(usage::dashboard(&mut tx).await?))
}

async fn members(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<orgs::MemberRow>>> {
    ctx.require(Permission::MembersManage).or_else(|_| ctx.require(Permission::AuditRead))?;
    let mut tx = s.db.global_tx().await?;
    Ok(Json(orgs::list_members(&mut tx, ctx.org_uuid()).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct RoleUpdate {
    pub role: Role,
}

async fn update_member(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, user)): Path<(Uuid, Uuid)>,
    Json(r): Json<RoleUpdate>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::MembersManage)?;
    if !ctx.role.can_grant(r.role) {
        return Err(ApiError::Forbidden);
    }
    let mut tx = s.db.global_tx().await?;
    let current = orgs::membership_role(&mut tx, user, ctx.org_uuid()).await?.ok_or(ApiError::NotFound)?;
    let current: Role = current.parse().map_err(ApiError::Internal)?;
    if !ctx.role.can_grant(current) {
        return Err(ApiError::Forbidden);
    }
    if current == Role::OrganizationOwner && r.role != Role::OrganizationOwner && orgs::count_owners(&mut tx, ctx.org_uuid()).await? <= 1 {
        return Err(ApiError::BadRequest("An organization must keep at least one owner.".into()));
    }
    orgs::set_member_role(&mut tx, ctx.org_uuid(), user, r.role.as_str()).await?;
    commit(tx).await?;
    audit(&s, &ctx, "member.role_changed", "user", user, json!({"from": current, "to": r.role})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn remove_member(State(s): State<AppState>, ctx: OrgCtx, Path((_, user)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::MembersManage)?;
    let mut tx = s.db.global_tx().await?;
    let current: Role =
        orgs::membership_role(&mut tx, user, ctx.org_uuid()).await?.ok_or(ApiError::NotFound)?.parse().map_err(ApiError::Internal)?;
    if !ctx.role.can_grant(current) && user != ctx.user.user_id {
        return Err(ApiError::Forbidden);
    }
    if current == Role::OrganizationOwner && orgs::count_owners(&mut tx, ctx.org_uuid()).await? <= 1 {
        return Err(ApiError::BadRequest("An organization must keep at least one owner.".into()));
    }
    orgs::remove_member(&mut tx, ctx.org_uuid(), user).await?;
    commit(tx).await?;
    audit(&s, &ctx, "member.removed", "user", user, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn invitations(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<auth_repo::InvitationRow>>> {
    ctx.require(Permission::MembersManage)?;
    let mut tx = s.db.global_tx().await?;
    Ok(Json(auth_repo::list_invitations(&mut tx, ctx.org_uuid()).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct InviteRequest {
    pub email: String,
    pub role: Role,
}

async fn invite(State(s): State<AppState>, ctx: OrgCtx, Json(r): Json<InviteRequest>) -> ApiResult<Json<auth_repo::InvitationRow>> {
    ctx.require(Permission::MembersManage)?;
    if !ctx.role.can_grant(r.role) {
        return Err(ApiError::Forbidden);
    }
    if !r.email.contains('@') {
        return Err(ApiError::BadRequest("A valid email is required.".into()));
    }
    let token = random_token();
    let mut tx = s.db.global_tx().await?;
    let inv =
        auth_repo::create_invitation(&mut tx, ctx.org_uuid(), &r.email, r.role.as_str(), &hash_token(&token), ctx.user.user_id).await?;
    let org_name = orgs::get_org(&mut tx, ctx.org_uuid()).await?.map(|o| o.name).unwrap_or_default();
    commit(tx).await?;
    let link = format!("{}/accept-invitation?token={token}", s.cfg.public_base_url);
    let _ = s
        .mailer
        .send(Email {
            to: r.email.clone(),
            subject: format!("You've been invited to {org_name} on SystemOwl Voice"),
            body: format!("{} invited you to join {org_name}.\n\nAccept the invitation (valid 7 days):\n{link}", ctx.user.display_name),
        })
        .await;
    audit(&s, &ctx, "member.invited", "invitation", inv.id, json!({"role": r.role})).await?;
    Ok(Json(inv))
}

async fn revoke_invitation(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::MembersManage)?;
    let mut tx = s.db.global_tx().await?;
    if !auth_repo::revoke_invitation(&mut tx, ctx.org_uuid(), id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "member.invitation_revoked", "invitation", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct RangeQuery {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub days: Option<i32>,
}

async fn usage_summary(State(s): State<AppState>, ctx: OrgCtx, Query(q): Query<RangeQuery>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::UsageRead)?;
    let to = q.to.unwrap_or_else(Utc::now);
    let from = q.from.unwrap_or(to - Duration::days(30));
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let rows = usage::summary(&mut tx, from, to).await?;
    let total: f64 = rows.iter().filter_map(|r| r.estimated_cost_usd).sum();
    Ok(Json(json!({
        "from": from, "to": to, "rows": rows, "estimated_total_usd": total,
        "note": "Costs are estimates from configured pricing, not provider invoices."
    })))
}

async fn usage_daily(State(s): State<AppState>, ctx: OrgCtx, Query(q): Query<RangeQuery>) -> ApiResult<Json<Vec<usage::DailyUsageRow>>> {
    ctx.require(Permission::UsageRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(usage::daily(&mut tx, q.days.unwrap_or(30)).await?))
}

#[derive(Deserialize)]
pub struct AuditQuery {
    pub action: Option<String>,
    pub before: Option<DateTime<Utc>>,
    pub limit: Option<i64>,
}

async fn audit_logs(State(s): State<AppState>, ctx: OrgCtx, Query(q): Query<AuditQuery>) -> ApiResult<Json<Vec<usage::AuditRow>>> {
    ctx.require(Permission::AuditRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(usage::list_audit(&mut tx, q.action.as_deref(), q.limit.unwrap_or(100).clamp(1, 500), q.before).await?))
}
