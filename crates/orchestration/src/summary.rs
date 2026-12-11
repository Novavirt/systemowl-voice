//! Structured post-call summaries for technicians.

use crate::engine::{CallOutcome, SessionEnd};
use crate::prompt::SUMMARY_PROMPT;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use systemowl_domain::ai::*;
use systemowl_domain::redact::redact_text;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CallSummary {
    pub issue: String,
    pub caller: String,
    #[serde(default)]
    pub steps_taken: Vec<String>,
    pub outcome: String,
    #[serde(default)]
    pub tickets: Vec<String>,
    #[serde(default)]
    pub follow_up: String,
    #[serde(default)]
    pub sentiment: String,
    /// `ai`, `deterministic`, or `metadata_only`.
    #[serde(default)]
    pub generated_by: String,
    /// Whether any field was derived from conversation content (what the
    /// caller or agent said). `false` for metadata-only summaries.
    #[serde(default)]
    pub content_derived: bool,
}

/// What a summary may contain, decided from privacy settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryPolicy {
    /// Conversation-derived summary (AI, with deterministic fallback).
    Full,
    /// Call metadata only: outcome, ticket references, verification level,
    /// tool counts. No caller or agent speech is read or stored, and no AI
    /// request is made.
    MetadataOnly,
}

impl SummaryPolicy {
    /// Caller opt-out or an organization disabling AI summaries both force
    /// metadata-only summaries.
    pub fn decide(store_ai_summaries: bool, caller_opted_out: bool) -> Self {
        if store_ai_summaries && !caller_opted_out { SummaryPolicy::Full } else { SummaryPolicy::MetadataOnly }
    }
}

/// Render the conversation as plain text (no opaque blocks, tool payloads summarised).
pub fn render_transcript(outcome: &CallOutcome) -> String {
    let mut out = String::new();
    for m in &outcome.history {
        for b in &m.content {
            match (m.role, b) {
                (ChatRole::User, ContentBlock::Text { text }) => out.push_str(&format!("Caller: {text}\n")),
                (ChatRole::Assistant, ContentBlock::Text { text }) => out.push_str(&format!("Agent: {text}\n")),
                (_, ContentBlock::ToolUse { name, .. }) => out.push_str(&format!("[tool: {name}]\n")),
                (_, ContentBlock::ToolResult { content, is_error, .. }) => {
                    let c: String = content.chars().take(300).collect();
                    out.push_str(&format!("[tool result{}: {c}]\n", if *is_error { " (error)" } else { "" }));
                }
                _ => {}
            }
        }
    }
    redact_text(&out)
}

fn outcome_text(outcome: &CallOutcome) -> String {
    match &outcome.end {
        Some(SessionEnd::Transfer { .. }) => "Transferred to a technician".into(),
        Some(SessionEnd::Hangup { .. }) => "Call ended by the agent".into(),
        Some(SessionEnd::MaxDuration) => "Call reached maximum duration".into(),
        Some(SessionEnd::BudgetExceeded) => "Call reached its usage limit; handed to the support team".into(),
        Some(SessionEnd::ProviderFailure) => "AI provider failure; fallback applied".into(),
        None => "Caller disconnected".into(),
    }
}

/// Metadata-only summary: contains no conversation content.
pub fn metadata_only(outcome: &CallOutcome) -> CallSummary {
    let st = &outcome.state;
    CallSummary {
        issue: "Not retained (privacy setting or caller opt-out)".into(),
        caller: match &st.caller {
            Some(c) => format!("{} {} ({}), {}", c.first_name, c.last_name, c.customer_name, st.verification.as_str()),
            None => format!("Unknown caller ({})", systemowl_domain::redact::mask_phone(&st.caller_phone)),
        },
        steps_taken: vec![format!("{} tool calls ({} failed)", st.stats.tool_calls, st.stats.failed_tool_calls)],
        outcome: outcome_text(outcome),
        tickets: st.stats.tickets_created.clone(),
        follow_up: if st.stats.tickets_created.is_empty() { "Review call; no ticket was created.".into() } else { String::new() },
        sentiment: String::new(),
        generated_by: "metadata_only".into(),
        content_derived: false,
    }
}

pub fn deterministic(outcome: &CallOutcome) -> CallSummary {
    let st = &outcome.state;
    let first_caller_text = outcome
        .history
        .iter()
        .filter(|m| m.role == ChatRole::User)
        .map(|m| m.text())
        .find(|t| !t.starts_with('[') && !t.trim().is_empty())
        .unwrap_or_default();
    let caller = match &st.caller {
        Some(c) => format!("{} {} ({}), {}", c.first_name, c.last_name, c.customer_name, st.verification.as_str()),
        None => format!("Unknown caller ({})", systemowl_domain::redact::mask_phone(&st.caller_phone)),
    };
    let outcome_text = match &outcome.end {
        Some(SessionEnd::Transfer { reason, .. }) => format!("Transferred to technician: {reason}"),
        Some(SessionEnd::Hangup { reason }) => format!("Call ended: {reason}"),
        _ => self::outcome_text(outcome),
    };
    CallSummary {
        issue: redact_text(&first_caller_text.chars().take(300).collect::<String>()),
        caller,
        steps_taken: vec![format!("{} tool calls ({} failed)", st.stats.tool_calls, st.stats.failed_tool_calls)],
        outcome: outcome_text,
        tickets: st.stats.tickets_created.clone(),
        follow_up: if st.stats.tickets_created.is_empty() { "Review call; no ticket was created.".into() } else { String::new() },
        sentiment: "neutral".into(),
        generated_by: "deterministic".into(),
        content_derived: true,
    }
}

fn extract_json(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (end > start).then(|| &text[start..=end])
}

/// Generate a summary according to `policy`. Returns the summary and the AI
/// usage it consumed (zero when no AI request was made) so callers can account
/// for it. Falls back to a deterministic summary on any AI failure.
pub async fn summarize(ai: &dyn AiProvider, model: &str, outcome: &CallOutcome, policy: SummaryPolicy) -> (CallSummary, Usage) {
    if policy == SummaryPolicy::MetadataOnly {
        return (metadata_only(outcome), Usage::default());
    }
    let fallback = deterministic(outcome);
    let transcript = render_transcript(outcome);
    if transcript.trim().is_empty() {
        return (fallback, Usage::default());
    }
    let req = ChatRequest {
        model: model.to_string(),
        system: SUMMARY_PROMPT.to_string(),
        messages: vec![ChatMessage::user_text(format!("<transcript>\n{transcript}\n</transcript>"))],
        tools: vec![],
        max_tokens: 2048,
        effort: Some("low".into()),
        timeout: Duration::from_secs(60),
    };
    let mut usage = Usage::default();
    let Ok(mut stream) = ai.stream(req).await else { return (fallback, usage) };
    let mut text = String::new();
    while let Some(ev) = stream.next().await {
        match ev {
            Ok(AiEvent::TextDelta(t)) => text.push_str(&t),
            Ok(AiEvent::Usage(u)) => usage.add(&u),
            Ok(AiEvent::Done(_)) => break,
            Err(_) => return (fallback, usage),
            _ => {}
        }
    }
    match extract_json(&text).and_then(|j| serde_json::from_str::<CallSummary>(j).ok()) {
        Some(mut s) => {
            s.generated_by = "ai".into();
            s.content_derived = true;
            // Tickets are authoritative from call state, not the model.
            s.tickets = fallback.tickets;
            (s, usage)
        }
        None => (fallback, usage),
    }
}
