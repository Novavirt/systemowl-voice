//! Usage tracking with estimated costs, dashboard metrics, audit logs, and
//! retention workflows.

use super::Conn;
use crate::DbResult;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

/// Record a usage metric; cost is *estimated* from `provider_pricing`.
pub async fn record(c: &mut Conn, org: Uuid, call: Option<Uuid>, metric: &str, quantity: f64, provider: &str, model: &str) -> DbResult<()> {
    if quantity <= 0.0 {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO usage_records (id, organization_id, call_session_id, metric, quantity, provider, model, estimated_cost_usd)
         VALUES ($1, $2, $3, $4, $5::numeric, $6, $7,
            $5::numeric * (SELECT unit_price_usd FROM provider_pricing p
                  WHERE p.provider = $6 AND p.metric = $4 AND (p.model = $7 OR p.model = '' OR $4 = 'call_seconds')
                    AND p.effective_from <= now()
                  ORDER BY (p.model = $7) DESC, p.effective_from DESC LIMIT 1))",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(call)
    .bind(metric)
    .bind(quantity)
    .bind(provider)
    .bind(model)
    .execute(c)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct UsageSummaryRow {
    pub metric: String,
    pub provider: String,
    pub model: String,
    pub quantity: f64,
    /// Estimated, not an invoice amount.
    pub estimated_cost_usd: Option<f64>,
}

pub async fn summary(c: &mut Conn, from: DateTime<Utc>, to: DateTime<Utc>) -> DbResult<Vec<UsageSummaryRow>> {
    Ok(sqlx::query_as::<_, UsageSummaryRow>(
        "SELECT metric, provider, model, sum(quantity)::float8 AS quantity, sum(estimated_cost_usd)::float8 AS estimated_cost_usd
         FROM usage_records WHERE recorded_at >= $1 AND recorded_at < $2
         GROUP BY metric, provider, model ORDER BY metric, provider, model",
    )
    .bind(from)
    .bind(to)
    .fetch_all(c)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct DailyUsageRow {
    pub day: chrono::NaiveDate,
    pub calls: i64,
    pub ai_tokens: f64,
    pub estimated_cost_usd: f64,
}

pub async fn daily(c: &mut Conn, days: i32) -> DbResult<Vec<DailyUsageRow>> {
    Ok(sqlx::query_as::<_, DailyUsageRow>(
        "WITH d AS (SELECT generate_series(current_date - ($1::int - 1), current_date, interval '1 day')::date AS day)
         SELECT d.day,
            (SELECT count(*) FROM call_sessions cs WHERE cs.started_at::date = d.day) AS calls,
            coalesce((SELECT sum(quantity) FROM usage_records u WHERE u.recorded_at::date = d.day AND u.metric IN ('ai_input_tokens', 'ai_output_tokens')), 0)::float8 AS ai_tokens,
            coalesce((SELECT sum(estimated_cost_usd) FROM usage_records u WHERE u.recorded_at::date = d.day), 0)::float8 AS estimated_cost_usd
         FROM d ORDER BY d.day",
    )
    .bind(days.clamp(1, 366))
    .fetch_all(c)
    .await?)
}

/// Platform-wide totals across all tenants, for hosted-demo protection:
/// (active calls, AI tokens today, estimated spend today). Elevates to
/// privileged visibility for these aggregate reads only, then restores the
/// tenant scope. Reviewed privileged path (aggregates only, no row data).
pub async fn platform_totals(c: &mut Conn) -> DbResult<(i64, f64, f64)> {
    let org: Option<String> = sqlx::query_scalar("SELECT current_setting('app.org_id', true)").fetch_one(&mut *c).await?;
    sqlx::query("SELECT set_config('app.privileged', 'on', true)").execute(&mut *c).await?;
    let r: Result<(i64, f64, f64), sqlx::Error> = sqlx::query_as(
        "SELECT
            (SELECT count(*) FROM call_sessions
              WHERE (status = 'in_progress' AND started_at > now() - interval '3 hours')
                 OR (status = 'ringing' AND started_at > now() - interval '2 minutes')),
            coalesce((SELECT sum(quantity) FROM usage_records WHERE recorded_at >= date_trunc('day', now())
                        AND metric IN ('ai_input_tokens', 'ai_output_tokens')), 0)::float8,
            coalesce((SELECT sum(estimated_cost_usd) FROM usage_records WHERE recorded_at >= date_trunc('day', now())), 0)::float8",
    )
    .fetch_one(&mut *c)
    .await;
    sqlx::query("SELECT set_config('app.privileged', '', true), set_config('app.org_id', $1, true)")
        .bind(org.unwrap_or_default())
        .execute(&mut *c)
        .await?;
    Ok(r?)
}

/// AI tokens and estimated spend so far today (UTC) for limit enforcement.
pub async fn today_totals(c: &mut Conn) -> DbResult<(f64, f64)> {
    Ok(sqlx::query_as(
        "SELECT coalesce(sum(quantity) FILTER (WHERE metric IN ('ai_input_tokens', 'ai_output_tokens')), 0)::float8,
                coalesce(sum(estimated_cost_usd), 0)::float8
         FROM usage_records WHERE recorded_at >= date_trunc('day', now())",
    )
    .fetch_one(c)
    .await?)
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DashboardMetrics {
    pub calls_today: i64,
    pub average_duration_seconds: Option<f64>,
    pub tickets_created_today: i64,
    pub calls_escalated_today: i64,
    /// Calls that ended without a human transfer. Not the same as "resolved".
    pub calls_completed_without_transfer_today: i64,
    pub failed_calls_today: i64,
    pub active_calls: i64,
    pub open_callbacks: i64,
    pub estimated_cost_today_usd: f64,
    pub estimated_cost_30d_usd: f64,
    pub recent_activity: Vec<ActivityRow>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct ActivityRow {
    pub kind: String,
    pub title: String,
    #[schema(value_type = Option<String>)]
    pub ref_id: Option<Uuid>,
    pub at: DateTime<Utc>,
}

pub async fn dashboard(c: &mut Conn) -> DbResult<DashboardMetrics> {
    #[allow(clippy::type_complexity)]
    let (calls_today, avg, escalated, no_transfer, failed, active): (i64, Option<f64>, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),
                avg(duration_seconds)::float8,
                count(*) FILTER (WHERE status = 'transferred' OR escalation IS NOT NULL),
                count(*) FILTER (WHERE status = 'completed'),
                count(*) FILTER (WHERE status IN ('failed', 'rejected')),
                (SELECT count(*) FROM call_sessions WHERE status IN ('ringing', 'in_progress') AND started_at > now() - interval '2 hours')
         FROM call_sessions WHERE started_at >= date_trunc('day', now())",
    )
    .fetch_one(&mut *c)
    .await?;
    let tickets: i64 =
        sqlx::query_scalar("SELECT count(*) FROM support_tickets WHERE created_at >= date_trunc('day', now())").fetch_one(&mut *c).await?;
    let callbacks: i64 = sqlx::query_scalar("SELECT count(*) FROM callback_requests WHERE status = 'open'").fetch_one(&mut *c).await?;
    let (cost_today, cost_30): (f64, f64) = sqlx::query_as(
        "SELECT coalesce(sum(estimated_cost_usd) FILTER (WHERE recorded_at >= date_trunc('day', now())), 0)::float8,
                coalesce(sum(estimated_cost_usd), 0)::float8
         FROM usage_records WHERE recorded_at >= now() - interval '30 days'",
    )
    .fetch_one(&mut *c)
    .await?;
    let recent = sqlx::query_as::<_, ActivityRow>(
        "(SELECT 'call' AS kind, 'Call from ' || from_number || ' — ' || status AS title, id AS ref_id, started_at AS at
            FROM call_sessions ORDER BY started_at DESC LIMIT 8)
         UNION ALL
         (SELECT 'ticket', reference || ': ' || subject, id, created_at FROM support_tickets ORDER BY created_at DESC LIMIT 8)
         UNION ALL
         (SELECT 'callback', 'Callback requested: ' || left(reason, 60), id, created_at FROM callback_requests ORDER BY created_at DESC LIMIT 4)
         ORDER BY at DESC LIMIT 12",
    )
    .fetch_all(c)
    .await?;
    Ok(DashboardMetrics {
        calls_today,
        average_duration_seconds: avg,
        tickets_created_today: tickets,
        calls_escalated_today: escalated,
        calls_completed_without_transfer_today: no_transfer,
        failed_calls_today: failed,
        active_calls: active,
        open_callbacks: callbacks,
        estimated_cost_today_usd: cost_today,
        estimated_cost_30d_usd: cost_30,
        recent_activity: recent,
    })
}

// ---------------------------------------------------------------------------
// Audit
// ---------------------------------------------------------------------------

pub struct AuditEntry<'a> {
    pub org: Option<Uuid>,
    pub actor_kind: &'a str,
    pub actor_user_id: Option<Uuid>,
    pub action: &'a str,
    pub target_type: Option<&'a str>,
    pub target_id: Option<String>,
    pub metadata: serde_json::Value,
    pub ip: Option<&'a str>,
}

pub async fn audit(c: &mut Conn, e: AuditEntry<'_>) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO audit_logs (id, organization_id, actor_kind, actor_user_id, action, target_type, target_id, metadata, ip)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(Uuid::now_v7())
    .bind(e.org)
    .bind(e.actor_kind)
    .bind(e.actor_user_id)
    .bind(e.action)
    .bind(e.target_type)
    .bind(e.target_id)
    .bind(e.metadata)
    .bind(e.ip)
    .execute(c)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct AuditRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub actor_kind: String,
    pub actor_email: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    #[schema(value_type = Object)]
    pub metadata: serde_json::Value,
    pub ip: Option<String>,
    pub created_at: DateTime<Utc>,
}

pub async fn list_audit(c: &mut Conn, action: Option<&str>, limit: i64, before: Option<DateTime<Utc>>) -> DbResult<Vec<AuditRow>> {
    Ok(sqlx::query_as::<_, AuditRow>(
        "SELECT a.id, a.actor_kind, u.email AS actor_email, a.action, a.target_type, a.target_id, a.metadata, a.ip, a.created_at
         FROM audit_logs a LEFT JOIN users u ON u.id = a.actor_user_id
         WHERE ($1::text IS NULL OR a.action LIKE $1 || '%') AND ($3::timestamptz IS NULL OR a.created_at < $3)
         ORDER BY a.created_at DESC LIMIT $2",
    )
    .bind(action)
    .bind(limit)
    .bind(before)
    .fetch_all(c)
    .await?)
}

// ---------------------------------------------------------------------------
// Retention (privileged; run from `Db::system_tx("retention")`)
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Serialize)]
pub struct RetentionReport {
    pub transcripts_deleted: u64,
    pub verifications_deleted: u64,
    pub sessions_deleted: u64,
}

pub async fn apply_retention(c: &mut Conn) -> DbResult<RetentionReport> {
    let transcripts = sqlx::query(
        "DELETE FROM call_transcripts t USING call_sessions cs
         WHERE t.call_session_id = cs.id AND cs.transcript_expires_at IS NOT NULL AND cs.transcript_expires_at < now()",
    )
    .execute(&mut *c)
    .await?
    .rows_affected();
    let verifications = sqlx::query("DELETE FROM contact_verifications WHERE created_at < now() - interval '7 days'")
        .execute(&mut *c)
        .await?
        .rows_affected();
    let sessions =
        sqlx::query("DELETE FROM sessions WHERE expires_at < now() - interval '30 days' OR revoked_at < now() - interval '30 days'")
            .execute(&mut *c)
            .await?
            .rows_affected();
    sqlx::query("DELETE FROM email_tokens WHERE expires_at < now() - interval '7 days'").execute(&mut *c).await?;
    // Safety net: transcripts of opted-out calls (should already be gone).
    sqlx::query("DELETE FROM call_transcripts t USING call_sessions cs WHERE t.call_session_id = cs.id AND cs.transcript_opt_out")
        .execute(&mut *c)
        .await?;
    // Calls that never reached a terminal state (lost callbacks) are closed so
    // they stop occupying capacity and cannot be resumed.
    sqlx::query(
        "UPDATE call_sessions SET status = 'failed', outcome = coalesce(outcome, 'abandoned'), ended_at = coalesce(ended_at, now())
         WHERE (status = 'ringing' AND started_at < now() - interval '15 minutes')
            OR (status = 'in_progress' AND started_at < now() - interval '3 hours')",
    )
    .execute(&mut *c)
    .await?;
    Ok(RetentionReport { transcripts_deleted: transcripts, verifications_deleted: verifications, sessions_deleted: sessions })
}
