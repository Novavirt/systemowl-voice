//! Role-based access control. Roles map to a fixed permission set; checks are
//! always performed server-side against the authenticated membership.

use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    PlatformAdministrator,
    OrganizationOwner,
    OrganizationAdministrator,
    ServiceDeskManager,
    Technician,
    ReadOnlyAuditor,
}

impl Role {
    pub const ALL: [Role; 6] = [
        Role::PlatformAdministrator,
        Role::OrganizationOwner,
        Role::OrganizationAdministrator,
        Role::ServiceDeskManager,
        Role::Technician,
        Role::ReadOnlyAuditor,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Role::PlatformAdministrator => "platform_administrator",
            Role::OrganizationOwner => "organization_owner",
            Role::OrganizationAdministrator => "organization_administrator",
            Role::ServiceDeskManager => "service_desk_manager",
            Role::Technician => "technician",
            Role::ReadOnlyAuditor => "read_only_auditor",
        }
    }

    /// Organization-scoped permissions granted by this role.
    ///
    /// `PlatformAdministrator` is deliberately *not* granted tenant data
    /// permissions: platform administrators manage the platform, and must use
    /// an explicit, audited break-glass grant to view customer information.
    pub fn permissions(&self) -> &'static [Permission] {
        use Permission::*;
        match self {
            Role::PlatformAdministrator => &[PlatformManage],
            Role::OrganizationOwner => &[
                OrgManage,
                MembersManage,
                AgentsRead,
                AgentsWrite,
                AgentsPublish,
                NumbersManage,
                CallsRead,
                TranscriptsRead,
                TranscriptsDelete,
                TicketsRead,
                TicketsWrite,
                DirectoryRead,
                DirectoryWrite,
                KnowledgeRead,
                KnowledgeWrite,
                IntegrationsManage,
                PoliciesManage,
                UsageRead,
                AuditRead,
            ],
            Role::OrganizationAdministrator => &[
                MembersManage,
                AgentsRead,
                AgentsWrite,
                AgentsPublish,
                NumbersManage,
                CallsRead,
                TranscriptsRead,
                TicketsRead,
                TicketsWrite,
                DirectoryRead,
                DirectoryWrite,
                KnowledgeRead,
                KnowledgeWrite,
                IntegrationsManage,
                PoliciesManage,
                UsageRead,
                AuditRead,
            ],
            Role::ServiceDeskManager => &[
                AgentsRead,
                AgentsWrite,
                CallsRead,
                TranscriptsRead,
                TicketsRead,
                TicketsWrite,
                DirectoryRead,
                DirectoryWrite,
                KnowledgeRead,
                KnowledgeWrite,
                PoliciesManage,
                UsageRead,
            ],
            Role::Technician => &[AgentsRead, CallsRead, TranscriptsRead, TicketsRead, TicketsWrite, DirectoryRead, KnowledgeRead],
            Role::ReadOnlyAuditor => &[AgentsRead, CallsRead, TicketsRead, DirectoryRead, KnowledgeRead, UsageRead, AuditRead],
        }
    }

    pub fn has(&self, p: Permission) -> bool {
        self.permissions().contains(&p)
    }

    /// Whether a member holding `self` may grant `other` to someone else.
    pub fn can_grant(&self, other: Role) -> bool {
        match self {
            Role::OrganizationOwner => other != Role::PlatformAdministrator,
            Role::OrganizationAdministrator => !matches!(other, Role::PlatformAdministrator | Role::OrganizationOwner),
            _ => false,
        }
    }
}

impl FromStr for Role {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Role::ALL.into_iter().find(|r| r.as_str() == s).ok_or_else(|| format!("unknown role: {s}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    PlatformManage,
    OrgManage,
    MembersManage,
    AgentsRead,
    AgentsWrite,
    AgentsPublish,
    NumbersManage,
    CallsRead,
    TranscriptsRead,
    TranscriptsDelete,
    TicketsRead,
    TicketsWrite,
    DirectoryRead,
    DirectoryWrite,
    KnowledgeRead,
    KnowledgeWrite,
    IntegrationsManage,
    PoliciesManage,
    UsageRead,
    AuditRead,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_admin_has_no_tenant_data_access() {
        let r = Role::PlatformAdministrator;
        assert!(!r.has(Permission::TranscriptsRead));
        assert!(!r.has(Permission::CallsRead));
        assert!(!r.has(Permission::IntegrationsManage));
    }

    #[test]
    fn auditor_is_read_only() {
        let r = Role::ReadOnlyAuditor;
        assert!(r.has(Permission::AuditRead));
        assert!(!r.has(Permission::TicketsWrite));
        assert!(!r.has(Permission::AgentsWrite));
        assert!(!r.has(Permission::TranscriptsRead));
    }

    #[test]
    fn grant_rules() {
        assert!(Role::OrganizationOwner.can_grant(Role::OrganizationAdministrator));
        assert!(!Role::OrganizationAdministrator.can_grant(Role::OrganizationOwner));
        assert!(!Role::Technician.can_grant(Role::Technician));
        assert!(!Role::OrganizationOwner.can_grant(Role::PlatformAdministrator));
    }

    #[test]
    fn role_round_trip() {
        for r in Role::ALL {
            assert_eq!(r.as_str().parse::<Role>().unwrap(), r);
        }
    }
}
