//! Telephone numbers, provider configurations, and encrypted credentials.

use super::Conn;
use crate::crypto::{Sealed, SecretBox};
use crate::{DbError, DbResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use systemowl_domain::{OrgId, Secret};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct NumberRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub e164: String,
    pub provider: String,
    #[schema(value_type = Option<String>)]
    pub provider_config_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub agent_id: Option<Uuid>,
    pub agent_name: Option<String>,
    pub label: String,
    pub active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct NumberInput {
    pub e164: String,
    #[schema(value_type = Option<String>)]
    pub provider_config_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub agent_id: Option<Uuid>,
    #[serde(default)]
    pub label: String,
    #[serde(default = "t")]
    pub active: bool,
}

fn t() -> bool {
    true
}

const NUMBER_SELECT: &str =
    "SELECT n.id, n.e164, n.provider, n.provider_config_id, n.agent_id, a.name AS agent_name, n.label, n.active, n.created_at
    FROM telephone_numbers n LEFT JOIN voice_agents a ON a.id = n.agent_id";

pub fn valid_e164(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 8 && b.len() <= 16 && b[0] == b'+' && b[1] != b'0' && b[1..].iter().all(u8::is_ascii_digit)
}

pub async fn list_numbers(c: &mut Conn) -> DbResult<Vec<NumberRow>> {
    Ok(sqlx::query_as::<_, NumberRow>(sqlx::AssertSqlSafe(format!("{NUMBER_SELECT} ORDER BY n.e164"))).fetch_all(c).await?)
}

pub async fn create_number(c: &mut Conn, org: Uuid, i: &NumberInput) -> DbResult<NumberRow> {
    if !valid_e164(&i.e164) {
        return Err(DbError::Invalid("phone number must be in E.164 format, e.g. +15555550123".into()));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO telephone_numbers (id, organization_id, e164, provider, provider_config_id, agent_id, label, active)
         VALUES ($1, $2, $3, 'twilio', $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(org)
    .bind(&i.e164)
    .bind(i.provider_config_id)
    .bind(i.agent_id)
    .bind(&i.label)
    .bind(i.active)
    .execute(&mut *c)
    .await
    .map_err(|e| match DbError::from_sqlx(e) {
        DbError::Conflict(_) => DbError::Conflict("this number is already registered".into()),
        o => o,
    })?;
    Ok(sqlx::query_as::<_, NumberRow>(sqlx::AssertSqlSafe(format!("{NUMBER_SELECT} WHERE n.id = $1"))).bind(id).fetch_one(c).await?)
}

pub async fn update_number(c: &mut Conn, id: Uuid, i: &NumberInput) -> DbResult<Option<NumberRow>> {
    let n = sqlx::query("UPDATE telephone_numbers SET provider_config_id = $2, agent_id = $3, label = $4, active = $5 WHERE id = $1")
        .bind(id)
        .bind(i.provider_config_id)
        .bind(i.agent_id)
        .bind(&i.label)
        .bind(i.active)
        .execute(&mut *c)
        .await
        .map_err(DbError::from_sqlx)?
        .rows_affected();
    if n == 0 {
        return Ok(None);
    }
    Ok(sqlx::query_as::<_, NumberRow>(sqlx::AssertSqlSafe(format!("{NUMBER_SELECT} WHERE n.id = $1"))).bind(id).fetch_optional(c).await?)
}

pub async fn delete_number(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM telephone_numbers WHERE id = $1").bind(id).execute(c).await.map_err(DbError::from_sqlx)?.rows_affected()
        > 0)
}

/// Inbound routing (privileged): which organization/agent owns a dialed number.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Route {
    pub number_id: Uuid,
    pub organization_id: Uuid,
    pub agent_id: Option<Uuid>,
    pub provider_config_id: Option<Uuid>,
}

/// Must run in `Db::system_tx("inbound call routing")`.
pub async fn route_number(c: &mut Conn, provider: &str, e164: &str) -> DbResult<Option<Route>> {
    Ok(sqlx::query_as::<_, Route>(
        "SELECT id AS number_id, organization_id, agent_id, provider_config_id FROM telephone_numbers
         WHERE provider = $1 AND e164 = $2 AND active",
    )
    .bind(provider)
    .bind(e164)
    .fetch_optional(c)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct ProviderRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub kind: String,
    pub provider: String,
    pub display_name: String,
    #[schema(value_type = Object)]
    pub settings: serde_json::Value,
    pub has_credential: bool,
    pub credential_hint: Option<String>,
    pub is_default: bool,
    pub enabled: bool,
    pub updated_at: DateTime<Utc>,
}

const PROVIDER_SELECT: &str =
    "SELECT p.id, p.kind, p.provider, p.display_name, p.settings, (p.credential_id IS NOT NULL) AS has_credential,
    ic.hint AS credential_hint, p.is_default, p.enabled, p.updated_at
    FROM provider_configurations p LEFT JOIN integration_credentials ic ON ic.id = p.credential_id";

pub async fn list_providers(c: &mut Conn) -> DbResult<Vec<ProviderRow>> {
    Ok(sqlx::query_as::<_, ProviderRow>(sqlx::AssertSqlSafe(format!("{PROVIDER_SELECT} ORDER BY p.kind, p.display_name")))
        .fetch_all(c)
        .await?)
}

pub async fn get_provider(c: &mut Conn, id: Uuid) -> DbResult<Option<ProviderRow>> {
    Ok(sqlx::query_as::<_, ProviderRow>(sqlx::AssertSqlSafe(format!("{PROVIDER_SELECT} WHERE p.id = $1")))
        .bind(id)
        .fetch_optional(c)
        .await?)
}

pub async fn default_provider(c: &mut Conn, kind: &str) -> DbResult<Option<ProviderRow>> {
    Ok(sqlx::query_as::<_, ProviderRow>(sqlx::AssertSqlSafe(format!(
        "{PROVIDER_SELECT} WHERE p.kind = $1 AND p.enabled ORDER BY p.is_default DESC, p.updated_at DESC LIMIT 1"
    )))
    .bind(kind)
    .fetch_optional(c)
    .await?)
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct ProviderInput {
    pub kind: String,
    pub provider: String,
    pub display_name: String,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub settings: serde_json::Value,
    /// Write-only secret (API key / auth token). Never returned.
    #[schema(value_type = Option<String>)]
    pub secret: Option<Secret<String>>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default = "t")]
    pub enabled: bool,
}

fn hint(secret: &str) -> String {
    let n = secret.chars().count();
    if n <= 8 { "••••".into() } else { format!("••••{}", secret.chars().skip(n - 4).collect::<String>()) }
}

async fn store_secret(c: &mut Conn, sb: &SecretBox, org: Uuid, provider: &str, purpose: &str, secret: &str) -> DbResult<Uuid> {
    let id = Uuid::now_v7();
    let sealed = sb.seal(OrgId(org), id, purpose, secret).map_err(|e| DbError::Crypto(e.to_string()))?;
    sqlx::query(
        "INSERT INTO integration_credentials (id, organization_id, provider, purpose, ciphertext, nonce, key_version, hint)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(org)
    .bind(provider)
    .bind(purpose)
    .bind(&sealed.ciphertext)
    .bind(&sealed.nonce)
    .bind(sealed.key_version)
    .bind(hint(secret))
    .execute(c)
    .await?;
    Ok(id)
}

fn purpose(kind: &str, provider: &str) -> String {
    format!("{kind}:{provider}")
}

pub async fn create_provider(c: &mut Conn, sb: &SecretBox, org: Uuid, i: &ProviderInput) -> DbResult<ProviderRow> {
    let cred = match &i.secret {
        Some(s) if !s.expose().trim().is_empty() => {
            Some(store_secret(&mut *c, sb, org, &i.provider, &purpose(&i.kind, &i.provider), s.expose().trim()).await?)
        }
        _ => None,
    };
    if i.is_default {
        sqlx::query("UPDATE provider_configurations SET is_default = false WHERE kind = $1").bind(&i.kind).execute(&mut *c).await?;
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO provider_configurations (id, organization_id, kind, provider, display_name, settings, credential_id, is_default, enabled)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(org)
    .bind(&i.kind)
    .bind(&i.provider)
    .bind(&i.display_name)
    .bind(if i.settings.is_null() { serde_json::json!({}) } else { i.settings.clone() })
    .bind(cred)
    .bind(i.is_default)
    .bind(i.enabled)
    .execute(&mut *c)
    .await
    .map_err(DbError::from_sqlx)?;
    get_provider(c, id).await?.ok_or(DbError::NotFound)
}

pub async fn update_provider(c: &mut Conn, sb: &SecretBox, org: Uuid, id: Uuid, i: &ProviderInput) -> DbResult<Option<ProviderRow>> {
    let Some(existing) = get_provider(&mut *c, id).await? else { return Ok(None) };
    let new_cred = match &i.secret {
        Some(s) if !s.expose().trim().is_empty() => {
            Some(store_secret(&mut *c, sb, org, &existing.provider, &purpose(&existing.kind, &existing.provider), s.expose().trim()).await?)
        }
        _ => None,
    };
    if i.is_default {
        sqlx::query("UPDATE provider_configurations SET is_default = false WHERE kind = $1 AND id <> $2")
            .bind(&existing.kind)
            .bind(id)
            .execute(&mut *c)
            .await?;
    }
    sqlx::query(
        "UPDATE provider_configurations SET display_name = $2, settings = $3, credential_id = coalesce($4, credential_id),
            is_default = $5, enabled = $6, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&i.display_name)
    .bind(if i.settings.is_null() { serde_json::json!({}) } else { i.settings.clone() })
    .bind(new_cred)
    .bind(i.is_default)
    .bind(i.enabled)
    .execute(&mut *c)
    .await
    .map_err(DbError::from_sqlx)?;
    get_provider(c, id).await
}

pub async fn delete_provider(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM provider_configurations WHERE id = $1")
        .bind(id)
        .execute(c)
        .await
        .map_err(DbError::from_sqlx)?
        .rows_affected()
        > 0)
}

/// Decrypt the credential attached to a provider configuration.
pub async fn provider_secret(c: &mut Conn, sb: &SecretBox, org: Uuid, provider_id: Uuid) -> DbResult<Option<Secret<String>>> {
    let row: Option<(Uuid, String, Vec<u8>, Vec<u8>, i32)> = sqlx::query_as(
        "SELECT ic.id, ic.purpose, ic.ciphertext, ic.nonce, ic.key_version FROM provider_configurations p
         JOIN integration_credentials ic ON ic.id = p.credential_id WHERE p.id = $1",
    )
    .bind(provider_id)
    .fetch_optional(c)
    .await?;
    let Some((id, purpose, ciphertext, nonce, key_version)) = row else { return Ok(None) };
    sb.open(OrgId(org), id, &purpose, &Sealed { ciphertext, nonce, key_version }).map(Some).map_err(|e| DbError::Crypto(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn e164() {
        assert!(valid_e164("+15555550123"));
        assert!(!valid_e164("5555550123"));
        assert!(!valid_e164("+1555abc0123"));
        assert!(!valid_e164("+0123456789"));
        assert_eq!(hint("sk-ant-abcdefgh1234"), "••••1234");
    }
}
