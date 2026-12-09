//! Local ticketing (PSA) provider and the synthetic demonstration RMM provider,
//! both backed by PostgreSQL. Every operation runs in `Db::tenant_tx`.

use async_trait::async_trait;
use systemowl_database::Db;
use systemowl_database::repo::{directory, tickets};
use systemowl_domain::integrations::*;
use systemowl_domain::{ContactId, CustomerId, TenantScope};
use uuid::Uuid;

fn internal<E: std::fmt::Display>(e: E) -> IntegrationError {
    tracing::error!(error = %e, "local integration database error");
    IntegrationError::Internal("database error".into())
}

fn to_ticket(t: tickets::TicketRow) -> Ticket {
    Ticket {
        id: t.id,
        reference: t.reference,
        subject: t.subject,
        status: t.status,
        priority: TicketPriority::parse(&t.priority).unwrap_or(TicketPriority::Medium),
        created_at: t.created_at,
        updated_at: t.updated_at,
        last_public_note: t.last_public_note,
        provider: IntegrationKind::Local,
    }
}

#[derive(Clone)]
pub struct LocalTicketing {
    db: Db,
}

impl LocalTicketing {
    pub fn new(db: Db) -> Self {
        Self { db }
    }
}

#[async_trait]
impl TicketingProvider for LocalTicketing {
    fn kind(&self) -> IntegrationKind {
        IntegrationKind::Local
    }
    fn display_name(&self) -> &str {
        "SystemOwl local ticketing"
    }

    async fn create_ticket(&self, scope: &TenantScope, t: NewTicket, key: &str) -> Result<Ticket, IntegrationError> {
        if t.subject.trim().is_empty() {
            return Err(IntegrationError::Invalid("subject is required".into()));
        }
        let mut tx = self.db.tenant_tx(scope.org_id).await.map_err(internal)?;
        let row = tickets::create_ticket(
            &mut tx,
            &tickets::NewTicketRow {
                org: scope.org_id.0,
                customer_id: t.customer_id.map(|c| c.0),
                contact_id: t.contact_id.map(|c| c.0),
                subject: &t.subject,
                description: &t.description,
                priority: t.priority.as_str(),
                category: t.category.as_deref(),
                source: "voice",
                source_call_id: t.source_call_id,
                restricted_intake: t.restricted_intake,
                idempotency_key: Some(key),
            },
        )
        .await
        .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Ok(to_ticket(row))
    }

    async fn get_ticket_for_contact(&self, scope: &TenantScope, contact: ContactId, reference: &str) -> Result<Ticket, IntegrationError> {
        let mut tx = self.db.tenant_tx(scope.org_id).await.map_err(internal)?;
        let t = tickets::ticket_for_contact(&mut tx, contact.0, reference).await.map_err(internal)?;
        match t {
            Some(t) if scope.customer_id.is_none_or(|c| t.customer_id == Some(c.0)) => Ok(to_ticket(t)),
            _ => Err(IntegrationError::NotAvailable),
        }
    }

    async fn list_tickets_for_contact(
        &self,
        scope: &TenantScope,
        contact: ContactId,
        open_only: bool,
        limit: u32,
    ) -> Result<Vec<Ticket>, IntegrationError> {
        let mut tx = self.db.tenant_tx(scope.org_id).await.map_err(internal)?;
        let rows = tickets::tickets_for_contact(&mut tx, contact.0, open_only, i64::from(limit.min(20))).await.map_err(internal)?;
        Ok(rows.into_iter().filter(|t| scope.customer_id.is_none_or(|c| t.customer_id == Some(c.0))).map(to_ticket).collect())
    }

    async fn add_note(
        &self,
        scope: &TenantScope,
        contact: ContactId,
        reference: &str,
        note: &str,
        key: &str,
    ) -> Result<(), IntegrationError> {
        let mut tx = self.db.tenant_tx(scope.org_id).await.map_err(internal)?;
        let t =
            tickets::ticket_for_contact(&mut tx, contact.0, reference).await.map_err(internal)?.ok_or(IntegrationError::NotAvailable)?;
        tickets::add_note(&mut tx, scope.org_id.0, t.id, "caller", None, note, true, Some(key)).await.map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Ok(())
    }

    async fn priorities(&self, _scope: &TenantScope) -> Result<Vec<TicketPriority>, IntegrationError> {
        Ok(vec![TicketPriority::Low, TicketPriority::Medium, TicketPriority::High, TicketPriority::Critical])
    }
}

/// Synthetic RMM data for demonstrations. Results are always labelled
/// [`IntegrationKind::Demo`] so the agent discloses that they are synthetic.
#[derive(Clone)]
pub struct DemoRmm {
    db: Db,
}

impl DemoRmm {
    pub fn new(db: Db) -> Self {
        Self { db }
    }
}

fn summary(d: &directory::DeviceRow) -> DeviceSummary {
    DeviceSummary {
        id: d.id,
        hostname: d.hostname.clone(),
        device_type: d.device_type.clone(),
        os: d.os.clone(),
        online: d.online,
        last_seen_at: d.last_seen_at,
        provider: IntegrationKind::Demo,
    }
}

#[async_trait]
impl RmmProvider for DemoRmm {
    fn kind(&self) -> IntegrationKind {
        IntegrationKind::Demo
    }
    fn display_name(&self) -> &str {
        "Demonstration RMM (synthetic data)"
    }

    async fn find_devices_for_contact(
        &self,
        scope: &TenantScope,
        contact: ContactId,
        hint: Option<&str>,
    ) -> Result<Vec<DeviceSummary>, IntegrationError> {
        let mut tx = self.db.tenant_tx(scope.org_id).await.map_err(internal)?;
        let rows = directory::devices_for_contact(&mut tx, contact.0, hint).await.map_err(internal)?;
        Ok(rows.iter().filter(|d| scope.customer_id.is_none_or(|c| d.customer_id == c.0)).map(summary).collect())
    }

    async fn device_health(&self, scope: &TenantScope, contact: ContactId, device: Uuid) -> Result<DeviceHealth, IntegrationError> {
        let mut tx = self.db.tenant_tx(scope.org_id).await.map_err(internal)?;
        let rows = directory::devices_for_contact(&mut tx, contact.0, None).await.map_err(internal)?;
        let d = rows.into_iter().find(|d| d.id == device).ok_or(IntegrationError::NotAvailable)?;
        let h = &d.health;
        let f = |k: &str| h[k].as_f64().map(|v| v as f32);
        Ok(DeviceHealth {
            hostname: d.hostname,
            online: d.online,
            last_seen_at: d.last_seen_at,
            os: d.os,
            cpu_percent: f("cpu_percent"),
            memory_percent: f("memory_percent"),
            disk_free_percent: f("disk_free_percent"),
            pending_reboot: h["pending_reboot"].as_bool(),
            notes: h["notes"].as_array().map(|a| a.iter().filter_map(|n| n.as_str().map(String::from)).collect()).unwrap_or_default(),
            provider: IntegrationKind::Demo,
        })
    }

    async fn active_alerts(&self, scope: &TenantScope, customer: CustomerId) -> Result<Vec<MonitoringAlert>, IntegrationError> {
        if scope.customer_id.is_some_and(|c| c != customer) {
            return Err(IntegrationError::NotAvailable);
        }
        let mut tx = self.db.tenant_tx(scope.org_id).await.map_err(internal)?;
        let rows = directory::list_alerts(&mut tx, Some(customer.0), true).await.map_err(internal)?;
        Ok(rows
            .into_iter()
            .map(|a| MonitoringAlert {
                id: a.id.to_string(),
                hostname: a.hostname,
                severity: a.severity,
                title: a.title,
                raised_at: a.raised_at,
                provider: IntegrationKind::Demo,
            })
            .collect())
    }
}

/// Used when an organization has no RMM configured.
pub struct NoRmm;

#[async_trait]
impl RmmProvider for NoRmm {
    fn kind(&self) -> IntegrationKind {
        IntegrationKind::Local
    }
    fn display_name(&self) -> &str {
        "No RMM configured"
    }
    async fn find_devices_for_contact(
        &self,
        _: &TenantScope,
        _: ContactId,
        _: Option<&str>,
    ) -> Result<Vec<DeviceSummary>, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
    async fn device_health(&self, _: &TenantScope, _: ContactId, _: Uuid) -> Result<DeviceHealth, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
    async fn active_alerts(&self, _: &TenantScope, _: CustomerId) -> Result<Vec<MonitoringAlert>, IntegrationError> {
        Err(IntegrationError::NotConfigured)
    }
}
