//! Business-hour schedules, escalation policies, and escalation destinations.

use super::commit;
use crate::auth::{OrgCtx, audit};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use systemowl_database::repo::{policies, telephony::valid_e164};
use systemowl_domain::escalation::{EscalationAction, EscalationPolicy};
use systemowl_domain::hours::{HoursState, Schedule};
use systemowl_domain::roles::Permission;
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/schedules", get(list_schedules).post(create_schedule))
        .route("/schedules/{id}", put(update_schedule).delete(delete_schedule))
        .route("/schedules/{id}/status", get(schedule_status))
        .route("/escalation-policies", get(list_policies).post(create_policy))
        .route("/escalation-policies/{id}", put(update_policy).delete(delete_policy))
        .route("/escalation-destinations", get(list_destinations).post(create_destination))
        .route("/escalation-destinations/{id}", put(update_destination).delete(delete_destination))
}

async fn list_schedules(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<policies::ScheduleRecord>>> {
    ctx.require(Permission::AgentsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(policies::list_schedules(&mut tx).await?))
}

fn check_schedule(sc: &Schedule) -> ApiResult<()> {
    if sc.name.trim().is_empty() {
        return Err(ApiError::BadRequest("Schedule name is required.".into()));
    }
    sc.validate().map_err(|e| ApiError::BadRequest(e.to_string()))?;
    Ok(())
}

async fn create_schedule(State(s): State<AppState>, ctx: OrgCtx, Json(sc): Json<Schedule>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::PoliciesManage)?;
    check_schedule(&sc)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let id = policies::create_schedule(&mut tx, ctx.org_uuid(), &sc.name, &sc.timezone, &sc.windows).await?;
    policies::update_schedule(&mut tx, ctx.org_uuid(), id, &sc).await?;
    commit(tx).await?;
    audit(&s, &ctx, "schedule.created", "schedule", id, json!({})).await?;
    Ok(Json(json!({"id": id})))
}

async fn update_schedule(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(sc): Json<Schedule>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::PoliciesManage)?;
    check_schedule(&sc)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    policies::update_schedule(&mut tx, ctx.org_uuid(), id, &sc).await?;
    commit(tx).await?;
    audit(&s, &ctx, "schedule.updated", "schedule", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_schedule(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::PoliciesManage)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !policies::delete_schedule(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "schedule.deleted", "schedule", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn schedule_status(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::AgentsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let sc = policies::load_schedule(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    let st = sc.evaluate(jiff::Timestamp::now()).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    Ok(Json(json!({
        "open": st.is_open(),
        "state": st,
        "description": sc.describe(),
        "closes_at": match &st { HoursState::Open { closes_at } => Some(closes_at.to_string()), _ => None },
    })))
}

async fn list_policies(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<policies::PolicyRow>>> {
    ctx.require(Permission::AgentsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(policies::list_policies(&mut tx).await?))
}

/// Validate a policy: every referenced destination must belong to this org.
async fn check_policy(s: &AppState, ctx: &OrgCtx, p: &EscalationPolicy) -> ApiResult<()> {
    if p.name.trim().is_empty() || p.rules.len() > 50 {
        return Err(ApiError::BadRequest("Policy name is required and at most 50 rules are allowed.".into()));
    }
    let ids: Vec<Uuid> = p
        .rules
        .iter()
        .filter_map(|r| match &r.action {
            EscalationAction::Transfer { destination_ids, .. } => Some(destination_ids.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    if !ids.is_empty() {
        let mut tx = s.db.tenant_tx(ctx.org).await?;
        let found = policies::destinations_by_ids(&mut tx, &ids).await?;
        if found.len() != ids.iter().collect::<std::collections::HashSet<_>>().len() {
            return Err(ApiError::BadRequest("A rule references an unknown escalation destination.".into()));
        }
    }
    Ok(())
}

async fn create_policy(State(s): State<AppState>, ctx: OrgCtx, Json(p): Json<EscalationPolicy>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::PoliciesManage)?;
    check_policy(&s, &ctx, &p).await?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let id = policies::create_policy(&mut tx, ctx.org_uuid(), &p).await?;
    commit(tx).await?;
    audit(&s, &ctx, "escalation_policy.created", "escalation_policy", id, json!({})).await?;
    Ok(Json(json!({"id": id})))
}

async fn update_policy(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(p): Json<EscalationPolicy>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::PoliciesManage)?;
    check_policy(&s, &ctx, &p).await?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !policies::update_policy(&mut tx, id, &p).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "escalation_policy.updated", "escalation_policy", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_policy(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::PoliciesManage)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !policies::delete_policy(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "escalation_policy.deleted", "escalation_policy", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn list_destinations(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<policies::DestinationRow>>> {
    ctx.require(Permission::AgentsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(policies::list_destinations(&mut tx).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct DestinationInput {
    pub label: String,
    /// `phone`, `sip`, or `queue`.
    pub kind: String,
    pub target: String,
    #[serde(default = "yes")]
    pub available: bool,
}

fn yes() -> bool {
    true
}

fn check_destination(d: &DestinationInput) -> ApiResult<()> {
    let ok = match d.kind.as_str() {
        "phone" => valid_e164(&d.target),
        "sip" => d.target.starts_with("sip:") && d.target.len() < 256 && !d.target.contains(char::is_whitespace),
        "queue" => !d.target.trim().is_empty(),
        _ => false,
    };
    if !ok || d.label.trim().is_empty() {
        return Err(ApiError::BadRequest("Destination needs a label and a valid E.164 number, sip: URI, or queue name.".into()));
    }
    Ok(())
}

async fn create_destination(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Json(d): Json<DestinationInput>,
) -> ApiResult<Json<policies::DestinationRow>> {
    ctx.require(Permission::PoliciesManage)?;
    check_destination(&d)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = policies::create_destination(&mut tx, ctx.org_uuid(), &d.label, &d.kind, &d.target, d.available).await?;
    commit(tx).await?;
    audit(&s, &ctx, "escalation_destination.created", "escalation_destination", row.id, json!({"kind": d.kind})).await?;
    Ok(Json(row))
}

async fn update_destination(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(d): Json<DestinationInput>,
) -> ApiResult<Json<policies::DestinationRow>> {
    ctx.require(Permission::PoliciesManage)?;
    check_destination(&d)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = policies::update_destination(&mut tx, id, &d.label, &d.kind, &d.target, d.available).await?.ok_or(ApiError::NotFound)?;
    commit(tx).await?;
    audit(&s, &ctx, "escalation_destination.updated", "escalation_destination", id, json!({"available": d.available})).await?;
    Ok(Json(row))
}

async fn delete_destination(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::PoliciesManage)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !policies::delete_destination(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "escalation_destination.deleted", "escalation_destination", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}
