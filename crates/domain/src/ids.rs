//! Strongly typed identifiers. All internal identifiers are UUIDs (v7 for new rows).

use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

macro_rules! id_type {
    ($($name:ident),* $(,)?) => {$(
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, utoipa::ToSchema)]
        #[serde(transparent)]
        #[schema(value_type = String, format = Uuid)]
        pub struct $name(pub Uuid);

        impl $name {
            pub fn new() -> Self { Self(Uuid::now_v7()) }
            pub fn as_uuid(&self) -> Uuid { self.0 }
        }
        impl Default for $name { fn default() -> Self { Self::new() } }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
        }
        impl From<Uuid> for $name { fn from(u: Uuid) -> Self { Self(u) } }
        impl From<$name> for Uuid { fn from(v: $name) -> Uuid { v.0 } }
    )*};
}

id_type!(
    UserId,
    OrgId,
    CustomerId,
    SiteId,
    ContactId,
    DeviceId,
    AgentId,
    AgentVersionId,
    PhoneNumberId,
    CallSessionId,
    TicketId,
    KnowledgeBaseId,
    ArticleId,
    PolicyId,
    ScheduleId,
);

/// The tenant scope under which an operation executes. Always constructed
/// server-side from trusted data (session membership or phone number mapping).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TenantScope {
    pub org_id: OrgId,
    /// When set, the operation is further restricted to a single customer.
    pub customer_id: Option<CustomerId>,
}

impl TenantScope {
    pub fn org(org_id: OrgId) -> Self {
        Self { org_id, customer_id: None }
    }
    pub fn customer(org_id: OrgId, customer_id: CustomerId) -> Self {
        Self { org_id, customer_id: Some(customer_id) }
    }
}
