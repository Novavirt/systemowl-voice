//! AI provider selection per organization and agent (bring-your-own-key or
//! platform default). Credentials never leave the server.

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
    #[error("{0}")]
    Other(String),
}

/// Resolve the AI provider for `provider_name` in `org`.
pub async fn provider_for(state: &AppState, org: OrgId, provider_name: &str) -> Result<Arc<dyn AiProvider>, ProviderError> {
    if let Some(p) = &state.ai_override {
        return Ok(p.clone());
    }
    match provider_name {
        "mock" => Ok(Arc::new(demo_mock())),
        "anthropic" => {
            // Organization BYOK first, then the platform key.
            let mut key = None;
            let mut base_url = state.cfg.anthropic_base_url.clone();
            if let Ok(mut tx) = state.db.tenant_tx(org).await
                && let Ok(Some(cfg)) = telephony::default_provider(&mut tx, "ai").await
                && cfg.provider == "anthropic"
                && cfg.enabled
            {
                if let Some(u) = cfg.settings["base_url"].as_str()
                    && crate::api::platform::validate_outbound_url(u).is_ok()
                {
                    base_url = u.to_string();
                }
                key = telephony::provider_secret(&mut tx, &state.secrets, org.0, cfg.id)
                    .await
                    .map_err(|e| ProviderError::Other(e.to_string()))?
                    .map(|s| s.into_inner());
            }
            let key =
                key.or_else(|| state.cfg.anthropic_api_key.clone()).ok_or_else(|| ProviderError::NotConfigured("anthropic".into()))?;
            let p = AnthropicProvider::new(AnthropicConfig { api_key: key, base_url, server_side_fallbacks: true })
                .map_err(|e| ProviderError::Other(e.to_string()))?;
            Ok(Arc::new(p))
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
