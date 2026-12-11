//! The service-desk backend the orchestrator calls into. Implemented by the
//! server over PostgreSQL and configured integration providers; mocked in tests.

use crate::context::CallerIdentity;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use systemowl_domain::{
    AgentId, ArticleId, CallSessionId, ContactId, CustomerId, OrgId,
    escalation::EscalationPolicy,
    hours::Schedule,
    integrations::{IntegrationError, RmmProvider, TicketingProvider},
};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum DeskError {
    #[error("not available")]
    NotAvailable,
    #[error("rate limited")]
    RateLimited,
    #[error("not configured: {0}")]
    NotConfigured(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl From<IntegrationError> for DeskError {
    fn from(e: IntegrationError) -> Self {
        match e {
            IntegrationError::NotAvailable => DeskError::NotAvailable,
            IntegrationError::NotConfigured => DeskError::NotConfigured("integration".into()),
            other => DeskError::Internal(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationStarted {
    /// Masked destination, e.g. `j***@example.com`.
    pub masked_destination: String,
    pub channel: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeCheck {
    Valid,
    Invalid,
    /// Expired, too many attempts, or no active challenge.
    Unavailable,
}

/// Result of a mid-call usage check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageCheck {
    Allowed,
    /// An organization or platform daily limit has been reached.
    Exhausted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeHit {
    pub article_id: ArticleId,
    pub title: String,
    pub excerpt: String,
    pub customer_specific: bool,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    Phone,
    Sip,
    Queue,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Destination {
    pub id: Uuid,
    pub label: String,
    pub kind: DestinationKind,
    /// Phone number or SIP URI; never exposed to the model.
    pub target: String,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolExecutionRecord {
    pub call_session_id: CallSessionId,
    pub org_id: OrgId,
    pub tool: String,
    pub status: String,
    pub duration_ms: u64,
    /// Redacted input summary (never raw secrets).
    pub input: serde_json::Value,
    pub output_summary: String,
    pub idempotency_key: Option<String>,
    pub verification_level: String,
}

#[async_trait]
pub trait ServiceDesk: Send + Sync {
    /// Match a caller's phone number against registered contacts in `org`.
    async fn identify_caller(&self, org: OrgId, phone: &str) -> Result<Option<CallerIdentity>, DeskError>;

    /// Send a one-time code to the contact's *previously registered* channel.
    async fn start_verification(&self, org: OrgId, call: CallSessionId, contact: ContactId) -> Result<VerificationStarted, DeskError>;

    async fn check_verification(&self, org: OrgId, call: CallSessionId, contact: ContactId, code: &str) -> Result<CodeCheck, DeskError>;

    async fn ticketing(&self, org: OrgId) -> Result<Arc<dyn TicketingProvider>, DeskError>;
    async fn rmm(&self, org: OrgId) -> Result<Arc<dyn RmmProvider>, DeskError>;

    /// Search knowledge. Customer-specific articles are only included when
    /// `customer` is `Some` (i.e. the caller is verified for that customer).
    async fn search_knowledge(
        &self,
        org: OrgId,
        customer: Option<CustomerId>,
        query: &str,
        limit: u32,
    ) -> Result<Vec<KnowledgeHit>, DeskError>;

    /// Full text of an approved article (used after search).
    async fn get_article(
        &self,
        org: OrgId,
        customer: Option<CustomerId>,
        article: ArticleId,
    ) -> Result<Option<(String, String)>, DeskError>;

    async fn business_hours(&self, org: OrgId, customer: Option<CustomerId>, agent: AgentId) -> Result<Option<Schedule>, DeskError>;

    async fn escalation_policy(&self, org: OrgId, agent: AgentId) -> Result<EscalationPolicy, DeskError>;

    async fn destinations(&self, org: OrgId, ids: &[Uuid]) -> Result<Vec<Destination>, DeskError>;

    async fn request_callback(
        &self,
        org: OrgId,
        call: CallSessionId,
        contact: Option<ContactId>,
        customer: Option<CustomerId>,
        phone: &str,
        reason: &str,
        priority: &str,
        idempotency_key: &str,
    ) -> Result<String, DeskError>;

    async fn record_tool_execution(&self, record: ToolExecutionRecord);

    /// Re-check daily usage limits before each AI request. Implementations
    /// must return an error (treated as exhausted) when limits can't be read.
    async fn check_usage(&self, _org: OrgId) -> Result<UsageCheck, DeskError> {
        Ok(UsageCheck::Allowed)
    }
}
