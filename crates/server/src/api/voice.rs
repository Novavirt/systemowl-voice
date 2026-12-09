//! Voice agents, telephone numbers, and provider/integration configuration.

use super::commit;
use crate::auth::{OrgCtx, audit};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use systemowl_database::repo::{agents, telephony};
use systemowl_domain::agent::{AgentSettings, DEFAULT_TOOLS};
use systemowl_domain::roles::Permission;
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/agents", get(list_agents).post(create_agent))
        .route("/agents/{id}", get(get_agent).put(update_agent).delete(delete_agent))
        .route("/agents/{id}/publish", post(publish))
        .route("/agents/{id}/versions", get(versions))
        .route("/agent-tools", get(tools))
        .route("/numbers", get(list_numbers).post(create_number))
        .route("/numbers/{id}", axum::routing::put(update_number).delete(delete_number))
        .route("/integrations", get(list_providers).post(create_provider))
        .route("/integrations/{id}", axum::routing::put(update_provider).delete(delete_provider))
        .route("/capabilities", get(capabilities))
}

async fn list_agents(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<agents::AgentRow>>> {
    ctx.require(Permission::AgentsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(agents::list_agents(&mut tx).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct AgentInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub settings: AgentSettings,
}

fn yes() -> bool {
    true
}

fn check_agent(a: &AgentInput) -> ApiResult<()> {
    if a.name.trim().is_empty() || a.name.len() > 100 {
        return Err(ApiError::BadRequest("Agent name is required (max 100 characters).".into()));
    }
    // Drafts may be incomplete, but unknown tools are never accepted.
    for t in &a.settings.allowed_tools {
        if !DEFAULT_TOOLS.contains(&t.as_str()) {
            return Err(ApiError::BadRequest(format!("Unknown tool '{t}'.")));
        }
    }
    Ok(())
}

/// Settings reference schedules, policies, and knowledge bases by ID inside
/// JSON (no foreign keys), so verify each ID is visible in this tenant.
async fn check_agent_refs(tx: &mut systemowl_database::Tx, a: &AgentInput) -> ApiResult<()> {
    use systemowl_database::sqlx;
    let st = &a.settings;
    let exists = |table: &'static str| move |id: Uuid| (table, id);
    let mut refs = Vec::new();
    refs.extend(st.schedule_id.map(exists("business_hour_schedules")));
    refs.extend(st.escalation_policy_id.map(exists("escalation_policies")));
    refs.extend(st.knowledge_base_ids.iter().copied().map(exists("knowledge_bases")));
    for (table, id) in refs {
        let sql = match table {
            "business_hour_schedules" => "SELECT EXISTS (SELECT 1 FROM business_hour_schedules WHERE id = $1)",
            "escalation_policies" => "SELECT EXISTS (SELECT 1 FROM escalation_policies WHERE id = $1)",
            _ => "SELECT EXISTS (SELECT 1 FROM knowledge_bases WHERE id = $1)",
        };
        let ok: bool = sqlx::query_scalar(sql).bind(id).fetch_one(&mut **tx).await.map_err(|e| ApiError::Internal(e.to_string()))?;
        if !ok {
            return Err(ApiError::BadRequest("The agent references a schedule, policy, or knowledge base that doesn't exist.".into()));
        }
    }
    Ok(())
}

async fn create_agent(State(s): State<AppState>, ctx: OrgCtx, Json(a): Json<AgentInput>) -> ApiResult<Json<agents::AgentRow>> {
    ctx.require(Permission::AgentsWrite)?;
    check_agent(&a)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    check_agent_refs(&mut tx, &a).await?;
    let id = agents::create_agent(&mut tx, ctx.org_uuid(), &a.name, &a.description, &a.settings).await?;
    let row = agents::get_agent(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    commit(tx).await?;
    audit(&s, &ctx, "agent.created", "voice_agent", id, json!({"name": a.name})).await?;
    Ok(Json(row))
}

async fn get_agent(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<agents::AgentRow>> {
    ctx.require(Permission::AgentsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(agents::get_agent(&mut tx, id).await?.ok_or(ApiError::NotFound)?))
}

async fn update_agent(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(a): Json<AgentInput>,
) -> ApiResult<Json<agents::AgentRow>> {
    ctx.require(Permission::AgentsWrite)?;
    check_agent(&a)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    check_agent_refs(&mut tx, &a).await?;
    if !agents::update_agent(&mut tx, id, &a.name, &a.description, a.enabled, &a.settings).await? {
        return Err(ApiError::NotFound);
    }
    let row = agents::get_agent(&mut tx, id).await?.ok_or(ApiError::NotFound)?;
    commit(tx).await?;
    audit(&s, &ctx, "agent.draft_updated", "voice_agent", id, json!({})).await?;
    Ok(Json(row))
}

async fn delete_agent(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::AgentsWrite)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !agents::delete_agent(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "agent.deleted", "voice_agent", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn publish(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::AgentsPublish)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let (vid, version) = agents::publish(&mut tx, ctx.org_uuid(), id, Some(ctx.user.user_id)).await?;
    commit(tx).await?;
    audit(&s, &ctx, "agent.published", "voice_agent", id, json!({"version": version})).await?;
    Ok(Json(json!({"ok": true, "version_id": vid, "version": version})))
}

async fn versions(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Vec<agents::VersionRow>>> {
    ctx.require(Permission::AgentsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(agents::list_versions(&mut tx, id).await?))
}

async fn tools(ctx: OrgCtx) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::AgentsRead)?;
    let defs: Vec<_> = systemowl_orchestration::tools::definitions()
        .into_iter()
        .map(|d| {
            json!({
                "name": d.name, "description": d.description,
                "min_verification": d.min_verification, "mutating": d.mutating,
                "requires_confirmation": d.confirmation != systemowl_orchestration::tools::Confirmation::None,
                "timeout_seconds": d.timeout.as_secs(),
            })
        })
        .collect();
    Ok(Json(json!(defs)))
}

async fn list_numbers(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<telephony::NumberRow>>> {
    ctx.require(Permission::AgentsRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(telephony::list_numbers(&mut tx).await?))
}

async fn create_number(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Json(n): Json<telephony::NumberInput>,
) -> ApiResult<Json<telephony::NumberRow>> {
    ctx.require(Permission::NumbersManage)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = telephony::create_number(&mut tx, ctx.org_uuid(), &n).await?;
    commit(tx).await?;
    audit(&s, &ctx, "number.created", "telephone_number", row.id, json!({"e164": row.e164})).await?;
    Ok(Json(row))
}

async fn update_number(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(n): Json<telephony::NumberInput>,
) -> ApiResult<Json<telephony::NumberRow>> {
    ctx.require(Permission::NumbersManage)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = telephony::update_number(&mut tx, id, &n).await?.ok_or(ApiError::NotFound)?;
    commit(tx).await?;
    audit(&s, &ctx, "number.updated", "telephone_number", id, json!({"agent_id": n.agent_id, "active": n.active})).await?;
    Ok(Json(row))
}

async fn delete_number(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::NumbersManage)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !telephony::delete_number(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "number.deleted", "telephone_number", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn list_providers(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<telephony::ProviderRow>>> {
    ctx.require(Permission::IntegrationsManage).or_else(|_| ctx.require(Permission::AgentsRead))?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(telephony::list_providers(&mut tx).await?))
}

const KNOWN: &[(&str, &str)] = &[
    ("telephony", "twilio"),
    ("ai", "anthropic"),
    ("ai", "mock"),
    ("embedding", "openai_compatible"),
    ("psa", "superops"),
    ("rmm", "superops"),
    ("email", "smtp"),
];

fn check_provider(p: &telephony::ProviderInput, allowlist: &[String], has_existing_secret: bool) -> ApiResult<()> {
    if !KNOWN.contains(&(p.kind.as_str(), p.provider.as_str())) {
        return Err(ApiError::BadRequest(format!("Unsupported provider '{}' for kind '{}'.", p.provider, p.kind)));
    }
    if !p.settings.is_null() && !p.settings.is_object() {
        return Err(ApiError::BadRequest("settings must be an object".into()));
    }
    // SSRF protection for configurable endpoints: syntax + operator allowlist at
    // save time; DNS resolution is re-validated and pinned at use time.
    for key in ["base_url", "api_endpoint"] {
        if let Some(u) = p.settings.get(key).and_then(|v| v.as_str()).filter(|u| !u.trim().is_empty()) {
            crate::outbound::check_approved(u, allowlist).map_err(|e| ApiError::BadRequest(e.to_string()))?;
            if key == "base_url" && p.secret.as_ref().is_none_or(|s| s.expose().trim().is_empty()) && !has_existing_secret {
                return Err(ApiError::BadRequest(
                    "A custom endpoint requires an organization-owned API key; platform keys are never sent to custom endpoints.".into(),
                ));
            }
        }
    }
    if p.provider == "superops" {
        let st: systemowl_integrations_superops::SuperOpsSettings = serde_json::from_value(p.settings.clone())
            .map_err(|_| ApiError::BadRequest("SuperOps requires api_endpoint and customer_subdomain".into()))?;
        st.validate().map_err(ApiError::BadRequest)?;
    }
    Ok(())
}

async fn create_provider(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Json(p): Json<telephony::ProviderInput>,
) -> ApiResult<Json<telephony::ProviderRow>> {
    ctx.require(Permission::IntegrationsManage)?;
    check_provider(&p, &s.cfg.outbound_endpoint_allowlist, false)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let row = telephony::create_provider(&mut tx, &s.secrets, ctx.org_uuid(), &p).await?;
    commit(tx).await?;
    audit(
        &s,
        &ctx,
        "integration.created",
        "provider_configuration",
        row.id,
        json!({"kind": p.kind, "provider": p.provider, "secret_set": p.secret.is_some()}),
    )
    .await?;
    Ok(Json(row))
}

async fn update_provider(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(p): Json<telephony::ProviderInput>,
) -> ApiResult<Json<telephony::ProviderRow>> {
    ctx.require(Permission::IntegrationsManage)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let has_secret = telephony::get_provider(&mut tx, id).await?.ok_or(ApiError::NotFound)?.has_credential;
    check_provider(&p, &s.cfg.outbound_endpoint_allowlist, has_secret)?;
    let row = telephony::update_provider(&mut tx, &s.secrets, ctx.org_uuid(), id, &p).await?.ok_or(ApiError::NotFound)?;
    commit(tx).await?;
    audit(&s, &ctx, "integration.updated", "provider_configuration", id, json!({"secret_rotated": p.secret.is_some()})).await?;
    Ok(Json(row))
}

async fn delete_provider(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::IntegrationsManage)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !telephony::delete_provider(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "integration.deleted", "provider_configuration", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

/// Provider capability discovery for the admin UI.
async fn capabilities(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::AgentsRead)?;
    Ok(Json(json!({
        "telephony": {
            "twilio": systemowl_telephony_twilio::capabilities(),
        },
        "ai": {
            "anthropic": {"streaming": true, "tool_calling": true, "structured_output": true, "usage_reporting": true, "cancellation": true,
                          "platform_key_configured": s.cfg.anthropic_api_key.is_some()},
            "mock": {"streaming": true, "tool_calling": true, "note": "Development only; takes no real actions."},
        },
        "psa": {"local": {"status": "available"}, "superops": {"status": "blocked", "note": "Pending verified API access; operations return 'not configured'."}},
        "rmm": {"demo": {"status": "available", "synthetic": true}, "superops": {"status": "blocked"}},
        "public_base_url": s.cfg.public_base_url,
        "twilio_webhook_url": format!("{}/twilio/voice", s.cfg.public_base_url),
        "twilio_status_callback_url": format!("{}/twilio/status", s.cfg.public_base_url),
    })))
}
