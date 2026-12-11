//! Explicitly enabled demonstration tenant with synthetic data
//! (`systemowl-voice seed-demo` or `DEMO_SEED=true`).
//!
//! Creates FringeIT (demo) → Northstar Manufacturing, etc. No user accounts are
//! created; use `systemowl-voice create-user … --demo-member` to grant access.
//! All RMM data is flagged synthetic and the agent discloses it.

use crate::state::AppState;
use anyhow::Result;
use serde_json::json;
use systemowl_database::Db;
use systemowl_database::repo::{agents, directory, knowledge, orgs, policies, telephony, tickets};
use systemowl_domain::OrgId;
use systemowl_domain::agent::AgentSettings;
use systemowl_domain::escalation::{Condition, EscalationAction, EscalationPolicy, Fallback, Rule, Severity};
use systemowl_domain::hours::{Day, MON_FRI, weekday_windows};
use uuid::Uuid;

pub const DEMO_SLUG: &str = "fringeit-demo";

fn env_or(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| d.to_string())
}

pub async fn demo_org_id(db: &Db) -> Result<Option<Uuid>> {
    let mut tx = db.global_tx().await?;
    Ok(systemowl_database::sqlx::query_scalar("SELECT id FROM organizations WHERE slug = $1")
        .bind(DEMO_SLUG)
        .fetch_optional(&mut *tx)
        .await?)
}

/// Seed the demo tenant. Idempotent: returns the existing org if present.
pub async fn seed(state: &AppState) -> Result<Uuid> {
    if let Some(id) = demo_org_id(&state.db).await? {
        tracing::info!(%id, "demo organization already exists");
        return Ok(id);
    }
    let org_id = Uuid::now_v7();
    let mut tx = state.db.tenant_tx(OrgId(org_id)).await?;
    let c = &mut *tx;
    let org = orgs::create_org(c, org_id, "FringeIT (Demo)", DEMO_SLUG, "msp", true).await?;
    let boot = orgs::bootstrap_org(c, &org, "America/New_York").await?;
    systemowl_database::sqlx::query("UPDATE organizations SET rmm_mode = 'demo' WHERE id = $1").bind(org_id).execute(&mut *c).await?;

    // Schedules (demonstration configurations, not platform assumptions).
    let essentials = policies::create_schedule(
        c,
        org_id,
        "Essentials (Mon–Fri 8–5 ET)",
        "America/New_York",
        &weekday_windows(&MON_FRI, (8, 0), (17, 0)),
    )
    .await?;
    let mut std_windows = weekday_windows(&MON_FRI, (7, 0), (19, 0));
    std_windows.extend(weekday_windows(&[Day::Saturday], (8, 0), (12, 0)));
    let standard = policies::create_schedule(c, org_id, "Standard (Mon–Fri 7–7, Sat 8–12 ET)", "America/New_York", &std_windows).await?;

    // Escalation destinations and policy.
    let on_call =
        policies::create_destination(c, org_id, "On-call technician", "phone", &env_or("DEMO_TECH_NUMBER", "+15555550123"), true).await?;
    let desk = policies::create_destination(
        c,
        org_id,
        "Service desk",
        "phone",
        &env_or("DEMO_DESK_NUMBER", &env_or("DEMO_TECH_NUMBER", "+15555550123")),
        true,
    )
    .await?;
    let mut policy = EscalationPolicy::default_policy(vec![on_call.id], vec![desk.id]);
    policy.name = "FringeIT standard escalation".into();
    policy.rules.insert(
        1,
        Rule {
            name: "Monitoring alerts with multiple users".into(),
            conditions: vec![Condition::CriticalAlertsAtLeast(1), Condition::AffectedUsersAtLeast(2)],
            action: EscalationAction::Transfer { destination_ids: vec![on_call.id], fallback: Fallback::Callback },
        },
    );
    policy.rules.push(Rule {
        name: "High severity on Essentials plan after hours".into(),
        conditions: vec![Condition::CustomerPlan("Essentials".into()), Condition::AfterHours, Condition::SeverityAtLeast(Severity::High)],
        action: EscalationAction::Callback,
    });
    let policy_id = policies::create_policy(c, org_id, &policy).await?;
    systemowl_database::sqlx::query("UPDATE organizations SET default_schedule_id = $2, default_escalation_policy_id = $3 WHERE id = $1")
        .bind(org_id)
        .bind(standard)
        .bind(policy_id)
        .execute(&mut *c)
        .await?;

    // Customers, sites, contacts.
    let cust = |name: &str, plan: &str, sched: Uuid| directory::CustomerInput {
        name: name.into(),
        plan: Some(plan.into()),
        schedule_id: Some(sched),
        escalation_policy_id: None,
        notes: "Synthetic demonstration customer.".into(),
    };
    let northstar = directory::create_customer(c, org_id, &cust("Northstar Manufacturing", "Standard", standard)).await?;
    let lakeside = directory::create_customer(c, org_id, &cust("Lakeside Accounting", "Essentials", essentials)).await?;
    directory::create_customer(c, org_id, &cust("Harbor Law Group", "Standard", standard)).await?;
    let hq = directory::create_site(c, org_id, northstar.id, "Headquarters", "100 Main St", Some("America/New_York")).await?;
    let plant =
        directory::create_site(c, org_id, northstar.id, "Manufacturing Facility", "400 Industrial Pkwy", Some("America/New_York")).await?;

    let contact =
        |cid: Uuid, site: Option<Uuid>, f: &str, l: &str, email: String, phone: Option<String>, title: &str| directory::ContactInput {
            customer_id: cid,
            site_id: site,
            first_name: f.into(),
            last_name: l.into(),
            email: Some(email),
            phone_e164: phone,
            mobile_e164: None,
            title: Some(title.into()),
            is_vip: false,
            active: true,
        };
    let jane = directory::create_contact(
        c,
        org_id,
        &contact(
            northstar.id,
            Some(hq.id),
            "Jane",
            "Doe",
            env_or("DEMO_CALLER_EMAIL", "jane.doe@northstar.example"),
            Some(env_or("DEMO_CALLER_NUMBER", "+15555550100")),
            "Operations Manager",
        ),
    )
    .await?;
    let bob = directory::create_contact(
        c,
        org_id,
        &contact(
            northstar.id,
            Some(plant.id),
            "Bob",
            "Smith",
            "bob.smith@northstar.example".into(),
            Some("+15555550101".into()),
            "Plant Supervisor",
        ),
    )
    .await?;
    directory::create_contact(
        c,
        org_id,
        &contact(lakeside.id, None, "Maria", "Garcia", "maria@lakeside.example".into(), Some("+15555550102".into()), "Office Manager"),
    )
    .await?;

    // Synthetic devices and alerts.
    let dev = |cid, site, assigned, host: &str, kind: &str, os: &str, online, health| directory::DeviceInput {
        customer_id: cid,
        site_id: site,
        assigned_contact_id: assigned,
        hostname: host.into(),
        device_type: kind.into(),
        os: Some(os.into()),
        online,
        health: Some(health),
        is_synthetic: true,
    };
    directory::create_device(
        c,
        org_id,
        &dev(
            northstar.id,
            Some(hq.id),
            Some(jane.id),
            "NSM-WS-104",
            "workstation",
            "Windows 11 Pro 24H2",
            true,
            json!({"cpu_percent": 12, "memory_percent": 61, "disk_free_percent": 38, "pending_reboot": true,
               "notes": ["VPN client service restarted 3 times in the last hour", "Pending Windows update requires reboot"]}),
        ),
    )
    .await?;
    let erp = directory::create_device(
        c,
        org_id,
        &dev(
            northstar.id,
            Some(hq.id),
            None,
            "NSM-APP-01",
            "server",
            "Windows Server 2022",
            false,
            json!({"cpu_percent": null, "memory_percent": null, "disk_free_percent": 22, "pending_reboot": false,
               "notes": ["ERP application service not responding to health checks"]}),
        ),
    )
    .await?;
    directory::create_device(
        c,
        org_id,
        &dev(
            northstar.id,
            Some(plant.id),
            Some(bob.id),
            "NSM-WS-110",
            "workstation",
            "Windows 11 Pro 24H2",
            true,
            json!({"cpu_percent": 8, "memory_percent": 44, "disk_free_percent": 71, "pending_reboot": false, "notes": []}),
        ),
    )
    .await?;
    directory::create_alert(c, org_id, northstar.id, Some(erp.id), "critical", "ERP application server NSM-APP-01 offline", true).await?;
    directory::create_alert(c, org_id, northstar.id, None, "warning", "Site-to-site VPN tunnel latency elevated (HQ ↔ Plant)", true)
        .await?;

    // Existing ticket for Scenario B.
    let t = tickets::create_ticket(
        c,
        &tickets::NewTicketRow {
            org: org_id,
            customer_id: Some(northstar.id),
            contact_id: Some(jane.id),
            subject: "Outlook repeatedly prompts for password",
            description: "Synthetic demo ticket. Outlook on NSM-WS-104 asks for credentials every few minutes.",
            priority: "medium",
            category: Some("Microsoft 365"),
            source: "portal",
            source_call_id: None,
            restricted_intake: false,
            idempotency_key: Some("demo-seed-ticket-1"),
        },
    )
    .await?;
    tickets::update_ticket(c, t.id, &tickets::TicketUpdate { status: Some("in_progress".into()), priority: None, subject: None }).await?;
    tickets::add_note(
        c,
        org_id,
        t.id,
        "technician",
        None,
        "We reset the Outlook profile remotely and are monitoring. A technician will follow up tomorrow morning to confirm it's resolved.",
        true,
        Some("demo-seed-note-1"),
    )
    .await?;

    // Knowledge.
    let northstar_kb = knowledge::create_kb(c, org_id, Some(northstar.id), "Northstar procedures", "Customer-specific procedures").await?;
    let art = |kb, title: &str, category: &str, body: &str| knowledge::ArticleInput {
        knowledge_base_id: kb,
        title: title.into(),
        body: body.into(),
        category: category.into(),
        format: "markdown".into(),
        publish: true,
    };
    for a in [
        art(boot.knowledge_base_id, "VPN troubleshooting", "vpn", include_str!("../../../examples/knowledge/vpn-troubleshooting.md")),
        art(
            boot.knowledge_base_id,
            "Microsoft 365 sign-in and Outlook issues",
            "microsoft 365",
            include_str!("../../../examples/knowledge/microsoft-365.md"),
        ),
        art(boot.knowledge_base_id, "Printer troubleshooting", "printing", include_str!("../../../examples/knowledge/printer.md")),
        art(boot.knowledge_base_id, "Internet connectivity problems", "network", include_str!("../../../examples/knowledge/internet.md")),
        art(boot.knowledge_base_id, "Password reset procedure", "accounts", include_str!("../../../examples/knowledge/password-reset.md")),
        art(
            northstar_kb,
            "Northstar escalation procedure (ERP and plant systems)",
            "escalation",
            include_str!("../../../examples/knowledge/northstar-escalation.md"),
        ),
    ] {
        knowledge::create_article(c, org_id, &a, None).await?;
    }

    // Agent.
    let ai_provider = if state.cfg.anthropic_api_key.is_some() { "anthropic" } else { "mock" };
    let settings = AgentSettings {
        greeting: "Thanks for calling FringeIT support. You're speaking with Owl, an AI support assistant. How can I help you today?".into(),
        persona: "Owl: warm, calm, concise IT service desk agent for FringeIT, a managed service provider.".into(),
        instructions: "This is a DEMONSTRATION environment with synthetic data. Device health and monitoring data come from a demonstration RMM; mention that when you share it. Always try approved knowledge base steps before creating a ticket for single-user issues.".into(),
        ai_provider: ai_provider.into(),
        model: state.cfg.default_ai_model.clone(),
        schedule_id: None,
        escalation_policy_id: Some(policy_id),
        ..Default::default()
    };
    let agent_id = boot.agent_id;
    agents::update_agent(c, agent_id, "Owl — FringeIT Service Desk", "Demo service desk agent", true, &settings).await?;
    agents::publish(c, org_id, agent_id, None).await?;
    if let Some(n) = &state.cfg.demo_phone_number {
        telephony::create_number(
            c,
            org_id,
            &telephony::NumberInput {
                e164: n.clone(),
                provider_config_id: None,
                agent_id: Some(agent_id),
                label: "Demo hotline".into(),
                active: true,
            },
        )
        .await?;
    }
    tx.commit().await?;
    tracing::info!(%org_id, ai_provider, "demo organization seeded");
    Ok(org_id)
}

/// Register a judge or tester as a contact of the synthetic "Northstar
/// Manufacturing" customer in the **demo** tenant, so they can pass email
/// verification with their own phone and inbox and see only synthetic data.
/// Refuses to touch any organization that is not flagged `is_demo`.
pub async fn add_demo_contact(state: &AppState, phone: &str, email: &str, first: &str, last: &str) -> Result<Uuid> {
    anyhow::ensure!(telephony::valid_e164(phone), "phone must be E.164, e.g. +15555550123");
    anyhow::ensure!(email.contains('@') && !email.contains(char::is_whitespace), "invalid email");
    let org = demo_org_id(&state.db).await?.ok_or_else(|| anyhow::anyhow!("demo organization not seeded (run seed-demo)"))?;
    let mut tx = state.db.tenant_tx(OrgId(org)).await?;
    let o = orgs::get_org(&mut tx, org).await?.ok_or_else(|| anyhow::anyhow!("demo organization missing"))?;
    anyhow::ensure!(o.is_demo, "refusing: target organization is not a demo tenant");
    let customer = directory::list_customers(&mut tx)
        .await?
        .into_iter()
        .find(|c| c.name == "Northstar Manufacturing")
        .ok_or_else(|| anyhow::anyhow!("demo customer missing"))?;
    // Caller ID must map to exactly one contact; refuse duplicates.
    anyhow::ensure!(
        directory::contact_by_phone(&mut tx, phone).await?.is_none(),
        "a contact with this phone already exists in the demo tenant"
    );
    let c = directory::create_contact(
        &mut tx,
        org,
        &directory::ContactInput {
            customer_id: customer.id,
            site_id: None,
            first_name: first.into(),
            last_name: last.into(),
            email: Some(email.into()),
            phone_e164: Some(phone.into()),
            mobile_e164: None,
            title: Some("Hackathon judge / tester".into()),
            is_vip: false,
            active: true,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(c.id)
}
