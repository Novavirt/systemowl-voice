//! AI provider selection per organization and agent (bring-your-own-key or
//! platform default). Credentials never leave the server.
//!
//! Credential rules (see `docs/security-model.md`):
//! - The **platform** key (`ANTHROPIC_API_KEY`) is only ever sent to the
//!   platform-configured endpoint (`ANTHROPIC_BASE_URL`).
//! - An organization-configured **custom endpoint** requires an
//!   organization-owned key. Without one, the provider is unavailable; we never
//!   fall back to the platform key.
//! - Custom endpoints must be on the operator allowlist and resolve only to
//!   public addresses, which are pinned into the client. Redirects are never
//!   followed.

use crate::outbound::resolve_approved;
use crate::state::AppState;
use std::sync::Arc;
use systemowl_ai_anthropic::{AnthropicConfig, AnthropicProvider};
use systemowl_ai_mock::MockAi;
use systemowl_database::repo::telephony;
use systemowl_domain::OrgId;
use systemowl_domain::ai::{AiProvider, ChatMessage};

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("AI provider '{0}' is not configured")]
    NotConfigured(String),
    #[error("custom AI endpoint rejected: {0}")]
    EndpointRejected(String),
    #[error("{0}")]
    Other(String),
}

/// The credential and endpoint chosen for a call (exposed for tests and audits).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    Platform,
    Organization,
}

pub struct Resolved {
    pub config: AnthropicConfig,
    pub key_source: KeySource,
}

/// Decide which key and endpoint to use for Anthropic in `org`.
pub async fn resolve_anthropic(state: &AppState, org: OrgId) -> Result<Resolved, ProviderError> {
    let platform_base = state.cfg.anthropic_base_url.trim_end_matches('/').to_string();
    let mut tx = state.db.tenant_tx(org).await.map_err(|e| ProviderError::Other(e.to_string()))?;
    let org_cfg = telephony::default_provider(&mut tx, "ai")
        .await
        .map_err(|e| ProviderError::Other(e.to_string()))?
        .filter(|c| c.provider == "anthropic" && c.enabled);

    if let Some(cfg) = org_cfg {
        let org_key = telephony::provider_secret(&mut tx, &state.secrets, org.0, cfg.id)
            .await
            .map_err(|e| ProviderError::Other(e.to_string()))?
            .map(|s| s.into_inner())
            .filter(|k| !k.trim().is_empty());
        let custom = cfg.settings["base_url"]
            .as_str()
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty() && *u != platform_base);

        if let Some(url) = custom {
            // Never send the platform key to an organization-controlled endpoint.
            let key =
                org_key.ok_or_else(|| ProviderError::EndpointRejected("custom endpoints require an organization-owned API key".into()))?;
            let ep = resolve_approved(&url, &state.cfg.outbound_endpoint_allowlist)
                .await
                .map_err(|e| ProviderError::EndpointRejected(e.to_string()))?;
            return Ok(Resolved {
                config: AnthropicConfig {
                    api_key: key,
                    base_url: ep.url.clone(),
                    server_side_fallbacks: true,
                    pinned_addrs: Some((ep.host, ep.addrs)),
                },
                key_source: KeySource::Organization,
            });
        }
        if let Some(key) = org_key {
            return Ok(Resolved {
                config: AnthropicConfig { api_key: key, base_url: platform_base, server_side_fallbacks: true, pinned_addrs: None },
                key_source: KeySource::Organization,
            });
        }
    }
    let key = state.cfg.anthropic_api_key.clone().ok_or_else(|| ProviderError::NotConfigured("anthropic".into()))?;
    Ok(Resolved {
        config: AnthropicConfig { api_key: key, base_url: platform_base, server_side_fallbacks: true, pinned_addrs: None },
        key_source: KeySource::Platform,
    })
}

/// Resolve the AI provider for `provider_name` in `org`.
pub async fn provider_for(state: &AppState, org: OrgId, provider_name: &str) -> Result<Arc<dyn AiProvider>, ProviderError> {
    if let Some(p) = &state.ai_override {
        return Ok(p.clone());
    }
    match provider_name {
        "mock" => Ok(Arc::new(demo_mock())),
        "anthropic" => {
            let r = resolve_anthropic(state, org).await?;
            Ok(Arc::new(AnthropicProvider::new(r.config).map_err(|e| ProviderError::Other(e.to_string()))?))
        }
        other => Err(ProviderError::NotConfigured(other.to_string())),
    }
}

/// A deterministic mock used when an agent is configured with the `mock`
/// provider (development without API keys). It never claims to perform actions.
pub fn demo_mock() -> MockAi {
    MockAi::responder(|req| {
        let last = req.messages.iter().rev().find(|m| m.role == systemowl_domain::ai::ChatRole::User).map(|m| m.text()).unwrap_or_default();
        let lower = last.to_lowercase();
        let reply = if lower.contains("bye") || lower.contains("that's all") {
            "Thanks for calling. This was the SystemOwl mock AI provider. Goodbye."
        } else {
            "This is the SystemOwl mock AI provider, used for development without an AI key. I heard you, but I can't take real actions. Configure an AI provider to enable the full agent."
        };
        ChatMessage::assistant_text(reply)
    })
}
