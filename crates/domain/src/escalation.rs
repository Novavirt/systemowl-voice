//! Deterministic escalation policy evaluation.
//!
//! The model may *report* facts (caller asked for a human, number of affected
//! users, whether the issue is security related), but the decision of whether
//! and where to escalate is made here, from administrator-configured rules.
//! Destinations are referenced by ID and resolved server-side; neither the
//! model nor the caller can supply a destination.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Normal,
    High,
    Critical,
}

impl Severity {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "normal" | "medium" => Self::Normal,
            "high" => Self::High,
            "critical" | "urgent" => Self::Critical,
            _ => return None,
        })
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

/// Facts available when evaluating escalation. Fields derived from the
/// conversation are treated as *claims*; fields such as `business_open`,
/// `critical_alerts`, and `customer_plan` come from trusted server data.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EscalationInput {
    pub caller_requested_human: bool,
    pub business_open: bool,
    pub reported_severity: Option<Severity>,
    pub affected_users: u32,
    pub critical_alerts: u32,
    pub security_related: bool,
    pub ai_uncertain: bool,
    pub failed_troubleshooting_attempts: u32,
    pub customer_plan: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Condition {
    CallerRequestedHuman,
    DuringBusinessHours,
    AfterHours,
    SeverityAtLeast(Severity),
    AffectedUsersAtLeast(u32),
    CriticalAlertsAtLeast(u32),
    SecurityRelated,
    AiUncertain,
    FailedAttemptsAtLeast(u32),
    CustomerPlan(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EscalationAction {
    /// Attempt live transfer to destinations in order; fall back to `fallback`.
    Transfer {
        #[schema(value_type = Vec<String>)]
        destination_ids: Vec<Uuid>,
        fallback: Fallback,
    },
    /// Offer a callback from the support team.
    Callback,
    /// Create or raise a ticket at the given severity without live transfer.
    TicketOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fallback {
    Callback,
    TicketOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Rule {
    pub name: String,
    /// All conditions must match. An empty list always matches.
    pub conditions: Vec<Condition>,
    pub action: EscalationAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct EscalationPolicy {
    pub name: String,
    /// Rules evaluated in order; first match wins.
    pub rules: Vec<Rule>,
    /// Affected-user count at or above which an incident is treated as critical.
    #[serde(default = "default_threshold")]
    pub critical_affected_users: u32,
}

fn default_threshold() -> u32 {
    3
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EscalationDecision {
    pub escalate: bool,
    pub effective_severity: Severity,
    pub matched_rule: Option<String>,
    pub action: Option<EscalationAction>,
    pub reasons: Vec<String>,
}

impl EscalationPolicy {
    /// Severity derived from trusted and reported facts. Reported severity can
    /// raise but the derived floor cannot be lowered by the caller or model.
    pub fn effective_severity(&self, i: &EscalationInput) -> (Severity, Vec<String>) {
        let mut sev = i.reported_severity.unwrap_or(Severity::Normal);
        let mut reasons = Vec::new();
        if i.affected_users >= self.critical_affected_users {
            sev = sev.max(Severity::Critical);
            reasons.push(format!("{} users affected", i.affected_users));
        } else if i.affected_users > 1 {
            sev = sev.max(Severity::High);
            reasons.push(format!("{} users affected", i.affected_users));
        }
        if i.critical_alerts > 0 {
            sev = sev.max(Severity::High);
            reasons.push(format!("{} active critical monitoring alert(s)", i.critical_alerts));
            if i.affected_users > 1 {
                sev = Severity::Critical;
            }
        }
        if i.security_related {
            sev = sev.max(Severity::High);
            reasons.push("possible security issue".into());
        }
        (sev, reasons)
    }

    fn matches(c: &Condition, i: &EscalationInput, sev: Severity) -> bool {
        match c {
            Condition::CallerRequestedHuman => i.caller_requested_human,
            Condition::DuringBusinessHours => i.business_open,
            Condition::AfterHours => !i.business_open,
            Condition::SeverityAtLeast(s) => sev >= *s,
            Condition::AffectedUsersAtLeast(n) => i.affected_users >= *n,
            Condition::CriticalAlertsAtLeast(n) => i.critical_alerts >= *n,
            Condition::SecurityRelated => i.security_related,
            Condition::AiUncertain => i.ai_uncertain,
            Condition::FailedAttemptsAtLeast(n) => i.failed_troubleshooting_attempts >= *n,
            Condition::CustomerPlan(p) => i.customer_plan.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(p)),
        }
    }

    pub fn evaluate(&self, input: &EscalationInput) -> EscalationDecision {
        let (sev, mut reasons) = self.effective_severity(input);
        for rule in &self.rules {
            if rule.conditions.iter().all(|c| Self::matches(c, input, sev)) {
                reasons.push(format!("matched rule '{}'", rule.name));
                return EscalationDecision {
                    escalate: true,
                    effective_severity: sev,
                    matched_rule: Some(rule.name.clone()),
                    action: Some(rule.action.clone()),
                    reasons,
                };
            }
        }
        EscalationDecision { escalate: false, effective_severity: sev, matched_rule: None, action: None, reasons }
    }

    /// A sensible default policy used when an organization has not configured one.
    pub fn default_policy(on_call: Vec<Uuid>, desk: Vec<Uuid>) -> Self {
        EscalationPolicy {
            name: "Default".into(),
            critical_affected_users: 3,
            rules: vec![
                Rule {
                    name: "Critical incident".into(),
                    conditions: vec![Condition::SeverityAtLeast(Severity::Critical)],
                    action: EscalationAction::Transfer { destination_ids: on_call.clone(), fallback: Fallback::Callback },
                },
                Rule {
                    name: "Security issue".into(),
                    conditions: vec![Condition::SecurityRelated],
                    action: EscalationAction::Transfer { destination_ids: on_call, fallback: Fallback::Callback },
                },
                Rule {
                    name: "Caller requested a technician (business hours)".into(),
                    conditions: vec![Condition::CallerRequestedHuman, Condition::DuringBusinessHours],
                    action: EscalationAction::Transfer { destination_ids: desk, fallback: Fallback::Callback },
                },
                Rule {
                    name: "Caller requested a technician (after hours)".into(),
                    conditions: vec![Condition::CallerRequestedHuman, Condition::AfterHours],
                    action: EscalationAction::Callback,
                },
                Rule {
                    name: "Troubleshooting exhausted".into(),
                    conditions: vec![Condition::FailedAttemptsAtLeast(2)],
                    action: EscalationAction::TicketOnly,
                },
                Rule { name: "AI uncertain".into(), conditions: vec![Condition::AiUncertain], action: EscalationAction::TicketOnly },
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> EscalationPolicy {
        EscalationPolicy::default_policy(vec![Uuid::nil()], vec![Uuid::max()])
    }

    #[test]
    fn multiple_users_is_critical_and_transfers_on_call() {
        let d = policy().evaluate(&EscalationInput { affected_users: 12, business_open: true, ..Default::default() });
        assert!(d.escalate);
        assert_eq!(d.effective_severity, Severity::Critical);
        assert_eq!(d.matched_rule.as_deref(), Some("Critical incident"));
        assert!(matches!(d.action, Some(EscalationAction::Transfer { ref destination_ids, .. }) if destination_ids == &vec![Uuid::nil()]));
    }

    #[test]
    fn reported_low_cannot_lower_derived_severity() {
        let d = policy().evaluate(&EscalationInput { affected_users: 5, reported_severity: Some(Severity::Low), ..Default::default() });
        assert_eq!(d.effective_severity, Severity::Critical);
    }

    #[test]
    fn alerts_plus_multiple_users_is_critical() {
        let p = policy();
        let (s, _) = p.effective_severity(&EscalationInput { affected_users: 2, critical_alerts: 1, ..Default::default() });
        assert_eq!(s, Severity::Critical);
    }

    #[test]
    fn after_hours_request_gets_callback() {
        let d = policy().evaluate(&EscalationInput { caller_requested_human: true, business_open: false, ..Default::default() });
        assert_eq!(d.action, Some(EscalationAction::Callback));
    }

    #[test]
    fn business_hours_request_transfers_to_desk() {
        let d = policy().evaluate(&EscalationInput { caller_requested_human: true, business_open: true, ..Default::default() });
        assert!(matches!(d.action, Some(EscalationAction::Transfer { ref destination_ids, .. }) if destination_ids == &vec![Uuid::max()]));
    }

    #[test]
    fn routine_issue_does_not_escalate() {
        let d = policy().evaluate(&EscalationInput { business_open: true, affected_users: 1, ..Default::default() });
        assert!(!d.escalate);
        assert_eq!(d.effective_severity, Severity::Normal);
    }

    #[test]
    fn customer_plan_condition() {
        let p = EscalationPolicy {
            name: "x".into(),
            critical_affected_users: 3,
            rules: vec![Rule {
                name: "Premium".into(),
                conditions: vec![Condition::CustomerPlan("Standard".into()), Condition::SeverityAtLeast(Severity::High)],
                action: EscalationAction::Callback,
            }],
        };
        let i = EscalationInput { customer_plan: Some("standard".into()), security_related: true, ..Default::default() };
        assert!(p.evaluate(&i).escalate);
        let i = EscalationInput { customer_plan: Some("essentials".into()), security_related: true, ..Default::default() };
        assert!(!p.evaluate(&i).escalate);
    }

    #[test]
    fn policy_serde_round_trip() {
        let p = policy();
        let j = serde_json::to_string(&p).unwrap();
        let back: EscalationPolicy = serde_json::from_str(&j).unwrap();
        assert_eq!(p, back);
    }
}
