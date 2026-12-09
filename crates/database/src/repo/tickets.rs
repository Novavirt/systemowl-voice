//! Local ticketing storage and callback requests.

use super::Conn;
use crate::{DbError, DbResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct TicketRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub reference: String,
    #[schema(value_type = Option<String>)]
    pub customer_id: Option<Uuid>,
    pub customer_name: Option<String>,
    #[schema(value_type = Option<String>)]
    pub contact_id: Option<Uuid>,
    pub contact_name: Option<String>,
    pub subject: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub category: Option<String>,
    pub source: String,
    #[schema(value_type = Option<String>)]
    pub source_call_id: Option<Uuid>,
    pub restricted_intake: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_public_note: Option<String>,
}

const TICKET_SELECT: &str = "SELECT t.id, t.reference, t.customer_id, cu.name AS customer_name, t.contact_id,
    (ct.first_name || ' ' || ct.last_name) AS contact_name, t.subject, t.description, t.status, t.priority, t.category,
    t.source, t.source_call_id, t.restricted_intake, t.created_at, t.updated_at,
    (SELECT n.body FROM ticket_notes n WHERE n.ticket_id = t.id AND n.is_public ORDER BY n.created_at DESC LIMIT 1) AS last_public_note
    FROM support_tickets t LEFT JOIN customers cu ON cu.id = t.customer_id LEFT JOIN contacts ct ON ct.id = t.contact_id";

pub struct NewTicketRow<'a> {
    pub org: Uuid,
    pub customer_id: Option<Uuid>,
    pub contact_id: Option<Uuid>,
    pub subject: &'a str,
    pub description: &'a str,
    pub priority: &'a str,
    pub category: Option<&'a str>,
    pub source: &'a str,
    pub source_call_id: Option<Uuid>,
    pub restricted_intake: bool,
    pub idempotency_key: Option<&'a str>,
}

/// Create a ticket. With an idempotency key, a retry returns the original ticket.
pub async fn create_ticket(c: &mut Conn, t: &NewTicketRow<'_>) -> DbResult<TicketRow> {
    if let Some(k) = t.idempotency_key
        && let Some(existing) = sqlx::query_as::<_, TicketRow>(sqlx::AssertSqlSafe(format!("{TICKET_SELECT} WHERE t.idempotency_key = $1")))
            .bind(k)
            .fetch_optional(&mut *c)
            .await?
    {
        return Ok(existing);
    }
    let number: i64 = sqlx::query_scalar(
        "INSERT INTO ticket_sequences (organization_id, next_number) VALUES ($1, 1002)
         ON CONFLICT (organization_id) DO UPDATE SET next_number = ticket_sequences.next_number + 1
         RETURNING next_number - 1",
    )
    .bind(t.org)
    .fetch_one(&mut *c)
    .await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO support_tickets (id, organization_id, customer_id, contact_id, number, reference, subject, description, priority,
            category, source, source_call_id, restricted_intake, idempotency_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(id)
    .bind(t.org)
    .bind(t.customer_id)
    .bind(t.contact_id)
    .bind(number)
    .bind(format!("T-{number}"))
    .bind(t.subject)
    .bind(t.description)
    .bind(t.priority)
    .bind(t.category)
    .bind(t.source)
    .bind(t.source_call_id)
    .bind(t.restricted_intake)
    .bind(t.idempotency_key)
    .execute(&mut *c)
    .await
    .map_err(DbError::from_sqlx)?;
    get_ticket(c, id).await?.ok_or(DbError::NotFound)
}

pub async fn get_ticket(c: &mut Conn, id: Uuid) -> DbResult<Option<TicketRow>> {
    Ok(sqlx::query_as::<_, TicketRow>(sqlx::AssertSqlSafe(format!("{TICKET_SELECT} WHERE t.id = $1"))).bind(id).fetch_optional(c).await?)
}

/// A ticket by reference, only if owned by `contact` and not a restricted intake.
pub async fn ticket_for_contact(c: &mut Conn, contact: Uuid, reference: &str) -> DbResult<Option<TicketRow>> {
    let r = normalize_reference(reference);
    Ok(sqlx::query_as::<_, TicketRow>(sqlx::AssertSqlSafe(format!(
        "{TICKET_SELECT} WHERE t.contact_id = $1 AND upper(t.reference) = $2 AND NOT t.restricted_intake"
    )))
    .bind(contact)
    .bind(r)
    .fetch_optional(c)
    .await?)
}

/// Normalise spoken references: "t 1 0 4 2", "ticket 1042", "T-1042" → "T-1042".
pub fn normalize_reference(s: &str) -> String {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    format!("T-{digits}")
}

pub async fn tickets_for_contact(c: &mut Conn, contact: Uuid, open_only: bool, limit: i64) -> DbResult<Vec<TicketRow>> {
    Ok(sqlx::query_as::<_, TicketRow>(sqlx::AssertSqlSafe(format!(
        "{TICKET_SELECT} WHERE t.contact_id = $1 AND NOT t.restricted_intake
           AND (NOT $2 OR t.status NOT IN ('resolved', 'closed'))
         ORDER BY t.updated_at DESC LIMIT $3"
    )))
    .bind(contact)
    .bind(open_only)
    .bind(limit)
    .fetch_all(c)
    .await?)
}

pub async fn list_tickets(c: &mut Conn, status: Option<&str>, customer: Option<Uuid>, limit: i64) -> DbResult<Vec<TicketRow>> {
    Ok(sqlx::query_as::<_, TicketRow>(sqlx::AssertSqlSafe(format!(
        "{TICKET_SELECT} WHERE ($1::text IS NULL OR t.status = $1) AND ($2::uuid IS NULL OR t.customer_id = $2)
         ORDER BY t.updated_at DESC LIMIT $3"
    )))
    .bind(status)
    .bind(customer)
    .bind(limit)
    .fetch_all(c)
    .await?)
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct TicketUpdate {
    pub status: Option<String>,
    pub priority: Option<String>,
    pub subject: Option<String>,
}

pub async fn update_ticket(c: &mut Conn, id: Uuid, u: &TicketUpdate) -> DbResult<Option<TicketRow>> {
    let n = sqlx::query(
        "UPDATE support_tickets SET status = coalesce($2, status), priority = coalesce($3, priority), subject = coalesce($4, subject),
            updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&u.status)
    .bind(&u.priority)
    .bind(&u.subject)
    .execute(&mut *c)
    .await
    .map_err(DbError::from_sqlx)?
    .rows_affected();
    if n == 0 {
        return Ok(None);
    }
    get_ticket(c, id).await
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct NoteRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub author_kind: String,
    pub author_name: Option<String>,
    pub body: String,
    pub is_public: bool,
    pub created_at: DateTime<Utc>,
}

pub async fn notes(c: &mut Conn, ticket: Uuid) -> DbResult<Vec<NoteRow>> {
    Ok(sqlx::query_as::<_, NoteRow>(
        "SELECT n.id, n.author_kind, u.display_name AS author_name, n.body, n.is_public, n.created_at
         FROM ticket_notes n LEFT JOIN users u ON u.id = n.author_user_id WHERE n.ticket_id = $1 ORDER BY n.created_at",
    )
    .bind(ticket)
    .fetch_all(c)
    .await?)
}

#[allow(clippy::too_many_arguments)]
pub async fn add_note(
    c: &mut Conn,
    org: Uuid,
    ticket: Uuid,
    author_kind: &str,
    author: Option<Uuid>,
    body: &str,
    public: bool,
    idempotency_key: Option<&str>,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO ticket_notes (id, organization_id, ticket_id, author_kind, author_user_id, body, is_public, idempotency_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (organization_id, idempotency_key) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(ticket)
    .bind(author_kind)
    .bind(author)
    .bind(body)
    .bind(public)
    .bind(idempotency_key)
    .execute(&mut *c)
    .await?;
    sqlx::query("UPDATE support_tickets SET updated_at = now() WHERE id = $1").bind(ticket).execute(c).await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct CallbackRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = Option<String>)]
    pub call_session_id: Option<Uuid>,
    pub customer_name: Option<String>,
    pub contact_name: Option<String>,
    pub phone: String,
    pub reason: String,
    pub priority: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[allow(clippy::too_many_arguments)]
pub async fn create_callback(
    c: &mut Conn,
    org: Uuid,
    call: Option<Uuid>,
    customer: Option<Uuid>,
    contact: Option<Uuid>,
    phone: &str,
    reason: &str,
    priority: &str,
    key: Option<&str>,
) -> DbResult<Uuid> {
    if let Some(k) = key
        && let Some(id) = sqlx::query_scalar::<_, Uuid>("SELECT id FROM callback_requests WHERE idempotency_key = $1")
            .bind(k)
            .fetch_optional(&mut *c)
            .await?
    {
        return Ok(id);
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO callback_requests (id, organization_id, call_session_id, customer_id, contact_id, phone, reason, priority, idempotency_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(org)
    .bind(call)
    .bind(customer)
    .bind(contact)
    .bind(phone)
    .bind(reason)
    .bind(priority)
    .bind(key)
    .execute(c)
    .await
    .map_err(DbError::from_sqlx)?;
    Ok(id)
}

pub async fn list_callbacks(c: &mut Conn, status: Option<&str>) -> DbResult<Vec<CallbackRow>> {
    Ok(sqlx::query_as::<_, CallbackRow>(
        "SELECT cb.id, cb.call_session_id, cu.name AS customer_name, (ct.first_name || ' ' || ct.last_name) AS contact_name,
                cb.phone, cb.reason, cb.priority, cb.status, cb.created_at
         FROM callback_requests cb LEFT JOIN customers cu ON cu.id = cb.customer_id LEFT JOIN contacts ct ON ct.id = cb.contact_id
         WHERE ($1::text IS NULL OR cb.status = $1) ORDER BY cb.created_at DESC LIMIT 500",
    )
    .bind(status)
    .fetch_all(c)
    .await?)
}

pub async fn set_callback_status(c: &mut Conn, id: Uuid, status: &str) -> DbResult<bool> {
    Ok(sqlx::query("UPDATE callback_requests SET status = $2, completed_at = CASE WHEN $2 = 'open' THEN NULL ELSE now() END WHERE id = $1")
        .bind(id)
        .bind(status)
        .execute(c)
        .await
        .map_err(DbError::from_sqlx)?
        .rows_affected()
        > 0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn references() {
        assert_eq!(super::normalize_reference("t 1 0 4 2"), "T-1042");
        assert_eq!(super::normalize_reference("T-1042"), "T-1042");
        assert_eq!(super::normalize_reference("ticket number 1042"), "T-1042");
    }
}
