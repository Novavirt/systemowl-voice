//! Database integration tests. Require `TEST_DATABASE_URL` pointing at a
//! PostgreSQL database (with pgvector) owned by a NON-superuser role, e.g.
//! `postgres://systemowl_app:systemowl_app_dev_password@127.0.0.1:55432/systemowl_test`.
//! Skipped (pass trivially) when unset.

use systemowl_database::repo::{calls, directory, knowledge, orgs, telephony, tickets};
use systemowl_database::{Db, DbError};
use systemowl_domain::OrgId;
use uuid::Uuid;

/// Each `#[tokio::test]` has its own runtime, so each test gets its own pool.
/// Migrations are idempotent and serialized by an advisory lock.
async fn db() -> Option<Db> {
    let url = std::env::var("TEST_DATABASE_URL").ok()?;
    let db = Db::connect(&url, 3).await.expect("connect");
    db.migrate().await.expect("migrate");
    Some(db)
}

macro_rules! require_db {
    () => {
        match db().await {
            Some(d) => d,
            None => {
                eprintln!("TEST_DATABASE_URL not set; skipping");
                return;
            }
        }
    };
}

async fn new_org(db: &Db, kind: &str) -> Uuid {
    let id = Uuid::now_v7();
    let mut tx = db.tenant_tx(OrgId(id)).await.unwrap();
    let org = orgs::create_org(&mut tx, id, "Test Org", &format!("test-{id}"), kind, false).await.unwrap();
    orgs::bootstrap_org(&mut tx, &org, "America/New_York").await.unwrap();
    tx.commit().await.unwrap();
    id
}

async fn new_customer(db: &Db, org: Uuid, name: &str) -> Uuid {
    let mut tx = db.tenant_tx(OrgId(org)).await.unwrap();
    let c = directory::create_customer(
        &mut tx,
        org,
        &directory::CustomerInput { name: name.into(), plan: None, schedule_id: None, escalation_policy_id: None, notes: String::new() },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    c.id
}

#[tokio::test]
async fn role_is_subject_to_rls() {
    let db = require_db!();
    let s = db.role_safety().await.unwrap();
    assert!(s.rls_effective(), "test role must not be superuser or BYPASSRLS: {s:?}");
}

#[tokio::test]
async fn tenants_cannot_see_each_other() {
    let db = require_db!();
    let a = new_org(&db, "msp").await;
    let b = new_org(&db, "msp").await;
    let ca = new_customer(&db, a, "Alpha Co").await;
    let cb = new_customer(&db, b, "Beta Co").await;

    let mut tx = db.tenant_tx(OrgId(a)).await.unwrap();
    let list = directory::list_customers(&mut tx).await.unwrap();
    assert!(list.iter().any(|c| c.id == ca));
    assert!(list.iter().all(|c| c.id != cb), "org A sees org B's customer");
    assert!(directory::get_customer(&mut tx, cb).await.unwrap().is_none());
    // Updates and deletes of another tenant's row affect nothing.
    assert!(!directory::delete_customer(&mut tx, cb).await.unwrap());
    tx.commit().await.unwrap();

    let mut tx = db.tenant_tx(OrgId(b)).await.unwrap();
    assert!(directory::get_customer(&mut tx, cb).await.unwrap().is_some());
}

#[tokio::test]
async fn writes_into_another_tenant_are_rejected() {
    let db = require_db!();
    let a = new_org(&db, "msp").await;
    let b = new_org(&db, "msp").await;
    let mut tx = db.tenant_tx(OrgId(a)).await.unwrap();
    let r = directory::create_customer(
        &mut tx,
        b, // forged organization id
        &directory::CustomerInput { name: "Evil".into(), plan: None, schedule_id: None, escalation_policy_id: None, notes: String::new() },
    )
    .await;
    assert!(r.is_err(), "RLS WITH CHECK must reject cross-tenant insert");
}

#[tokio::test]
async fn composite_foreign_keys_prevent_cross_tenant_references() {
    let db = require_db!();
    let a = new_org(&db, "msp").await;
    let b = new_org(&db, "msp").await;
    let cb = new_customer(&db, b, "Beta Co").await;
    let mut tx = db.tenant_tx(OrgId(a)).await.unwrap();
    let r = directory::create_contact(
        &mut tx,
        a,
        &directory::ContactInput {
            customer_id: cb,
            site_id: None,
            first_name: "X".into(),
            last_name: "Y".into(),
            email: None,
            phone_e164: None,
            mobile_e164: None,
            title: None,
            is_vip: false,
            active: true,
        },
    )
    .await;
    assert!(r.is_err());
}

#[tokio::test]
async fn no_tenant_context_sees_nothing() {
    let db = require_db!();
    let a = new_org(&db, "msp").await;
    new_customer(&db, a, "Alpha Co").await;
    let mut tx = db.global_tx().await.unwrap();
    let list = directory::list_customers(&mut tx).await.unwrap();
    assert!(list.is_empty(), "queries without tenant context must fail closed");
}

#[tokio::test]
async fn inbound_routing_requires_privileged_context() {
    let db = require_db!();
    let a = new_org(&db, "msp").await;
    let e164 = format!("+1555{}", Uuid::now_v7().simple().to_string().chars().filter(|c| c.is_ascii_digit()).take(7).collect::<String>());
    let e164 = format!("{e164:0<12}");
    let mut tx = db.tenant_tx(OrgId(a)).await.unwrap();
    telephony::create_number(
        &mut tx,
        a,
        &telephony::NumberInput { e164: e164.clone(), provider_config_id: None, agent_id: None, label: "x".into(), active: true },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let mut tx = db.global_tx().await.unwrap();
    assert!(telephony::route_number(&mut tx, "twilio", &e164).await.unwrap().is_none());
    drop(tx);
    let mut tx = db.system_tx("test routing").await.unwrap();
    let r = telephony::route_number(&mut tx, "twilio", &e164).await.unwrap().unwrap();
    assert_eq!(r.organization_id, a);

    // The same number cannot be registered by another tenant.
    let b = new_org(&db, "msp").await;
    let mut tx = db.tenant_tx(OrgId(b)).await.unwrap();
    let dup = telephony::create_number(
        &mut tx,
        b,
        &telephony::NumberInput { e164, provider_config_id: None, agent_id: None, label: String::new(), active: true },
    )
    .await;
    assert!(matches!(dup, Err(DbError::Conflict(_))));
}

#[tokio::test]
async fn ticket_creation_is_idempotent_and_numbered_per_org() {
    let db = require_db!();
    let a = new_org(&db, "internal_it").await;
    let mut tx = db.tenant_tx(OrgId(a)).await.unwrap();
    let mk = |key: &'static str| tickets::NewTicketRow {
        org: a,
        customer_id: None,
        contact_id: None,
        subject: "VPN down",
        description: "desc",
        priority: "high",
        category: None,
        source: "voice",
        source_call_id: None,
        restricted_intake: true,
        idempotency_key: Some(key),
    };
    let t1 = tickets::create_ticket(&mut tx, &mk("k1")).await.unwrap();
    let t1b = tickets::create_ticket(&mut tx, &mk("k1")).await.unwrap();
    let t2 = tickets::create_ticket(&mut tx, &mk("k2")).await.unwrap();
    assert_eq!(t1.id, t1b.id);
    assert_eq!(t1.reference, "T-1001");
    assert_eq!(t2.reference, "T-1002");
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn restricted_and_foreign_tickets_are_hidden_from_callers() {
    let db = require_db!();
    let a = new_org(&db, "msp").await;
    let cust = new_customer(&db, a, "Northstar").await;
    let mut tx = db.tenant_tx(OrgId(a)).await.unwrap();
    let mk_contact = |first: &str| directory::ContactInput {
        customer_id: cust,
        site_id: None,
        first_name: first.into(),
        last_name: "Doe".into(),
        email: Some(format!("{first}@example.com")),
        phone_e164: None,
        mobile_e164: None,
        title: None,
        is_vip: false,
        active: true,
    };
    let jane = directory::create_contact(&mut tx, a, &mk_contact("jane")).await.unwrap();
    let bob = directory::create_contact(&mut tx, a, &mk_contact("bob")).await.unwrap();
    let t = tickets::create_ticket(
        &mut tx,
        &tickets::NewTicketRow {
            org: a,
            customer_id: Some(cust),
            contact_id: Some(bob.id),
            subject: "Bob's",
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
    assert!(tickets::ticket_for_contact(&mut tx, jane.id, &t.reference).await.unwrap().is_none());
    assert!(tickets::ticket_for_contact(&mut tx, bob.id, &t.reference).await.unwrap().is_some());
    assert!(tickets::ticket_for_contact(&mut tx, bob.id, "t 1 0 0 1").await.unwrap().is_some(), "spoken reference");
}

#[tokio::test]
async fn verification_challenges_are_single_use_and_limited() {
    let db = require_db!();
    let a = new_org(&db, "msp").await;
    let cust = new_customer(&db, a, "Northstar").await;
    let mut tx = db.tenant_tx(OrgId(a)).await.unwrap();
    let contact = directory::create_contact(
        &mut tx,
        a,
        &directory::ContactInput {
            customer_id: cust,
            site_id: None,
            first_name: "Jane".into(),
            last_name: "Doe".into(),
            email: Some("jane@example.com".into()),
            phone_e164: Some("+15555550100".into()),
            mobile_e164: None,
            title: None,
            is_vip: false,
            active: true,
        },
    )
    .await
    .unwrap();
    let call = calls::create_call(
        &mut tx,
        &calls::NewCall {
            id: Uuid::now_v7(),
            org: a,
            agent_id: None,
            agent_version_id: None,
            number_id: None,
            provider: "test",
            provider_call_id: &Uuid::now_v7().to_string(),
            from: "+15555550100",
            to: "+15555550199",
            status: "in_progress",
        },
    )
    .await
    .unwrap();
    calls::create_challenge(&mut tx, a, contact.id, call, "123456", "pepper", 600, 3).await.unwrap();
    use calls::ChallengeResult::*;
    assert_eq!(calls::check_challenge(&mut tx, contact.id, call, "000000", "pepper").await.unwrap(), Invalid);
    assert_eq!(calls::check_challenge(&mut tx, contact.id, call, "123456", "pepper").await.unwrap(), Valid);
    assert_eq!(calls::check_challenge(&mut tx, contact.id, call, "123456", "pepper").await.unwrap(), Unavailable, "replay");

    calls::create_challenge(&mut tx, a, contact.id, call, "654321", "pepper", 600, 2).await.unwrap();
    assert_eq!(calls::check_challenge(&mut tx, contact.id, call, "000000", "pepper").await.unwrap(), Invalid);
    assert_eq!(calls::check_challenge(&mut tx, contact.id, call, "000001", "pepper").await.unwrap(), Unavailable);
    assert_eq!(
        calls::check_challenge(&mut tx, contact.id, call, "654321", "pepper").await.unwrap(),
        Unavailable,
        "locked after max attempts"
    );
    // Caller-ID lookup.
    assert_eq!(directory::contact_by_phone(&mut tx, "+15555550100").await.unwrap().unwrap().id, contact.id);
}

#[tokio::test]
async fn knowledge_visibility_respects_customer_scope() {
    let db = require_db!();
    let a = new_org(&db, "msp").await;
    let c1 = new_customer(&db, a, "One").await;
    let c2 = new_customer(&db, a, "Two").await;
    let mut tx = db.tenant_tx(OrgId(a)).await.unwrap();
    let general = knowledge::create_kb(&mut tx, a, None, "General", "").await.unwrap();
    let kb1 = knowledge::create_kb(&mut tx, a, Some(c1), "One KB", "").await.unwrap();
    let art = |kb, title: &str, publish| knowledge::ArticleInput {
        knowledge_base_id: kb,
        title: title.into(),
        body: format!("{title}: restart the VPN client and reconnect."),
        category: "vpn".into(),
        format: "markdown".into(),
        publish,
    };
    knowledge::create_article(&mut tx, a, &art(general, "General VPN", true), None).await.unwrap();
    let secret = knowledge::create_article(&mut tx, a, &art(kb1, "Customer One VPN escalation", true), None).await.unwrap();
    knowledge::create_article(&mut tx, a, &art(general, "Draft VPN", false), None).await.unwrap();

    let anon = knowledge::search(&mut tx, None, "vpn reconnect", 10).await.unwrap();
    assert_eq!(anon.len(), 1, "anonymous: only published org-wide articles");
    let one = knowledge::search(&mut tx, Some(c1), "vpn reconnect", 10).await.unwrap();
    assert_eq!(one.len(), 2);
    let two = knowledge::search(&mut tx, Some(c2), "vpn reconnect", 10).await.unwrap();
    assert_eq!(two.len(), 1);
    assert!(knowledge::published_content(&mut tx, Some(c2), secret).await.unwrap().is_none());
    assert!(knowledge::published_content(&mut tx, Some(c1), secret).await.unwrap().is_some());
    // Verbose spoken query falls back to OR matching.
    let verbose = knowledge::search(&mut tx, None, "my vpn thing keeps doing weird stuff", 10).await.unwrap();
    assert!(!verbose.is_empty());
}

#[tokio::test]
async fn publishing_freezes_agent_versions() {
    use systemowl_database::repo::agents;
    let db = require_db!();
    let a = new_org(&db, "msp").await;
    let mut tx = db.tenant_tx(OrgId(a)).await.unwrap();
    let list = agents::list_agents(&mut tx).await.unwrap();
    let agent = list[0].id;
    assert!(agents::published(&mut tx, agent).await.unwrap().is_none(), "drafts are never live");
    let (_, v1) = agents::publish(&mut tx, a, agent, None).await.unwrap();
    assert_eq!(v1, 1);
    let mut s = agents::published(&mut tx, agent).await.unwrap().unwrap().settings;
    s.greeting = "Changed greeting, AI assistant here".into();
    agents::update_agent(&mut tx, agent, "General IT Service Desk", "", true, &s).await.unwrap();
    let live = agents::published(&mut tx, agent).await.unwrap().unwrap();
    assert_ne!(live.settings.greeting, s.greeting, "draft edits don't affect the live version");
    assert!(agents::get_agent(&mut tx, agent).await.unwrap().unwrap().has_unpublished_changes);
    let (_, v2) = agents::publish(&mut tx, a, agent, None).await.unwrap();
    assert_eq!(v2, 2);
}
