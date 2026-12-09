//! Calls, transcripts, tickets, and callback requests.

use super::commit;
use crate::auth::{OrgCtx, audit};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use systemowl_database::repo::{calls, tickets};
use systemowl_domain::redact::redact_text;
use systemowl_domain::roles::Permission;
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/calls", get(list_calls))
        .route("/calls/{id}", get(call_detail))
        .route("/calls/{id}/transcript", axum::routing::delete(delete_transcript))
        .route("/tickets", get(list_tickets).post(create_ticket))
        .route("/tickets/{id}", get(get_ticket).patch(update_ticket))
        .route("/tickets/{id}/notes", post(add_note))
        .route("/callbacks", get(list_callbacks))
        .route("/callbacks/{id}", patch(update_callback))
}

#[derive(Deserialize)]
pub struct CallFilter {
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

async fn list_calls(State(s): State<AppState>, ctx: OrgCtx, Query(f): Query<CallFilter>) -> ApiResult<Json<Vec<calls::CallListRow>>> {
    ctx.require(Permission::CallsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(calls::list_calls(&mut tx, f.status.as_deref(), f.limit.unwrap_or(50).clamp(1, 200), f.offset.unwrap_or(0).max(0)).await?))
}

async fn call_detail(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<calls::CallDetail>> {
    ctx.require(Permission::CallsRead)?;
    let with_transcript = ctx.can(Permission::TranscriptsRead);
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let d = calls::call_detail(&mut tx, id, with_transcript).await?.ok_or(ApiError::NotFound)?;
    drop(tx);
    if with_transcript {
        // Transcript access is restricted and audited.
        audit(&s, &ctx, "transcript.viewed", "call_session", id, json!({})).await?;
    }
    Ok(Json(d))
}

async fn delete_transcript(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::TranscriptsDelete)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let n = calls::delete_transcript(&mut tx, id).await?;
    commit(tx).await?;
    audit(&s, &ctx, "transcript.deleted", "call_session", id, json!({"lines": n})).await?;
    Ok(Json(json!({"ok": true, "deleted_lines": n})))
}

#[derive(Deserialize)]
pub struct TicketFilter {
    pub status: Option<String>,
    pub customer_id: Option<Uuid>,
    pub limit: Option<i64>,
}

async fn list_tickets(State(s): State<AppState>, ctx: OrgCtx, Query(f): Query<TicketFilter>) -> ApiResult<Json<Vec<tickets::TicketRow>>> {
    ctx.require(Permission::TicketsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(tickets::list_tickets(&mut tx, f.status.as_deref(), f.customer_id, f.limit.unwrap_or(100).clamp(1, 500)).await?))
}

async fn get_ticket(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::TicketsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let t = tickets::get_ticket(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    let notes = tickets::notes(&mut tx, id).await?;
    Ok(Json(json!({"ticket": t, "notes": notes})))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct TicketInput {
    #[schema(value_type = Option<String>)]
    pub customer_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub contact_id: Option<Uuid>,
    pub subject: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "medium")]
    pub priority: String,
    pub category: Option<String>,
}

fn medium() -> String {
    "medium".into()
}

const STATUSES: &[&str] = &["new", "open", "in_progress", "waiting_on_customer", "resolved", "closed"];
const PRIORITIES: &[&str] = &["low", "medium", "high", "critical"];

async fn create_ticket(State(s): State<AppState>, ctx: OrgCtx, Json(t): Json<TicketInput>) -> ApiResult<Json<tickets::TicketRow>> {
    ctx.require(Permission::TicketsWrite)?;
    if t.subject.trim().is_empty() || !PRIORITIES.contains(&t.priority.as_str()) {
        return Err(ApiError::BadRequest("Subject and a valid priority are required.".into()));
    }
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = tickets::create_ticket(
        &mut tx,
        &tickets::NewTicketRow {
            org: ctx.org_uuid(),
            customer_id: t.customer_id,
            contact_id: t.contact_id,
            subject: t.subject.trim(),
            description: &redact_text(&t.description),
            priority: &t.priority,
            category: t.category.as_deref(),
            source: "technician",
            source_call_id: None,
            restricted_intake: false,
            idempotency_key: None,
        },
    )
    .await?;
    commit(tx).await?;
    audit(&s, &ctx, "ticket.created", "ticket", row.id, json!({"reference": row.reference})).await?;
    Ok(Json(row))
}

async fn update_ticket(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(u): Json<tickets::TicketUpdate>,
) -> ApiResult<Json<tickets::TicketRow>> {
    ctx.require(Permission::TicketsWrite)?;
    if u.status.as_deref().is_some_and(|x| !STATUSES.contains(&x)) || u.priority.as_deref().is_some_and(|x| !PRIORITIES.contains(&x)) {
        return Err(ApiError::BadRequest("Invalid status or priority.".into()));
    }
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = tickets::update_ticket(&mut tx, id, &u).await?.ok_or(ApiError::NotFound)?;
    commit(tx).await?;
    audit(&s, &ctx, "ticket.updated", "ticket", id, json!({"status": u.status, "priority": u.priority})).await?;
    Ok(Json(row))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct NoteInput {
    pub body: String,
    #[serde(default = "yes")]
    pub is_public: bool,
}

fn yes() -> bool {
    true
}

async fn add_note(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(n): Json<NoteInput>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::TicketsWrite)?;
    if n.body.trim().is_empty() {
        return Err(ApiError::BadRequest("Note text is required.".into()));
    }
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    tickets::get_ticket(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    tickets::add_note(&mut tx, ctx.org_uuid(), id, "technician", Some(ctx.user.user_id), &redact_text(&n.body), n.is_public, None).await?;
    commit(tx).await?;
    audit(&s, &ctx, "ticket.note_added", "ticket", id, json!({"public": n.is_public})).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct CallbackFilter {
    pub status: Option<String>,
}

async fn list_callbacks(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Query(f): Query<CallbackFilter>,
) -> ApiResult<Json<Vec<tickets::CallbackRow>>> {
    ctx.require(Permission::TicketsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(tickets::list_callbacks(&mut tx, f.status.as_deref()).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct CallbackUpdate {
    pub status: String,
}

async fn update_callback(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(u): Json<CallbackUpdate>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::TicketsWrite)?;
    if !matches!(u.status.as_str(), "open" | "completed" | "cancelled") {
        return Err(ApiError::BadRequest("Invalid status.".into()));
    }
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !tickets::set_callback_status(&mut tx, id, &u.status).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "callback.updated", "callback", id, json!({"status": u.status})).await?;
    Ok(Json(json!({"ok": true})))
}
