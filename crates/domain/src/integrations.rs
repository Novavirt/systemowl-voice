//! Vendor-neutral PSA (ticketing) and RMM interfaces.
//!
//! Implementations: `systemowl-integrations-local` (local ticketing + demo RMM)
//! and `systemowl-integrations-superops` (external, pending API verification).
//! Every method takes a [`TenantScope`] constructed server-side.

use crate::{ContactId, CustomerId, TenantScope};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum IntegrationError {
    /// Not found *or* not authorized. Deliberately indistinguishable.
    #[error("no matching record is available")]
    NotAvailable,
    #[error("integration is not configured")]
    NotConfigured,
    #[error("integration does not support this operation")]
    Unsupported,
    #[error("external integration failed: {0}")]
    External(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("internal error: {0}")]
    Internal(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationKind {
    Local,
    Demo,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TicketPriority {
    Low,
    Medium,
    High,
    Critical,
}

impl TicketPriority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "medium" | "normal" => Self::Medium,
            "high" => Self::High,
            "critical" | "urgent" => Self::Critical,
            _ => return None,
        })
    }
    pub fn from_severity(s: crate::escalation::Severity) -> Self {
        use crate::escalation::Severity::*;
        match s {
            Low => Self::Low,
            Normal => Self::Medium,
            High => Self::High,
            Critical => Self::Critical,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewTicket {
    /// `None` for anonymous intake records not yet associated with a customer.
    pub customer_id: Option<CustomerId>,
    pub contact_id: Option<ContactId>,
    pub subject: String,
    pub description: String,
    pub priority: TicketPriority,
    pub category: Option<String>,
    pub source_call_id: Option<uuid::Uuid>,
    /// Restricted intake records are created for unverified callers and are
    /// not visible to the caller afterwards.
    pub restricted_intake: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Ticket {
    #[schema(value_type = String)]
    pub id: uuid::Uuid,
    /// Human-facing reference read to callers, e.g. `T-1042`.
    pub reference: String,
    pub subject: String,
    pub status: String,
    pub priority: TicketPriority,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Latest public note, if any.
    pub last_public_note: Option<String>,
    pub provider: IntegrationKind,
}

#[async_trait]
pub trait TicketingProvider: Send + Sync {
    fn kind(&self) -> IntegrationKind;
    fn display_name(&self) -> &str;
    async fn create_ticket(&self, scope: &TenantScope, ticket: NewTicket, idempotency_key: &str) -> Result<Ticket, IntegrationError>;
    /// Retrieve a ticket by reference **only if** it belongs to `contact` within `scope`.
    async fn get_ticket_for_contact(&self, scope: &TenantScope, contact: ContactId, reference: &str) -> Result<Ticket, IntegrationError>;
    async fn list_tickets_for_contact(
        &self,
        scope: &TenantScope,
        contact: ContactId,
        open_only: bool,
        limit: u32,
    ) -> Result<Vec<Ticket>, IntegrationError>;
    async fn add_note(
        &self,
        scope: &TenantScope,
        contact: ContactId,
        reference: &str,
        note: &str,
        idempotency_key: &str,
    ) -> Result<(), IntegrationError>;
    async fn priorities(&self, scope: &TenantScope) -> Result<Vec<TicketPriority>, IntegrationError>;
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DeviceSummary {
    #[schema(value_type = String)]
    pub id: uuid::Uuid,
    pub hostname: String,
    pub device_type: String,
    pub os: Option<String>,
    pub online: bool,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub provider: IntegrationKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DeviceHealth {
    pub hostname: String,
    pub online: bool,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub os: Option<String>,
    pub cpu_percent: Option<f32>,
    pub memory_percent: Option<f32>,
    pub disk_free_percent: Option<f32>,
    pub pending_reboot: Option<bool>,
    pub notes: Vec<String>,
    /// `demo` data is synthetic and must be disclosed as such.
    pub provider: IntegrationKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct MonitoringAlert {
    pub id: String,
    pub hostname: Option<String>,
    pub severity: String,
    pub title: String,
    pub raised_at: DateTime<Utc>,
    pub provider: IntegrationKind,
}

#[async_trait]
pub trait RmmProvider: Send + Sync {
    fn kind(&self) -> IntegrationKind;
    fn display_name(&self) -> &str;
    /// Devices the contact is authorized to ask about (their own assigned
    /// devices, and shared devices at their site).
    async fn find_devices_for_contact(
        &self,
        scope: &TenantScope,
        contact: ContactId,
        hostname_hint: Option<&str>,
    ) -> Result<Vec<DeviceSummary>, IntegrationError>;
    async fn device_health(&self, scope: &TenantScope, contact: ContactId, device_id: uuid::Uuid)
    -> Result<DeviceHealth, IntegrationError>;
    /// Active alerts for the caller's customer.
    async fn active_alerts(&self, scope: &TenantScope, customer: CustomerId) -> Result<Vec<MonitoringAlert>, IntegrationError>;
}
