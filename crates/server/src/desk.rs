//! PostgreSQL-backed implementation of the orchestrator's `ServiceDesk`.
//!
//! The desk is constructed per call with the organization resolved from
//! trusted telephone-number configuration; every query runs in
//! `Db::tenant_tx(org)`.

use crate::mail::Email;
use crate::state::AppState;
use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;
use systemowl_database::repo::{calls, directory, knowledge, orgs, policies, tickets, usage};
use systemowl_database::tokens::numeric_code;
use systemowl_domain::agent::AgentSettings;
use systemowl_domain::escalation::EscalationPolicy;
use systemowl_domain::hours::Schedule;
use systemowl_domain::integrations::{RmmProvider, TicketingProvider};
use systemowl_domain::redact::mask_email;
use systemowl_domain::verification::VerificationPolicy;
use systemowl_domain::*;
use systemowl_integrations_local::{DemoRmm, LocalTicketing, NoRmm};
use systemowl_orchestration::CallerIdentity;
use systemowl_orchestration::desk::*;
use uuid::Uuid;

pub struct DbDesk {
    state: AppState,
    settings: AgentSettings,
    verification: VerificationPolicy,
}

impl DbDesk {
    pub fn new(state: AppState, settings: AgentSettings) -> Self {
        Self { state, settings, verification: VerificationPolicy::default() }
    }
}

fn internal<E: std::fmt::Display>(e: E) -> DeskError {
    tracing::error!(error = %e, "service desk database error");
    DeskError::Internal("database error".into())
}

#[async_trait]
impl ServiceDesk for DbDesk {
    async fn identify_caller(&self, org: OrgId, phone: &str) -> Result<Option<CallerIdentity>, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        let Some(c) = directory::contact_by_phone(&mut tx, phone).await.map_err(internal)? else { return Ok(None) };
        let plan = directory::get_customer(&mut tx, c.customer_id).await.map_err(internal)?.and_then(|cu| cu.plan);
        Ok(Some(CallerIdentity {
            contact_id: ContactId(c.id),
            customer_id: CustomerId(c.customer_id),
            first_name: c.first_name,
            last_name: c.last_name,
            customer_name: c.customer_name,
            customer_plan: plan,
            can_verify: c.email.as_deref().is_some_and(|e| e.contains('@')),
        }))
    }

    async fn start_verification(&self, org: OrgId, call: CallSessionId, contact: ContactId) -> Result<VerificationStarted, DeskError> {
        if !self.state.limiter.check(&format!("verify:{}", contact.0), 3, Duration::from_secs(3600)) {
            return Err(DeskError::RateLimited);
        }
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        if !calls::lock_contact(&mut tx, contact.0).await.map_err(internal)? {
            return Err(DeskError::NotAvailable);
        }
        if calls::recent_challenges(&mut tx, contact.0).await.map_err(internal)? >= self.verification.max_challenges_per_hour {
            return Err(DeskError::RateLimited);
        }
        let c = directory::get_contact(&mut tx, contact.0).await.map_err(internal)?.ok_or(DeskError::NotAvailable)?;
        // The destination is the contact's *registered* email, never caller-supplied.
        let email = c.email.filter(|e| e.contains('@')).ok_or(DeskError::NotAvailable)?;
        let code = numeric_code(self.verification.code_length);
        calls::create_challenge(
            &mut tx,
            org.0,
            contact.0,
            call.0,
            &code,
            &self.state.cfg.verification_pepper,
            self.verification.ttl_seconds,
            self.verification.max_attempts,
        )
        .await
        .map_err(internal)?;
        let org_name = orgs::get_org(&mut tx, org.0).await.map_err(internal)?.map(|o| o.name).unwrap_or_default();
        usage::record(&mut tx, org.0, Some(call.0), "verification_emails", 1.0, "email", "").await.map_err(internal)?;
        tx.commit().await.map_err(internal)?;

        self.state
            .mailer
            .send(Email {
                to: email.clone(),
                subject: format!("Your {org_name} support verification code"),
                body: format!(
                    "Your verification code is: {code}\n\nIt expires in {} minutes. Read it to the support assistant or enter it on your phone keypad.\n\nIf you are not on a call with {org_name} support, you can ignore this email. Support staff will never ask for your password.",
                    self.verification.ttl_seconds / 60
                ),
            })
            .await
            .map_err(|_| DeskError::Internal("verification email could not be sent".into()))?;
        Ok(VerificationStarted { masked_destination: mask_email(&email), channel: "email".into() })
    }

    async fn check_verification(&self, org: OrgId, call: CallSessionId, contact: ContactId, code: &str) -> Result<CodeCheck, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        let r = calls::check_challenge(&mut tx, contact.0, call.0, code, &self.state.cfg.verification_pepper).await.map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Ok(match r {
            calls::ChallengeResult::Valid => CodeCheck::Valid,
            calls::ChallengeResult::Invalid => CodeCheck::Invalid,
            calls::ChallengeResult::Unavailable => CodeCheck::Unavailable,
        })
    }

    async fn ticketing(&self, org: OrgId) -> Result<Arc<dyn TicketingProvider>, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        let o = orgs::get_org(&mut tx, org.0).await.map_err(internal)?.ok_or(DeskError::NotAvailable)?;
        match o.ticketing_mode.as_str() {
            "local" => Ok(Arc::new(LocalTicketing::new(self.state.db.clone()))),
            // External PSA adapters report NotConfigured until verified; never silently fall back.
            _ => Err(DeskError::NotConfigured("external PSA".into())),
        }
    }

    async fn rmm(&self, org: OrgId) -> Result<Arc<dyn RmmProvider>, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        let o = orgs::get_org(&mut tx, org.0).await.map_err(internal)?.ok_or(DeskError::NotAvailable)?;
        Ok(match o.rmm_mode.as_str() {
            "demo" => Arc::new(DemoRmm::new(self.state.db.clone())),
            _ => Arc::new(NoRmm),
        })
    }

    async fn search_knowledge(
        &self,
        org: OrgId,
        customer: Option<CustomerId>,
        query: &str,
        limit: u32,
    ) -> Result<Vec<KnowledgeHit>, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        let hits = knowledge::search(&mut tx, customer.map(|c| c.0), query, i64::from(limit.min(10))).await.map_err(internal)?;
        Ok(hits
            .into_iter()
            .map(|h| KnowledgeHit {
                article_id: ArticleId(h.id),
                title: h.title,
                excerpt: h.excerpt,
                customer_specific: h.customer_specific,
                score: h.score,
            })
            .collect())
    }

    async fn get_article(
        &self,
        org: OrgId,
        customer: Option<CustomerId>,
        article: ArticleId,
    ) -> Result<Option<(String, String)>, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        knowledge::published_content(&mut tx, customer.map(|c| c.0), article.0).await.map_err(internal)
    }

    async fn business_hours(&self, org: OrgId, customer: Option<CustomerId>, _agent: AgentId) -> Result<Option<Schedule>, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        // Precedence: agent override → customer override → organization default.
        let mut candidates: Vec<Option<Uuid>> = vec![self.settings.schedule_id];
        if let Some(c) = customer {
            candidates.push(directory::get_customer(&mut tx, c.0).await.map_err(internal)?.and_then(|c| c.schedule_id));
        }
        candidates.push(orgs::get_org(&mut tx, org.0).await.map_err(internal)?.and_then(|o| o.default_schedule_id));
        for id in candidates.into_iter().flatten() {
            if let Some(s) = policies::load_schedule(&mut tx, id).await.map_err(internal)? {
                return Ok(Some(s));
            }
        }
        Ok(None)
    }

    async fn escalation_policy(&self, org: OrgId, _agent: AgentId) -> Result<EscalationPolicy, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        let mut candidates = vec![self.settings.escalation_policy_id];
        candidates.push(orgs::get_org(&mut tx, org.0).await.map_err(internal)?.and_then(|o| o.default_escalation_policy_id));
        for id in candidates.into_iter().flatten() {
            if let Some(p) = policies::load_policy(&mut tx, id).await.map_err(internal)? {
                return Ok(p);
            }
        }
        Ok(EscalationPolicy::default_policy(vec![], vec![]))
    }

    async fn destinations(&self, org: OrgId, ids: &[Uuid]) -> Result<Vec<Destination>, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        let rows = policies::destinations_by_ids(&mut tx, ids).await.map_err(internal)?;
        Ok(rows
            .into_iter()
            .map(|d| Destination {
                id: d.id,
                label: d.label,
                kind: match d.kind.as_str() {
                    "sip" => DestinationKind::Sip,
                    "queue" => DestinationKind::Queue,
                    _ => DestinationKind::Phone,
                },
                target: d.target,
                available: d.available,
            })
            .collect())
    }

    async fn request_callback(
        &self,
        org: OrgId,
        call: CallSessionId,
        contact: Option<ContactId>,
        customer: Option<CustomerId>,
        phone: &str,
        reason: &str,
        priority: &str,
        key: &str,
    ) -> Result<String, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        let id = tickets::create_callback(
            &mut tx,
            org.0,
            Some(call.0),
            customer.map(|c| c.0),
            contact.map(|c| c.0),
            phone,
            reason,
            priority,
            Some(key),
        )
        .await
        .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Ok(format!("CB-{}", &id.simple().to_string()[24..]))
    }

    async fn check_usage(&self, org: OrgId) -> Result<UsageCheck, DeskError> {
        let mut tx = self.state.db.tenant_tx(org).await.map_err(internal)?;
        let o = orgs::get_org(&mut tx, org.0).await.map_err(internal)?.ok_or(DeskError::NotAvailable)?;
        let limits = o.limits();
        let (tokens, spend) = usage::today_totals(&mut tx).await.map_err(internal)?;
        if tokens >= limits.max_daily_ai_tokens as f64 || spend >= limits.max_daily_estimated_spend_usd {
            return Ok(UsageCheck::Exhausted);
        }
        let p = &self.state.cfg.platform_limits;
        if p.any() {
            let (active, ptokens, pspend) = usage::platform_totals(&mut tx).await.map_err(internal)?;
            if !p.allows(active, ptokens, pspend, false) {
                return Ok(UsageCheck::Exhausted);
            }
        }
        Ok(UsageCheck::Allowed)
    }

    async fn record_tool_execution(&self, r: ToolExecutionRecord) {
        let res: Result<(), systemowl_database::DbError> = async {
            let mut tx = self.state.db.tenant_tx(r.org_id).await?;
            calls::record_tool(
                &mut tx,
                r.org_id.0,
                r.call_session_id.0,
                &r.tool,
                &r.status,
                r.duration_ms.min(i32::MAX as u64) as i32,
                &r.input,
                &r.output_summary,
                r.idempotency_key.as_deref(),
                &r.verification_level,
            )
            .await?;
            usage::record(&mut tx, r.org_id.0, Some(r.call_session_id.0), "tool_executions", 1.0, "systemowl", &r.tool).await?;
            tx.commit().await?;
            Ok(())
        }
        .await;
        if let Err(e) = res {
            tracing::error!(error = %e, "failed to record tool execution");
        }
    }
}
