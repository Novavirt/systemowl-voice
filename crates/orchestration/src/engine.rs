//! Real-time conversation engine.
//!
//! Transport-agnostic: the telephony adapter feeds [`EngineInput`] events and
//! forwards [`EngineOutput`] events. One caller turn runs at a time; a new
//! utterance or an interruption cancels any in-flight model response.
//!
//! Generated vs. delivered text: the engine tracks the text it *sent*, and
//! on interruption replaces the assistant turn in history with what the
//! provider reports was actually spoken (`utteranceUntilInterrupt`).

use crate::context::CallState;
use crate::desk::{CodeCheck, ServiceDesk, UsageCheck};
use crate::prompt;
use crate::tools;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use systemowl_domain::ai::*;
use systemowl_domain::redact::redact_text;
use systemowl_domain::verification::{extract_code, scrub_digit_runs};
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Maximum number of model round-trips (tool loops) within one caller turn.
const MAX_STEPS_PER_TURN: usize = 6;
/// Keep at most this many messages; older exchanges are dropped at user-turn boundaries.
const MAX_HISTORY_MESSAGES: usize = 40;
/// Length of keypad verification codes (matches `VerificationPolicy::default`).
const DTMF_CODE_LENGTH: usize = 6;

#[derive(Debug, Clone, PartialEq)]
pub enum EngineInput {
    /// A complete caller utterance (speech-to-text final).
    Utterance(String),
    /// The caller interrupted; `spoken` is what was heard before the barge-in.
    Interrupt {
        spoken: String,
    },
    Dtmf(String),
    /// The caller hung up or the transport closed.
    Hangup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    Caller,
    Agent,
    System,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EngineOutput {
    /// Stream a token to text-to-speech. `last` ends the talk cycle.
    Speak {
        text: String,
        last: bool,
    },
    /// A transcript line (already redacted).
    Transcript {
        speaker: Speaker,
        text: String,
        interrupted: bool,
    },
    Usage(Usage),
    /// Server-side latency for one caller turn.
    TurnMetrics(TurnMetrics),
    /// The caller opted out of transcript retention: stop storing transcript
    /// lines for this call and delete any already stored.
    TranscriptOptOut,
    /// End the AI session (hang up, transfer, …).
    End(SessionEnd),
}

/// Server-side timing for one caller turn, measured from when the final
/// utterance was accepted (after Twilio's end-of-speech detection) to the
/// first streamed token and to the end of the talk cycle. Excludes Twilio STT
/// end-pointing and TTS playback, which can only be measured on a live call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnMetrics {
    /// Time to first token spoken to the caller in this turn.
    pub first_token_ms: Option<u64>,
    /// Per-request time from sending the AI request to its first text token.
    pub ai_first_token_ms: Vec<u64>,
    pub total_ms: u64,
    pub ai_requests: u32,
    pub tool_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionEnd {
    Hangup {
        reason: String,
    },
    Transfer {
        destination_ids: Vec<Uuid>,
        reason: String,
        summary: String,
        severity: String,
    },
    MaxDuration,
    BudgetExceeded,
    /// The AI provider failed repeatedly; the server applies deterministic fallback.
    ProviderFailure,
}

pub struct EngineConfig {
    pub ai_timeout: Duration,
    pub retry: RetryPolicy,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self { ai_timeout: Duration::from_secs(30), retry: RetryPolicy::default() }
    }
}

struct Inner {
    call: CallState,
    history: Vec<ChatMessage>,
    usage: Usage,
    ended: bool,
    consecutive_ai_failures: u32,
}

/// Final state after a call ends, used for summaries and persistence.
pub struct CallOutcome {
    pub state: CallState,
    pub history: Vec<ChatMessage>,
    pub usage: Usage,
    pub end: Option<SessionEnd>,
}

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Mutex<Inner>>,
    ai: Arc<dyn AiProvider>,
    desk: Arc<dyn ServiceDesk>,
    out: mpsc::Sender<EngineOutput>,
    cfg: Arc<EngineConfig>,
    system: Arc<String>,
}

enum TurnResult {
    Completed,
    Cancelled,
}

impl Engine {
    pub fn new(
        state: CallState,
        ai: Arc<dyn AiProvider>,
        desk: Arc<dyn ServiceDesk>,
        out: mpsc::Sender<EngineOutput>,
        cfg: EngineConfig,
    ) -> Self {
        let system = prompt::system_prompt(&state.agent);
        Self {
            inner: Arc::new(Mutex::new(Inner {
                call: state,
                history: Vec::new(),
                usage: Usage::default(),
                ended: false,
                consecutive_ai_failures: 0,
            })),
            ai,
            desk,
            out,
            cfg: Arc::new(cfg),
            system: Arc::new(system),
        }
    }

    /// Identify the caller from telephony metadata and record the greeting
    /// (which the telephony provider speaks) in history.
    pub async fn start(&self) {
        let mut inner = self.inner.lock().await;
        let greeting = inner.call.agent.disclosed_greeting();
        if let Ok(Some(c)) = self.desk.identify_caller(inner.call.org_id, &inner.call.caller_phone).await {
            inner.call.caller = Some(c);
            inner.call.verification = systemowl_domain::verification::VerificationLevel::Recognized;
        }
        inner.history.push(ChatMessage::user_text("[call connected]"));
        inner.history.push(ChatMessage::assistant_text(greeting.clone()));
        let _ = self.out.send(EngineOutput::Transcript { speaker: Speaker::Agent, text: greeting, interrupted: false }).await;
    }

    /// Run until hangup or session end. Returns the final call outcome.
    pub async fn run(self, mut inputs: mpsc::Receiver<EngineInput>) -> CallOutcome {
        let max = Duration::from_secs(u64::from(self.inner.lock().await.call.agent.max_call_seconds.max(30)));
        let deadline = tokio::time::sleep(max);
        tokio::pin!(deadline);
        let mut current: Option<(CancellationToken, JoinHandle<()>)> = None;
        let mut end: Option<SessionEnd> = None;
        // Keypad digits are buffered until a full code (6 digits) or '#'.
        let mut dtmf_buffer = String::new();

        loop {
            tokio::select! {
                _ = &mut deadline => {
                    Self::cancel(&mut current).await;
                    self.say("We've reached the maximum length for this call. A member of the support team will follow up if needed. Goodbye.").await;
                    end = Some(SessionEnd::MaxDuration);
                    let _ = self.out.send(EngineOutput::End(SessionEnd::MaxDuration)).await;
                    break;
                }
                input = inputs.recv() => {
                    let Some(input) = input else { break };
                    match input {
                        EngineInput::Hangup => {
                            Self::cancel(&mut current).await;
                            break;
                        }
                        EngineInput::Interrupt { spoken } => {
                            Self::cancel(&mut current).await;
                            self.record_interruption(&spoken).await;
                        }
                        EngineInput::Utterance(text) => {
                            Self::cancel(&mut current).await;
                            if self.inner.lock().await.ended { continue; }
                            if self.accept_utterance(&text).await {
                                current = Some(self.spawn_turn());
                            }
                        }
                        EngineInput::Dtmf(digits) => {
                            // Keypad entry is only used for verification codes.
                            let awaiting = self.inner.lock().await.call.awaiting_verification_code;
                            if !awaiting {
                                dtmf_buffer.clear();
                                continue;
                            }
                            let submit = digits.contains('#');
                            dtmf_buffer.extend(digits.chars().filter(|c| c.is_ascii_digit()));
                            if submit || dtmf_buffer.len() >= DTMF_CODE_LENGTH {
                                let code = std::mem::take(&mut dtmf_buffer);
                                Self::cancel(&mut current).await;
                                if !code.is_empty() && self.accept_code(&code, None).await {
                                    current = Some(self.spawn_turn());
                                }
                            }
                        }
                    }
                }
            }
        }
        // Let a finishing turn complete (e.g. goodbye after end_call).
        if let Some((_, h)) = current.take() {
            let _ = tokio::time::timeout(Duration::from_secs(10), h).await;
        }
        let mut inner = self.inner.lock().await;
        inner.ended = true;
        if end.is_none() {
            end = inner.call.end_requested.clone();
        }
        CallOutcome { state: inner.call.clone(), history: inner.history.clone(), usage: inner.usage, end }
    }

    async fn cancel(current: &mut Option<(CancellationToken, JoinHandle<()>)>) {
        if let Some((tok, h)) = current.take() {
            tok.cancel();
            let _ = h.await;
        }
    }

    async fn say(&self, text: &str) {
        let _ = self.out.send(EngineOutput::Speak { text: text.to_string(), last: true }).await;
        let _ = self.out.send(EngineOutput::Transcript { speaker: Speaker::Agent, text: text.to_string(), interrupted: false }).await;
    }

    /// Record a caller utterance. Verification codes are intercepted here and
    /// never reach the model or transcript. Returns whether to run a turn.
    async fn accept_utterance(&self, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        let (awaiting, code_issued, opted_out) = {
            let inner = self.inner.lock().await;
            (inner.call.awaiting_verification_code, inner.call.verification_attempts > 0, inner.call.transcript_opt_out)
        };
        // Transcript consent: a deterministic opt-out, honoured before this
        // utterance is stored.
        if !opted_out && is_transcript_opt_out(text) {
            let mut inner = self.inner.lock().await;
            inner.call.transcript_opt_out = true;
            let _ = self.out.send(EngineOutput::TranscriptOptOut).await;
            push_user(
                &mut inner.history,
                "[System: the caller asked not to have this call transcribed. Transcript storage has been stopped and prior lines deleted. Confirm this briefly.]".into(),
            );
        }
        // Verification codes are intercepted *anywhere* in the utterance and
        // never reach the model or transcript.
        if awaiting && let Some((code, remainder)) = extract_code(text, 4, 10) {
            return self.accept_code(&code, Some(remainder)).await;
        }
        // Defense in depth: once a code has been issued on this call, scrub
        // code-length digit runs from anything the caller says.
        let text = if code_issued { scrub_digit_runs(text, DTMF_CODE_LENGTH) } else { text.to_string() };
        let mut inner = self.inner.lock().await;
        inner.call.caller_turn += 1;
        let redacted = redact_text(&text);
        let _ = self.out.send(EngineOutput::Transcript { speaker: Speaker::Caller, text: redacted.clone(), interrupted: false }).await;
        push_user(&mut inner.history, redacted);
        true
    }

    async fn accept_code(&self, code: &str, remainder: Option<String>) -> bool {
        let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
        let mut inner = self.inner.lock().await;
        inner.call.caller_turn += 1;
        let remainder = remainder
            .map(|r| redact_text(&scrub_digit_runs(r.trim(), 4)))
            .filter(|r| r.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).count() >= 3);
        let shown = match &remainder {
            Some(r) => format!("[verification code redacted] {r}"),
            None => "[verification code redacted]".into(),
        };
        let _ = self.out.send(EngineOutput::Transcript { speaker: Speaker::Caller, text: shown, interrupted: false }).await;
        let result = tools::check_code(&mut inner.call, self.desk.as_ref(), &digits).await;
        let note = match result {
            CodeCheck::Valid => "[System: the caller entered the correct verification code. The caller is now VERIFIED.]",
            CodeCheck::Invalid => {
                "[System: the caller entered an incorrect verification code. They may try again; the code is still pending.]"
            }
            CodeCheck::Unavailable => {
                "[System: verification could not be completed (expired or too many attempts). The caller remains unverified. Offer an intake ticket or a callback.]"
            }
        };
        let _ = self.out.send(EngineOutput::Transcript { speaker: Speaker::System, text: note.into(), interrupted: false }).await;
        push_user(&mut inner.history, note.to_string());
        if let Some(r) = remainder {
            push_user(&mut inner.history, format!("[Caller also said:] {r}"));
        }
        true
    }

    async fn record_interruption(&self, spoken: &str) {
        let mut inner = self.inner.lock().await;
        inner.call.stats.interruptions += 1;
        if let Some(last) = inner.history.last_mut()
            && last.role == ChatRole::Assistant
            && last.tool_uses().is_empty()
        {
            let delivered = if spoken.trim().is_empty() { last.text() } else { spoken.trim().to_string() };
            // Replace with what was actually delivered; drop provider-opaque blocks of the edited turn.
            last.content = vec![ContentBlock::Text { text: format!("{delivered} [interrupted by caller]") }];
            let _ = self.out.send(EngineOutput::Transcript { speaker: Speaker::Agent, text: delivered, interrupted: true }).await;
        }
    }

    fn spawn_turn(&self) -> (CancellationToken, JoinHandle<()>) {
        let tok = CancellationToken::new();
        let this = self.clone();
        let t = tok.clone();
        let h = tokio::spawn(async move {
            let _ = this.run_turn(t).await;
        });
        (tok, h)
    }

    /// End the AI session because a usage limit was reached. The caller is
    /// handed to the support team (transfer or callback) by the telephony
    /// layer; no limit details are spoken.
    async fn end_for_budget(&self) -> TurnResult {
        self.say("I've reached the limit of what I can handle on this call. Let me get you to the support team.").await;
        let mut inner = self.inner.lock().await;
        inner.call.end_requested = Some(SessionEnd::BudgetExceeded);
        let _ = self.out.send(EngineOutput::End(SessionEnd::BudgetExceeded)).await;
        TurnResult::Completed
    }

    async fn run_turn(&self, cancel: CancellationToken) -> TurnResult {
        let turn_started = Instant::now();
        let mut metrics = TurnMetrics::default();
        let mut inner = self.inner.lock().await;
        let mut spoke_anything = false;
        let mut last_char_ws = true;

        for _step in 0..MAX_STEPS_PER_TURN {
            if cancel.is_cancelled() {
                return TurnResult::Cancelled;
            }
            // In-call budget (per call, from the published agent).
            let budget = inner.call.agent.max_conversation_tokens;
            if budget > 0 && inner.usage.input_tokens + inner.usage.output_tokens >= budget {
                drop(inner);
                return self.end_for_budget().await;
            }
            // Organization and platform daily limits, re-checked before every AI
            // request so a long call can't run past them. Errors fail closed.
            match self.desk.check_usage(inner.call.org_id).await {
                Ok(UsageCheck::Allowed) => {}
                Ok(UsageCheck::Exhausted) | Err(_) => {
                    tracing::warn!("usage limit reached or unverifiable mid-call; ending AI session");
                    drop(inner);
                    return self.end_for_budget().await;
                }
            }

            trim_history(&mut inner.history);
            let req = ChatRequest {
                model: inner.call.agent.model.clone(),
                system: (*self.system).clone(),
                messages: with_call_state(&inner.history, &inner.call.render_state()),
                tools: tools::specs_for(&inner.call.agent.allowed_tools),
                max_tokens: inner.call.agent.max_output_tokens_per_turn.max(1024),
                effort: inner.call.agent.effort.clone(),
                timeout: self.cfg.ai_timeout,
            };
            inner.call.stats.ai_requests += 1;
            metrics.ai_requests += 1;
            let request_started = Instant::now();

            let mut stream = match self.open_stream(req, &cancel).await {
                Some(Ok(s)) => s,
                Some(Err(e)) => {
                    tracing::warn!(error = %e, "AI provider failed");
                    inner.consecutive_ai_failures += 1;
                    let failures = inner.consecutive_ai_failures;
                    drop(inner);
                    if failures >= 2 {
                        self.say("I'm sorry, I'm having trouble with my systems right now. Let me get you to the support team.").await;
                        let mut inner = self.inner.lock().await;
                        inner.call.end_requested = Some(SessionEnd::ProviderFailure);
                        let _ = self.out.send(EngineOutput::End(SessionEnd::ProviderFailure)).await;
                    } else {
                        self.say("I'm sorry, I didn't quite manage that. Could you say that again?").await;
                    }
                    return TurnResult::Completed;
                }
                None => return TurnResult::Cancelled,
            };

            let mut message: Option<ChatMessage> = None;
            let mut sent = String::new();
            let mut stream_error = None;
            loop {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        // Keep only what was delivered; tool calls in an unfinished message are discarded.
                        if !sent.trim().is_empty() {
                            inner.history.push(ChatMessage::assistant_text(sent.clone()));
                            let _ = self.out.send(EngineOutput::Transcript { speaker: Speaker::Agent, text: sent.clone(), interrupted: true }).await;
                        }
                        return TurnResult::Cancelled;
                    }
                    ev = stream.next() => match ev {
                        Some(Ok(AiEvent::TextDelta(mut t))) => {
                            if metrics.first_token_ms.is_none() {
                                metrics.first_token_ms = Some(turn_started.elapsed().as_millis() as u64);
                            }
                            if sent.is_empty() && metrics.ai_first_token_ms.len() < metrics.ai_requests as usize {
                                metrics.ai_first_token_ms.push(request_started.elapsed().as_millis() as u64);
                            }
                            if sent.is_empty() && !last_char_ws && !t.starts_with(char::is_whitespace) {
                                t.insert(0, ' ');
                            }
                            last_char_ws = t.ends_with(char::is_whitespace);
                            sent.push_str(&t);
                            spoke_anything = true;
                            let _ = self.out.send(EngineOutput::Speak { text: t, last: false }).await;
                        }
                        Some(Ok(AiEvent::Message(m))) => message = Some(m),
                        Some(Ok(AiEvent::Usage(u))) => {
                            inner.usage.add(&u);
                            let _ = self.out.send(EngineOutput::Usage(u)).await;
                        }
                        Some(Ok(AiEvent::Done(_))) => break,
                        Some(Err(e)) => { stream_error = Some(e); break; }
                        None => break,
                    }
                }
            }
            if let Some(e) = stream_error {
                tracing::warn!(error = %e, "AI stream failed mid-response");
                inner.consecutive_ai_failures += 1;
                if !sent.trim().is_empty() {
                    inner.history.push(ChatMessage::assistant_text(sent.clone()));
                }
                drop(inner);
                self.say(" Sorry, I lost my train of thought. Could you repeat that?").await;
                return TurnResult::Completed;
            }
            inner.consecutive_ai_failures = 0;
            let message = message.unwrap_or_else(|| ChatMessage::assistant_text(sent.clone()));
            if !message.text().trim().is_empty() {
                let _ = self
                    .out
                    .send(EngineOutput::Transcript { speaker: Speaker::Agent, text: redact_text(&message.text()), interrupted: false })
                    .await;
            }
            let calls: Vec<(String, String, serde_json::Value)> =
                message.tool_uses().into_iter().map(|(i, n, v)| (i.to_string(), n.to_string(), v.clone())).collect();
            inner.history.push(message);
            if calls.is_empty() {
                break;
            }
            // Tool execution is not cancelled mid-flight, so history always pairs
            // each tool_use with its tool_result and side effects are recorded.
            let mut results = Vec::new();
            let tools_started = Instant::now();
            for (id, name, input) in calls {
                let (content, is_error) = tools::execute(&mut inner.call, self.desk.as_ref(), &name, &input).await;
                results.push(ContentBlock::ToolResult { tool_use_id: id, content: content.to_string(), is_error });
            }
            metrics.tool_ms += tools_started.elapsed().as_millis() as u64;
            inner.history.push(ChatMessage { role: ChatRole::User, content: results });
        }

        let _ = self.out.send(EngineOutput::Speak { text: String::new(), last: true }).await;
        if !spoke_anything {
            tracing::debug!("turn completed without speech");
        }
        metrics.total_ms = turn_started.elapsed().as_millis() as u64;
        tracing::info!(
            first_token_ms = ?metrics.first_token_ms,
            total_ms = metrics.total_ms,
            ai_requests = metrics.ai_requests,
            tool_ms = metrics.tool_ms,
            "turn latency"
        );
        let _ = self.out.send(EngineOutput::TurnMetrics(metrics)).await;
        if let Some(end) = inner.call.end_requested.clone() {
            inner.ended = true;
            let _ = self.out.send(EngineOutput::End(end)).await;
        }
        TurnResult::Completed
    }

    /// Open a model stream with retries. Retries only happen before any output,
    /// so the caller never hears duplicated speech. `None` means cancelled.
    async fn open_stream(&self, req: ChatRequest, cancel: &CancellationToken) -> Option<Result<AiStream, AiError>> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let r = tokio::select! {
                _ = cancel.cancelled() => return None,
                r = self.ai.stream(req.clone()) => r,
            };
            match r {
                Ok(s) => return Some(Ok(s)),
                Err(e) if e.is_retryable() && attempt < self.cfg.retry.max_attempts => {
                    let delay = match &e {
                        AiError::RateLimited { retry_after: Some(d) } => (*d).min(Duration::from_secs(3)),
                        _ => self.cfg.retry.base_delay * attempt,
                    };
                    tokio::select! {
                        _ = cancel.cancelled() => return None,
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
                Err(e) => return Some(Err(e)),
            }
        }
    }

    /// Snapshot for tests and diagnostics.
    pub async fn snapshot(&self) -> (CallState, Vec<ChatMessage>) {
        let i = self.inner.lock().await;
        (i.call.clone(), i.history.clone())
    }
}

/// Deterministic detection of a request not to transcribe or record the call.
pub fn is_transcript_opt_out(text: &str) -> bool {
    let t = text.to_lowercase().replace('\u{2019}', "'");
    const PHRASES: &[&str] = &[
        "don't record",
        "do not record",
        "don't transcribe",
        "do not transcribe",
        "stop recording",
        "stop transcribing",
        "no transcript",
        "don't want this recorded",
        "don't want this transcribed",
        "not be recorded",
        "not be transcribed",
        "don't keep a transcript",
        "delete the transcript",
    ];
    PHRASES.iter().any(|p| t.contains(p))
}

/// Append caller text, merging with a trailing user text message to keep roles alternating.
fn push_user(history: &mut Vec<ChatMessage>, text: String) {
    if let Some(last) = history.last_mut()
        && last.role == ChatRole::User
        && last.content.iter().all(|b| matches!(b, ContentBlock::Text { .. }))
    {
        last.content.push(ContentBlock::Text { text });
        return;
    }
    history.push(ChatMessage::user_text(text));
}

/// Attach trusted call state to a copy of the latest user message.
fn with_call_state(history: &[ChatMessage], state: &str) -> Vec<ChatMessage> {
    let mut msgs = history.to_vec();
    if let Some(last) = msgs.iter_mut().rev().find(|m| m.role == ChatRole::User) {
        last.content.push(ContentBlock::Text { text: format!("<call_state source=\"system\">\n{state}</call_state>") });
    }
    msgs
}

/// Bound history size. Drops the oldest messages, cutting only at a user text
/// message so tool_use/tool_result pairs are never split.
fn trim_history(history: &mut Vec<ChatMessage>) {
    if history.len() <= MAX_HISTORY_MESSAGES {
        return;
    }
    let excess = history.len() - MAX_HISTORY_MESSAGES;
    let cut = (excess..history.len())
        .find(|&i| history[i].role == ChatRole::User && history[i].content.iter().all(|b| matches!(b, ContentBlock::Text { .. })))
        .unwrap_or(excess);
    history.drain(..cut);
    history.insert(
        0,
        ChatMessage::user_text("[Earlier parts of this call were omitted for brevity. Rely on the call state for verified facts.]"),
    );
    // Ensure alternation after the inserted note.
    if history.len() > 1 && history[1].role == ChatRole::User {
        let note = history.remove(0);
        if let ContentBlock::Text { text } = &note.content[0] {
            history[0].content.insert(0, ContentBlock::Text { text: text.clone() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_keeps_pairs() {
        let mut h = Vec::new();
        for i in 0..30 {
            h.push(ChatMessage::user_text(format!("u{i}")));
            h.push(ChatMessage {
                role: ChatRole::Assistant,
                content: vec![ContentBlock::ToolUse { id: format!("t{i}"), name: "x".into(), input: serde_json::json!({}) }],
            });
            h.push(ChatMessage {
                role: ChatRole::User,
                content: vec![ContentBlock::ToolResult { tool_use_id: format!("t{i}"), content: "{}".into(), is_error: false }],
            });
            h.push(ChatMessage::assistant_text(format!("a{i}")));
        }
        trim_history(&mut h);
        assert!(h.len() <= MAX_HISTORY_MESSAGES + 1);
        assert_eq!(h[0].role, ChatRole::User);
        assert!(matches!(h[0].content[0], ContentBlock::Text { .. }));
        // No orphan tool results at the start.
        for (i, m) in h.iter().enumerate() {
            for b in &m.content {
                if let ContentBlock::ToolResult { tool_use_id, .. } = b {
                    assert!(h[..i].iter().any(|p| p.tool_uses().iter().any(|(id, _, _)| id == tool_use_id)));
                }
            }
        }
    }

    #[test]
    fn call_state_attached_to_copy_only() {
        let h = vec![ChatMessage::user_text("hi")];
        let m = with_call_state(&h, "verification_level: anonymous\n");
        assert_eq!(h[0].content.len(), 1);
        assert_eq!(m[0].content.len(), 2);
    }
}
