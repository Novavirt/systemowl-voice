//! End-to-end tests of the two required vertical slices over real HTTP and
//! WebSocket connections, using the mock AI provider and the scripted
//! ConversationRelay client (no Twilio or AI charges).
//!
//! Requires `TEST_DATABASE_URL` (non-superuser role); skipped otherwise.

use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use systemowl_ai_mock::{MockAi, tool_call};
use systemowl_database::Db;
use systemowl_database::repo::{agents, directory, orgs, telephony};
use systemowl_domain::OrgId;
use systemowl_domain::agent::AgentSettings;
use systemowl_domain::ai::ChatMessage;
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
    org: Uuid,
    number: String,
    caller: String,
    mailer: Arc<MemoryMailer>,
}

fn unique_number() -> String {
    let n: String = Uuid::now_v7().as_u128().to_string().chars().rev().take(7).collect();
    format!("+1555{n}")
}

async fn setup(ai: MockAi) -> Option<Env> {
    let url = std::env::var("TEST_DATABASE_URL").ok()?;
    let db = Db::connect(&url, 5).await.unwrap();
    db.migrate().await.unwrap();
    let org = Uuid::now_v7();
    let number = unique_number();
    let caller = unique_number();
    {
        let mut tx = db.tenant_tx(OrgId(org)).await.unwrap();
        let o = orgs::create_org(&mut tx, org, "Slice Test MSP", &format!("slice-{org}"), "msp", false).await.unwrap();
        let boot = orgs::bootstrap_org(&mut tx, &o, "America/New_York").await.unwrap();
        let cust = directory::create_customer(
            &mut tx,
            org,
            &directory::CustomerInput {
                name: "Northstar Manufacturing".into(),
                plan: Some("Standard".into()),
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
    }
    let mailer = Arc::new(MemoryMailer::default());
    let mut state = AppState::new(db.clone(), Config::for_tests(&url), mailer.clone()).unwrap();
    state.ai_override = Some(Arc::new(ai));
    let app = systemowl_server::router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap();
    });
    Some(Env { base: format!("http://{addr}"), db, org, number, caller, mailer })
}

/// Simulate Twilio's incoming-call webhook. Returns (TwiML, call session id).
async fn incoming(env: &Env, call_sid: &str, signature_token: &str) -> (u16, String, Option<Uuid>) {
    let params = vec![
        ("AccountSid".to_string(), "ACtest".to_string()),
        ("CallSid".to_string(), call_sid.to_string()),
        ("From".to_string(), env.caller.clone()),
        ("To".to_string(), env.number.clone()),
        ("CallStatus".to_string(), "ringing".to_string()),
        ("Direction".to_string(), "inbound".to_string()),
    ];
    let sig = sign(signature_token, &format!("{PUBLIC}/twilio/voice"), &params);
    let resp = reqwest::Client::new()
        .post(format!("{}/twilio/voice", env.base))
        .header("x-twilio-signature", sig)
        .form(&params)
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap();
    let call = body.split("relay?call=").nth(1).and_then(|r| r.get(..36)).and_then(|s| s.parse().ok());
    (status, body, call)
}

async fn connect(env: &Env, call: Uuid) -> RelayClient {
    let connect_url = format!("{}/twilio/relay?call={call}", env.base.replace("http://", "ws://"));
    let signed = format!("wss://voice.test.example/twilio/relay?call={call}");
    RelayClient::connect(&connect_url, &signed, TOKEN).await.unwrap()
}

async fn wait_for<F: Fn(&serde_json::Value) -> bool>(db: &Db, org: Uuid, call: Uuid, f: F) -> serde_json::Value {
    for _ in 0..50 {
        let mut tx = db.tenant_tx(OrgId(org)).await.unwrap();
        if let Some(d) = systemowl_database::repo::calls::call_detail(&mut tx, call, true).await.unwrap() {
            let v = serde_json::to_value(&d).unwrap();
            if f(&v) {
                return v;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("condition not reached");
}

#[tokio::test]
async fn slice_1_call_to_streamed_ai_response_to_completed_session() {
    let ai = MockAi::scripted(vec![ChatMessage::assistant_text("I'm sorry your VPN isn't working. Let's get that sorted out.")]);
    let Some(env) = setup(ai.clone()).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let sid = format!("CA{}", Uuid::now_v7().simple());

    let (status, twiml, call) = incoming(&env, &sid, TOKEN).await;
    assert_eq!(status, 200, "{twiml}");
    assert!(twiml.contains("<ConversationRelay"), "{twiml}");
    assert!(twiml.contains("AI support assistant"), "greeting discloses AI: {twiml}");
    assert!(twiml.contains(r#"dtmfDetection="true""#));
    let call = call.expect("relay url with call id");

    let mut relay = connect(&env, call).await;
    relay.setup(&sid, &env.caller, &env.number).await.unwrap();
    let reply = relay.say("My VPN won't connect").await.unwrap();
    assert_eq!(reply.text, "I'm sorry your VPN isn't working. Let's get that sorted out.");
    relay.hangup().await.unwrap();

    let v = wait_for(&env.db, env.org, call, |v| v["summary"].is_object() && v["status"] == "completed").await;
    assert_eq!(v["status"], "completed");
    assert_eq!(v["verification_level"], "recognized", "caller ID match only");
    let transcript = v["transcript"].as_array().unwrap();
    assert!(transcript.iter().any(|l| l["speaker"] == "caller" && l["text"] == "My VPN won't connect"));
    assert!(transcript.iter().any(|l| l["speaker"] == "agent" && l["text"].as_str().unwrap().contains("VPN isn't working")));
    // The model saw the caller's words and trusted call state.
    let req = &ai.requests()[0];
    assert!(req.messages.iter().any(|m| m.text().contains("My VPN won't connect")));
}

#[tokio::test]
async fn slice_2_caller_identification_tool_execution_ticket_and_spoken_confirmation() {
    let ai = MockAi::scripted(vec![
        // Turn 1: identify the caller, propose the ticket (policy requires confirmation).
        tool_call("t1", "lookup_caller", json!({})),
        tool_call(
            "t2",
            "create_support_ticket",
            json!({"subject": "VPN not connecting", "description": "NSM-WS-104 cannot connect to VPN", "priority": "high"}),
        ),
        ChatMessage::assistant_text("Thanks Jane. Shall I open a ticket for your VPN problem?"),
        // Turn 2: caller confirmed.
        tool_call(
            "t3",
            "create_support_ticket",
            json!({"subject": "VPN not connecting", "description": "NSM-WS-104 cannot connect to VPN", "priority": "high"}),
        ),
        ChatMessage::assistant_text("Done. Your ticket number is T 1 0 0 1."),
    ]);
    let Some(env) = setup(ai.clone()).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let sid = format!("CA{}", Uuid::now_v7().simple());
    let (_, _, call) = incoming(&env, &sid, TOKEN).await;
    let call = call.unwrap();
    let mut relay = connect(&env, call).await;
    relay.setup(&sid, &env.caller, &env.number).await.unwrap();

    let r1 = relay.say("Hi, my VPN is broken, can you open a ticket?").await.unwrap();
    assert!(r1.text.contains("Thanks Jane"), "{}", r1.text);
    let r2 = relay.say("Yes please").await.unwrap();
    assert!(r2.text.contains("T 1 0 0 1"), "{}", r2.text);
    relay.hangup().await.unwrap();

    let v = wait_for(&env.db, env.org, call, |v| v["summary"].is_object() && v["status"] == "completed").await;
    let tools: Vec<_> = v["tool_executions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["tool"].as_str().unwrap().to_string(), t["status"].as_str().unwrap().to_string()))
        .collect();
    assert_eq!(
        tools,
        vec![
            ("lookup_caller".into(), "ok".into()),
            ("create_support_ticket".into(), "confirmation_required".into()),
            ("create_support_ticket".into(), "created".into()),
        ],
    );
    assert_eq!(v["tickets"], 1);
    // Ticket exists, is a restricted intake (caller unverified), linked to the call and customer.
    let mut tx = env.db.tenant_tx(OrgId(env.org)).await.unwrap();
    let ts = systemowl_database::repo::tickets::list_tickets(&mut tx, None, None, 10).await.unwrap();
    assert_eq!(ts.len(), 1);
    assert_eq!(ts[0].reference, "T-1001");
    assert!(ts[0].restricted_intake);
    assert_eq!(ts[0].source_call_id, Some(call));
    assert_eq!(ts[0].customer_name.as_deref(), Some("Northstar Manufacturing"));
    assert!(ts[0].contact_id.is_none(), "unverified caller is not linked as requester");
    // The AI summary note was attached to the ticket.
    let notes = systemowl_database::repo::tickets::notes(&mut tx, ts[0].id).await.unwrap();
    assert!(notes.iter().any(|n| n.author_kind == "ai_agent" && !n.is_public));
}

#[tokio::test]
async fn webhook_and_websocket_signatures_are_enforced() {
    let Some(env) = setup(MockAi::scripted(vec![])).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let sid = format!("CA{}", Uuid::now_v7().simple());
    let (status, _, _) = incoming(&env, &sid, "wrong_token").await;
    assert_eq!(status, 403);

    let (status, _, call) = incoming(&env, &sid, TOKEN).await;
    assert_eq!(status, 200);
    let call = call.unwrap();
    let connect_url = format!("{}/twilio/relay?call={call}", env.base.replace("http://", "ws://"));
    // Wrong token.
    assert!(RelayClient::connect(&connect_url, &format!("wss://voice.test.example/twilio/relay?call={call}"), "nope").await.is_err());
    // Signature for a different URL (e.g. host header spoofing) is rejected.
    assert!(RelayClient::connect(&connect_url, &format!("wss://evil.example/twilio/relay?call={call}"), TOKEN).await.is_err());

    // A relay session must present the CallSid of the authenticated webhook.
    let mut relay = connect(&env, call).await;
    relay.setup("CAforged", &env.caller, &env.number).await.unwrap();
    assert!(relay.read_reply(Duration::from_secs(3)).await.is_err(), "session closed on callSid mismatch");
}

#[tokio::test]
async fn verification_code_by_email_end_to_end() {
    let ai = MockAi::scripted(vec![
        tool_call("t1", "verify_caller", json!({})),
        ChatMessage::assistant_text("I've emailed you a code. Please read it out."),
        tool_call("t2", "list_my_tickets", json!({})),
        ChatMessage::assistant_text("Thanks, you're verified. You have no open tickets."),
    ]);
    let Some(env) = setup(ai.clone()).await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let sid = format!("CA{}", Uuid::now_v7().simple());
    let (_, _, call) = incoming(&env, &sid, TOKEN).await;
    let call = call.unwrap();
    let mut relay = connect(&env, call).await;
    relay.setup(&sid, &env.caller, &env.number).await.unwrap();
    relay.say("What tickets do I have open?").await.unwrap();

    let email = env.mailer.sent.lock().unwrap().last().cloned().expect("verification email sent");
    assert_eq!(email.to, "jane@northstar.example", "sent to the registered address");
    let code: String = email.body.split("code is: ").nth(1).unwrap().chars().take(6).collect();
    // Enter the code on the keypad.
    for d in code.chars() {
        relay.dtmf(&d.to_string()).await.unwrap();
    }
    let r = relay.read_reply(Duration::from_secs(10)).await.unwrap();
    assert!(r.text.contains("verified"), "{}", r.text);
    relay.hangup().await.unwrap();

    let v = wait_for(&env.db, env.org, call, |v| v["summary"].is_object() && v["status"] == "completed").await;
    assert_eq!(v["verification_level"], "verified", "{v:#}");
    let transcript = serde_json::to_string(&v["transcript"]).unwrap();
    assert!(!transcript.contains(&code), "code must not appear in transcript");
    for req in ai.requests() {
        for m in &req.messages {
            assert!(!m.text().contains(&code), "code must not reach the model");
        }
    }
}
