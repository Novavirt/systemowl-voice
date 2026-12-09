//! SuperOps PSA/RMM adapter: **blocked pending verified API access.**
//!
//! SuperOps exposes a GraphQL API (<https://developer.superops.com/msp>). The
//! operation names, required scopes, field shapes, and regional endpoints must
//! be verified against the official documentation with real credentials before
//! any query is written. Inventing operations would produce an integration that
//! *appears* to work but fails in production.
//!
//! Until then this adapter:
//! - validates configuration (region endpoint, subdomain, API token present),
//! - reports [`IntegrationError::NotConfigured`] for every data operation,
//!   which the AI agent relays honestly ("that system isn't connected"),
//! - never fabricates success.
//!
//! See `docs/external-apis.md` for the verification checklist.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use systemowl_domain::integrations::*;
use systemowl_domain::{ContactId, CustomerId, TenantScope};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuperOpsSettings {
    /// Region-specific GraphQL endpoint as documented by SuperOps (e.g. US or EU).
    pub api_endpoint: String,
    /// The customer's SuperOps subdomain (sent as a header per SuperOps docs; verify).
    pub customer_subdomain: String,
}

impl SuperOpsSettings {
    /// Basic SSRF-safe validation: HTTPS only and host must be a superops domain.
    pub fn validate(&self) -> Result<(), String> {
        let u = url::Url::parse(&self.api_endpoint).map_err(|_| "invalid endpoint URL".to_string())?;
        if u.scheme() != "https" {
            return Err("endpoint must use https".into());
        }
        let host = u.host_str().unwrap_or_default();
        if !(host == "superops.ai" || host.ends_with(".superops.ai") || host.ends_with(".superops.com")) {
            return Err("endpoint host must be a SuperOps domain".into());
        }
        if self.customer_subdomain.trim().is_empty() || !self.customer_subdomain.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err("invalid subdomain".into());
        }
        Ok(())
    }
}

pub struct SuperOps {
    #[allow(dead_code)]
    settings: SuperOpsSettings,
}

impl SuperOps {
    pub fn new(settings: SuperOpsSettings) -> Result<Self, String> {
        settings.validate()?;
        Ok(Self { settings })
    }
}

#[async_trait]
impl TicketingProvider for SuperOps {
    fn kind(&self) -> IntegrationKind {
        IntegrationKind::External
    }
    fn display_name(&self) -> &str {
        "SuperOps (not yet verified)"
    }
    async fn create_ticket(&self, _: &TenantScope, _: NewTicket, _: &str) -> Result<Ticket, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
    async fn get_ticket_for_contact(&self, _: &TenantScope, _: ContactId, _: &str) -> Result<Ticket, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
    async fn list_tickets_for_contact(&self, _: &TenantScope, _: ContactId, _: bool, _: u32) -> Result<Vec<Ticket>, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
    async fn add_note(&self, _: &TenantScope, _: ContactId, _: &str, _: &str, _: &str) -> Result<(), IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
    async fn priorities(&self, _: &TenantScope) -> Result<Vec<TicketPriority>, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
}

#[async_trait]
impl RmmProvider for SuperOps {
    fn kind(&self) -> IntegrationKind {
        IntegrationKind::External
    }
    fn display_name(&self) -> &str {
        "SuperOps RMM (not yet verified)"
    }
    async fn find_devices_for_contact(
        &self,
        _: &TenantScope,
        _: ContactId,
        _: Option<&str>,
    ) -> Result<Vec<DeviceSummary>, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
    async fn device_health(&self, _: &TenantScope, _: ContactId, _: Uuid) -> Result<DeviceHealth, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
    async fn active_alerts(&self, _: &TenantScope, _: CustomerId) -> Result<Vec<MonitoringAlert>, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_validation_blocks_ssrf() {
        let ok = SuperOpsSettings { api_endpoint: "https://api.superops.ai/msp".into(), customer_subdomain: "fringeit".into() };
        assert!(ok.validate().is_ok());
        for bad in [
            "http://api.superops.ai/msp",
            "https://169.254.169.254/latest",
            "https://evil.com/superops.ai",
            "https://superops.ai.evil.com/",
        ] {
            let s = SuperOpsSettings { api_endpoint: bad.into(), customer_subdomain: "x".into() };
            assert!(s.validate().is_err(), "{bad}");
        }
    }
}
