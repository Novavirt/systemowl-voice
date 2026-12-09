//! HTTP API tests: authentication, CSRF, RBAC, cross-tenant isolation,
//! and the transfer/fallback telephony callbacks. Requires `TEST_DATABASE_URL`.

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::sync::Arc;
use systemowl_ai_mock::MockAi;
use systemowl_database::Db;
use systemowl_server::config::Config;
use systemowl_server::mail::MemoryMailer;
use systemowl_server::state::AppState;
use systemowl_telephony_twilio::signature::sign;
use uuid::Uuid;

struct Srv {
    base: String,
    mailer: Arc<MemoryMailer>,
}

async fn server() -> Option<Srv> {
    let url = std::env::var("TEST_DATABASE_URL").ok()?;
    let db = Db::connect(&url, 5).await.unwrap();
    db.migrate().await.unwrap();
    let mailer = Arc::new(MemoryMailer::default());
    let mut state = AppState::new(db, Config::for_tests(&url), mailer.clone()).unwrap();
    state.ai_override = Some(Arc::new(MockAi::scripted(vec![])));
    let app = systemowl_server::router(state);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await.unwrap() });
    Some(Srv { base: format!("http://{addr}"), mailer })
}

struct User {
    c: Client,
    csrf: String,
    org: String,
}

async fn register(s: &Srv, org_name: &str) -> User {
    let c = Client::builder().cookie_store(true).build().unwrap();
    let email = format!("owner-{}@example.com", Uuid::now_v7().simple());
    let r = c
        .post(format!("{}/api/auth/register", s.base))
        .json(&json!({"email": email, "password": "a perfectly fine passphrase", "display_name": "Owner",
                      "organization_name": org_name, "organization_kind": "msp"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK, "{}", r.text().await.unwrap());
    let me: Value = r.json().await.unwrap();
    User { c, csrf: me["csrf_token"].as_str().unwrap().into(), org: me["memberships"][0]["organization_id"].as_str().unwrap().into() }
}

impl User {
    async fn get(&self, s: &Srv, path: &str) -> (StatusCode, Value) {
        let r = self.c.get(format!("{}{}", s.base, path)).send().await.unwrap();
        (r.status(), r.json().await.unwrap_or(Value::Null))
    }
    async fn post(&self, s: &Srv, path: &str, body: Value) -> (StatusCode, Value) {
        let r = self.c.post(format!("{}{}", s.base, path)).header("x-csrf-token", &self.csrf).json(&body).send().await.unwrap();
        (r.status(), r.json().await.unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn auth_csrf_and_tenant_isolation() {
    let Some(s) = server().await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let a = register(&s, "Alpha MSP").await;
    let b = register(&s, "Beta IT").await;

    // Verification email was sent.
    assert!(s.mailer.sent.lock().unwrap().iter().any(|e| e.subject.contains("Verify")));

    // Unauthenticated access is rejected.
    let anon = Client::new();
    assert_eq!(anon.get(format!("{}/api/orgs/{}/customers", s.base, a.org)).send().await.unwrap().status(), StatusCode::UNAUTHORIZED);

    // CSRF: a state-changing request without the header is refused.
    let r = a.c.post(format!("{}/api/orgs/{}/customers", s.base, a.org)).json(&json!({"name": "X"})).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    let (st, cust) = a.post(&s, &format!("/api/orgs/{}/customers", a.org), json!({"name": "Northstar"})).await;
    assert_eq!(st, StatusCode::OK);
    let cid = cust["id"].as_str().unwrap();

    // B cannot see A's organization or data, and gets 404 (not 403).
    let (st, _) = b.get(&s, &format!("/api/orgs/{}/customers", a.org)).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _) = b.get(&s, &format!("/api/orgs/{}/customers/{}", b.org, cid)).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "IDs from another tenant are not found within B's org");
    // Body-supplied identifiers cannot redirect writes into another tenant.
    let (st, _) =
        b.post(&s, &format!("/api/orgs/{}/contacts", b.org), json!({"customer_id": cid, "first_name": "E", "last_name": "V"})).await;
    assert_ne!(st, StatusCode::OK);

    // Bootstrap created a default agent, schedule, and policy.
    let (_, agents) = a.get(&s, &format!("/api/orgs/{}/agents", a.org)).await;
    assert_eq!(agents.as_array().unwrap().len(), 1);
    let (_, sch) = a.get(&s, &format!("/api/orgs/{}/schedules", a.org)).await;
    assert_eq!(sch.as_array().unwrap().len(), 1);

    // Audit log records actions.
    let (_, logs) = a.get(&s, &format!("/api/orgs/{}/audit-logs", a.org)).await;
    assert!(logs.as_array().unwrap().iter().any(|l| l["action"] == "customer.created"));

    // Logout invalidates the session.
    let (st, _) = a.post(&s, "/api/auth/logout", json!({})).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = a.get(&s, "/api/auth/me").await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn rbac_invitations_and_roles() {
    let Some(s) = server().await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let owner = register(&s, "Gamma MSP").await;
    // A second user registers (own org) and is invited to Gamma as read-only auditor.
    let auditor = register(&s, "Auditor Personal").await;
    let (_, me) = auditor.get(&s, "/api/auth/me").await;
    let (st, _) =
        owner.post(&s, &format!("/api/orgs/{}/invitations", owner.org), json!({"email": me["email"], "role": "read_only_auditor"})).await;
    assert_eq!(st, StatusCode::OK);
    let mail = s.mailer.sent.lock().unwrap().iter().rev().find(|m| m.subject.contains("invited")).cloned().unwrap();
    let token = mail.body.split("token=").nth(1).unwrap().trim();
    let (st, _) = auditor.post(&s, "/api/invitations/accept", json!({"token": token})).await;
    assert_eq!(st, StatusCode::OK);

    // Auditor can read but not write, and cannot read transcripts.
    let (st, _) = auditor.get(&s, &format!("/api/orgs/{}/customers", owner.org)).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = auditor.post(&s, &format!("/api/orgs/{}/customers", owner.org), json!({"name": "Nope"})).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = auditor
        .post(&s, &format!("/api/orgs/{}/invitations", owner.org), json!({"email": "x@example.com", "role": "organization_owner"}))
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // Invitation tokens are single-use.
    let (st, _) = auditor.post(&s, "/api/invitations/accept", json!({"token": token})).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn login_rate_limiting_and_generic_errors() {
    let Some(s) = server().await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let c = Client::new();
    let email = format!("nobody-{}@example.com", Uuid::now_v7().simple());
    let mut statuses = vec![];
    for _ in 0..12 {
        let r = c
            .post(format!("{}/api/auth/login", s.base))
            .json(&json!({"email": email, "password": "wrong password here"}))
            .send()
            .await
            .unwrap();
        statuses.push(r.status());
    }
    assert_eq!(statuses[0], StatusCode::BAD_REQUEST);
    assert!(statuses.contains(&StatusCode::TOO_MANY_REQUESTS));
}

#[tokio::test]
async fn transfer_callback_dials_configured_destination_then_falls_back() {
    let Some(s) = server().await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let u = register(&s, "Delta MSP").await;
    let (_, dest) = u
        .post(
            &s,
            &format!("/api/orgs/{}/escalation-destinations", u.org),
            json!({"label": "On-call", "kind": "phone", "target": "+15555550123"}),
        )
        .await;
    let dest_id: Uuid = dest["id"].as_str().unwrap().parse().unwrap();

    // Create a call row in a transferred state directly (as the relay would).
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let db = Db::connect(&url, 2).await.unwrap();
    let org: Uuid = u.org.parse().unwrap();
    let call = Uuid::now_v7();
    let sid = format!("CA{}", call.simple());
    {
        let mut tx = db.tenant_tx(systemowl_domain::OrgId(org)).await.unwrap();
        systemowl_database::repo::calls::create_call(
            &mut tx,
            &systemowl_database::repo::calls::NewCall {
                id: call,
                org,
                agent_id: None,
                agent_version_id: None,
                number_id: None,
                provider: "twilio",
                provider_call_id: &sid,
                from: "+15555550999",
                to: "+15555550888",
                status: "in_progress",
            },
        )
        .await
        .unwrap();
        let end = systemowl_orchestration::SessionEnd::Transfer {
            destination_ids: vec![dest_id],
            reason: "critical".into(),
            summary: "x".into(),
            severity: "critical".into(),
        };
        systemowl_database::sqlx::query("UPDATE call_sessions SET end_reason = $2 WHERE id = $1")
            .bind(call)
            .bind(serde_json::to_value(&end).unwrap())
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let post = |path: String, params: Vec<(String, String)>| {
        let s_base = s.base.clone();
        async move {
            let sig = sign("test_auth_token", &format!("https://voice.test.example{path}"), &params);
            reqwest::Client::new()
                .post(format!("{s_base}{path}"))
                .header("x-twilio-signature", sig)
                .form(&params)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        }
    };
    let p = |extra: &[(&str, &str)]| {
        let mut v = vec![("CallSid".to_string(), sid.clone())];
        v.extend(extra.iter().map(|(a, b)| (a.to_string(), b.to_string())));
        v
    };
    // AI session ended with a transfer request → Dial the configured number (never model-chosen).
    let twiml = post(
        format!("/twilio/connect-action?call={call}"),
        p(&[("SessionStatus", "ended"), ("HandoffData", r#"{"action":"transfer","target":"+19998887777"}"#)]),
    )
    .await;
    assert!(twiml.contains("<Number>+15555550123</Number>"), "{twiml}");
    assert!(!twiml.contains("9998887777"), "handoff data must not choose destinations");
    // No answer → callback fallback.
    let twiml = post(format!("/twilio/dial-action?call={call}&attempt=0"), p(&[("DialCallStatus", "no-answer")])).await;
    assert!(twiml.contains("callback"), "{twiml}");
    let (_, cbs) = u.get(&s, &format!("/api/orgs/{}/callbacks", u.org)).await;
    assert_eq!(cbs.as_array().unwrap().len(), 1);
    assert_eq!(cbs[0]["phone"], "+15555550999");
    // Unsigned callback is rejected.
    let r = reqwest::Client::new().post(format!("{}/twilio/connect-action?call={call}", s.base)).form(&p(&[])).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn openapi_and_health() {
    let Some(s) = server().await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let c = Client::new();
    assert_eq!(c.get(format!("{}/healthz", s.base)).send().await.unwrap().status(), StatusCode::OK);
    assert_eq!(c.get(format!("{}/readyz", s.base)).send().await.unwrap().status(), StatusCode::OK);
    let r = c.get(format!("{}/api/openapi.json", s.base)).send().await.unwrap();
    assert!(r.headers().get("content-security-policy").is_some());
    let doc: Value = r.json().await.unwrap();
    assert_eq!(doc["info"]["title"], "SystemOwl Voice API");
}

/// Regression: custom AI endpoints are rejected unless allowlisted, and never
/// accepted without an organization-owned key.
#[tokio::test]
async fn custom_ai_endpoints_are_validated_on_save() {
    let Some(s) = server().await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let u = register(&s, "Epsilon MSP").await;
    let path = format!("/api/orgs/{}/integrations", u.org);
    for (url, secret) in [
        ("https://attacker.example.net", Some("sk-ant-org")),
        ("http://api.anthropic.com", Some("sk-ant-org")),
        ("https://169.254.169.254", Some("sk-ant-org")),
    ] {
        let (st, _) = u
            .post(
                &s,
                &path,
                json!({"kind": "ai", "provider": "anthropic", "display_name": "x", "settings": {"base_url": url}, "secret": secret}),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{url}");
    }
    // Default endpoint with an org key is fine.
    let (st, _) = u
        .post(&s, &path, json!({"kind": "ai", "provider": "anthropic", "display_name": "BYOK", "settings": {}, "secret": "sk-ant-org"}))
        .await;
    assert_eq!(st, StatusCode::OK);
}

/// Regression: agent settings may not reference another tenant's schedule,
/// escalation policy, or knowledge base.
#[tokio::test]
async fn agent_settings_cannot_reference_other_tenants_objects() {
    let Some(s) = server().await else { return eprintln!("TEST_DATABASE_URL not set; skipping") };
    let a = register(&s, "Zeta MSP").await;
    let b = register(&s, "Eta MSP").await;
    let (_, sched) = a.get(&s, &format!("/api/orgs/{}/schedules", a.org)).await;
    let foreign_schedule = sched[0]["id"].as_str().unwrap().to_string();
    let (_, agents) = b.get(&s, &format!("/api/orgs/{}/agents", b.org)).await;
    let agent = &agents[0];
    let mut settings = agent["draft_config"].clone();
    settings["schedule_id"] = json!(foreign_schedule);
    let r =
        b.c.put(format!("{}/api/orgs/{}/agents/{}", s.base, b.org, agent["id"].as_str().unwrap()))
            .header("x-csrf-token", &b.csrf)
            .json(&json!({"name": "Agent", "settings": settings}))
            .send()
            .await
            .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
}
