//! Twilio Voice + ConversationRelay endpoints.
//!
//! Flow:
//! 1. `POST /twilio/voice`: incoming-call webhook. Validates the signature,
//!    maps the dialed number to (organization, agent) from server-side
//!    configuration, enforces usage limits, creates the call session, and
//!    returns `<Connect><ConversationRelay>` TwiML.
//! 2. `GET /twilio/relay?call=…`: ConversationRelay WebSocket. Signature is
//!    validated on upgrade; `setup.callSid` must match the session.
//! 3. `POST /twilio/connect-action?call=…`: `<Connect action>` callback when the
//!    AI session ends. Performs transfer / fallback from *stored* state.
//! 4. `POST /twilio/dial-action?call=…&attempt=n`: result of a transfer attempt.
//! 5. `POST /twilio/status`: call status callback (final duration).
//!
//! All signature checks use the configured `PUBLIC_BASE_URL`, never request
//! headers, so TLS termination and proxies cannot spoof the canonical URL.

use crate::ai::provider_for;
use crate::desk::DbDesk;
use crate::state::AppState;
use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use systemowl_database::repo::{agents, calls, orgs, policies, telephony, tickets, usage};
use systemowl_domain::*;
use systemowl_orchestration::summary;
use systemowl_orchestration::{AgentConfig, CallState, Engine, EngineConfig, EngineInput, EngineOutput, SessionEnd, Speaker};
use systemowl_telephony_twilio::messages::{InboundMessage, OutboundMessage, parse_inbound};
use systemowl_telephony_twilio::twiml::{self, ConversationRelayConfig, DialTarget};
use systemowl_telephony_twilio::validate_signature;
use tokio::sync::mpsc;
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/twilio/voice", post(incoming_call))
        .route("/twilio/relay", get(relay))
        .route("/twilio/connect-action", post(connect_action))
        .route("/twilio/dial-action", post(dial_action))
        .route("/twilio/status", post(status_callback))
}

fn xml(body: String) -> Response {
    ([(header::CONTENT_TYPE, "text/xml; charset=utf-8")], body).into_response()
}

fn forbidden() -> Response {
    (StatusCode::FORBIDDEN, "invalid signature").into_response()
}

fn form(body: &Bytes) -> Vec<(String, String)> {
    serde_urlencoded::from_bytes::<Vec<(String, String)>>(body).unwrap_or_default()
}

fn param<'a>(p: &'a [(String, String)], k: &str) -> &'a str {
    p.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()).unwrap_or_default()
}

/// Resolve the Twilio auth token for a number: org-specific telephony
/// provider config if present, otherwise the platform token.
async fn auth_token(state: &AppState, org: Uuid, provider_config_id: Option<Uuid>) -> Option<String> {
    if let Some(pid) = provider_config_id
        && let Ok(mut tx) = state.db.tenant_tx(OrgId(org)).await
        && let Ok(Some(s)) = telephony::provider_secret(&mut tx, &state.secrets, org, pid).await
    {
        return Some(s.into_inner());
    }
    state.cfg.twilio_auth_token.clone()
}

fn signature_ok(state: &AppState, token: Option<&str>, url: &str, params: &[(String, String)], headers: &HeaderMap) -> bool {
    if !state.cfg.twilio_validate_signatures {
        // Only possible in development (enforced in Config::from_env).
        return true;
    }
    let sig = headers.get("x-twilio-signature").and_then(|v| v.to_str().ok()).unwrap_or_default();
    match token {
        Some(t) => validate_signature(t, url, params, sig),
        None => false,
    }
}

const UNAVAILABLE: &str = "We're sorry, support is temporarily unavailable. Please try again later. Goodbye.";

/// Outcome of call admission.
enum Admission {
    Connect { call_id: Uuid, published: Box<agents::PublishedAgent>, org: Box<orgs::OrgRow> },
    Reject { message: &'static str },
}

/// Admit an inbound call. Runs in a single tenant transaction holding a
/// per-organization advisory lock, so concurrent webhooks are serialized and
/// cannot jointly exceed limits. Any database error propagates, and the
/// caller then fails closed.
async fn admit(state: &AppState, route: &telephony::Route, call_sid: &str, from: &str, to: &str) -> anyhow::Result<Admission> {
    let org = route.organization_id;
    let mut tx = state.db.tenant_tx(OrgId(org)).await?;
    let platform = &state.cfg.platform_limits;
    if platform.any() {
        // Lock order: platform before org (all admissions take them in this order).
        calls::lock_platform_admission(&mut tx).await?;
    }
    calls::lock_admission(&mut tx, org).await?;
    let org_row = orgs::get_org(&mut tx, org).await?.ok_or_else(|| anyhow::anyhow!("organization missing"))?;

    // Webhook retry (same CallSid): reuse the existing session; never reopen a
    // call that was rejected, already connected, or finished.
    if let Some(existing) = calls::call_ref_by_provider_id(&mut tx, "twilio", call_sid).await? {
        if existing.status != "ringing" {
            return Ok(Admission::Reject { message: "This call has already been handled. Goodbye." });
        }
        let published = match existing.agent_id {
            Some(a) => agents::published_version(&mut tx, a, existing.agent_version_id).await?,
            None => None,
        };
        tx.commit().await?;
        return Ok(match published {
            Some(p) => Admission::Connect { call_id: existing.id, published: Box::new(p), org: Box::new(org_row) },
            None => Admission::Reject { message: UNAVAILABLE },
        });
    }

    let limits = org_row.limits();
    let published = match route.agent_id {
        Some(a) => agents::published(&mut tx, a).await?.filter(|p| p.enabled),
        None => None,
    };
    // Limit checks: errors propagate (fail closed); never default to zero.
    let active = calls::active_call_count(&mut tx).await?;
    let recent = calls::recent_calls_from(&mut tx, from).await?;
    let (tokens_today, spend_today) = usage::today_totals(&mut tx).await?;
    let platform_ok = if platform.any() {
        let (p_active, p_tokens, p_spend) = usage::platform_totals(&mut tx).await?;
        platform.allows(p_active, p_tokens, p_spend, true)
    } else {
        true
    };

    let rejection: Option<(&str, &'static str)> = if published.is_none() {
        Some(("no_published_agent", "This support line is not available right now. Please try again later."))
    } else if active >= i64::from(limits.max_concurrent_calls) {
        Some(("concurrency_limit", "All of our lines are busy. Please try again in a few minutes."))
    } else if recent >= i64::from(limits.max_calls_per_caller_per_hour) {
        Some(("caller_rate_limit", "We've received several calls from this number recently. Please try again later."))
    } else if !platform_ok {
        Some(("platform_limit", "Our automated assistant is unavailable right now. Please contact support by email or try again later."))
    } else if tokens_today >= limits.max_daily_ai_tokens as f64 || spend_today >= limits.max_daily_estimated_spend_usd {
        Some(("daily_usage_limit", "Our automated assistant is unavailable right now. Please contact support by email or try again later."))
    } else {
        None
    };

    let call_id = calls::create_call(
        &mut tx,
        &calls::NewCall {
            id: Uuid::now_v7(),
            org,
            agent_id: published.as_ref().map(|p| p.agent_id),
            agent_version_id: published.as_ref().map(|p| p.version_id),
            number_id: Some(route.number_id),
            provider: "twilio",
            provider_call_id: call_sid,
            from,
            to,
            status: if rejection.is_some() { "rejected" } else { "ringing" },
        },
    )
    .await?;
    if let Some((reason, message)) = rejection {
        calls::set_status(&mut tx, call_id, "rejected", Some(reason)).await?;
        calls::add_event(&mut tx, org, call_id, "rejected", json!({"reason": reason})).await?;
        tx.commit().await?;
        return Ok(Admission::Reject { message });
    }
    tx.commit().await?;
    Ok(Admission::Connect { call_id, published: Box::new(published.expect("checked above")), org: Box::new(org_row) })
}

async fn incoming_call(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let p = form(&body);
    let (call_sid, from, to) = (param(&p, "CallSid"), param(&p, "From"), param(&p, "To"));
    if call_sid.is_empty() || to.is_empty() {
        return (StatusCode::BAD_REQUEST, "missing parameters").into_response();
    }

    // 1. Route by dialed number (privileged, read-only lookup of a trusted mapping).
    let route = match state.db.system_tx("inbound call routing").await {
        Ok(mut tx) => telephony::route_number(&mut tx, "twilio", to).await,
        Err(e) => Err(e),
    };
    let route = match route {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(error = %e, "inbound routing failed; failing closed");
            return xml(twiml::say_and_hangup(UNAVAILABLE));
        }
    };
    let url = format!("{}/twilio/voice", state.cfg.public_base_url);
    let Some(route) = route else {
        // Validate against the platform token before responding to unknown numbers.
        if !signature_ok(&state, state.cfg.twilio_auth_token.as_deref(), &url, &p, &headers) {
            return forbidden();
        }
        tracing::warn!(to = %redact::mask_phone(to), "call to unconfigured number");
        return xml(twiml::say_and_hangup("This number is not configured for support. Goodbye."));
    };

    // 2. Authenticate the webhook with the token of the account that owns the number.
    let token = auth_token(&state, route.organization_id, route.provider_config_id).await;
    if !signature_ok(&state, token.as_deref(), &url, &p, &headers) {
        tracing::warn!("rejected Twilio webhook with invalid signature");
        return forbidden();
    }

    // 3. Atomic admission (limits enforced under a per-org lock; fail closed).
    let (call_id, published, org_row) = match admit(&state, &route, call_sid, from, to).await {
        Ok(Admission::Connect { call_id, published, org }) => (call_id, published, org),
        Ok(Admission::Reject { message }) => return xml(twiml::say_and_hangup(message)),
        Err(e) => {
            tracing::error!(error = %e, "call admission failed; failing closed");
            return xml(twiml::say_and_hangup(UNAVAILABLE));
        }
    };

    let settings = &published.settings;
    let agent_cfg = agent_config(&state, &org_row, &published);
    let ws = format!("{}/twilio/relay?call={call_id}", state.cfg.public_ws_base());
    let action = format!("{}/twilio/connect-action?call={call_id}", state.cfg.public_base_url);
    xml(ConversationRelayConfig {
        url: ws,
        action_url: Some(action),
        welcome_greeting: Some(agent_cfg.disclosed_greeting()),
        // Disclosures must be heard in full; the caller can interrupt later responses.
        welcome_greeting_interruptible: Some("none".into()),
        language: Some(settings.language.clone()),
        tts_provider: settings.tts_provider.clone(),
        voice: settings.voice.clone(),
        interruptible: Some("any".into()),
        dtmf_detection: true,
        ..Default::default()
    }
    .to_twiml())
}

pub fn agent_config(state: &AppState, org: &orgs::OrgRow, p: &agents::PublishedAgent) -> AgentConfig {
    let s = &p.settings;
    let org_name = org.name.as_str();
    AgentConfig {
        agent_id: AgentId(p.agent_id),
        version_id: AgentVersionId(p.version_id),
        name: p.name.clone(),
        organization_name: org_name.to_string(),
        greeting: s.greeting.clone(),
        persona: s.persona.clone(),
        instructions: s.instructions.clone(),
        language: s.language.clone(),
        voice: s.voice.clone(),
        tts_provider: s.tts_provider.clone(),
        ai_provider: s.ai_provider.clone(),
        model: if s.model.is_empty() { state.cfg.default_ai_model.clone() } else { s.model.clone() },
        allowed_tools: s.allowed_tools.clone(),
        max_call_seconds: s.max_call_seconds,
        max_conversation_tokens: s.max_conversation_tokens,
        max_output_tokens_per_turn: s.max_output_tokens_per_turn,
        auto_create_intake_tickets: s.auto_create_intake_tickets,
        verification_required: s.verification_required,
        effort: s.effort.clone(),
        transcript_notice: org.store_transcripts.then(|| org.transcript_notice.clone()),
    }
}

#[derive(Deserialize)]
struct CallQuery {
    call: Uuid,
    #[serde(default)]
    attempt: usize,
}

async fn relay(State(state): State<AppState>, Query(q): Query<CallQuery>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let call = match state.db.system_tx("relay websocket authentication").await {
        Ok(mut tx) => calls::call_ref(&mut tx, q.call).await.ok().flatten(),
        Err(_) => None,
    };
    // Unknown, foreign, and badly signed requests all get the same response
    // (no oracle for valid call IDs).
    let Some(call) = call else { return forbidden() };
    let provider_cfg = match state.db.tenant_tx(OrgId(call.organization_id)).await {
        Ok(mut tx) => match call.telephone_number_id {
            Some(n) => telephony::list_numbers(&mut tx)
                .await
                .ok()
                .and_then(|ns| ns.into_iter().find(|x| x.id == n))
                .and_then(|n| n.provider_config_id),
            None => None,
        },
        Err(_) => None,
    };
    let token = auth_token(&state, call.organization_id, provider_cfg).await;
    let url = format!("{}/twilio/relay?call={}", state.cfg.public_ws_base(), q.call);
    if !signature_ok(&state, token.as_deref(), &url, &[], &headers) {
        tracing::warn!("rejected ConversationRelay WebSocket with invalid signature");
        return forbidden();
    }
    // Only a freshly admitted call may open its (single) relay connection; the
    // atomic claim in `run_relay` closes the remaining race.
    if call.status != "ringing" {
        return forbidden();
    }
    ws.max_message_size(64 * 1024).on_upgrade(move |socket| async move {
        if let Err(e) = run_relay(state, call, socket).await {
            tracing::warn!(error = %e, "relay session ended with error");
        }
    })
}

/// Drive one ConversationRelay session.
async fn run_relay(state: AppState, call: calls::CallRef, socket: WebSocket) -> anyhow::Result<()> {
    let org = OrgId(call.organization_id);
    let (mut sink, mut stream) = socket.split();

    // Wait for `setup` (Twilio sends it first).
    let setup = loop {
        match tokio::time::timeout(Duration::from_secs(10), stream.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => match parse_inbound(&t) {
                Ok(InboundMessage::Setup(s)) => break s,
                Ok(_) => continue,
                Err(_) => anyhow::bail!("malformed first message"),
            },
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
            _ => anyhow::bail!("no setup message received"),
        }
    };
    // Bind the socket to the call created by the authenticated webhook.
    if setup.call_sid != call.provider_call_id {
        tracing::warn!("relay setup callSid mismatch; closing");
        return Ok(());
    }

    let mut tx = state.db.tenant_tx(org).await?;
    // Single-use claim: a replayed or duplicate WebSocket for the same call is refused.
    if !calls::claim_relay(&mut tx, call.id, &setup.session_id).await? {
        tracing::warn!("relay claim refused (duplicate, replayed, stale, or terminal call); closing");
        drop(tx);
        let _ = sink.close().await;
        return Ok(());
    }
    let org_row = orgs::get_org(&mut tx, org.0).await?.ok_or_else(|| anyhow::anyhow!("org missing"))?;
    // Use exactly the agent version recorded at admission.
    let published = match call.agent_id {
        Some(a) => agents::published_version(&mut tx, a, call.agent_version_id).await?,
        None => None,
    }
    .ok_or_else(|| anyhow::anyhow!("no published agent"))?;
    calls::add_event(&mut tx, org.0, call.id, "relay_connected", json!({"session": setup.session_id})).await?;
    tx.commit().await?;

    let agent_cfg = agent_config(&state, &org_row, &published);
    let ai = match provider_for(&state, org, &agent_cfg.ai_provider).await {
        Ok(ai) => ai,
        Err(e) => {
            tracing::error!(error = %e, "AI provider unavailable for call");
            let _ = sink
                .send(Message::Text(
                    OutboundMessage::token("I'm sorry, our assistant is unavailable right now. Let me get you to the support team.", true)
                        .to_json()
                        .into(),
                ))
                .await;
            let _ = sink.send(Message::Text(OutboundMessage::end(Some(json!({"action": "provider_failure"}))).to_json().into())).await;
            persist_end(&state, org, call.id, &SessionEnd::ProviderFailure).await;
            return Ok(());
        }
    };
    let desk = Arc::new(DbDesk::new(state.clone(), published.settings.clone()));
    let call_state = CallState::new(CallSessionId(call.id), org, call.from_number.clone(), agent_cfg.clone());
    let (out_tx, mut out_rx) = mpsc::channel::<EngineOutput>(512);
    let (in_tx, in_rx) = mpsc::channel::<EngineInput>(64);
    let engine = Engine::new(call_state, ai.clone(), desk, out_tx, EngineConfig::default());
    engine.start().await;
    if let Ok(mut m) = state.live_calls.lock() {
        m.insert(call.id, chrono::Utc::now());
    }
    let engine_task = tokio::spawn(engine.run(in_rx));

    // Writer: engine outputs → Twilio, transcripts and usage → database.
    let store_transcripts = org_row.store_transcripts;
    let writer_state = state.clone();
    let call_id = call.id;
    let model = agent_cfg.model.clone();
    let provider_name = ai.name().to_string();
    let writer = tokio::spawn(async move {
        let mut seq: i32 = 0;
        let mut opted_out = false;
        while let Some(o) = out_rx.recv().await {
            match o {
                EngineOutput::Speak { text, last } => {
                    if sink.send(Message::Text(OutboundMessage::token(text, last).to_json().into())).await.is_err() {
                        break;
                    }
                }
                EngineOutput::TranscriptOptOut => {
                    // In-memory guard first (no further writes from this task),
                    // then the durable flag; the DB triggers delete stored lines
                    // and refuse new ones. Retried; finalize re-applies it.
                    opted_out = true;
                    if let Err(e) = apply_opt_out(&writer_state, org, call_id).await {
                        tracing::error!(call = %call_id, error = %e, "transcript opt-out could not be persisted yet; will retry at call end");
                    }
                }
                EngineOutput::TurnMetrics(m) => {
                    if let Ok(mut tx) = writer_state.db.tenant_tx(org).await {
                        let _ =
                            calls::add_event(&mut tx, org.0, call_id, "turn_metrics", serde_json::to_value(&m).unwrap_or_default()).await;
                        let _ = tx.commit().await;
                    }
                }
                EngineOutput::Transcript { speaker, text, interrupted } => {
                    if store_transcripts
                        && !opted_out
                        && let Ok(mut tx) = writer_state.db.tenant_tx(org).await
                    {
                        seq += 1;
                        let sp = match speaker {
                            Speaker::Caller => "caller",
                            Speaker::Agent => "agent",
                            Speaker::System => "system",
                        };
                        let _ = calls::add_transcript_line(&mut tx, org.0, call_id, seq, sp, &text, interrupted).await;
                        let _ = tx.commit().await;
                    }
                }
                EngineOutput::Usage(u) => {
                    if let Ok(mut tx) = writer_state.db.tenant_tx(org).await {
                        let _ =
                            usage::record(&mut tx, org.0, Some(call_id), "ai_input_tokens", u.input_tokens as f64, &provider_name, &model)
                                .await;
                        let _ = usage::record(
                            &mut tx,
                            org.0,
                            Some(call_id),
                            "ai_output_tokens",
                            u.output_tokens as f64,
                            &provider_name,
                            &model,
                        )
                        .await;
                        let _ = usage::record(
                            &mut tx,
                            org.0,
                            Some(call_id),
                            "ai_cache_read_tokens",
                            u.cache_read_input_tokens as f64,
                            &provider_name,
                            &model,
                        )
                        .await;
                        let _ = tx.commit().await;
                    }
                }
                EngineOutput::End(end) => {
                    persist_end(&writer_state, org, call_id, &end).await;
                    let action = match &end {
                        SessionEnd::Transfer { .. } => "transfer",
                        SessionEnd::ProviderFailure => "provider_failure",
                        _ => "hangup",
                    };
                    // handoffData carries only a hint; the action handler re-reads trusted state.
                    let _ = sink.send(Message::Text(OutboundMessage::end(Some(json!({"action": action}))).to_json().into())).await;
                }
            }
        }
        let _ = sink.close().await;
    });

    // Reader: Twilio → engine.
    while let Some(msg) = stream.next().await {
        let text = match msg {
            Ok(Message::Text(t)) => t,
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => continue,
        };
        let input = match parse_inbound(&text) {
            Ok(InboundMessage::Prompt(p)) if p.last => Some(EngineInput::Utterance(p.voice_prompt)),
            Ok(InboundMessage::Prompt(_)) => None,
            Ok(InboundMessage::Interrupt(i)) => Some(EngineInput::Interrupt { spoken: i.utterance_until_interrupt }),
            Ok(InboundMessage::Dtmf(d)) => Some(EngineInput::Dtmf(d.digit)),
            Ok(InboundMessage::Error(e)) => {
                tracing::warn!(description = %e.description, "ConversationRelay error");
                if let Ok(mut tx) = state.db.tenant_tx(org).await {
                    let _ = calls::add_event(&mut tx, org.0, call.id, "relay_error", json!({"description": e.description})).await;
                    let _ = tx.commit().await;
                }
                None
            }
            Ok(_) => None,
            Err(_) => {
                tracing::debug!("ignoring malformed relay frame");
                None
            }
        };
        if let Some(i) = input
            && in_tx.send(i).await.is_err()
        {
            break;
        }
    }
    let _ = in_tx.send(EngineInput::Hangup).await;
    drop(in_tx);
    let outcome = engine_task.await?;
    let _ = tokio::time::timeout(Duration::from_secs(5), writer).await;
    if let Ok(mut m) = state.live_calls.lock() {
        m.remove(&call.id);
    }
    finalize_call(&state, org, call.id, &org_row, &ai, &agent_cfg.model, outcome).await;
    Ok(())
}

/// Persist a caller's transcript opt-out, retrying transient failures. Each
/// failure is logged (with the call ID only, never content).
async fn apply_opt_out(state: &AppState, org: OrgId, call: Uuid) -> anyhow::Result<()> {
    let mut last_err = None;
    for attempt in 0..3u32 {
        let r: anyhow::Result<()> = async {
            let mut tx = state.db.tenant_tx(org).await?;
            let remaining = calls::opt_out_transcript(&mut tx, call).await?;
            if remaining != 0 {
                anyhow::bail!("{remaining} transcript lines remained after deletion");
            }
            calls::add_event(&mut tx, org.0, call, "transcript_opt_out", json!({"attempt": attempt + 1})).await?;
            tx.commit().await?;
            Ok(())
        }
        .await;
        match r {
            Ok(()) => return Ok(()),
            Err(e) => {
                tracing::warn!(call = %call, attempt = attempt + 1, error = %e, "transcript opt-out attempt failed");
                last_err = Some(e);
                tokio::time::sleep(Duration::from_millis(200 * u64::from(attempt + 1))).await;
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("opt-out failed")))
}

async fn persist_end(state: &AppState, org: OrgId, call: Uuid, end: &SessionEnd) {
    if let Ok(mut tx) = state.db.tenant_tx(org).await {
        let escalation = matches!(end, SessionEnd::Transfer { .. }).then(|| serde_json::to_value(end).unwrap_or_default());
        let _ = sqlx_set_end(&mut tx, call, serde_json::to_value(end).unwrap_or_default(), escalation).await;
        let _ = calls::add_event(&mut tx, org.0, call, "session_end", serde_json::to_value(end).unwrap_or_default()).await;
        let _ = tx.commit().await;
    }
}

async fn sqlx_set_end(
    tx: &mut systemowl_database::Tx,
    call: Uuid,
    end: serde_json::Value,
    escalation: Option<serde_json::Value>,
) -> Result<(), systemowl_database::sqlx::Error> {
    systemowl_database::sqlx::query("UPDATE call_sessions SET end_reason = $2, escalation = coalesce($3, escalation) WHERE id = $1")
        .bind(call)
        .bind(end)
        .bind(escalation)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn finalize_call(
    state: &AppState,
    org: OrgId,
    call: Uuid,
    org_row: &orgs::OrgRow,
    ai: &Arc<dyn systemowl_domain::ai::AiProvider>,
    model: &str,
    outcome: systemowl_orchestration::CallOutcome,
) {
    let st = &outcome.state;
    // Privacy settings are independent: transcripts (stored during the call),
    // conversation-derived summaries, and summary notes on tickets.
    let policy = summary::SummaryPolicy::decide(org_row.store_ai_summaries, st.transcript_opt_out);
    let (summary, summary_usage) = summary::summarize(ai.as_ref(), model, &outcome, policy).await;
    let (status, outcome_text) = match &outcome.end {
        Some(SessionEnd::Transfer { .. }) => ("in_progress", "transfer_requested"),
        Some(SessionEnd::ProviderFailure) => ("in_progress", "provider_failure_fallback"),
        Some(SessionEnd::BudgetExceeded) => ("in_progress", "usage_limit_fallback"),
        Some(SessionEnd::Hangup { .. }) => ("completed", "ended_by_agent"),
        Some(SessionEnd::MaxDuration) => ("completed", "max_duration"),
        None => ("completed", "caller_hung_up"),
    };
    let provider_name = ai.name().to_string();
    let res: Result<(), systemowl_database::DbError> = async {
        let mut tx = state.db.tenant_tx(org).await?;
        calls::complete_ai_session(
            &mut tx,
            call,
            &calls::CallCompletion {
                status,
                outcome: outcome_text,
                end_reason: outcome.end.as_ref().map(|e| serde_json::to_value(e).unwrap_or_default()),
                escalation: st.last_escalation.as_ref().filter(|d| d.escalate).map(|d| serde_json::to_value(d).unwrap_or_default()),
                customer_id: st.caller.as_ref().map(|c| c.customer_id.0),
                contact_id: st.verified_caller().map(|c| c.contact_id.0),
                verification_level: st.verification.as_str(),
                ai_input_tokens: (outcome.usage.input_tokens + summary_usage.input_tokens) as i64,
                ai_output_tokens: (outcome.usage.output_tokens + summary_usage.output_tokens) as i64,
                tool_calls: st.stats.tool_calls as i32,
                interruptions: st.stats.interruptions as i32,
                transcript_retention_days: Some(org_row.transcript_retention_days),
                // Re-applied here so an opt-out that failed mid-call is enforced.
                transcript_opt_out: st.transcript_opt_out,
            },
        )
        .await?;
        // Post-call summarization is billable AI usage too.
        usage::record(&mut tx, org.0, Some(call), "ai_input_tokens", summary_usage.input_tokens as f64, &provider_name, model).await?;
        usage::record(&mut tx, org.0, Some(call), "ai_output_tokens", summary_usage.output_tokens as f64, &provider_name, model).await?;
        calls::save_summary(
            &mut tx,
            org.0,
            call,
            &serde_json::to_value(&summary).unwrap_or_default(),
            &summary.generated_by,
            summary.content_derived,
        )
        .await?;
        if org_row.attach_summaries_to_tickets {
            for reference in &st.stats.tickets_created {
                let id: Option<Uuid> = systemowl_database::sqlx::query_scalar("SELECT id FROM support_tickets WHERE reference = $1")
                    .bind(reference)
                    .fetch_optional(&mut *tx)
                    .await?;
                if let Some(id) = id {
                    let note = format!(
                        "{} call summary\nIssue: {}\nCaller: {}\nSteps: {}\nOutcome: {}\nFollow-up: {}",
                        if summary.content_derived { "AI" } else { "Metadata-only" },
                        summary.issue,
                        summary.caller,
                        summary.steps_taken.join("; "),
                        summary.outcome,
                        summary.follow_up
                    );
                    tickets::add_note(&mut tx, org.0, id, "ai_agent", None, &note, false, Some(&format!("summary:{call}:{reference}")))
                        .await?;
                }
            }
        }
        tx.commit().await?;
        Ok(())
    }
    .await;
    if let Err(e) = res {
        tracing::error!(call = %call, error = %e, "failed to finalize call");
        // The opt-out must hold even if the rest of finalization failed.
        if st.transcript_opt_out
            && let Err(e) = apply_opt_out(state, org, call).await
        {
            tracing::error!(call = %call, error = %e, "transcript opt-out still not persisted; retention job will purge");
        }
    }
}

/// `<Connect action>`: the AI session ended. Decide what happens next from trusted state.
async fn connect_action(State(state): State<AppState>, Query(q): Query<CallQuery>, headers: HeaderMap, body: Bytes) -> Response {
    let p = form(&body);
    let Some((call, token)) = load_call_for_callback(&state, q.call).await else { return forbidden() };
    let url = format!("{}/twilio/connect-action?call={}", state.cfg.public_base_url, q.call);
    if !signature_ok(&state, token.as_deref(), &url, &p, &headers) || param(&p, "CallSid") != call.provider_call_id {
        return forbidden();
    }
    let org = OrgId(call.organization_id);
    let session_status = param(&p, "SessionStatus");
    let handoff: serde_json::Value = serde_json::from_str(param(&p, "HandoffData")).unwrap_or_default();
    if let Ok(mut tx) = state.db.tenant_tx(org).await {
        let _ = calls::add_event(
            &mut tx,
            org.0,
            call.id,
            "connect_action",
            json!({"session_status": session_status, "session_duration": param(&p, "SessionDuration"),
                   "error_code": param(&p, "ErrorCode"), "handoff": handoff}),
        )
        .await;
        let _ = tx.commit().await;
    }
    // Caller hung up: nothing to do.
    if session_status == "completed" {
        return xml(twiml::empty_response());
    }
    // Replayed or late callback for a finished call: never re-run transfers.
    if calls::is_terminal(&call.status) {
        return xml(r#"<?xml version="1.0" encoding="UTF-8"?><Response><Hangup/></Response>"#.into());
    }

    let end = load_end(&state, org, call.id).await;
    match end {
        Some(SessionEnd::Transfer { destination_ids, .. }) => dial_next(&state, org, call.id, &destination_ids, 0).await,
        Some(SessionEnd::Hangup { .. }) | Some(SessionEnd::MaxDuration) => {
            xml(r#"<?xml version="1.0" encoding="UTF-8"?><Response><Hangup/></Response>"#.into())
        }
        // Provider failure, relay failure (SessionStatus=failed), or unknown: deterministic fallback.
        _ => fallback_transfer(&state, org, &call).await,
    }
}

/// The stored (trusted) reason the AI session ended.
async fn load_end(state: &AppState, org: OrgId, call: Uuid) -> Option<SessionEnd> {
    let mut tx = state.db.tenant_tx(org).await.ok()?;
    let v: Option<serde_json::Value> = systemowl_database::sqlx::query_scalar("SELECT end_reason FROM call_sessions WHERE id = $1")
        .bind(call)
        .fetch_optional(&mut *tx)
        .await
        .ok()
        .flatten()
        .flatten();
    v.and_then(|v| serde_json::from_value(v).ok())
}

async fn load_call_for_callback(state: &AppState, call: Uuid) -> Option<(calls::CallRef, Option<String>)> {
    let mut tx = state.db.system_tx("twilio callback authentication").await.ok()?;
    let c = calls::call_ref(&mut tx, call).await.ok().flatten()?;
    drop(tx);
    let pcfg = match c.telephone_number_id {
        Some(n) => match state.db.tenant_tx(OrgId(c.organization_id)).await {
            Ok(mut tx) => telephony::list_numbers(&mut tx)
                .await
                .ok()
                .and_then(|ns| ns.into_iter().find(|x| x.id == n))
                .and_then(|n| n.provider_config_id),
            Err(_) => None,
        },
        None => None,
    };
    let token = auth_token(state, c.organization_id, pcfg).await;
    Some((c, token))
}

/// Dial the destination at `attempt`, with a dial-action callback for failover.
async fn dial_next(state: &AppState, org: OrgId, call: Uuid, ids: &[Uuid], attempt: usize) -> Response {
    let dests = match state.db.tenant_tx(org).await {
        Ok(mut tx) => policies::destinations_by_ids(&mut tx, ids).await.unwrap_or_default(),
        Err(_) => vec![],
    };
    let available: Vec<_> = dests.into_iter().filter(|d| d.available && d.kind != "queue").collect();
    let Some(d) = available.get(attempt) else {
        return transfer_failed(state, org, call).await;
    };
    let target = if d.kind == "sip" { DialTarget::Sip(d.target.clone()) } else { DialTarget::Number(d.target.clone()) };
    let action = format!("{}/twilio/dial-action?call={call}&attempt={attempt}", state.cfg.public_base_url);
    if let Ok(mut tx) = state.db.tenant_tx(org).await {
        let _ = calls::add_event(&mut tx, org.0, call, "transfer_attempt", json!({"destination": d.label, "attempt": attempt})).await;
        let _ = tx.commit().await;
    }
    let announcement = (attempt == 0).then_some("Connecting you to a technician now. Please hold.");
    xml(twiml::dial(announcement, &target, Some(&action), 20))
}

async fn dial_action(State(state): State<AppState>, Query(q): Query<CallQuery>, headers: HeaderMap, body: Bytes) -> Response {
    let p = form(&body);
    let Some((call, token)) = load_call_for_callback(&state, q.call).await else { return forbidden() };
    let url = format!("{}/twilio/dial-action?call={}&attempt={}", state.cfg.public_base_url, q.call, q.attempt);
    if !signature_ok(&state, token.as_deref(), &url, &p, &headers) || param(&p, "CallSid") != call.provider_call_id {
        return forbidden();
    }
    let org = OrgId(call.organization_id);
    let status = param(&p, "DialCallStatus");
    if status == "completed" {
        if let Ok(mut tx) = state.db.tenant_tx(org).await {
            let _ = calls::set_status(&mut tx, call.id, "transferred", Some("transferred_to_technician")).await;
            let _ = calls::add_event(&mut tx, org.0, call.id, "transfer_completed", json!({"attempt": q.attempt})).await;
            let _ = tx.commit().await;
        }
        return xml(r#"<?xml version="1.0" encoding="UTF-8"?><Response><Hangup/></Response>"#.into());
    }
    if let Ok(mut tx) = state.db.tenant_tx(org).await {
        let _ = calls::add_event(&mut tx, org.0, call.id, "transfer_attempt_failed", json!({"attempt": q.attempt, "status": status})).await;
        let _ = tx.commit().await;
    }
    let ids: Vec<Uuid> = match load_end(&state, org, call.id).await {
        Some(SessionEnd::Transfer { destination_ids, .. }) => destination_ids,
        _ => vec![],
    };
    if ids.is_empty() {
        // Fallback transfer (provider failure path) uses org destinations.
        return fallback_transfer_attempt(&state, org, &call, q.attempt + 1).await;
    }
    dial_next(&state, org, call.id, &ids, q.attempt + 1).await
}

/// Deterministic fallback when the AI could not complete: try any available
/// configured destination; otherwise log a callback.
async fn fallback_transfer(state: &AppState, org: OrgId, call: &calls::CallRef) -> Response {
    fallback_transfer_attempt(state, org, call, 0).await
}

async fn fallback_transfer_attempt(state: &AppState, org: OrgId, call: &calls::CallRef, attempt: usize) -> Response {
    let ids: Vec<Uuid> = match state.db.tenant_tx(org).await {
        Ok(mut tx) => policies::list_destinations(&mut tx)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|d| d.available && d.kind != "queue")
            .map(|d| d.id)
            .collect(),
        Err(_) => vec![],
    };
    if ids.is_empty() {
        return transfer_failed(state, org, call.id).await;
    }
    dial_next(state, org, call.id, &ids, attempt).await
}

async fn transfer_failed(state: &AppState, org: OrgId, call: Uuid) -> Response {
    let mut logged = false;
    // Tenant-scoped lookup (RLS): no privileged transaction needed here.
    if let Ok(mut tx) = state.db.tenant_tx(org).await
        && let Ok(Some(c)) = calls::call_ref(&mut tx, call).await
    {
        logged = tickets::create_callback(
            &mut tx,
            org.0,
            Some(call),
            None,
            None,
            &c.from_number,
            "Live transfer failed or no technician was available",
            "high",
            Some(&format!("transfer-fallback:{call}")),
        )
        .await
        .is_ok();
        let _ = calls::set_status(&mut tx, call, "completed", Some("transfer_failed_callback_logged")).await;
        let _ = calls::add_event(&mut tx, org.0, call, "transfer_fallback", json!({"callback_logged": logged})).await;
        let _ = tx.commit().await;
    }
    let msg = if logged {
        "I'm sorry, no technician is available right now. We've logged an urgent callback request, and the support team will call you back as soon as possible. Goodbye."
    } else {
        "I'm sorry, no technician is available right now. Please call back or contact support by email. Goodbye."
    };
    xml(twiml::say_and_hangup(msg))
}

async fn status_callback(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let p = form(&body);
    let sid = param(&p, "CallSid");
    let call = match state.db.system_tx("twilio status callback").await {
        Ok(mut tx) => calls::call_ref_by_provider_id(&mut tx, "twilio", sid).await.ok().flatten(),
        Err(_) => None,
    };
    let url = format!("{}/twilio/status", state.cfg.public_base_url);
    let Some(call) = call else {
        // Unknown CallSid: same response as a bad signature unless it is
        // validly signed by the platform account (no existence oracle).
        return if signature_ok(&state, state.cfg.twilio_auth_token.as_deref(), &url, &p, &headers) {
            StatusCode::NO_CONTENT.into_response()
        } else {
            forbidden()
        };
    };
    let Some((_, token)) = load_call_for_callback(&state, call.id).await else { return forbidden() };
    if !signature_ok(&state, token.as_deref(), &url, &p, &headers) {
        return forbidden();
    }
    let status = param(&p, "CallStatus");
    if matches!(status, "completed" | "busy" | "failed" | "no-answer" | "canceled") {
        let duration: Option<i32> = param(&p, "CallDuration").parse().ok();
        let org = OrgId(call.organization_id);
        if let Ok(mut tx) = state.db.tenant_tx(org).await {
            let final_status = if status == "completed" { None } else { Some("failed") };
            // Usage is recorded only on the first (non-duplicate) end event.
            let first = calls::mark_ended(&mut tx, call.id, final_status, duration).await.unwrap_or(false);
            if first && let Some(d) = duration {
                let _ = usage::record(&mut tx, org.0, Some(call.id), "call_seconds", f64::from(d), "twilio", "conversationrelay").await;
            }
            let _ = tx.commit().await;
        }
    }
    StatusCode::NO_CONTENT.into_response()
}
