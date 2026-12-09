//! Per-call state and the published agent configuration used for the call.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use systemowl_domain::{
    AgentId, AgentVersionId, ArticleId, CallSessionId, ContactId, CustomerId, OrgId, TenantScope, escalation::EscalationDecision,
    verification::VerificationLevel,
};

/// Snapshot of a *published* agent version. Calls never see drafts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    pub agent_id: AgentId,
    pub version_id: AgentVersionId,
    pub name: String,
    pub organization_name: String,
    pub greeting: String,
    pub persona: String,
    pub instructions: String,
    pub language: String,
    pub voice: Option<String>,
    pub tts_provider: Option<String>,
    pub ai_provider: String,
    pub model: String,
    /// Tools this agent may use. Tools not listed are never advertised.
    pub allowed_tools: Vec<String>,
    pub max_call_seconds: u32,
    /// Total AI token budget (input + output) for one call.
    pub max_conversation_tokens: u64,
    pub max_output_tokens_per_turn: u32,
    /// Allow intake tickets to be created without explicit caller confirmation.
    pub auto_create_intake_tickets: bool,
    /// Minimum verification for ticket lookups etc. (defaults to Verified).
    pub verification_required: VerificationLevel,
    /// Provider-neutral effort hint for latency/quality tradeoff.
    pub effort: Option<String>,
    /// Transcription notice spoken after the AI disclosure (None when
    /// transcripts are not stored).
    #[serde(default)]
    pub transcript_notice: Option<String>,
}

impl AgentConfig {
    /// A greeting that always discloses the AI nature of the agent.
    pub fn disclosed_greeting(&self) -> String {
        let base = self.ai_disclosed_greeting();
        match self.transcript_notice.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => format!("{base} {n}"),
            None => base,
        }
    }

    fn ai_disclosed_greeting(&self) -> String {
        let g = self.greeting.trim();
        let lower = g.to_lowercase();
        let discloses =
            ["ai ", "a.i.", "artificial intelligence", "virtual assistant", "automated assistant", "ai-powered", "ai assistant"]
                .iter()
                .any(|k| lower.contains(k));
        if discloses && !g.is_empty() {
            g.to_string()
        } else if g.is_empty() {
            format!(
                "Thank you for calling {}. You're speaking with an AI support assistant. How can I help you today?",
                self.organization_name
            )
        } else {
            format!("{g} Please note, you're speaking with an AI support assistant.")
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CallerIdentity {
    pub contact_id: ContactId,
    pub customer_id: CustomerId,
    pub first_name: String,
    pub last_name: String,
    pub customer_name: String,
    pub customer_plan: Option<String>,
    /// Whether a verification channel (e.g. email) is registered.
    pub can_verify: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CallStats {
    pub tool_calls: u32,
    pub failed_tool_calls: u32,
    pub ai_requests: u32,
    pub interruptions: u32,
    pub tickets_created: Vec<String>,
}

/// Mutable state of a live call, owned by the conversation engine.
#[derive(Debug, Clone)]
pub struct CallState {
    pub call_session_id: CallSessionId,
    pub org_id: OrgId,
    pub caller_phone: String,
    pub agent: AgentConfig,
    pub caller: Option<CallerIdentity>,
    pub verification: VerificationLevel,
    /// Set while waiting for the caller to read back a one-time code.
    pub awaiting_verification_code: bool,
    pub verification_attempts: u32,
    /// Index of the current caller turn (incremented per caller utterance).
    pub caller_turn: u64,
    /// Pending confirmations: idempotency key → caller turn when proposed.
    pub pending_confirmations: HashMap<String, u64>,
    /// Results of executed mutating tools keyed by idempotency key.
    pub executed: HashMap<String, serde_json::Value>,
    pub retrieved_articles: HashSet<ArticleId>,
    pub last_escalation: Option<EscalationDecision>,
    pub failed_troubleshooting_attempts: u32,
    pub end_requested: Option<crate::engine::SessionEnd>,
    /// The caller opted out of transcript retention for this call.
    pub transcript_opt_out: bool,
    pub stats: CallStats,
}

impl CallState {
    pub fn new(call_session_id: CallSessionId, org_id: OrgId, caller_phone: String, agent: AgentConfig) -> Self {
        Self {
            call_session_id,
            org_id,
            caller_phone,
            agent,
            caller: None,
            verification: VerificationLevel::Anonymous,
            awaiting_verification_code: false,
            verification_attempts: 0,
            caller_turn: 0,
            pending_confirmations: HashMap::new(),
            executed: HashMap::new(),
            retrieved_articles: HashSet::new(),
            last_escalation: None,
            failed_troubleshooting_attempts: 0,
            end_requested: None,
            transcript_opt_out: false,
            stats: CallStats::default(),
        }
    }

    /// Org-level scope; customer added only when the caller is verified.
    pub fn scope(&self) -> TenantScope {
        match (&self.caller, self.verification >= VerificationLevel::Verified) {
            (Some(c), true) => TenantScope::customer(self.org_id, c.customer_id),
            _ => TenantScope::org(self.org_id),
        }
    }

    /// The verified caller, if any.
    pub fn verified_caller(&self) -> Option<&CallerIdentity> {
        if self.verification >= VerificationLevel::Verified { self.caller.as_ref() } else { None }
    }

    /// Short, model-visible summary of trusted call state. Rendered into the
    /// latest user turn rather than the system prompt to keep the prompt cache stable.
    pub fn render_state(&self) -> String {
        let mut s = format!("verification_level: {}\n", self.verification.as_str());
        match &self.caller {
            Some(c) => {
                s.push_str(&format!(
                    "caller_id_match: {} {} at {}{}\n",
                    c.first_name,
                    if self.verification >= VerificationLevel::Verified { c.last_name.as_str() } else { "" },
                    c.customer_name,
                    if self.verification < VerificationLevel::Verified {
                        " (unverified — confirm name; do not disclose account details)"
                    } else {
                        ""
                    }
                ));
                if !c.can_verify {
                    s.push_str("verification_channel: none registered\n");
                }
            }
            None => s.push_str("caller_id_match: none\n"),
        }
        if self.awaiting_verification_code {
            s.push_str("awaiting_verification_code: true (ask the caller to read the code or type it on the keypad)\n");
        }
        if !self.stats.tickets_created.is_empty() {
            s.push_str(&format!("tickets_created_this_call: {}\n", self.stats.tickets_created.join(", ")));
        }
        s
    }
}
