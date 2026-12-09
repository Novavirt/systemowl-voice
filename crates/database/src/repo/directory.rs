//! Customers, sites, contacts, managed devices, and monitoring alerts.
//! All functions must run inside `Db::tenant_tx` (RLS scopes rows to the org).

use super::Conn;
use crate::{DbError, DbResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct CustomerRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub name: String,
    pub plan: Option<String>,
    pub is_internal_default: bool,
    #[schema(value_type = Option<String>)]
    pub schedule_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub escalation_policy_id: Option<Uuid>,
    pub notes: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct CustomerInput {
    pub name: String,
    pub plan: Option<String>,
    #[schema(value_type = Option<String>)]
    pub schedule_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub escalation_policy_id: Option<Uuid>,
    #[serde(default)]
    pub notes: String,
}

const CUSTOMER_COLS: &str = "id, name, plan, is_internal_default, schedule_id, escalation_policy_id, notes, created_at";

pub async fn list_customers(c: &mut Conn) -> DbResult<Vec<CustomerRow>> {
    Ok(sqlx::query_as::<_, CustomerRow>(sqlx::AssertSqlSafe(format!("SELECT {CUSTOMER_COLS} FROM customers ORDER BY name")))
        .fetch_all(c)
        .await?)
}

pub async fn get_customer(c: &mut Conn, id: Uuid) -> DbResult<Option<CustomerRow>> {
    Ok(sqlx::query_as::<_, CustomerRow>(sqlx::AssertSqlSafe(format!("SELECT {CUSTOMER_COLS} FROM customers WHERE id = $1")))
        .bind(id)
        .fetch_optional(c)
        .await?)
}

pub async fn create_customer(c: &mut Conn, org: Uuid, i: &CustomerInput) -> DbResult<CustomerRow> {
    sqlx::query_as::<_, CustomerRow>(sqlx::AssertSqlSafe(format!(
        "INSERT INTO customers (id, organization_id, name, plan, schedule_id, escalation_policy_id, notes)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {CUSTOMER_COLS}"
    )))
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(i.name.trim())
    .bind(&i.plan)
    .bind(i.schedule_id)
    .bind(i.escalation_policy_id)
    .bind(&i.notes)
    .fetch_one(c)
    .await
    .map_err(DbError::from_sqlx)
}

pub async fn update_customer(c: &mut Conn, id: Uuid, i: &CustomerInput) -> DbResult<Option<CustomerRow>> {
    sqlx::query_as::<_, CustomerRow>(sqlx::AssertSqlSafe(format!(
        "UPDATE customers SET name = $2, plan = $3, schedule_id = $4, escalation_policy_id = $5, notes = $6, updated_at = now()
         WHERE id = $1 RETURNING {CUSTOMER_COLS}"
    )))
    .bind(id)
    .bind(i.name.trim())
    .bind(&i.plan)
    .bind(i.schedule_id)
    .bind(i.escalation_policy_id)
    .bind(&i.notes)
    .fetch_optional(c)
    .await
    .map_err(DbError::from_sqlx)
}

pub async fn delete_customer(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM customers WHERE id = $1 AND NOT is_internal_default").bind(id).execute(c).await?.rows_affected() > 0)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct SiteRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = String)]
    pub customer_id: Uuid,
    pub name: String,
    pub address: String,
    pub timezone: Option<String>,
}

pub async fn list_sites(c: &mut Conn, customer: Option<Uuid>) -> DbResult<Vec<SiteRow>> {
    Ok(sqlx::query_as::<_, SiteRow>(
        "SELECT id, customer_id, name, address, timezone FROM customer_sites WHERE ($1::uuid IS NULL OR customer_id = $1) ORDER BY name",
    )
    .bind(customer)
    .fetch_all(c)
    .await?)
}

pub async fn create_site(c: &mut Conn, org: Uuid, customer: Uuid, name: &str, address: &str, tz: Option<&str>) -> DbResult<SiteRow> {
    sqlx::query_as::<_, SiteRow>(
        "INSERT INTO customer_sites (id, organization_id, customer_id, name, address, timezone) VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, customer_id, name, address, timezone",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(customer)
    .bind(name)
    .bind(address)
    .bind(tz)
    .fetch_one(c)
    .await
    .map_err(DbError::from_sqlx)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct ContactRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = String)]
    pub customer_id: Uuid,
    pub customer_name: String,
    #[schema(value_type = Option<String>)]
    pub site_id: Option<Uuid>,
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone_e164: Option<String>,
    pub mobile_e164: Option<String>,
    pub title: Option<String>,
    pub is_vip: bool,
    pub active: bool,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct ContactInput {
    #[schema(value_type = String)]
    pub customer_id: Uuid,
    #[schema(value_type = Option<String>)]
    pub site_id: Option<Uuid>,
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone_e164: Option<String>,
    pub mobile_e164: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub is_vip: bool,
    #[serde(default = "yes")]
    pub active: bool,
}

fn yes() -> bool {
    true
}

const CONTACT_SELECT: &str = "SELECT ct.id, ct.customer_id, cu.name AS customer_name, ct.site_id, ct.first_name, ct.last_name,
    ct.email, ct.phone_e164, ct.mobile_e164, ct.title, ct.is_vip, ct.active
    FROM contacts ct JOIN customers cu ON cu.id = ct.customer_id";

pub async fn list_contacts(c: &mut Conn, customer: Option<Uuid>, q: Option<&str>) -> DbResult<Vec<ContactRow>> {
    Ok(sqlx::query_as::<_, ContactRow>(sqlx::AssertSqlSafe(format!(
        "{CONTACT_SELECT} WHERE ($1::uuid IS NULL OR ct.customer_id = $1)
           AND ($2::text IS NULL OR (ct.first_name || ' ' || ct.last_name || ' ' || coalesce(ct.email, '')) ILIKE '%' || $2 || '%')
         ORDER BY ct.last_name, ct.first_name LIMIT 500"
    )))
    .bind(customer)
    .bind(q)
    .fetch_all(c)
    .await?)
}

pub async fn get_contact(c: &mut Conn, id: Uuid) -> DbResult<Option<ContactRow>> {
    Ok(sqlx::query_as::<_, ContactRow>(sqlx::AssertSqlSafe(format!("{CONTACT_SELECT} WHERE ct.id = $1")))
        .bind(id)
        .fetch_optional(c)
        .await?)
}

pub async fn create_contact(c: &mut Conn, org: Uuid, i: &ContactInput) -> DbResult<ContactRow> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO contacts (id, organization_id, customer_id, site_id, first_name, last_name, email, phone_e164, mobile_e164, title, is_vip, active)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(org)
    .bind(i.customer_id)
    .bind(i.site_id)
    .bind(i.first_name.trim())
    .bind(i.last_name.trim())
    .bind(i.email.as_deref().map(str::trim))
    .bind(&i.phone_e164)
    .bind(&i.mobile_e164)
    .bind(&i.title)
    .bind(i.is_vip)
    .bind(i.active)
    .execute(&mut *c)
    .await
    .map_err(DbError::from_sqlx)?;
    get_contact(c, id).await?.ok_or(DbError::NotFound)
}

pub async fn update_contact(c: &mut Conn, id: Uuid, i: &ContactInput) -> DbResult<Option<ContactRow>> {
    let n = sqlx::query(
        "UPDATE contacts SET customer_id = $2, site_id = $3, first_name = $4, last_name = $5, email = $6, phone_e164 = $7,
            mobile_e164 = $8, title = $9, is_vip = $10, active = $11, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(i.customer_id)
    .bind(i.site_id)
    .bind(i.first_name.trim())
    .bind(i.last_name.trim())
    .bind(i.email.as_deref().map(str::trim))
    .bind(&i.phone_e164)
    .bind(&i.mobile_e164)
    .bind(&i.title)
    .bind(i.is_vip)
    .bind(i.active)
    .execute(&mut *c)
    .await
    .map_err(DbError::from_sqlx)?
    .rows_affected();
    if n == 0 {
        return Ok(None);
    }
    get_contact(c, id).await
}

pub async fn delete_contact(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM contacts WHERE id = $1").bind(id).execute(c).await?.rows_affected() > 0)
}

/// Caller identification: active contacts whose phone or mobile matches.
/// Returns `None` when zero or several contacts match (ambiguous caller ID is
/// treated as unrecognized).
pub async fn contact_by_phone(c: &mut Conn, phone: &str) -> DbResult<Option<ContactRow>> {
    let rows = sqlx::query_as::<_, ContactRow>(sqlx::AssertSqlSafe(format!(
        "{CONTACT_SELECT} WHERE ct.active AND (ct.phone_e164 = $1 OR ct.mobile_e164 = $1) LIMIT 2"
    )))
    .bind(phone)
    .fetch_all(c)
    .await?;
    Ok(if rows.len() == 1 { rows.into_iter().next() } else { None })
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct DeviceRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = String)]
    pub customer_id: Uuid,
    #[schema(value_type = Option<String>)]
    pub site_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub assigned_contact_id: Option<Uuid>,
    pub hostname: String,
    pub device_type: String,
    pub os: Option<String>,
    pub online: bool,
    pub last_seen_at: Option<DateTime<Utc>>,
    #[schema(value_type = Object)]
    pub health: serde_json::Value,
    pub is_synthetic: bool,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct DeviceInput {
    #[schema(value_type = String)]
    pub customer_id: Uuid,
    #[schema(value_type = Option<String>)]
    pub site_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub assigned_contact_id: Option<Uuid>,
    pub hostname: String,
    #[serde(default = "ws")]
    pub device_type: String,
    pub os: Option<String>,
    #[serde(default)]
    pub online: bool,
    #[schema(value_type = Option<Object>)]
    pub health: Option<serde_json::Value>,
    #[serde(default)]
    pub is_synthetic: bool,
}

fn ws() -> String {
    "workstation".into()
}

const DEVICE_COLS: &str =
    "id, customer_id, site_id, assigned_contact_id, hostname, device_type, os, online, last_seen_at, health, is_synthetic";

pub async fn list_devices(c: &mut Conn, customer: Option<Uuid>) -> DbResult<Vec<DeviceRow>> {
    Ok(sqlx::query_as::<_, DeviceRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DEVICE_COLS} FROM managed_devices WHERE ($1::uuid IS NULL OR customer_id = $1) ORDER BY hostname LIMIT 1000"
    )))
    .bind(customer)
    .fetch_all(c)
    .await?)
}

pub async fn create_device(c: &mut Conn, org: Uuid, i: &DeviceInput) -> DbResult<DeviceRow> {
    sqlx::query_as::<_, DeviceRow>(sqlx::AssertSqlSafe(format!(
        "INSERT INTO managed_devices (id, organization_id, customer_id, site_id, assigned_contact_id, hostname, device_type, os, online, last_seen_at, health, is_synthetic)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now(), $10, $11) RETURNING {DEVICE_COLS}"
    )))
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(i.customer_id)
    .bind(i.site_id)
    .bind(i.assigned_contact_id)
    .bind(i.hostname.trim())
    .bind(&i.device_type)
    .bind(&i.os)
    .bind(i.online)
    .bind(i.health.clone().unwrap_or_else(|| serde_json::json!({})))
    .bind(i.is_synthetic)
    .fetch_one(c)
    .await
    .map_err(DbError::from_sqlx)
}

pub async fn delete_device(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM managed_devices WHERE id = $1").bind(id).execute(c).await?.rows_affected() > 0)
}

/// Devices a contact may ask about: assigned to them, or unassigned shared
/// devices at their site. Optional hostname substring filter.
pub async fn devices_for_contact(c: &mut Conn, contact: Uuid, hint: Option<&str>) -> DbResult<Vec<DeviceRow>> {
    Ok(sqlx::query_as::<_, DeviceRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DEVICE_COLS} FROM managed_devices d
         WHERE d.customer_id = (SELECT customer_id FROM contacts WHERE id = $1)
           AND (d.assigned_contact_id = $1
                OR (d.assigned_contact_id IS NULL AND d.site_id IS NOT DISTINCT FROM (SELECT site_id FROM contacts WHERE id = $1)))
           AND ($2::text IS NULL OR d.hostname ILIKE '%' || $2 || '%')
         ORDER BY d.hostname LIMIT 20"
    )))
    .bind(contact)
    .bind(hint)
    .fetch_all(c)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct AlertRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = String)]
    pub customer_id: Uuid,
    pub hostname: Option<String>,
    pub severity: String,
    pub title: String,
    pub raised_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub is_synthetic: bool,
}

pub async fn list_alerts(c: &mut Conn, customer: Option<Uuid>, active_only: bool) -> DbResult<Vec<AlertRow>> {
    Ok(sqlx::query_as::<_, AlertRow>(
        "SELECT a.id, a.customer_id, d.hostname, a.severity, a.title, a.raised_at, a.resolved_at, a.is_synthetic
         FROM device_alerts a LEFT JOIN managed_devices d ON d.id = a.device_id
         WHERE ($1::uuid IS NULL OR a.customer_id = $1) AND (NOT $2 OR a.resolved_at IS NULL)
         ORDER BY a.raised_at DESC LIMIT 200",
    )
    .bind(customer)
    .bind(active_only)
    .fetch_all(c)
    .await?)
}

pub async fn create_alert(
    c: &mut Conn,
    org: Uuid,
    customer: Uuid,
    device: Option<Uuid>,
    severity: &str,
    title: &str,
    synthetic: bool,
) -> DbResult<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO device_alerts (id, organization_id, customer_id, device_id, severity, title, is_synthetic) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(org)
    .bind(customer)
    .bind(device)
    .bind(severity)
    .bind(title)
    .bind(synthetic)
    .execute(c)
    .await
    .map_err(DbError::from_sqlx)?;
    Ok(id)
}
