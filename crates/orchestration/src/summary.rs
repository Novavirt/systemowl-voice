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
    /// `ai` or `deterministic`.
    #[serde(default)]
    pub generated_by: String,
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
        Some(SessionEnd::MaxDuration) => "Call reached maximum duration".into(),
        Some(SessionEnd::BudgetExceeded) => "Call reached AI usage budget".into(),
        Some(SessionEnd::ProviderFailure) => "AI provider failure; fallback applied".into(),
        None => "Caller disconnected".into(),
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
    }
}

fn extract_json(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (end > start).then(|| &text[start..=end])
}

/// Generate an AI summary, falling back to a deterministic summary on failure.
pub async fn summarize(ai: &dyn AiProvider, model: &str, outcome: &CallOutcome) -> CallSummary {
    let fallback = deterministic(outcome);
    let transcript = render_transcript(outcome);
    if transcript.trim().is_empty() {
        return fallback;
    }
    let req = ChatRequest {
        model: model.to_string(),
        system: SUMMARY_PROMPT.to_string(),
        messages: vec![ChatMessage::user_text(format!("<transcript>\n{transcript}\n</transcript>"))],
        tools: vec![],
        max_tokens: 4096,
        effort: Some("low".into()),
        timeout: Duration::from_secs(60),
    };
    let Ok(mut stream) = ai.stream(req).await else { return fallback };
    let mut text = String::new();
    while let Some(ev) = stream.next().await {
        match ev {
            Ok(AiEvent::TextDelta(t)) => text.push_str(&t),
            Ok(AiEvent::Done(_)) => break,
            Err(_) => return fallback,
            _ => {}
        }
    }
    match extract_json(&text).and_then(|j| serde_json::from_str::<CallSummary>(j).ok()) {
        Some(mut s) => {
            s.generated_by = "ai".into();
            // Tickets are authoritative from call state, not the model.
            s.tickets = fallback.tickets;
            s
        }
        None => fallback,
    }
}
