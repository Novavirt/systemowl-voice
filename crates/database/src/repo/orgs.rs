//! Organizations, memberships, and organization bootstrap.

use super::Conn;
use crate::{DbError, DbResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use systemowl_domain::agent::AgentSettings;
use systemowl_domain::escalation::EscalationPolicy;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct OrgRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub kind: String,
    pub ticketing_mode: String,
    pub rmm_mode: String,
    pub transcript_retention_days: i32,
    pub store_transcripts: bool,
    pub recording_enabled: bool,
    #[schema(value_type = Object)]
    pub limits: serde_json::Value,
    #[schema(value_type = Object)]
    pub branding: serde_json::Value,
    #[schema(value_type = Option<String>)]
    pub default_schedule_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub default_escalation_policy_id: Option<Uuid>,
    pub is_demo: bool,
    /// Spoken after the AI disclosure when transcripts are stored.
    pub transcript_notice: String,
    /// Store AI-generated, conversation-derived call summaries.
    pub store_ai_summaries: bool,
    /// Add the call summary as an internal note on tickets created during the call.
    pub attach_summaries_to_tickets: bool,
    pub created_at: DateTime<Utc>,
}

const ORG_COLS: &str = "id, name, slug, kind, ticketing_mode, rmm_mode, transcript_retention_days, store_transcripts, recording_enabled, limits, branding, default_schedule_id, default_escalation_policy_id, is_demo, transcript_notice, store_ai_summaries, attach_summaries_to_tickets, created_at";

/// Usage limits configurable per organization (stored in `organizations.limits`).
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct OrgLimits {
    pub max_concurrent_calls: u32,
    pub max_call_seconds: u32,
    pub max_calls_per_caller_per_hour: u32,
    pub max_daily_ai_tokens: u64,
    pub max_daily_estimated_spend_usd: f64,
}

impl Default for OrgLimits {
    fn default() -> Self {
        Self {
            max_concurrent_calls: 5,
            max_call_seconds: 1200,
            max_calls_per_caller_per_hour: 6,
            max_daily_ai_tokens: 5_000_000,
            max_daily_estimated_spend_usd: 50.0,
        }
    }
}

impl OrgRow {
    pub fn limits(&self) -> OrgLimits {
        serde_json::from_value(self.limits.clone()).unwrap_or_default()
    }
}

pub async fn get_org(c: &mut Conn, id: Uuid) -> DbResult<Option<OrgRow>> {
    Ok(sqlx::query_as::<_, OrgRow>(sqlx::AssertSqlSafe(format!("SELECT {ORG_COLS} FROM organizations WHERE id = $1")))
        .bind(id)
        .fetch_optional(c)
        .await?)
}

pub async fn create_org(c: &mut Conn, id: Uuid, name: &str, slug: &str, kind: &str, is_demo: bool) -> DbResult<OrgRow> {
    sqlx::query_as::<_, OrgRow>(sqlx::AssertSqlSafe(format!(
        "INSERT INTO organizations (id, name, slug, kind, is_demo, limits) VALUES ($1, $2, $3, $4, $5, $6) RETURNING {ORG_COLS}"
    )))
    .bind(id)
    .bind(name.trim())
    .bind(slug)
    .bind(kind)
    .bind(is_demo)
    .bind(serde_json::to_value(OrgLimits::default()).unwrap_or_default())
    .fetch_one(c)
    .await
    .map_err(DbError::from_sqlx)
}

#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
pub struct OrgSettingsUpdate {
    pub name: Option<String>,
    pub ticketing_mode: Option<String>,
    pub rmm_mode: Option<String>,
    pub transcript_retention_days: Option<i32>,
    pub store_transcripts: Option<bool>,
    pub transcript_notice: Option<String>,
    pub store_ai_summaries: Option<bool>,
    pub attach_summaries_to_tickets: Option<bool>,
    pub limits: Option<OrgLimits>,
    #[schema(value_type = Option<Object>)]
    pub branding: Option<serde_json::Value>,
    #[schema(value_type = Option<String>)]
    pub default_schedule_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub default_escalation_policy_id: Option<Uuid>,
}

pub async fn update_org(c: &mut Conn, id: Uuid, u: &OrgSettingsUpdate) -> DbResult<OrgRow> {
    sqlx::query_as::<_, OrgRow>(sqlx::AssertSqlSafe(format!(
        "UPDATE organizations SET
            name = coalesce($2, name),
            ticketing_mode = coalesce($3, ticketing_mode),
            rmm_mode = coalesce($4, rmm_mode),
            transcript_retention_days = coalesce($5, transcript_retention_days),
            store_transcripts = coalesce($6, store_transcripts),
            limits = coalesce($7, limits),
            branding = coalesce($8, branding),
            default_schedule_id = coalesce($9, default_schedule_id),
            default_escalation_policy_id = coalesce($10, default_escalation_policy_id),
            transcript_notice = coalesce($11, transcript_notice),
            store_ai_summaries = coalesce($12, store_ai_summaries),
            attach_summaries_to_tickets = coalesce($13, attach_summaries_to_tickets),
            updated_at = now()
         WHERE id = $1 RETURNING {ORG_COLS}"
    )))
    .bind(id)
    .bind(&u.name)
    .bind(&u.ticketing_mode)
    .bind(&u.rmm_mode)
    .bind(u.transcript_retention_days)
    .bind(u.store_transcripts)
    .bind(u.limits.as_ref().map(|l| serde_json::to_value(l).unwrap_or_default()))
    .bind(&u.branding)
    .bind(u.default_schedule_id)
    .bind(u.default_escalation_policy_id)
    .bind(&u.transcript_notice)
    .bind(u.store_ai_summaries)
    .bind(u.attach_summaries_to_tickets)
    .fetch_one(c)
    .await
    .map_err(DbError::from_sqlx)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct MembershipRow {
    #[schema(value_type = String)]
    pub organization_id: Uuid,
    pub organization_name: String,
    pub organization_kind: String,
    pub role: String,
}

pub async fn memberships_for_user(c: &mut Conn, user: Uuid) -> DbResult<Vec<MembershipRow>> {
    Ok(sqlx::query_as::<_, MembershipRow>(
        "SELECT o.id AS organization_id, o.name AS organization_name, o.kind AS organization_kind, m.role
         FROM organization_memberships m JOIN organizations o ON o.id = m.organization_id
         WHERE m.user_id = $1 ORDER BY o.name",
    )
    .bind(user)
    .fetch_all(c)
    .await?)
}

pub async fn membership_role(c: &mut Conn, user: Uuid, org: Uuid) -> DbResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT role FROM organization_memberships WHERE user_id = $1 AND organization_id = $2")
        .bind(user)
        .bind(org)
        .fetch_optional(c)
        .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct MemberRow {
    #[schema(value_type = String)]
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub role: String,
    pub created_at: DateTime<Utc>,
}

pub async fn list_members(c: &mut Conn, org: Uuid) -> DbResult<Vec<MemberRow>> {
    Ok(sqlx::query_as::<_, MemberRow>(
        "SELECT u.id AS user_id, u.email, u.display_name, m.role, m.created_at
         FROM organization_memberships m JOIN users u ON u.id = m.user_id
         WHERE m.organization_id = $1 ORDER BY u.display_name",
    )
    .bind(org)
    .fetch_all(c)
    .await?)
}

pub async fn add_member(c: &mut Conn, org: Uuid, user: Uuid, role: &str) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO organization_memberships (id, organization_id, user_id, role) VALUES ($1, $2, $3, $4)
         ON CONFLICT (organization_id, user_id) DO UPDATE SET role = EXCLUDED.role",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(user)
    .bind(role)
    .execute(c)
    .await?;
    Ok(())
}

pub async fn set_member_role(c: &mut Conn, org: Uuid, user: Uuid, role: &str) -> DbResult<bool> {
    Ok(sqlx::query("UPDATE organization_memberships SET role = $3 WHERE organization_id = $1 AND user_id = $2")
        .bind(org)
        .bind(user)
        .bind(role)
        .execute(c)
        .await?
        .rows_affected()
        > 0)
}

pub async fn remove_member(c: &mut Conn, org: Uuid, user: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM organization_memberships WHERE organization_id = $1 AND user_id = $2")
        .bind(org)
        .bind(user)
        .execute(c)
        .await?
        .rows_affected()
        > 0)
}

pub async fn count_owners(c: &mut Conn, org: Uuid) -> DbResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM organization_memberships WHERE organization_id = $1 AND role = 'organization_owner'")
        .bind(org)
        .fetch_one(c)
        .await?)
}

pub struct Bootstrapped {
    pub schedule_id: Uuid,
    pub policy_id: Uuid,
    pub knowledge_base_id: Uuid,
    pub agent_id: Uuid,
    pub internal_customer_id: Option<Uuid>,
}

/// Create default records for a new organization. Must run inside
/// `Db::tenant_tx(org)` after `create_org`.
pub async fn bootstrap_org(c: &mut Conn, org: &OrgRow, timezone: &str) -> DbResult<Bootstrapped> {
    sqlx::query("INSERT INTO ticket_sequences (organization_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(org.id).execute(&mut *c).await?;

    // Default business hours: Monday–Friday 08:00–17:00 local time.
    let windows = systemowl_domain::hours::weekday_windows(&systemowl_domain::hours::MON_FRI, (8, 0), (17, 0));
    let schedule_id = super::policies::create_schedule(&mut *c, org.id, "Standard business hours", timezone, &windows).await?;

    let policy = EscalationPolicy::default_policy(vec![], vec![]);
    let policy_id = super::policies::create_policy(&mut *c, org.id, &policy).await?;

    sqlx::query("UPDATE organizations SET default_schedule_id = $2, default_escalation_policy_id = $3 WHERE id = $1")
        .bind(org.id)
        .bind(schedule_id)
        .bind(policy_id)
        .execute(&mut *c)
        .await?;

    let internal_customer_id = if org.kind == "internal_it" {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO customers (id, organization_id, name, plan, is_internal_default) VALUES ($1, $2, $3, 'Internal', true)")
            .bind(id)
            .bind(org.id)
            .bind(format!("{} Employees", org.name))
            .execute(&mut *c)
            .await?;
        Some(id)
    } else {
        None
    };

    let knowledge_base_id =
        super::knowledge::create_kb(&mut *c, org.id, None, "General IT knowledge", "Organization-wide procedures").await?;

    let settings = AgentSettings {
        greeting: format!(
            "Thank you for calling {} IT support. You're speaking with an AI support assistant. How can I help you today?",
            org.name
        ),
        ..Default::default()
    };
    let agent_id = super::agents::create_agent(&mut *c, org.id, "General IT Service Desk", "Default service desk agent", &settings).await?;

    Ok(Bootstrapped { schedule_id, policy_id, knowledge_base_id, agent_id, internal_customer_id })
}
