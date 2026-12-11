//! Regression tests for production-hardening fixes (security review 2026-12).
//! Requires `TEST_DATABASE_URL` (non-superuser role); skipped otherwise.

use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use systemowl_ai_mock::{MockAi, tool_call};
use systemowl_database::Db;
use systemowl_database::repo::{agents, calls, directory, orgs, telephony, tickets};
use systemowl_domain::agent::AgentSettings;
use systemowl_domain::ai::ChatMessage;
use systemowl_domain::integrations::{IntegrationError, TicketingProvider};
use systemowl_domain::{ContactId, OrgId, Secret, TenantScope};
use systemowl_server::config::Config;
use systemowl_server::mail::MemoryMailer;
use systemowl_server::state::AppState;
use systemowl_telephony_mock::RelayClient;
use systemowl_telephony_twilio::signature::sign;
use uuid::Uuid;

const TOKEN: &str = "test_auth_token";
const PUBLIC: &str = "https://voice.test.example";

struct Env {
    base: String,
    db: Db,
    state: AppState,
    org: Uuid,
    number: String,
    caller: String,
}

fn db_url() -> Option<String> {
    std::env::var("TEST_DATABASE_URL").ok()
}

fn unique_number() -> String {
    let n: String = Uuid::now_v7().as_u128().to_string().chars().rev().take(7).collect();
    format!("+1555{n}")
}

async fn seed_org(db: &Db, store_transcripts: bool) -> (Uuid, String, String) {
    let org = Uuid::now_v7();
    let number = unique_number();
    let caller = unique_number();
    let mut tx = db.tenant_tx(OrgId(org)).await.unwrap();
    let o = orgs::create_org(&mut tx, org, "Hardening MSP", &format!("hard-{org}"), "msp", false).await.unwrap();
    let boot = orgs::bootstrap_org(&mut tx, &o, "America/New_York").await.unwrap();
    orgs::update_org(&mut tx, org, &orgs::OrgSettingsUpdate { store_transcripts: Some(store_transcripts), ..Default::default() })
        .await
        .unwrap();
    let cust = directory::create_customer(
        &mut tx,
        org,
        &directory::CustomerInput {
            name: "Northstar".into(),
            plan: None,
            schedule_id: None,
            escalation_policy_id: None,
            notes: String::new(),
        },
    )
    .await
    .unwrap();
    directory::create_contact(
        &mut tx,
        org,
        &directory::ContactInput {
            customer_id: cust.id,
            site_id: None,
            first_name: "Jane".into(),
            last_name: "Doe".into(),
            email: Some("jane@northstar.example".into()),
            phone_e164: Some(caller.clone()),
            mobile_e164: None,
            title: None,
            is_vip: false,
            active: true,
        },
    )
    .await
    .unwrap();
    let settings =
        AgentSettings { ai_provider: "mock".into(), model: "mock".into(), greeting: "Hi, this is Owl.".into(), ..Default::default() };
    agents::update_agent(&mut tx, boot.agent_id, "Owl", "", true, &settings).await.unwrap();
    agents::publish(&mut tx, org, boot.agent_id, None).await.unwrap();
    telephony::create_number(
        &mut tx,
        org,
        &telephony::NumberInput {
            e164: number.clone(),
            provider_config_id: None,
            agent_id: Some(boot.agent_id),
            label: String::new(),
            active: true,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (org, number, caller)
}

async fn setup_with(ai: MockAi, store_transcripts: bool, tweak: impl FnOnce(&mut Config)) -> Option<Env> {
    let url = db_url()?;
    let db = Db::connect(&url, 10).await.unwrap();
    db.migrate().await.unwrap();
    let (org, number, caller) = seed_org(&db, store_transcripts).await;
    let mut cfg = Config::for_tests(&url);
    tweak(&mut cfg);
    let mut state = AppState::new(db.clone(), cfg, Arc::new(MemoryMailer::default())).unwrap();
    state.ai_override = Some(Arc::new(ai));
    let app = systemowl_server::router(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap();
    });
    Some(Env { base: format!("http://{addr}"), db, state, org, number, caller })
}

async fn setup(ai: MockAi) -> Option<Env> {
    setup_with(ai, true, |_| {}).await
}

fn webhook_params(call_sid: &str, from: &str, to: &str) -> Vec<(String, String)> {
    [("AccountSid", "ACtest"), ("CallSid", call_sid), ("From", from), ("To", to), ("CallStatus", "ringing"), ("Direction", "inbound")]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

async fn post_signed(base: &str, path: &str, params: &[(String, String)]) -> (u16, String) {
    let sig = sign(TOKEN, &format!("{PUBLIC}{path}"), params);
    let r = reqwest::Client::new().post(format!("{base}{path}")).header("x-twilio-signature", sig).form(params).send().await.unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

async fn incoming(env: &Env, call_sid: &str) -> (String, Option<Uuid>) {
    let (_, body) = post_signed(&env.base, "/twilio/voice", &webhook_params(call_sid, &env.caller, &env.number)).await;
    let call = body.split("relay?call=").nth(1).and_then(|r| r.get(..36)).and_then(|s| s.parse().ok());
    (body, call)
}

async fn connect(env: &Env, call: Uuid) -> anyhow::Result<RelayClient> {
    let connect_url = format!("{}/twilio/relay?call={call}", env.base.replace("http://", "ws://"));
    RelayClient::connect(&connect_url, &format!("wss://voice.test.example/twilio/relay?call={call}"), TOKEN).await
}

fn sid() -> String {
    format!("CA{}", Uuid::now_v7().simple())
}

// ---------------------------------------------------------------------------
// 1. AI credential handling
// ---------------------------------------------------------------------------

async fn add_ai_config(db: &Db, state: &AppState, org: Uuid, base_url: Option<&str>, secret: Option<&str>) {
    let mut tx = db.tenant_tx(OrgId(org)).await.unwrap();
    telephony::create_provider(
        &mut tx,
        &state.secrets,
        org,
        &telephony::ProviderInput {
            kind: "ai".into(),
            provider: "anthropic".into(),
            display_name: "BYOK".into(),
            settings: base_url.map(|u| json!({"base_url": u})).unwrap_or(json!({})),
            secret: secret.map(|s| Secret::new(s.to_string())),
            is_default: true,
            enabled: true,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn platform_key_is_never_sent_to_org_configured_endpoint() {
    let Some(env) = setup_with(MockAi::scripted(vec![]), true, |c| {
        c.anthropic_api_key = Some("sk-ant-PLATFORM".into());
        c.outbound_endpoint_allowlist = vec!["gateway.example.com".into()];
    })
    .await
    else {
        return eprintln!("TEST_DATABASE_URL not set; skipping");
    };
    // Org configured a custom endpoint but no key of its own.
    add_ai_config(&env.db, &env.state, env.org, Some("https://gateway.example.com"), None).await;
    let r = systemowl_server::ai::resolve_anthropic(&env.state, OrgId(env.org)).await;
    assert!(
        matches!(r, Err(systemowl_server::ai::ProviderError::EndpointRejected(_))),
        "platform key must not be used for custom endpoints"
    );
}

#[tokio::test]
async fn custom_endpoint_must_be_allowlisted_even_with_org_key() {
    let Some(env) = setup_with(MockAi::scripted(vec![]), true, |c| c.anthropic_api_key = Some("sk-ant-PLATFORM".into())).await else {
        return eprintln!("TEST_DATABASE_URL not set; skipping");
    };
    add_ai_config(&env.db, &env.state, env.org, Some("https://attacker.example.net"), Some("sk-ant-ORG")).await;
    let r = systemowl_server::ai::resolve_anthropic(&env.state, OrgId(env.org)).await;
    assert!(matches!(r, Err(systemowl_server::ai::ProviderError::EndpointRejected(_))));
}

#[tokio::test]
async fn org_key_with_default_endpoint_and_platform_fallback() {
    let Some(env) = setup_with(MockAi::scripted(vec![]), true, |c| c.anthropic_api_key = Some("sk-ant-PLATFORM".into())).await else {
        return eprintln!("TEST_DATABASE_URL not set; skipping");
    };
    let r = systemowl_server::ai::resolve_anthropic(&env.state, OrgId(env.org)).await.unwrap();
    assert_eq!(r.key_source, systemowl_server::ai::KeySource::Platform);
    assert_eq!(r.config.base_url, "https://api.anthropic.com");
    add_ai_config(&env.db, &env.state, env.org, None, Some("sk-ant-ORG")).await;
    let r = systemowl_server::ai::resolve_anthropic(&env.state, OrgId(env.org)).await.unwrap();
    assert_eq!(r.key_source, systemowl_server::ai::KeySource::Organization);
    assert_eq!(r.config.api_key, "sk-ant-ORG");
    assert_eq!(r.config.base_url, "https://api.anthropic.com");
}

// ---------------------------------------------------------------------------
// 3. Concurrent admission and fail-closed limits
// ---------------------------------------------------------------------------

#[tokio::test]
async fn concurrent_webhooks_cannot_exceed_concurrency_limit() {
    let Some(env) = setup(MockAi::scripted(vec![])).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    {
        let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
        let limits = orgs::OrgLimits { max_concurrent_calls: 2, max_calls_per_caller_per_hour: 100, ..Default::default() };
        orgs::update_org(&mut tx, env.org, &orgs::OrgSettingsUpdate { limits: Some(limits), ..Default::default() }).await.unwrap();
        tx.commit().await.unwrap();
    }
    let mut handles = Vec::new();
    for _ in 0..10 {
        let base = env.base.clone();
        let params = webhook_params(&sid(), &env.caller, &env.number);
        handles.push(tokio::spawn(async move { post_signed(&base, "/twilio/voice", &params).await.1 }));
    }
    let mut connected = 0;
    for h in handles {
        if h.await.unwrap().contains("<ConversationRelay") {
            connected += 1;
        }
    }
    assert_eq!(connected, 2, "exactly max_concurrent_calls calls may be admitted");
}

#[tokio::test]
async fn admission_fails_closed_when_the_database_is_unavailable() {
    let Some(env) = setup(MockAi::scripted(vec![])).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    env.db.pool().close().await;
    let (body, call) = incoming(&env, &sid()).await;
    assert!(call.is_none() && !body.contains("<ConversationRelay"), "{body}");
    assert!(body.contains("<Hangup/>"));
}

#[tokio::test]
async fn per_caller_rate_limit_is_enforced() {
    let Some(env) = setup(MockAi::scripted(vec![])).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    {
        let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
        let limits = orgs::OrgLimits { max_calls_per_caller_per_hour: 2, ..Default::default() };
        orgs::update_org(&mut tx, env.org, &orgs::OrgSettingsUpdate { limits: Some(limits), ..Default::default() }).await.unwrap();
        tx.commit().await.unwrap();
    }
    let mut ok = 0;
    for _ in 0..4 {
        if incoming(&env, &sid()).await.1.is_some() {
            ok += 1;
        }
    }
    assert_eq!(ok, 2);
}

// ---------------------------------------------------------------------------
// 4. Webhook retries, replay, single relay connection, terminal states
// ---------------------------------------------------------------------------

#[tokio::test]
async fn webhook_retry_reuses_the_call_and_never_reopens_it() {
    let Some(env) = setup(MockAi::scripted(vec![ChatMessage::assistant_text("Hello.")])).await else {
        return eprintln!("TEST_DATABASE_URL not set; skipping");
    };
    let call_sid = sid();
    let (_, a) = incoming(&env, &call_sid).await;
    let (_, b) = incoming(&env, &call_sid).await;
    assert_eq!(a, b, "retry maps to the same session");
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    let n: i64 = systemowl_database::sqlx::query_scalar("SELECT count(*) FROM call_sessions WHERE provider_call_id = $1")
        .bind(&call_sid)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(n, 1);
    drop(tx);
    // Once the relay is connected, a replayed webhook gets no new relay.
    let mut relay = connect(&env, a.unwrap()).await.unwrap();
    relay.setup(&call_sid, &env.caller, &env.number).await.unwrap();
    relay.say("hi").await.unwrap();
    let (body, c) = incoming(&env, &call_sid).await;
    assert!(c.is_none() && body.contains("already been handled"), "{body}");
}

#[tokio::test]
async fn only_one_relay_connection_per_call() {
    let Some(env) = setup(MockAi::scripted(vec![ChatMessage::assistant_text("Hello there.")])).await else {
        return eprintln!("TEST_DATABASE_URL not set; skipping");
    };
    let call_sid = sid();
    let (_, call) = incoming(&env, &call_sid).await;
    let call = call.unwrap();
    // Two sockets race before either sends setup.
    let mut a = connect(&env, call).await.unwrap();
    let mut b = connect(&env, call).await.unwrap();
    a.setup(&call_sid, &env.caller, &env.number).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    b.setup(&call_sid, &env.caller, &env.number).await.unwrap();
    let ra = a.say("hello").await;
    b.prompt("hello").await.ok();
    let rb = b.read_reply(Duration::from_secs(2)).await;
    assert!(ra.is_ok(), "first socket serves the call");
    assert!(rb.is_err(), "second socket is refused");
    // After the claim, new upgrades are refused outright (replay protection).
    assert!(connect(&env, call).await.is_err());
}

#[tokio::test]
async fn stale_or_unknown_calls_cannot_open_a_relay() {
    let Some(env) = setup(MockAi::scripted(vec![ChatMessage::assistant_text("Hello.")])).await else {
        return eprintln!("TEST_DATABASE_URL not set; skipping");
    };
    let call_sid = sid();
    let (_, call) = incoming(&env, &call_sid).await;
    let call = call.unwrap();
    {
        let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
        systemowl_database::sqlx::query("UPDATE call_sessions SET started_at = now() - interval '11 minutes' WHERE id = $1")
            .bind(call)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let mut r = connect(&env, call).await.unwrap();
    r.setup(&call_sid, &env.caller, &env.number).await.unwrap();
    r.prompt("hello").await.ok();
    assert!(r.read_reply(Duration::from_secs(2)).await.is_err(), "stale (replayed) call refused at claim");

    // Unknown call ID: indistinguishable from a bad signature.
    let unknown = Uuid::now_v7();
    let e1 = format!("{:#}", connect(&env, unknown).await.err().expect("refused"));
    let bad = RelayClient::connect(
        &format!("{}/twilio/relay?call={call}", env.base.replace("http://", "ws://")),
        &format!("wss://voice.test.example/twilio/relay?call={call}"),
        "wrong",
    )
    .await
    .err()
    .map(|e| format!("{e:#}"))
    .expect("refused");
    assert!(e1.contains("403"), "{e1}");
    assert!(bad.contains("403"), "{bad}");
}

#[tokio::test]
async fn duplicate_status_callbacks_record_usage_once_and_terminal_state_is_kept() {
    let Some(env) = setup(MockAi::scripted(vec![])).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let call_sid = sid();
    let (_, call) = incoming(&env, &call_sid).await;
    let call = call.unwrap();
    let params: Vec<(String, String)> = [("CallSid", call_sid.as_str()), ("CallStatus", "completed"), ("CallDuration", "42")]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    for _ in 0..3 {
        assert_eq!(post_signed(&env.base, "/twilio/status", &params).await.0, 204);
    }
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    let n: i64 =
        systemowl_database::sqlx::query_scalar("SELECT count(*) FROM usage_records WHERE call_session_id = $1 AND metric = 'call_seconds'")
            .bind(call)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(n, 1, "usage must not be double counted");
    // A late session completion cannot resurrect the call.
    calls::set_status(&mut tx, call, "in_progress", None).await.unwrap();
    let status: String = systemowl_database::sqlx::query_scalar("SELECT status FROM call_sessions WHERE id = $1")
        .bind(call)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(status, "completed");
    tx.commit().await.unwrap();
    // A replayed connect-action for the finished call does not dial anyone.
    let p: Vec<(String, String)> =
        [("CallSid", call_sid.as_str()), ("SessionStatus", "ended")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let (_, twiml) = post_signed(&env.base, &format!("/twilio/connect-action?call={call}"), &p).await;
    assert!(!twiml.contains("<Dial"), "{twiml}");
    // Unknown CallSid on the status callback without a valid signature: 403.
    let r = reqwest::Client::new().post(format!("{}/twilio/status", env.base)).form(&[("CallSid", "CAnope")]).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
}

// ---------------------------------------------------------------------------
// 5. Tenant isolation through tool paths
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ticket_references_never_cross_tenants() {
    let Some(url) = db_url() else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let db = Db::connect(&url, 5).await.unwrap();
    db.migrate().await.unwrap();
    let (org_a, _, _) = seed_org(&db, true).await;
    let (org_b, _, _) = seed_org(&db, true).await;
    // Both orgs have a T-1001; B's belongs to B's contact.
    let contact_a = {
        let mut tx = db.tenant_tx(OrgId(org_a)).await.unwrap();
        directory::list_contacts(&mut tx, None, None).await.unwrap()[0].id
    };
    let contact_b = {
        let mut tx = db.tenant_tx(OrgId(org_b)).await.unwrap();
        let c = directory::list_contacts(&mut tx, None, None).await.unwrap()[0].clone();
        tickets::create_ticket(
            &mut tx,
            &tickets::NewTicketRow {
                org: org_b,
                customer_id: Some(c.customer_id),
                contact_id: Some(c.id),
                subject: "B secret",
                description: "",
                priority: "low",
                category: None,
                source: "portal",
                source_call_id: None,
                restricted_intake: false,
                idempotency_key: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        c.id
    };
    let t = systemowl_integrations_local::LocalTicketing::new(db.clone());
    // Org A scope with B's contact ID (as if an attacker injected it): nothing.
    let r = t.get_ticket_for_contact(&TenantScope::org(OrgId(org_a)), ContactId(contact_b), "T-1001").await;
    assert!(matches!(r, Err(IntegrationError::NotAvailable)));
    let r = t.get_ticket_for_contact(&TenantScope::org(OrgId(org_a)), ContactId(contact_a), "T-1001").await;
    assert!(matches!(r, Err(IntegrationError::NotAvailable)));
    assert!(t.list_tickets_for_contact(&TenantScope::org(OrgId(org_a)), ContactId(contact_b), false, 10).await.unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// 6 & 7. Verification codes in sentences (end to end) and transcript consent
// ---------------------------------------------------------------------------

#[tokio::test]
async fn code_spoken_in_a_sentence_is_intercepted_end_to_end() {
    let ai = MockAi::scripted(vec![
        tool_call("t1", "verify_caller", json!({})),
        ChatMessage::assistant_text("I've emailed a code."),
        ChatMessage::assistant_text("Thanks, you're verified."),
    ]);
    let Some(env) = setup(ai.clone()).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let call_sid = sid();
    let (_, call) = incoming(&env, &call_sid).await;
    let call = call.unwrap();
    let mut relay = connect(&env, call).await.unwrap();
    relay.setup(&call_sid, &env.caller, &env.number).await.unwrap();
    relay.say("please verify me").await.unwrap();
    // A code-shaped sentence while a challenge is pending must never leak,
    // whether or not the code is correct.
    relay.say("sure, it's 9 8 7 6 5 4 I think").await.unwrap();
    relay.hangup().await.unwrap();
    for req in ai.requests() {
        for m in &req.messages {
            assert!(!m.text().contains("9 8 7 6 5 4") && !m.text().contains("987654"), "{}", m.text());
        }
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    let lines: Vec<String> = systemowl_database::sqlx::query_scalar("SELECT text FROM call_transcripts WHERE call_session_id = $1")
        .bind(call)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert!(lines.iter().all(|l| !l.contains("9 8 7") && !l.contains("987654")), "{lines:?}");
}

#[tokio::test]
async fn transcript_notice_and_opt_out_are_enforced() {
    let ai = MockAi::scripted(vec![
        ChatMessage::assistant_text("Sure, how can I help?"),
        ChatMessage::assistant_text("Understood, I won't keep a transcript."),
        ChatMessage::assistant_text("Okay."),
    ]);
    let Some(env) = setup(ai).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let call_sid = sid();
    let (twiml, call) = incoming(&env, &call_sid).await;
    assert!(twiml.contains("transcribed"), "greeting must include the transcription notice: {twiml}");
    let call = call.unwrap();
    let mut relay = connect(&env, call).await.unwrap();
    relay.setup(&call_sid, &env.caller, &env.number).await.unwrap();
    relay.say("hello, my laptop is slow").await.unwrap();
    relay.say("actually please don't transcribe this call").await.unwrap();
    relay.say("my password reset didn't work").await.unwrap();
    relay.hangup().await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    let (opted, n): (bool, i64) = systemowl_database::sqlx::query_as(
        "SELECT cs.transcript_opt_out, (SELECT count(*) FROM call_transcripts t WHERE t.call_session_id = cs.id) FROM call_sessions cs WHERE cs.id = $1",
    )
    .bind(call)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert!(opted);
    assert_eq!(n, 0, "earlier lines deleted and later lines never stored");
}

#[tokio::test]
async fn no_transcript_notice_when_transcripts_are_disabled() {
    let Some(env) = setup_with(MockAi::scripted(vec![]), false, |_| {}).await else {
        return eprintln!("TEST_DATABASE_URL not set; skipping");
    };
    let (twiml, _) = incoming(&env, &sid()).await;
    assert!(twiml.contains("AI") && !twiml.contains("transcribed"), "{twiml}");
}

#[tokio::test]
async fn audio_recording_cannot_be_enabled() {
    let Some(url) = db_url() else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let db = Db::connect(&url, 2).await.unwrap();
    db.migrate().await.unwrap();
    let (org, _, _) = seed_org(&db, true).await;
    let mut tx = db.tenant_tx(OrgId(org)).await.unwrap();
    let r = systemowl_database::sqlx::query("UPDATE organizations SET recording_enabled = true WHERE id = $1")
        .bind(org)
        .execute(&mut *tx)
        .await;
    assert!(r.is_err(), "recording must stay disabled until a consent workflow exists");
}

// ===========================================================================
// Review 2 (2026-12-10): transcript privacy and usage enforcement
// ===========================================================================

async fn set_org(env: &Env, u: orgs::OrgSettingsUpdate) {
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    orgs::update_org(&mut tx, env.org, &u).await.unwrap();
    tx.commit().await.unwrap();
}

/// Run a call with a ticket created mid-call, then hang up and return
/// (call id, summary json, content_derived, ai notes on tickets).
async fn call_with_ticket(env: &Env, utterances: &[&str]) -> (Uuid, serde_json::Value, bool, Vec<String>) {
    let call_sid = sid();
    let (_, call) = incoming(env, &call_sid).await;
    let call = call.unwrap();
    let mut relay = connect(env, call).await.unwrap();
    relay.setup(&call_sid, &env.caller, &env.number).await.unwrap();
    for u in utterances {
        relay.say(u).await.unwrap();
    }
    relay.hangup().await.unwrap();
    for _ in 0..50 {
        let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
        let row: Option<(serde_json::Value, bool)> =
            systemowl_database::sqlx::query_as("SELECT summary, content_derived FROM call_summaries WHERE call_session_id = $1")
                .bind(call)
                .fetch_optional(&mut *tx)
                .await
                .unwrap();
        if let Some((summary, derived)) = row {
            let notes: Vec<String> = systemowl_database::sqlx::query_scalar(
                "SELECT n.body FROM ticket_notes n JOIN support_tickets t ON t.id = n.ticket_id
                 WHERE t.source_call_id = $1 AND n.author_kind = 'ai_agent'",
            )
            .bind(call)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
            return (call, summary, derived, notes);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("summary not saved");
}

fn ticket_script(summary_json: Option<&str>) -> MockAi {
    let input = json!({"subject": "Bluebird VPN down", "description": "Project Bluebird VPN is down"});
    let mut v = vec![
        tool_call("t1", "create_support_ticket", input.clone()),
        ChatMessage::assistant_text("Shall I open a ticket?"),
        tool_call("t2", "create_support_ticket", input),
        ChatMessage::assistant_text("Ticket created."),
    ];
    if let Some(j) = summary_json {
        v.push(ChatMessage::assistant_text(j));
    }
    MockAi::scripted(v)
}

const AI_SUMMARY: &str = r#"{"issue":"Project Bluebird VPN down","caller":"Jane","steps_taken":["x"],"outcome":"ticket","tickets":[],"follow_up":"","sentiment":"neutral"}"#;

#[tokio::test]
async fn ai_summaries_follow_the_org_setting_independently_of_transcripts() {
    let ai = ticket_script(None);
    let Some(env) = setup(ai.clone()).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    set_org(&env, orgs::OrgSettingsUpdate { store_ai_summaries: Some(false), ..Default::default() }).await;
    let (_, summary, derived, notes) = call_with_ticket(&env, &["my Bluebird VPN is down, open a ticket", "yes"]).await;
    assert!(!derived);
    assert_eq!(summary["generated_by"], "metadata_only");
    assert!(!summary.to_string().contains("Bluebird"), "{summary}");
    // No summarization request was sent to the AI (4 scripted conversation requests only).
    assert_eq!(ai.requests().len(), 4);
    // Ticket documentation is a separate setting: still attached, metadata-only.
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("Metadata-only call summary") && !notes[0].contains("Bluebird"), "{}", notes[0]);
}

#[tokio::test]
async fn ticket_summary_notes_follow_their_own_setting() {
    let Some(env) = setup(ticket_script(Some(AI_SUMMARY))).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    set_org(&env, orgs::OrgSettingsUpdate { attach_summaries_to_tickets: Some(false), ..Default::default() }).await;
    let (_, summary, derived, notes) = call_with_ticket(&env, &["open a ticket please", "yes"]).await;
    assert!(derived && summary["generated_by"] == "ai");
    assert!(notes.is_empty(), "no summary note when ticket documentation is disabled");
}

#[tokio::test]
async fn caller_opt_out_suppresses_conversation_derived_summaries() {
    let ai = ticket_script(None);
    let Some(env) = setup(ai.clone()).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let (call, summary, derived, notes) =
        call_with_ticket(&env, &["don't transcribe this, my Bluebird VPN is down, open a ticket", "yes"]).await;
    assert!(!derived, "{summary}");
    assert!(!summary.to_string().contains("Bluebird"));
    assert!(notes.iter().all(|n| !n.contains("Bluebird")));
    assert_eq!(ai.requests().len(), 4, "no summarization request after opt-out");
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    let n: i64 = systemowl_database::sqlx::query_scalar("SELECT count(*) FROM call_transcripts WHERE call_session_id = $1")
        .bind(call)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn transcript_consent_is_enforced_by_the_database() {
    let Some(env) = setup(MockAi::scripted(vec![])).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let (_, call) = incoming(&env, &sid()).await;
    let call = call.unwrap();
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    calls::add_transcript_line(&mut tx, env.org, call, 1, "caller", "before", false).await.unwrap();
    // Setting the flag deletes stored lines (trigger)…
    systemowl_database::sqlx::query("UPDATE call_sessions SET transcript_opt_out = true WHERE id = $1")
        .bind(call)
        .execute(&mut *tx)
        .await
        .unwrap();
    // …and any code path that inserts directly is refused (trigger).
    systemowl_database::sqlx::query(
        "INSERT INTO call_transcripts (id, organization_id, call_session_id, seq, speaker, text) VALUES ($1, $2, $3, 2, 'caller', 'after')",
    )
    .bind(Uuid::now_v7())
    .bind(env.org)
    .bind(call)
    .execute(&mut *tx)
    .await
    .unwrap();
    // The opt-out can't be reverted.
    systemowl_database::sqlx::query("UPDATE call_sessions SET transcript_opt_out = false WHERE id = $1")
        .bind(call)
        .execute(&mut *tx)
        .await
        .unwrap();
    let (n, opted): (i64, bool) = systemowl_database::sqlx::query_as(
        "SELECT (SELECT count(*) FROM call_transcripts WHERE call_session_id = $1), transcript_opt_out FROM call_sessions WHERE id = $1",
    )
    .bind(call)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(n, 0);
    assert!(opted);
    tx.commit().await.unwrap();

    // Organization-level `store_transcripts = false` is enforced the same way.
    set_org(&env, orgs::OrgSettingsUpdate { store_transcripts: Some(false), ..Default::default() }).await;
    let (_, call2) = incoming(&env, &sid()).await;
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    calls::add_transcript_line(&mut tx, env.org, call2.unwrap(), 1, "caller", "x", false).await.unwrap();
    let n: i64 = systemowl_database::sqlx::query_scalar("SELECT count(*) FROM call_transcripts WHERE call_session_id = $1")
        .bind(call2.unwrap())
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn summarization_usage_is_accounted() {
    let Some(env) = setup(ticket_script(Some(AI_SUMMARY))).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let (call, _, derived, _) = call_with_ticket(&env, &["open a ticket", "yes"]).await;
    assert!(derived);
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    let (recorded_in, call_in): (f64, i64) = systemowl_database::sqlx::query_as(
        "SELECT (SELECT coalesce(sum(quantity), 0)::float8 FROM usage_records WHERE call_session_id = $1 AND metric = 'ai_input_tokens'),
                (SELECT ai_input_tokens FROM call_sessions WHERE id = $1)",
    )
    .bind(call)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    // 4 conversation requests + 1 summary request, all recorded and totalled.
    let reqs: i64 = systemowl_database::sqlx::query_scalar(
        "SELECT count(*) FROM usage_records WHERE call_session_id = $1 AND metric = 'ai_input_tokens'",
    )
    .bind(call)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(reqs, 5);
    assert_eq!(recorded_in as i64, call_in, "call totals include the summary");
}

#[tokio::test]
async fn daily_limit_reached_during_a_call_hands_off_to_the_support_team() {
    let Some(env) = setup(MockAi::scripted(vec![ChatMessage::assistant_text("Hi."), ChatMessage::assistant_text("never")])).await else {
        return eprintln!("TEST_DATABASE_URL not set; skipping");
    };
    let call_sid = sid();
    let (_, call) = incoming(&env, &call_sid).await;
    let call = call.unwrap();
    let mut relay = connect(&env, call).await.unwrap();
    relay.setup(&call_sid, &env.caller, &env.number).await.unwrap();
    relay.say("hello").await.unwrap();
    // Another call consumed today's allowance meanwhile.
    {
        let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
        systemowl_database::repo::usage::record(&mut tx, env.org, None, "ai_input_tokens", 1e12, "anthropic", "m").await.unwrap();
        tx.commit().await.unwrap();
    }
    let r = relay.say("one more question").await.unwrap();
    assert!(r.text.contains("support team"), "{}", r.text);
    assert!(r.end.is_some(), "AI session ended");
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The <Connect action> callback hands the caller to a human or a callback (never just hangs up).
    let p: Vec<(String, String)> =
        [("CallSid", call_sid.as_str()), ("SessionStatus", "ended")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let (_, twiml) = post_signed(&env.base, &format!("/twilio/connect-action?call={call}"), &p).await;
    assert!(twiml.contains("<Dial") || twiml.contains("callback"), "{twiml}");
}

#[tokio::test]
async fn platform_limits_protect_the_hosted_demo() {
    let Some(url) = db_url() else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    // Concurrency across organizations.
    let Some(env) = setup_with(MockAi::scripted(vec![]), true, |c| {
        c.platform_limits.max_concurrent_calls = Some(1);
    })
    .await
    else {
        return;
    };
    // Another tenant already has a live call.
    let db = Db::connect(&url, 2).await.unwrap();
    let (other, _, _) = seed_org(&db, true).await;
    let other_call = {
        let mut tx = db.tenant_tx(OrgId(other)).await.unwrap();
        let id = calls::create_call(
            &mut tx,
            &calls::NewCall {
                id: Uuid::now_v7(),
                org: other,
                agent_id: None,
                agent_version_id: None,
                number_id: None,
                provider: "twilio",
                provider_call_id: &sid(),
                from: "+15550000001",
                to: "+15550000002",
                status: "in_progress",
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    };
    let (body, call) = incoming(&env, &sid()).await;
    assert!(call.is_none(), "platform-wide concurrency must reject: {body}");
    // Restore: close the other call; a platform spend cap now blocks instead.
    {
        let mut tx = db.tenant_tx(OrgId(other)).await.unwrap();
        calls::set_status(&mut tx, other_call, "completed", None).await.unwrap();
        tx.commit().await.unwrap();
    }
    let Some(env2) = setup_with(MockAi::scripted(vec![]), true, |c| c.platform_limits.daily_spend_usd = Some(0.0)).await else { return };
    let (body, call) = incoming(&env2, &sid()).await;
    assert!(call.is_none(), "platform spend cap must reject: {body}");
    assert!(!body.contains("platform") && !body.contains("limit"), "no internal details spoken: {body}");
}

#[tokio::test]
async fn judge_contacts_can_only_be_added_to_the_demo_tenant() {
    let Some(env) = setup(MockAi::scripted(vec![])).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    // Seed (idempotent) the synthetic demo tenant and add a judge.
    systemowl_server::demo::seed(&env.state).await.unwrap();
    let phone = unique_number();
    let id = systemowl_server::demo::add_demo_contact(&env.state, &phone, "judge@example.com", "Judge", "One").await.unwrap();
    let demo = systemowl_server::demo::demo_org_id(&env.db).await.unwrap().unwrap();
    let mut tx = env.db.tenant_tx(OrgId(demo)).await.unwrap();
    let c = directory::get_contact(&mut tx, id).await.unwrap().unwrap();
    assert_eq!(c.customer_name, "Northstar Manufacturing");
    // Duplicate phone refused (caller ID must stay unambiguous).
    assert!(systemowl_server::demo::add_demo_contact(&env.state, &phone, "j2@example.com", "J", "Two").await.is_err());
    // Bad input refused.
    assert!(systemowl_server::demo::add_demo_contact(&env.state, "12345", "judge@example.com", "J", "X").await.is_err());
}
