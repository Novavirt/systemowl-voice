//! Call sessions, events, transcripts, summaries, tool executions, and
//! caller verification challenges.

use super::Conn;
use crate::tokens::hash_code;
use crate::{DbError, DbResult};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct NewCall<'a> {
    pub id: Uuid,
    pub org: Uuid,
    pub agent_id: Option<Uuid>,
    pub agent_version_id: Option<Uuid>,
    pub number_id: Option<Uuid>,
    pub provider: &'a str,
    pub provider_call_id: &'a str,
    pub from: &'a str,
    pub to: &'a str,
    pub status: &'a str,
}

/// Create (or fetch, on webhook retry) the call session for a provider call.
pub async fn create_call(c: &mut Conn, n: &NewCall<'_>) -> DbResult<Uuid> {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO call_sessions (id, organization_id, agent_id, agent_version_id, telephone_number_id, provider, provider_call_id,
            from_number, to_number, status)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT (provider, provider_call_id) DO UPDATE SET provider = EXCLUDED.provider
         RETURNING id",
    )
    .bind(n.id)
    .bind(n.org)
    .bind(n.agent_id)
    .bind(n.agent_version_id)
    .bind(n.number_id)
    .bind(n.provider)
    .bind(n.provider_call_id)
    .bind(n.from)
    .bind(n.to)
    .bind(n.status)
    .fetch_one(c)
    .await
    .map_err(DbError::from_sqlx)?;
    Ok(id)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CallRef {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub agent_id: Option<Uuid>,
    pub agent_version_id: Option<Uuid>,
    pub telephone_number_id: Option<Uuid>,
    pub provider_call_id: String,
    pub from_number: String,
    pub to_number: String,
    pub status: String,
    pub escalation: Option<serde_json::Value>,
}

/// Privileged lookup by internal ID (used to authenticate the relay WebSocket,
/// before tenant context is known). Must run in `system_tx`.
pub async fn call_ref(c: &mut Conn, id: Uuid) -> DbResult<Option<CallRef>> {
    Ok(sqlx::query_as::<_, CallRef>(
        "SELECT id, organization_id, agent_id, agent_version_id, telephone_number_id, provider_call_id, from_number, to_number, status, escalation
         FROM call_sessions WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(c)
    .await?)
}

pub async fn call_ref_by_provider_id(c: &mut Conn, provider: &str, provider_call_id: &str) -> DbResult<Option<CallRef>> {
    Ok(sqlx::query_as::<_, CallRef>(
        "SELECT id, organization_id, agent_id, agent_version_id, telephone_number_id, provider_call_id, from_number, to_number, status, escalation
         FROM call_sessions WHERE provider = $1 AND provider_call_id = $2",
    )
    .bind(provider)
    .bind(provider_call_id)
    .fetch_optional(c)
    .await?)
}

pub struct CallCompletion<'a> {
    pub status: &'a str,
    pub outcome: &'a str,
    pub end_reason: Option<serde_json::Value>,
    pub escalation: Option<serde_json::Value>,
    pub customer_id: Option<Uuid>,
    pub contact_id: Option<Uuid>,
    pub verification_level: &'a str,
    pub ai_input_tokens: i64,
    pub ai_output_tokens: i64,
    pub tool_calls: i32,
    pub interruptions: i32,
    pub transcript_retention_days: Option<i32>,
    /// The caller opted out of transcription (sticky; triggers deletion).
    pub transcript_opt_out: bool,
}

pub async fn complete_ai_session(c: &mut Conn, id: Uuid, d: &CallCompletion<'_>) -> DbResult<()> {
    sqlx::query(
        "UPDATE call_sessions SET status = $2, outcome = $3, end_reason = $4, escalation = coalesce($5, escalation),
            customer_id = $6, contact_id = $7, verification_level = $8,
            ai_input_tokens = $9, ai_output_tokens = $10, tool_calls = $11, interruptions = $12,
            transcript_expires_at = CASE WHEN $13::int IS NULL THEN NULL ELSE now() + make_interval(days => $13::int) END,
            transcript_opt_out = transcript_opt_out OR $14
         WHERE id = $1",
    )
    .bind(id)
    .bind(d.status)
    .bind(d.outcome)
    .bind(&d.end_reason)
    .bind(&d.escalation)
    .bind(d.customer_id)
    .bind(d.contact_id)
    .bind(d.verification_level)
    .bind(d.ai_input_tokens)
    .bind(d.ai_output_tokens)
    .bind(d.tool_calls)
    .bind(d.interruptions)
    .bind(d.transcript_retention_days)
    .bind(d.transcript_opt_out)
    .execute(c)
    .await?;
    Ok(())
}

/// Final telephony status (from the provider's status callback). Returns
/// `true` only the first time (duplicate or replayed callbacks are no-ops).
pub async fn mark_ended(c: &mut Conn, id: Uuid, status: Option<&str>, duration: Option<i32>) -> DbResult<bool> {
    Ok(sqlx::query(
        "UPDATE call_sessions SET ended_at = now(),
            duration_seconds = coalesce($3, duration_seconds, extract(epoch FROM (now() - started_at))::int),
            status = CASE WHEN status IN ('ringing', 'in_progress') THEN coalesce($2, 'completed') ELSE status END
         WHERE id = $1 AND ended_at IS NULL",
    )
    .bind(id)
    .bind(status)
    .bind(duration)
    .execute(c)
    .await?
    .rows_affected()
        == 1)
}

pub async fn set_status(c: &mut Conn, id: Uuid, status: &str, outcome: Option<&str>) -> DbResult<()> {
    sqlx::query("UPDATE call_sessions SET status = $2, outcome = coalesce($3, outcome) WHERE id = $1")
        .bind(id)
        .bind(status)
        .bind(outcome)
        .execute(c)
        .await?;
    Ok(())
}

pub async fn add_event(c: &mut Conn, org: Uuid, call: Uuid, kind: &str, data: serde_json::Value) -> DbResult<()> {
    sqlx::query("INSERT INTO call_events (id, organization_id, call_session_id, kind, data) VALUES ($1, $2, $3, $4, $5)")
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(call)
        .bind(kind)
        .bind(data)
        .execute(c)
        .await?;
    Ok(())
}

pub async fn add_transcript_line(
    c: &mut Conn,
    org: Uuid,
    call: Uuid,
    seq: i32,
    speaker: &str,
    text: &str,
    interrupted: bool,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO call_transcripts (id, organization_id, call_session_id, seq, speaker, text, interrupted) VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (call_session_id, seq) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(call)
    .bind(seq)
    .bind(speaker)
    .bind(text)
    .bind(interrupted)
    .execute(c)
    .await?;
    Ok(())
}

pub async fn save_summary(
    c: &mut Conn,
    org: Uuid,
    call: Uuid,
    summary: &serde_json::Value,
    by: &str,
    content_derived: bool,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO call_summaries (id, organization_id, call_session_id, summary, generated_by, content_derived) VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (call_session_id) DO UPDATE SET summary = EXCLUDED.summary, generated_by = EXCLUDED.generated_by,
            content_derived = EXCLUDED.content_derived",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(call)
    .bind(summary)
    .bind(by)
    .bind(content_derived)
    .execute(c)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn record_tool(
    c: &mut Conn,
    org: Uuid,
    call: Uuid,
    tool: &str,
    status: &str,
    duration_ms: i32,
    input: &serde_json::Value,
    output: &str,
    key: Option<&str>,
    level: &str,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO tool_executions (id, organization_id, call_session_id, tool, status, duration_ms, input, output_summary, idempotency_key, verification_level)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(call)
    .bind(tool)
    .bind(status)
    .bind(duration_ms)
    .bind(input)
    .bind(output)
    .bind(key)
    .bind(level)
    .execute(c)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct CallListRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub provider_call_id: String,
    pub from_number: String,
    pub to_number: String,
    pub agent_name: Option<String>,
    pub customer_name: Option<String>,
    pub contact_name: Option<String>,
    pub status: String,
    pub outcome: Option<String>,
    pub verification_level: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_seconds: Option<i32>,
    pub tickets: i64,
}

pub async fn list_calls(c: &mut Conn, status: Option<&str>, limit: i64, offset: i64) -> DbResult<Vec<CallListRow>> {
    Ok(sqlx::query_as::<_, CallListRow>(
        "SELECT cs.id, cs.provider_call_id, cs.from_number, cs.to_number, a.name AS agent_name, cu.name AS customer_name,
                (ct.first_name || ' ' || ct.last_name) AS contact_name, cs.status, cs.outcome, cs.verification_level,
                cs.started_at, cs.ended_at, cs.duration_seconds,
                (SELECT count(*) FROM support_tickets t WHERE t.source_call_id = cs.id) AS tickets
         FROM call_sessions cs
         LEFT JOIN voice_agents a ON a.id = cs.agent_id
         LEFT JOIN customers cu ON cu.id = cs.customer_id
         LEFT JOIN contacts ct ON ct.id = cs.contact_id
         WHERE ($1::text IS NULL OR cs.status = $1)
         ORDER BY cs.started_at DESC LIMIT $2 OFFSET $3",
    )
    .bind(status)
    .bind(limit)
    .bind(offset)
    .fetch_all(c)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct TranscriptLine {
    pub seq: i32,
    pub speaker: String,
    pub text: String,
    pub interrupted: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct ToolExecutionRow {
    pub tool: String,
    pub status: String,
    pub duration_ms: i32,
    #[schema(value_type = Object)]
    pub input: serde_json::Value,
    pub output_summary: String,
    pub verification_level: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct CallEventRow {
    pub kind: String,
    #[schema(value_type = Object)]
    pub data: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct CallDetail {
    #[serde(flatten)]
    pub call: CallListRow,
    #[schema(value_type = Option<Object>)]
    pub end_reason: Option<serde_json::Value>,
    #[schema(value_type = Option<Object>)]
    pub escalation: Option<serde_json::Value>,
    pub ai_input_tokens: i64,
    pub ai_output_tokens: i64,
    pub tool_calls: i32,
    pub interruptions: i32,
    #[schema(value_type = Option<Object>)]
    pub summary: Option<serde_json::Value>,
    /// `None` when the viewer lacks transcript permission.
    pub transcript: Option<Vec<TranscriptLine>>,
    pub tool_executions: Vec<ToolExecutionRow>,
    pub events: Vec<CallEventRow>,
}

pub async fn call_detail(c: &mut Conn, id: Uuid, include_transcript: bool) -> DbResult<Option<CallDetail>> {
    let Some(call) = sqlx::query_as::<_, CallListRow>(
        "SELECT cs.id, cs.provider_call_id, cs.from_number, cs.to_number, a.name AS agent_name, cu.name AS customer_name,
                (ct.first_name || ' ' || ct.last_name) AS contact_name, cs.status, cs.outcome, cs.verification_level,
                cs.started_at, cs.ended_at, cs.duration_seconds,
                (SELECT count(*) FROM support_tickets t WHERE t.source_call_id = cs.id) AS tickets
         FROM call_sessions cs LEFT JOIN voice_agents a ON a.id = cs.agent_id
         LEFT JOIN customers cu ON cu.id = cs.customer_id LEFT JOIN contacts ct ON ct.id = cs.contact_id
         WHERE cs.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *c)
    .await?
    else {
        return Ok(None);
    };
    let (end_reason, escalation, ai_in, ai_out, tool_calls, interruptions): (
        Option<serde_json::Value>,
        Option<serde_json::Value>,
        i64,
        i64,
        i32,
        i32,
    ) = sqlx::query_as(
        "SELECT end_reason, escalation, ai_input_tokens, ai_output_tokens, tool_calls, interruptions FROM call_sessions WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&mut *c)
    .await?;
    let summary: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT summary FROM call_summaries WHERE call_session_id = $1").bind(id).fetch_optional(&mut *c).await?;
    let transcript = if include_transcript {
        Some(
            sqlx::query_as::<_, TranscriptLine>(
                "SELECT seq, speaker, text, interrupted, created_at FROM call_transcripts WHERE call_session_id = $1 ORDER BY seq",
            )
            .bind(id)
            .fetch_all(&mut *c)
            .await?,
        )
    } else {
        None
    };
    let tool_executions = sqlx::query_as::<_, ToolExecutionRow>(
        "SELECT tool, status, duration_ms, input, output_summary, verification_level, created_at FROM tool_executions
         WHERE call_session_id = $1 ORDER BY created_at",
    )
    .bind(id)
    .fetch_all(&mut *c)
    .await?;
    let events =
        sqlx::query_as::<_, CallEventRow>("SELECT kind, data, created_at FROM call_events WHERE call_session_id = $1 ORDER BY created_at")
            .bind(id)
            .fetch_all(c)
            .await?;
    Ok(Some(CallDetail {
        call,
        end_reason,
        escalation,
        ai_input_tokens: ai_in,
        ai_output_tokens: ai_out,
        tool_calls,
        interruptions,
        summary,
        transcript: if include_transcript { transcript } else { None },
        tool_executions,
        events,
    }))
}

pub async fn delete_transcript(c: &mut Conn, call: Uuid) -> DbResult<u64> {
    Ok(sqlx::query("DELETE FROM call_transcripts WHERE call_session_id = $1").bind(call).execute(c).await?.rows_affected())
}

/// Serialize call admission for one organization for the rest of the
/// transaction, so concurrent webhooks cannot all pass the limit checks.
pub async fn lock_admission(c: &mut Conn, org: Uuid) -> DbResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('systemowl:admission:' || $1::text, 0))").bind(org).execute(c).await?;
    Ok(())
}

/// Serialize admission platform-wide (only taken when platform-wide limits are
/// configured, e.g. the hosted demonstration environment). Always acquired
/// *before* the per-org lock to avoid lock-order inversions.
pub async fn lock_platform_admission(c: &mut Conn) -> DbResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('systemowl:admission:platform', 0))").execute(c).await?;
    Ok(())
}

/// Calls occupying capacity: connected calls (bounded by the 2 h maximum call
/// length) plus calls that were admitted in the last 2 minutes and are still
/// waiting for their relay connection.
pub async fn active_call_count(c: &mut Conn) -> DbResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM call_sessions
         WHERE (status = 'in_progress' AND started_at > now() - interval '3 hours')
            OR (status = 'ringing' AND started_at > now() - interval '2 minutes')",
    )
    .fetch_one(c)
    .await?)
}

/// Atomically claim the single ConversationRelay connection for a call.
/// Fails if the call is not freshly admitted, was already claimed (replay or
/// duplicate socket), or is terminal.
pub async fn claim_relay(c: &mut Conn, id: Uuid, session_id: &str) -> DbResult<bool> {
    Ok(sqlx::query(
        "UPDATE call_sessions SET status = 'in_progress', provider_session_id = $2, connected_at = now(), relay_claimed_at = now()
         WHERE id = $1 AND status = 'ringing' AND relay_claimed_at IS NULL AND started_at > now() - interval '10 minutes'",
    )
    .bind(id)
    .bind(session_id)
    .execute(c)
    .await?
    .rows_affected()
        == 1)
}

/// Record a caller's transcript opt-out. Setting the flag deletes stored
/// lines in the same transaction (trigger), and the insert trigger blocks new
/// ones. The explicit delete is belt-and-braces. Returns lines remaining
/// (must be 0).
pub async fn opt_out_transcript(c: &mut Conn, id: Uuid) -> DbResult<i64> {
    sqlx::query("UPDATE call_sessions SET transcript_opt_out = true WHERE id = $1").bind(id).execute(&mut *c).await?;
    sqlx::query("DELETE FROM call_transcripts WHERE call_session_id = $1").bind(id).execute(&mut *c).await?;
    Ok(sqlx::query_scalar("SELECT count(*) FROM call_transcripts WHERE call_session_id = $1").bind(id).fetch_one(c).await?)
}

pub fn is_terminal(status: &str) -> bool {
    matches!(status, "completed" | "transferred" | "failed" | "rejected")
}

/// Calls from one caller number in the last hour (per-caller limit).
pub async fn recent_calls_from(c: &mut Conn, from: &str) -> DbResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM call_sessions WHERE from_number = $1 AND started_at > now() - interval '1 hour'")
        .bind(from)
        .fetch_one(c)
        .await?)
}

// ---------------------------------------------------------------------------
// Caller verification challenges
// ---------------------------------------------------------------------------

/// Lock a contact row for the rest of the transaction so concurrent
/// verification requests are serialized (limits can't be raced).
pub async fn lock_contact(c: &mut Conn, contact: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("SELECT 1 FROM contacts WHERE id = $1 FOR UPDATE").bind(contact).fetch_optional(c).await?.is_some())
}

/// Number of challenges issued for a contact in the last hour.
pub async fn recent_challenges(c: &mut Conn, contact: Uuid) -> DbResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM contact_verifications WHERE contact_id = $1 AND created_at > now() - interval '1 hour'")
        .bind(contact)
        .fetch_one(c)
        .await?)
}

pub async fn create_challenge(
    c: &mut Conn,
    org: Uuid,
    contact: Uuid,
    call: Uuid,
    code: &str,
    pepper: &str,
    ttl_seconds: i64,
    max_attempts: i32,
) -> DbResult<Uuid> {
    // Supersede earlier unconsumed challenges for this contact.
    sqlx::query("UPDATE contact_verifications SET consumed_at = now() WHERE contact_id = $1 AND consumed_at IS NULL")
        .bind(contact)
        .execute(&mut *c)
        .await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO contact_verifications (id, organization_id, contact_id, call_session_id, channel, code_hash, max_attempts, expires_at)
         VALUES ($1, $2, $3, $4, 'email', $5, $6, now() + make_interval(secs => $7))",
    )
    .bind(id)
    .bind(org)
    .bind(contact)
    .bind(call)
    .bind(hash_code(&id, code, pepper))
    .bind(max_attempts)
    .bind(ttl_seconds as f64)
    .execute(c)
    .await?;
    Ok(id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChallengeResult {
    Valid,
    Invalid,
    Unavailable,
}

/// Check a code against the active challenge for (contact, call). Single use;
/// attempts are counted and limited; expired challenges never validate.
pub async fn check_challenge(c: &mut Conn, contact: Uuid, call: Uuid, code: &str, pepper: &str) -> DbResult<ChallengeResult> {
    let row: Option<(Uuid, String, i32, i32)> = sqlx::query_as(
        "SELECT id, code_hash, attempts, max_attempts FROM contact_verifications
         WHERE contact_id = $1 AND call_session_id = $2 AND consumed_at IS NULL AND expires_at > now()
         ORDER BY created_at DESC LIMIT 1 FOR UPDATE",
    )
    .bind(contact)
    .bind(call)
    .fetch_optional(&mut *c)
    .await?;
    let Some((id, hash, attempts, max)) = row else { return Ok(ChallengeResult::Unavailable) };
    if attempts >= max {
        sqlx::query("UPDATE contact_verifications SET consumed_at = now() WHERE id = $1").bind(id).execute(c).await?;
        return Ok(ChallengeResult::Unavailable);
    }
    let ok: bool = {
        use subtle_eq::ct_eq;
        ct_eq(hash_code(&id, code, pepper).as_bytes(), hash.as_bytes())
    };
    if ok {
        sqlx::query("UPDATE contact_verifications SET consumed_at = now(), attempts = attempts + 1 WHERE id = $1")
            .bind(id)
            .execute(c)
            .await?;
        Ok(ChallengeResult::Valid)
    } else {
        let n: i32 = sqlx::query_scalar("UPDATE contact_verifications SET attempts = attempts + 1 WHERE id = $1 RETURNING attempts")
            .bind(id)
            .fetch_one(&mut *c)
            .await?;
        if n >= max {
            sqlx::query("UPDATE contact_verifications SET consumed_at = now() WHERE id = $1").bind(id).execute(c).await?;
            return Ok(ChallengeResult::Unavailable);
        }
        Ok(ChallengeResult::Invalid)
    }
}

mod subtle_eq {
    /// Constant-time byte comparison.
    pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}
