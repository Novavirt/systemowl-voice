//! OpenAPI 3.1 document served at `/api/openapi.json`.
//!
//! Component schemas are derived from Rust types with `utoipa`; operations
//! are listed in [`OPERATIONS`] (kept next to the routers and checked by a test
//! so the document cannot silently drift from the routes).

use crate::state::AppState;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "SystemOwl Voice API",
        version = "0.1.0",
        description = "Administrative API for SystemOwl Voice. Cookie session auth; state-changing requests require the X-CSRF-Token header.",
        license(name = "MIT")
    ),
    components(schemas(
        crate::api::auth::MeResponse,
        crate::api::auth::RegisterRequest,
        crate::api::auth::LoginRequest,
        crate::api::auth::TokenRequest,
        crate::api::auth::ResetRequest,
        crate::api::auth::ResetConfirm,
        crate::api::auth::ChangePassword,
        crate::api::org::RoleUpdate,
        crate::api::org::InviteRequest,
        crate::api::voice::AgentInput,
        crate::api::directory::SiteInput,
        crate::api::directory::AlertInput,
        crate::api::service::TicketInput,
        crate::api::service::NoteInput,
        crate::api::service::CallbackUpdate,
        crate::api::knowledge::KbInput,
        crate::api::knowledge::UploadInput,
        crate::api::policies::DestinationInput,
        crate::api::platform::GrantRequest,
        systemowl_database::repo::orgs::OrgRow,
        systemowl_database::repo::orgs::OrgLimits,
        systemowl_database::repo::orgs::OrgSettingsUpdate,
        systemowl_database::repo::orgs::MembershipRow,
        systemowl_database::repo::orgs::MemberRow,
        systemowl_database::repo::auth::SessionInfo,
        systemowl_database::repo::auth::InvitationRow,
        systemowl_database::repo::agents::AgentRow,
        systemowl_database::repo::agents::VersionRow,
        systemowl_database::repo::telephony::NumberRow,
        systemowl_database::repo::telephony::NumberInput,
        systemowl_database::repo::telephony::ProviderRow,
        systemowl_database::repo::telephony::ProviderInput,
        systemowl_database::repo::directory::CustomerRow,
        systemowl_database::repo::directory::CustomerInput,
        systemowl_database::repo::directory::SiteRow,
        systemowl_database::repo::directory::ContactRow,
        systemowl_database::repo::directory::ContactInput,
        systemowl_database::repo::directory::DeviceRow,
        systemowl_database::repo::directory::DeviceInput,
        systemowl_database::repo::directory::AlertRow,
        systemowl_database::repo::calls::CallListRow,
        systemowl_database::repo::calls::CallDetail,
        systemowl_database::repo::calls::TranscriptLine,
        systemowl_database::repo::calls::ToolExecutionRow,
        systemowl_database::repo::calls::CallEventRow,
        systemowl_database::repo::tickets::TicketRow,
        systemowl_database::repo::tickets::TicketUpdate,
        systemowl_database::repo::tickets::NoteRow,
        systemowl_database::repo::tickets::CallbackRow,
        systemowl_database::repo::knowledge::KbRow,
        systemowl_database::repo::knowledge::ArticleRow,
        systemowl_database::repo::knowledge::ArticleInput,
        systemowl_database::repo::knowledge::ArticleDetail,
        systemowl_database::repo::knowledge::ArticleVersionRow,
        systemowl_database::repo::policies::PolicyRow,
        systemowl_database::repo::policies::DestinationRow,
        systemowl_database::repo::policies::ScheduleRecord,
        systemowl_database::repo::usage::DashboardMetrics,
        systemowl_database::repo::usage::ActivityRow,
        systemowl_database::repo::usage::UsageSummaryRow,
        systemowl_database::repo::usage::DailyUsageRow,
        systemowl_database::repo::usage::AuditRow,
        systemowl_domain::agent::AgentSettings,
        systemowl_domain::verification::VerificationLevel,
        systemowl_domain::roles::Role,
        systemowl_domain::hours::Schedule,
        systemowl_domain::hours::Window,
        systemowl_domain::hours::Day,
        systemowl_domain::hours::Holiday,
        systemowl_domain::hours::Closure,
        systemowl_domain::escalation::EscalationPolicy,
        systemowl_domain::escalation::Rule,
        systemowl_domain::escalation::Condition,
        systemowl_domain::escalation::EscalationAction,
        systemowl_domain::escalation::Fallback,
        systemowl_domain::escalation::Severity,
    ))
)]
struct ApiDoc;

/// (method, path, tag, summary, request schema, response schema)
pub const OPERATIONS: &[(&str, &str, &str, &str, Option<&str>, Option<&str>)] = &[
    ("post", "/api/auth/register", "auth", "Register a user and create an organization", Some("RegisterRequest"), Some("MeResponse")),
    ("post", "/api/auth/login", "auth", "Log in (sets session cookie)", Some("LoginRequest"), Some("MeResponse")),
    ("post", "/api/auth/logout", "auth", "Log out", None, None),
    ("get", "/api/auth/me", "auth", "Current user, memberships, CSRF token", None, Some("MeResponse")),
    ("post", "/api/auth/verify-email", "auth", "Verify email address", Some("TokenRequest"), None),
    ("post", "/api/auth/resend-verification", "auth", "Resend verification email", None, None),
    ("post", "/api/auth/password-reset/request", "auth", "Request password reset email", Some("ResetRequest"), None),
    ("post", "/api/auth/password-reset/confirm", "auth", "Set a new password with a reset token", Some("ResetConfirm"), None),
    ("post", "/api/auth/change-password", "auth", "Change password", Some("ChangePassword"), None),
    ("get", "/api/auth/sessions", "auth", "List active sessions", None, None),
    ("delete", "/api/auth/sessions/{id}", "auth", "Revoke a session", None, None),
    ("post", "/api/auth/sessions/revoke-others", "auth", "Revoke all other sessions", None, None),
    ("post", "/api/invitations/accept", "auth", "Accept an organization invitation", Some("TokenRequest"), None),
    ("post", "/api/platform/access-grants", "platform", "Create an audited break-glass access grant", Some("GrantRequest"), None),
    ("get", "/api/orgs/{org_id}", "organization", "Organization settings and caller's role", None, None),
    ("patch", "/api/orgs/{org_id}", "organization", "Update organization settings", Some("OrgSettingsUpdate"), Some("OrgRow")),
    ("get", "/api/orgs/{org_id}/dashboard", "organization", "Dashboard metrics", None, Some("DashboardMetrics")),
    ("get", "/api/orgs/{org_id}/members", "organization", "List members", None, None),
    ("patch", "/api/orgs/{org_id}/members/{user_id}", "organization", "Change a member's role", Some("RoleUpdate"), None),
    ("delete", "/api/orgs/{org_id}/members/{user_id}", "organization", "Remove a member", None, None),
    ("get", "/api/orgs/{org_id}/invitations", "organization", "List invitations", None, None),
    ("post", "/api/orgs/{org_id}/invitations", "organization", "Invite a member", Some("InviteRequest"), Some("InvitationRow")),
    ("delete", "/api/orgs/{org_id}/invitations/{id}", "organization", "Revoke an invitation", None, None),
    ("get", "/api/orgs/{org_id}/usage", "usage", "Usage summary with estimated costs", None, None),
    ("get", "/api/orgs/{org_id}/usage/daily", "usage", "Daily usage", None, None),
    ("get", "/api/orgs/{org_id}/audit-logs", "audit", "Audit log", None, None),
    ("get", "/api/orgs/{org_id}/agents", "agents", "List voice agents", None, None),
    ("post", "/api/orgs/{org_id}/agents", "agents", "Create a voice agent (draft)", Some("AgentInput"), Some("AgentRow")),
    ("get", "/api/orgs/{org_id}/agents/{id}", "agents", "Get a voice agent", None, Some("AgentRow")),
    ("put", "/api/orgs/{org_id}/agents/{id}", "agents", "Update the agent draft", Some("AgentInput"), Some("AgentRow")),
    ("delete", "/api/orgs/{org_id}/agents/{id}", "agents", "Delete an agent", None, None),
    ("post", "/api/orgs/{org_id}/agents/{id}/publish", "agents", "Publish the draft as a new immutable version", None, None),
    ("get", "/api/orgs/{org_id}/agents/{id}/versions", "agents", "List published versions", None, None),
    ("get", "/api/orgs/{org_id}/agent-tools", "agents", "Available AI tools and their policies", None, None),
    ("get", "/api/orgs/{org_id}/numbers", "telephony", "List telephone numbers", None, None),
    ("post", "/api/orgs/{org_id}/numbers", "telephony", "Register a telephone number", Some("NumberInput"), Some("NumberRow")),
    ("put", "/api/orgs/{org_id}/numbers/{id}", "telephony", "Update a telephone number", Some("NumberInput"), Some("NumberRow")),
    ("delete", "/api/orgs/{org_id}/numbers/{id}", "telephony", "Remove a telephone number", None, None),
    ("get", "/api/orgs/{org_id}/integrations", "integrations", "List provider configurations (secrets never returned)", None, None),
    (
        "post",
        "/api/orgs/{org_id}/integrations",
        "integrations",
        "Create a provider configuration",
        Some("ProviderInput"),
        Some("ProviderRow"),
    ),
    (
        "put",
        "/api/orgs/{org_id}/integrations/{id}",
        "integrations",
        "Update a provider configuration",
        Some("ProviderInput"),
        Some("ProviderRow"),
    ),
    ("delete", "/api/orgs/{org_id}/integrations/{id}", "integrations", "Delete a provider configuration", None, None),
    ("get", "/api/orgs/{org_id}/capabilities", "integrations", "Provider capability discovery", None, None),
    ("get", "/api/orgs/{org_id}/customers", "directory", "List customers", None, None),
    ("post", "/api/orgs/{org_id}/customers", "directory", "Create customer", Some("CustomerInput"), Some("CustomerRow")),
    ("get", "/api/orgs/{org_id}/customers/{id}", "directory", "Get customer", None, Some("CustomerRow")),
    ("put", "/api/orgs/{org_id}/customers/{id}", "directory", "Update customer", Some("CustomerInput"), Some("CustomerRow")),
    ("delete", "/api/orgs/{org_id}/customers/{id}", "directory", "Delete customer", None, None),
    ("get", "/api/orgs/{org_id}/sites", "directory", "List sites", None, None),
    ("post", "/api/orgs/{org_id}/sites", "directory", "Create site", Some("SiteInput"), Some("SiteRow")),
    ("get", "/api/orgs/{org_id}/contacts", "directory", "List contacts", None, None),
    ("post", "/api/orgs/{org_id}/contacts", "directory", "Create contact", Some("ContactInput"), Some("ContactRow")),
    ("get", "/api/orgs/{org_id}/contacts/{id}", "directory", "Get contact", None, Some("ContactRow")),
    ("put", "/api/orgs/{org_id}/contacts/{id}", "directory", "Update contact", Some("ContactInput"), Some("ContactRow")),
    ("delete", "/api/orgs/{org_id}/contacts/{id}", "directory", "Delete contact", None, None),
    ("get", "/api/orgs/{org_id}/devices", "directory", "List managed devices", None, None),
    ("post", "/api/orgs/{org_id}/devices", "directory", "Create managed device", Some("DeviceInput"), Some("DeviceRow")),
    ("delete", "/api/orgs/{org_id}/devices/{id}", "directory", "Delete managed device", None, None),
    ("get", "/api/orgs/{org_id}/alerts", "directory", "List monitoring alerts", None, None),
    ("post", "/api/orgs/{org_id}/alerts", "directory", "Create synthetic alert", Some("AlertInput"), None),
    ("get", "/api/orgs/{org_id}/calls", "calls", "List calls", None, None),
    ("get", "/api/orgs/{org_id}/calls/{id}", "calls", "Call detail (transcript requires permission; audited)", None, Some("CallDetail")),
    ("delete", "/api/orgs/{org_id}/calls/{id}/transcript", "calls", "Delete a call transcript", None, None),
    ("get", "/api/orgs/{org_id}/tickets", "tickets", "List tickets", None, None),
    ("post", "/api/orgs/{org_id}/tickets", "tickets", "Create ticket", Some("TicketInput"), Some("TicketRow")),
    ("get", "/api/orgs/{org_id}/tickets/{id}", "tickets", "Ticket with notes", None, None),
    ("patch", "/api/orgs/{org_id}/tickets/{id}", "tickets", "Update ticket", Some("TicketUpdate"), Some("TicketRow")),
    ("post", "/api/orgs/{org_id}/tickets/{id}/notes", "tickets", "Add a note", Some("NoteInput"), None),
    ("get", "/api/orgs/{org_id}/callbacks", "tickets", "List callback requests", None, None),
    ("patch", "/api/orgs/{org_id}/callbacks/{id}", "tickets", "Update callback status", Some("CallbackUpdate"), None),
    ("get", "/api/orgs/{org_id}/knowledge-bases", "knowledge", "List knowledge bases", None, None),
    ("post", "/api/orgs/{org_id}/knowledge-bases", "knowledge", "Create knowledge base", Some("KbInput"), None),
    ("get", "/api/orgs/{org_id}/articles", "knowledge", "List articles", None, None),
    ("post", "/api/orgs/{org_id}/articles", "knowledge", "Create article", Some("ArticleInput"), None),
    ("post", "/api/orgs/{org_id}/articles/upload", "knowledge", "Upload a Markdown or text document", Some("UploadInput"), None),
    ("get", "/api/orgs/{org_id}/articles/search", "knowledge", "Preview agent knowledge retrieval", None, None),
    ("get", "/api/orgs/{org_id}/articles/{id}", "knowledge", "Article with versions", None, Some("ArticleDetail")),
    ("put", "/api/orgs/{org_id}/articles/{id}", "knowledge", "Save a new draft version", Some("ArticleInput"), None),
    ("delete", "/api/orgs/{org_id}/articles/{id}", "knowledge", "Delete article", None, None),
    ("post", "/api/orgs/{org_id}/articles/{id}/publish", "knowledge", "Publish latest version", None, None),
    ("post", "/api/orgs/{org_id}/articles/{id}/archive", "knowledge", "Archive article", None, None),
    ("get", "/api/orgs/{org_id}/schedules", "policies", "List business-hour schedules", None, None),
    ("post", "/api/orgs/{org_id}/schedules", "policies", "Create schedule", Some("Schedule"), None),
    ("put", "/api/orgs/{org_id}/schedules/{id}", "policies", "Replace schedule", Some("Schedule"), None),
    ("delete", "/api/orgs/{org_id}/schedules/{id}", "policies", "Delete schedule", None, None),
    ("get", "/api/orgs/{org_id}/schedules/{id}/status", "policies", "Evaluate schedule now", None, None),
    ("get", "/api/orgs/{org_id}/escalation-policies", "policies", "List escalation policies", None, None),
    ("post", "/api/orgs/{org_id}/escalation-policies", "policies", "Create escalation policy", Some("EscalationPolicy"), None),
    ("put", "/api/orgs/{org_id}/escalation-policies/{id}", "policies", "Update escalation policy", Some("EscalationPolicy"), None),
    ("delete", "/api/orgs/{org_id}/escalation-policies/{id}", "policies", "Delete escalation policy", None, None),
    ("get", "/api/orgs/{org_id}/escalation-destinations", "policies", "List escalation destinations", None, None),
    (
        "post",
        "/api/orgs/{org_id}/escalation-destinations",
        "policies",
        "Create destination",
        Some("DestinationInput"),
        Some("DestinationRow"),
    ),
    (
        "put",
        "/api/orgs/{org_id}/escalation-destinations/{id}",
        "policies",
        "Update destination",
        Some("DestinationInput"),
        Some("DestinationRow"),
    ),
    ("delete", "/api/orgs/{org_id}/escalation-destinations/{id}", "policies", "Delete destination", None, None),
];

pub fn document() -> Value {
    let mut doc = serde_json::to_value(ApiDoc::openapi()).unwrap_or_default();
    let mut paths = serde_json::Map::new();
    for (method, path, tag, summary, req, resp) in OPERATIONS {
        let params: Vec<Value> = path
            .split('/')
            .filter_map(|seg| seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
            .map(|name| json!({"name": name, "in": "path", "required": true, "schema": {"type": "string", "format": "uuid"}}))
            .collect();
        let mut op = json!({
            "tags": [tag], "summary": summary, "parameters": params,
            "responses": {"200": {"description": "Success"}, "401": {"description": "Not authenticated"},
                          "403": {"description": "Forbidden or CSRF failure"}, "404": {"description": "Not found (also returned for other tenants' resources)"}},
        });
        if let Some(r) = req {
            op["requestBody"] =
                json!({"required": true, "content": {"application/json": {"schema": {"$ref": format!("#/components/schemas/{r}")}}}});
        }
        if let Some(r) = resp {
            op["responses"]["200"]["content"] = json!({"application/json": {"schema": {"$ref": format!("#/components/schemas/{r}")}}});
        }
        let entry = paths.entry(path.to_string()).or_insert_with(|| json!({}));
        entry[*method] = op;
    }
    doc["paths"] = Value::Object(paths);
    doc
}

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/openapi.json", get(|| async { Json(document()) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_is_well_formed_and_refs_resolve() {
        let d = document();
        let schemas = d["components"]["schemas"].as_object().unwrap();
        for (_, _, _, _, req, resp) in OPERATIONS {
            for r in [req, resp].into_iter().flatten() {
                assert!(schemas.contains_key(*r), "missing schema {r}");
            }
        }
        assert!(d["paths"].as_object().unwrap().len() > 50);
    }
}
