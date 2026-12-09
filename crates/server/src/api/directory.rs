//! Customers, sites, contacts, managed devices, and alerts.

use super::commit;
use crate::auth::{OrgCtx, audit};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use systemowl_database::repo::{directory, telephony::valid_e164};
use systemowl_domain::roles::Permission;
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/customers", get(list_customers).post(create_customer))
        .route("/customers/{id}", get(get_customer).put(update_customer).delete(delete_customer))
        .route("/sites", get(list_sites).post(create_site))
        .route("/contacts", get(list_contacts).post(create_contact))
        .route("/contacts/{id}", get(get_contact).put(update_contact).delete(delete_contact))
        .route("/devices", get(list_devices).post(create_device))
        .route("/devices/{id}", delete(delete_device))
        .route("/alerts", get(list_alerts).post(create_alert))
}

#[derive(Deserialize)]
pub struct Filter {
    pub customer_id: Option<Uuid>,
    pub q: Option<String>,
    pub active_only: Option<bool>,
}

async fn list_customers(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<directory::CustomerRow>>> {
    ctx.require(Permission::DirectoryRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(directory::list_customers(&mut tx).await?))
}

async fn get_customer(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<directory::CustomerRow>> {
    ctx.require(Permission::DirectoryRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(directory::get_customer(&mut tx, id).await?.ok_or(ApiError::NotFound)?))
}

fn check_customer(c: &directory::CustomerInput) -> ApiResult<()> {
    if c.name.trim().is_empty() || c.name.len() > 200 {
        return Err(ApiError::BadRequest("Customer name is required.".into()));
    }
    Ok(())
}

async fn create_customer(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Json(c): Json<directory::CustomerInput>,
) -> ApiResult<Json<directory::CustomerRow>> {
    ctx.require(Permission::DirectoryWrite)?;
    check_customer(&c)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = directory::create_customer(&mut tx, ctx.org_uuid(), &c).await?;
    commit(tx).await?;
    audit(&s, &ctx, "customer.created", "customer", row.id, json!({"name": row.name})).await?;
    Ok(Json(row))
}

async fn update_customer(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(c): Json<directory::CustomerInput>,
) -> ApiResult<Json<directory::CustomerRow>> {
    ctx.require(Permission::DirectoryWrite)?;
    check_customer(&c)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = directory::update_customer(&mut tx, id, &c).await?.ok_or(ApiError::NotFound)?;
    commit(tx).await?;
    audit(&s, &ctx, "customer.updated", "customer", id, json!({})).await?;
    Ok(Json(row))
}

async fn delete_customer(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::DirectoryWrite)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !directory::delete_customer(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "customer.deleted", "customer", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn list_sites(State(s): State<AppState>, ctx: OrgCtx, Query(f): Query<Filter>) -> ApiResult<Json<Vec<directory::SiteRow>>> {
    ctx.require(Permission::DirectoryRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(directory::list_sites(&mut tx, f.customer_id).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct SiteInput {
    #[schema(value_type = String)]
    pub customer_id: Uuid,
    pub name: String,
    #[serde(default)]
    pub address: String,
    pub timezone: Option<String>,
}

async fn create_site(State(s): State<AppState>, ctx: OrgCtx, Json(i): Json<SiteInput>) -> ApiResult<Json<directory::SiteRow>> {
    ctx.require(Permission::DirectoryWrite)?;
    if let Some(tz) = &i.timezone
        && jiff::tz::TimeZone::get(tz).is_err()
    {
        return Err(ApiError::BadRequest("Unknown time zone.".into()));
    }
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = directory::create_site(&mut tx, ctx.org_uuid(), i.customer_id, &i.name, &i.address, i.timezone.as_deref()).await?;
    commit(tx).await?;
    audit(&s, &ctx, "site.created", "site", row.id, json!({})).await?;
    Ok(Json(row))
}

async fn list_contacts(State(s): State<AppState>, ctx: OrgCtx, Query(f): Query<Filter>) -> ApiResult<Json<Vec<directory::ContactRow>>> {
    ctx.require(Permission::DirectoryRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(directory::list_contacts(&mut tx, f.customer_id, f.q.as_deref()).await?))
}

async fn get_contact(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<directory::ContactRow>> {
    ctx.require(Permission::DirectoryRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(directory::get_contact(&mut tx, id).await?.ok_or(ApiError::NotFound)?))
}

fn check_contact(c: &directory::ContactInput) -> ApiResult<()> {
    if c.first_name.trim().is_empty() || c.last_name.trim().is_empty() {
        return Err(ApiError::BadRequest("First and last name are required.".into()));
    }
    for p in [&c.phone_e164, &c.mobile_e164].into_iter().flatten() {
        if !valid_e164(p) {
            return Err(ApiError::BadRequest("Phone numbers must be E.164, e.g. +15555550123.".into()));
        }
    }
    if let Some(e) = &c.email
        && !e.contains('@')
    {
        return Err(ApiError::BadRequest("Invalid email address.".into()));
    }
    Ok(())
}

async fn create_contact(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Json(c): Json<directory::ContactInput>,
) -> ApiResult<Json<directory::ContactRow>> {
    ctx.require(Permission::DirectoryWrite)?;
    check_contact(&c)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = directory::create_contact(&mut tx, ctx.org_uuid(), &c).await?;
    commit(tx).await?;
    audit(&s, &ctx, "contact.created", "contact", row.id, json!({})).await?;
    Ok(Json(row))
}

async fn update_contact(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(c): Json<directory::ContactInput>,
) -> ApiResult<Json<directory::ContactRow>> {
    ctx.require(Permission::DirectoryWrite)?;
    check_contact(&c)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = directory::update_contact(&mut tx, id, &c).await?.ok_or(ApiError::NotFound)?;
    commit(tx).await?;
    // Changing the registered email changes the verification channel: audit it.
    audit(&s, &ctx, "contact.updated", "contact", id, json!({"verification_channel_changed": true})).await?;
    Ok(Json(row))
}

async fn delete_contact(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::DirectoryWrite)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !directory::delete_contact(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "contact.deleted", "contact", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn list_devices(State(s): State<AppState>, ctx: OrgCtx, Query(f): Query<Filter>) -> ApiResult<Json<Vec<directory::DeviceRow>>> {
    ctx.require(Permission::DirectoryRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(directory::list_devices(&mut tx, f.customer_id).await?))
}

async fn create_device(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Json(d): Json<directory::DeviceInput>,
) -> ApiResult<Json<directory::DeviceRow>> {
    ctx.require(Permission::DirectoryWrite)?;
    if d.hostname.trim().is_empty() {
        return Err(ApiError::BadRequest("Hostname is required.".into()));
    }
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = directory::create_device(&mut tx, ctx.org_uuid(), &d).await?;
    commit(tx).await?;
    audit(&s, &ctx, "device.created", "device", row.id, json!({"synthetic": d.is_synthetic})).await?;
    Ok(Json(row))
}

async fn delete_device(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::DirectoryWrite)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !directory::delete_device(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "device.deleted", "device", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn list_alerts(State(s): State<AppState>, ctx: OrgCtx, Query(f): Query<Filter>) -> ApiResult<Json<Vec<directory::AlertRow>>> {
    ctx.require(Permission::DirectoryRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(directory::list_alerts(&mut tx, f.customer_id, f.active_only.unwrap_or(true)).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct AlertInput {
    #[schema(value_type = String)]
    pub customer_id: Uuid,
    #[schema(value_type = Option<String>)]
    pub device_id: Option<Uuid>,
    pub severity: String,
    pub title: String,
}

/// Synthetic alerts for demonstrations (always flagged as synthetic).
async fn create_alert(State(s): State<AppState>, ctx: OrgCtx, Json(a): Json<AlertInput>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::DirectoryWrite)?;
    if !matches!(a.severity.as_str(), "info" | "warning" | "critical") {
        return Err(ApiError::BadRequest("severity must be info, warning, or critical".into()));
    }
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let id = directory::create_alert(&mut tx, ctx.org_uuid(), a.customer_id, a.device_id, &a.severity, &a.title, true).await?;
    commit(tx).await?;
    audit(&s, &ctx, "alert.created", "alert", id, json!({"synthetic": true})).await?;
    Ok(Json(json!({"ok": true, "id": id})))
}
