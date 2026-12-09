//! Voice agents with draft configuration and immutable published versions.

use super::Conn;
use crate::{DbError, DbResult};
use chrono::{DateTime, Utc};
use serde::Serialize;
use systemowl_domain::agent::AgentSettings;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct AgentRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    #[schema(value_type = Object)]
    pub draft_config: serde_json::Value,
    #[schema(value_type = Option<String>)]
    pub published_version_id: Option<Uuid>,
    pub published_version: Option<i32>,
    pub published_at: Option<DateTime<Utc>>,
    /// Whether the draft differs from the published version.
    pub has_unpublished_changes: bool,
    pub updated_at: DateTime<Utc>,
}

const AGENT_SELECT: &str = "SELECT a.id, a.name, a.description, a.enabled, a.draft_config, a.published_version_id,
    v.version AS published_version, v.published_at,
    (v.config IS DISTINCT FROM a.draft_config) AS has_unpublished_changes, a.updated_at
    FROM voice_agents a LEFT JOIN voice_agent_versions v ON v.id = a.published_version_id";

pub async fn create_agent(c: &mut Conn, org: Uuid, name: &str, description: &str, s: &AgentSettings) -> DbResult<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO voice_agents (id, organization_id, name, description, draft_config) VALUES ($1, $2, $3, $4, $5)")
        .bind(id)
        .bind(org)
        .bind(name.trim())
        .bind(description)
        .bind(serde_json::to_value(s).unwrap_or_default())
        .execute(c)
        .await
        .map_err(DbError::from_sqlx)?;
    Ok(id)
}

pub async fn list_agents(c: &mut Conn) -> DbResult<Vec<AgentRow>> {
    Ok(sqlx::query_as::<_, AgentRow>(sqlx::AssertSqlSafe(format!("{AGENT_SELECT} ORDER BY a.name"))).fetch_all(c).await?)
}

pub async fn get_agent(c: &mut Conn, id: Uuid) -> DbResult<Option<AgentRow>> {
    Ok(sqlx::query_as::<_, AgentRow>(sqlx::AssertSqlSafe(format!("{AGENT_SELECT} WHERE a.id = $1"))).bind(id).fetch_optional(c).await?)
}

pub async fn update_agent(c: &mut Conn, id: Uuid, name: &str, description: &str, enabled: bool, s: &AgentSettings) -> DbResult<bool> {
    Ok(sqlx::query(
        "UPDATE voice_agents SET name = $2, description = $3, enabled = $4, draft_config = $5, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(name.trim())
    .bind(description)
    .bind(enabled)
    .bind(serde_json::to_value(s).unwrap_or_default())
    .execute(c)
    .await
    .map_err(DbError::from_sqlx)?
    .rows_affected()
        > 0)
}

pub async fn delete_agent(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    sqlx::query("UPDATE voice_agents SET published_version_id = NULL WHERE id = $1").bind(id).execute(&mut *c).await?;
    Ok(sqlx::query("DELETE FROM voice_agents WHERE id = $1").bind(id).execute(c).await.map_err(DbError::from_sqlx)?.rows_affected() > 0)
}

/// Freeze the current draft as a new immutable version and make it live.
pub async fn publish(c: &mut Conn, org: Uuid, agent: Uuid, user: Option<Uuid>) -> DbResult<(Uuid, i32)> {
    let draft: serde_json::Value = sqlx::query_scalar("SELECT draft_config FROM voice_agents WHERE id = $1 FOR UPDATE")
        .bind(agent)
        .fetch_optional(&mut *c)
        .await?
        .ok_or(DbError::NotFound)?;
    let settings: AgentSettings = serde_json::from_value(draft.clone()).map_err(|e| DbError::Invalid(e.to_string()))?;
    settings.validate().map_err(DbError::Invalid)?;
    let next: i32 = sqlx::query_scalar("SELECT coalesce(max(version), 0) + 1 FROM voice_agent_versions WHERE agent_id = $1")
        .bind(agent)
        .fetch_one(&mut *c)
        .await?;
    let vid = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO voice_agent_versions (id, organization_id, agent_id, version, config, published_by) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(vid)
    .bind(org)
    .bind(agent)
    .bind(next)
    .bind(&draft)
    .bind(user)
    .execute(&mut *c)
    .await?;
    sqlx::query("UPDATE voice_agents SET published_version_id = $2, updated_at = now() WHERE id = $1")
        .bind(agent)
        .bind(vid)
        .execute(c)
        .await?;
    Ok((vid, next))
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct VersionRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub version: i32,
    #[schema(value_type = Object)]
    pub config: serde_json::Value,
    pub published_at: DateTime<Utc>,
}

pub async fn list_versions(c: &mut Conn, agent: Uuid) -> DbResult<Vec<VersionRow>> {
    Ok(sqlx::query_as::<_, VersionRow>(
        "SELECT id, version, config, published_at FROM voice_agent_versions WHERE agent_id = $1 ORDER BY version DESC",
    )
    .bind(agent)
    .fetch_all(c)
    .await?)
}

/// The live (published) configuration used by calls.
pub struct PublishedAgent {
    pub agent_id: Uuid,
    pub version_id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub settings: AgentSettings,
}

pub async fn published(c: &mut Conn, agent: Uuid) -> DbResult<Option<PublishedAgent>> {
    let row: Option<(Uuid, Uuid, String, bool, serde_json::Value)> = sqlx::query_as(
        "SELECT a.id, v.id, a.name, a.enabled, v.config FROM voice_agents a
         JOIN voice_agent_versions v ON v.id = a.published_version_id WHERE a.id = $1",
    )
    .bind(agent)
    .fetch_optional(c)
    .await?;
    Ok(row.map(|(agent_id, version_id, name, enabled, cfg)| PublishedAgent {
        agent_id,
        version_id,
        name,
        enabled,
        settings: serde_json::from_value(cfg).unwrap_or_default(),
    }))
}

/// The exact version recorded for a call at admission (falls back to the
/// current live version only when no version was recorded). Guarantees a
/// call uses one consistent configuration even if a new version is
/// published mid-call.
pub async fn published_version(c: &mut Conn, agent: Uuid, version: Option<Uuid>) -> DbResult<Option<PublishedAgent>> {
    let Some(version) = version else { return published(c, agent).await };
    let row: Option<(Uuid, Uuid, String, bool, serde_json::Value)> = sqlx::query_as(
        "SELECT a.id, v.id, a.name, a.enabled, v.config FROM voice_agents a
         JOIN voice_agent_versions v ON v.agent_id = a.id WHERE a.id = $1 AND v.id = $2",
    )
    .bind(agent)
    .bind(version)
    .fetch_optional(c)
    .await?;
    Ok(row.map(|(agent_id, version_id, name, enabled, cfg)| PublishedAgent {
        agent_id,
        version_id,
        name,
        enabled,
        settings: serde_json::from_value(cfg).unwrap_or_default(),
    }))
}
