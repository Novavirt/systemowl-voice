//! Business hours schedules, escalation policies, and escalation destinations.

use super::Conn;
use crate::{DbError, DbResult};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use systemowl_domain::escalation::EscalationPolicy;
use systemowl_domain::hours::{Closure, Day, Holiday, Schedule, Window};
use uuid::Uuid;

fn day_num(d: Day) -> i16 {
    Day::ALL.iter().position(|x| *x == d).map(|p| p as i16 + 1).unwrap_or(1)
}

fn num_day(n: i16) -> Day {
    Day::ALL[((n.clamp(1, 7)) - 1) as usize]
}

pub async fn create_schedule(c: &mut Conn, org: Uuid, name: &str, tz: &str, windows: &[Window]) -> DbResult<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO business_hour_schedules (id, organization_id, name, timezone) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(org)
        .bind(name)
        .bind(tz)
        .execute(&mut *c)
        .await
        .map_err(DbError::from_sqlx)?;
    replace_windows(c, org, id, windows).await?;
    Ok(id)
}

pub async fn replace_windows(c: &mut Conn, org: Uuid, schedule: Uuid, windows: &[Window]) -> DbResult<()> {
    sqlx::query("DELETE FROM business_hour_windows WHERE schedule_id = $1").bind(schedule).execute(&mut *c).await?;
    for w in windows {
        sqlx::query(
            "INSERT INTO business_hour_windows (id, organization_id, schedule_id, day, start_minute, end_minute) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(schedule)
        .bind(day_num(w.day))
        .bind(w.start_minute as i16)
        .bind(w.end_minute as i16)
        .execute(&mut *c)
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ScheduleRecord {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[serde(flatten)]
    pub schedule: Schedule,
}

pub async fn load_schedule(c: &mut Conn, id: Uuid) -> DbResult<Option<Schedule>> {
    let Some((name, timezone)): Option<(String, String)> =
        sqlx::query_as("SELECT name, timezone FROM business_hour_schedules WHERE id = $1").bind(id).fetch_optional(&mut *c).await?
    else {
        return Ok(None);
    };
    let windows: Vec<(i16, i16, i16)> =
        sqlx::query_as("SELECT day, start_minute, end_minute FROM business_hour_windows WHERE schedule_id = $1 ORDER BY day, start_minute")
            .bind(id)
            .fetch_all(&mut *c)
            .await?;
    let holidays: Vec<(NaiveDate, String)> =
        sqlx::query_as("SELECT date, name FROM holidays WHERE schedule_id = $1 AND date >= current_date - 1 ORDER BY date")
            .bind(id)
            .fetch_all(&mut *c)
            .await?;
    let closures: Vec<(DateTime<Utc>, DateTime<Utc>, String)> = sqlx::query_as(
        "SELECT starts_at, ends_at, reason FROM schedule_closures WHERE schedule_id = $1 AND ends_at > now() - interval '1 day' ORDER BY starts_at",
    )
    .bind(id)
    .fetch_all(&mut *c)
    .await?;
    let to_ts = |d: DateTime<Utc>| jiff::Timestamp::from_second(d.timestamp()).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    Ok(Some(Schedule {
        name,
        timezone,
        windows: windows.into_iter().map(|(d, s, e)| Window { day: num_day(d), start_minute: s as u16, end_minute: e as u16 }).collect(),
        holidays: holidays
            .into_iter()
            .filter_map(|(d, name)| {
                use chrono::Datelike;
                jiff::civil::Date::new(d.year() as i16, d.month() as i8, d.day() as i8).ok().map(|date| Holiday { date, name })
            })
            .collect(),
        closures: closures.into_iter().map(|(s, e, reason)| Closure { starts_at: to_ts(s), ends_at: to_ts(e), reason }).collect(),
    }))
}

pub async fn list_schedules(c: &mut Conn) -> DbResult<Vec<ScheduleRecord>> {
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM business_hour_schedules ORDER BY name").fetch_all(&mut *c).await?;
    let mut out = Vec::new();
    for id in ids {
        if let Some(schedule) = load_schedule(c, id).await? {
            out.push(ScheduleRecord { id, schedule });
        }
    }
    Ok(out)
}

/// Replace a schedule's name, zone, windows, holidays, and closures.
pub async fn update_schedule(c: &mut Conn, org: Uuid, id: Uuid, s: &Schedule) -> DbResult<()> {
    let n = sqlx::query("UPDATE business_hour_schedules SET name = $2, timezone = $3 WHERE id = $1")
        .bind(id)
        .bind(&s.name)
        .bind(&s.timezone)
        .execute(&mut *c)
        .await
        .map_err(DbError::from_sqlx)?
        .rows_affected();
    if n == 0 {
        return Err(DbError::NotFound);
    }
    replace_windows(c, org, id, &s.windows).await?;
    sqlx::query("DELETE FROM holidays WHERE schedule_id = $1").bind(id).execute(&mut *c).await?;
    for h in &s.holidays {
        let date = NaiveDate::from_ymd_opt(h.date.year() as i32, h.date.month() as u32, h.date.day() as u32)
            .ok_or_else(|| DbError::Invalid("holiday date".into()))?;
        sqlx::query("INSERT INTO holidays (id, organization_id, schedule_id, date, name) VALUES ($1, $2, $3, $4, $5)")
            .bind(Uuid::now_v7())
            .bind(org)
            .bind(id)
            .bind(date)
            .bind(&h.name)
            .execute(&mut *c)
            .await
            .map_err(DbError::from_sqlx)?;
    }
    sqlx::query("DELETE FROM schedule_closures WHERE schedule_id = $1").bind(id).execute(&mut *c).await?;
    for cl in &s.closures {
        let from = |t: jiff::Timestamp| DateTime::<Utc>::from_timestamp(t.as_second(), 0).unwrap_or_default();
        sqlx::query(
            "INSERT INTO schedule_closures (id, organization_id, schedule_id, starts_at, ends_at, reason) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(id)
        .bind(from(cl.starts_at))
        .bind(from(cl.ends_at))
        .bind(&cl.reason)
        .execute(&mut *c)
        .await?;
    }
    Ok(())
}

pub async fn delete_schedule(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM business_hour_schedules WHERE id = $1")
        .bind(id)
        .execute(c)
        .await
        .map_err(|e| match DbError::from_sqlx(e) {
            DbError::Sqlx(sqlx::Error::Database(d)) if d.code().as_deref() == Some("23503") => {
                DbError::Conflict("schedule is in use".into())
            }
            other => other,
        })?
        .rows_affected()
        > 0)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct PolicyRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub name: String,
    #[schema(value_type = Object)]
    pub policy: serde_json::Value,
    pub updated_at: DateTime<Utc>,
}

pub async fn create_policy(c: &mut Conn, org: Uuid, p: &EscalationPolicy) -> DbResult<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO escalation_policies (id, organization_id, name, policy) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(org)
        .bind(&p.name)
        .bind(serde_json::to_value(p).unwrap_or_default())
        .execute(c)
        .await
        .map_err(DbError::from_sqlx)?;
    Ok(id)
}

pub async fn update_policy(c: &mut Conn, id: Uuid, p: &EscalationPolicy) -> DbResult<bool> {
    Ok(sqlx::query("UPDATE escalation_policies SET name = $2, policy = $3, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(&p.name)
        .bind(serde_json::to_value(p).unwrap_or_default())
        .execute(c)
        .await
        .map_err(DbError::from_sqlx)?
        .rows_affected()
        > 0)
}

pub async fn list_policies(c: &mut Conn) -> DbResult<Vec<PolicyRow>> {
    Ok(sqlx::query_as::<_, PolicyRow>("SELECT id, name, policy, updated_at FROM escalation_policies ORDER BY name").fetch_all(c).await?)
}

pub async fn load_policy(c: &mut Conn, id: Uuid) -> DbResult<Option<EscalationPolicy>> {
    let v: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT policy FROM escalation_policies WHERE id = $1").bind(id).fetch_optional(c).await?;
    Ok(v.and_then(|v| serde_json::from_value(v).ok()))
}

pub async fn delete_policy(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM escalation_policies WHERE id = $1").bind(id).execute(c).await.map_err(DbError::from_sqlx)?.rows_affected()
        > 0)
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct DestinationRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    pub label: String,
    pub kind: String,
    pub target: String,
    pub available: bool,
}

pub async fn list_destinations(c: &mut Conn) -> DbResult<Vec<DestinationRow>> {
    Ok(sqlx::query_as::<_, DestinationRow>("SELECT id, label, kind, target, available FROM escalation_destinations ORDER BY label")
        .fetch_all(c)
        .await?)
}

pub async fn destinations_by_ids(c: &mut Conn, ids: &[Uuid]) -> DbResult<Vec<DestinationRow>> {
    let rows =
        sqlx::query_as::<_, DestinationRow>("SELECT id, label, kind, target, available FROM escalation_destinations WHERE id = ANY($1)")
            .bind(ids)
            .fetch_all(c)
            .await?;
    // Preserve configured order.
    Ok(ids.iter().filter_map(|i| rows.iter().find(|r| r.id == *i).cloned()).collect())
}

pub async fn create_destination(
    c: &mut Conn,
    org: Uuid,
    label: &str,
    kind: &str,
    target: &str,
    available: bool,
) -> DbResult<DestinationRow> {
    sqlx::query_as::<_, DestinationRow>(
        "INSERT INTO escalation_destinations (id, organization_id, label, kind, target, available) VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, label, kind, target, available",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(label)
    .bind(kind)
    .bind(target)
    .bind(available)
    .fetch_one(c)
    .await
    .map_err(DbError::from_sqlx)
}

pub async fn update_destination(
    c: &mut Conn,
    id: Uuid,
    label: &str,
    kind: &str,
    target: &str,
    available: bool,
) -> DbResult<Option<DestinationRow>> {
    Ok(sqlx::query_as::<_, DestinationRow>(
        "UPDATE escalation_destinations SET label = $2, kind = $3, target = $4, available = $5 WHERE id = $1
         RETURNING id, label, kind, target, available",
    )
    .bind(id)
    .bind(label)
    .bind(kind)
    .bind(target)
    .bind(available)
    .fetch_optional(c)
    .await?)
}

pub async fn delete_destination(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM escalation_destinations WHERE id = $1").bind(id).execute(c).await?.rows_affected() > 0)
}
