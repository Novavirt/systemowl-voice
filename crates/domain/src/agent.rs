//! Voice agent configuration as authored by administrators (draft) and frozen
//! into immutable published versions.

use crate::verification::VerificationLevel;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const DEFAULT_TOOLS: &[&str] = &[
    "lookup_caller",
    "verify_caller",
    "find_customer",
    "list_my_tickets",
    "get_ticket_status",
    "create_support_ticket",
    "add_ticket_note",
    "find_managed_device",
    "get_device_health",
    "get_active_alerts",
    "search_knowledge_base",
    "get_business_hours",
    "evaluate_escalation",
    "transfer_to_technician",
    "request_callback",
    "end_call",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default)]
pub struct AgentSettings {
    pub greeting: String,
    pub persona: String,
    pub instructions: String,
    /// BCP-47 language tag, e.g. `en-US`.
    pub language: String,
    /// ConversationRelay voice identifier (provider-specific).
    pub voice: Option<String>,
    /// `ElevenLabs`, `Google`, or `Amazon`.
    pub tts_provider: Option<String>,
    /// `anthropic` or `mock` (more providers later).
    pub ai_provider: String,
    pub model: String,
    pub allowed_tools: Vec<String>,
    pub max_call_seconds: u32,
    pub max_conversation_tokens: u64,
    pub max_output_tokens_per_turn: u32,
    pub auto_create_intake_tickets: bool,
    pub verification_required: VerificationLevel,
    /// `low`, `medium`, or `high`.
    pub effort: Option<String>,
    #[schema(value_type = Option<String>)]
    pub schedule_id: Option<Uuid>,
    #[schema(value_type = Option<String>)]
    pub escalation_policy_id: Option<Uuid>,
    #[schema(value_type = Vec<String>)]
    pub knowledge_base_ids: Vec<Uuid>,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            greeting: String::new(),
            persona: "Friendly, calm, and efficient IT service desk agent.".into(),
            instructions: String::new(),
            language: "en-US".into(),
            voice: None,
            tts_provider: None,
            ai_provider: "anthropic".into(),
            model: "claude-opus-5-5".into(),
            allowed_tools: DEFAULT_TOOLS.iter().map(|s| s.to_string()).collect(),
            max_call_seconds: 900,
            max_conversation_tokens: 400_000,
            max_output_tokens_per_turn: 2048,
            auto_create_intake_tickets: false,
            verification_required: VerificationLevel::Verified,
            effort: Some("low".into()),
            schedule_id: None,
            escalation_policy_id: None,
            knowledge_base_ids: vec![],
        }
    }
}

impl AgentSettings {
    /// Validate before publishing.
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.ai_provider.as_str(), "anthropic" | "mock") {
            return Err(format!("unsupported AI provider '{}'", self.ai_provider));
        }
        if self.model.trim().is_empty() {
            return Err("model is required".into());
        }
        for t in &self.allowed_tools {
            if !DEFAULT_TOOLS.contains(&t.as_str()) {
                return Err(format!("unknown tool '{t}'"));
            }
        }
        if !(30..=7200).contains(&self.max_call_seconds) {
            return Err("max_call_seconds must be between 30 and 7200".into());
        }
        if !(10_000..=5_000_000).contains(&self.max_conversation_tokens) {
            return Err("max_conversation_tokens must be between 10,000 and 5,000,000 (every call needs a budget)".into());
        }
        if self.max_output_tokens_per_turn < 256 || self.max_output_tokens_per_turn > 32_000 {
            return Err("max_output_tokens_per_turn must be between 256 and 32000".into());
        }
        if let Some(e) = &self.effort
            && !matches!(e.as_str(), "low" | "medium" | "high")
        {
            return Err("effort must be low, medium, or high".into());
        }
        if self.verification_required < VerificationLevel::Verified {
            return Err("verification_required must be at least 'verified' for account information".into());
        }
        if self.greeting.len() > 500 || self.instructions.len() > 20_000 || self.persona.len() > 2_000 {
            return Err("greeting, persona, or instructions too long".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_validate() {
        AgentSettings::default().validate().unwrap();
        let s = AgentSettings { allowed_tools: vec!["rm_rf".into()], ..Default::default() };
        assert!(s.validate().is_err());
        let s = AgentSettings { verification_required: VerificationLevel::Recognized, ..Default::default() };
        assert!(s.validate().is_err());
        // Regression: every published agent needs a finite per-call budget.
        let s = AgentSettings { max_conversation_tokens: 0, ..Default::default() };
        assert!(s.validate().is_err());
    }
}
