//! Business hours evaluation with IANA time zones and correct DST handling.
//!
//! Schedules are expressed in local wall-clock time; evaluation converts the
//! current instant into the schedule's zone. Windows are half-open
//! `[start, end)` in minutes since local midnight; `end == 1440` means midnight.

use jiff::{Timestamp, ToSpan, Zoned, civil, tz::TimeZone};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum HoursError {
    #[error("unknown time zone: {0}")]
    UnknownTimeZone(String),
    #[error("invalid window: {0}")]
    InvalidWindow(String),
    #[error("time computation failed: {0}")]
    Time(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Day {
    pub const ALL: [Day; 7] = [Day::Monday, Day::Tuesday, Day::Wednesday, Day::Thursday, Day::Friday, Day::Saturday, Day::Sunday];
    fn from_jiff(w: civil::Weekday) -> Self {
        match w {
            civil::Weekday::Monday => Day::Monday,
            civil::Weekday::Tuesday => Day::Tuesday,
            civil::Weekday::Wednesday => Day::Wednesday,
            civil::Weekday::Thursday => Day::Thursday,
            civil::Weekday::Friday => Day::Friday,
            civil::Weekday::Saturday => Day::Saturday,
            civil::Weekday::Sunday => Day::Sunday,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Day::Monday => "Monday",
            Day::Tuesday => "Tuesday",
            Day::Wednesday => "Wednesday",
            Day::Thursday => "Thursday",
            Day::Friday => "Friday",
            Day::Saturday => "Saturday",
            Day::Sunday => "Sunday",
        }
    }
    pub fn parse(s: &str) -> Option<Day> {
        Day::ALL.into_iter().find(|d| d.label().eq_ignore_ascii_case(s))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Window {
    pub day: Day,
    /// Minutes since local midnight (0..1440).
    pub start_minute: u16,
    /// Minutes since local midnight (1..=1440). Must be greater than `start_minute`.
    pub end_minute: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Holiday {
    /// Local date, `YYYY-MM-DD`.
    #[schema(value_type = String)]
    pub date: civil::Date,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Closure {
    #[schema(value_type = String)]
    pub starts_at: Timestamp,
    #[schema(value_type = String)]
    pub ends_at: Timestamp,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Schedule {
    pub name: String,
    /// IANA time zone, e.g. `America/New_York`.
    pub timezone: String,
    pub windows: Vec<Window>,
    #[serde(default)]
    pub holidays: Vec<Holiday>,
    #[serde(default)]
    pub closures: Vec<Closure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HoursState {
    Open { closes_at: Timestamp },
    Closed { reason: ClosedReason, next_open: Option<Timestamp> },
}

impl HoursState {
    pub fn is_open(&self) -> bool {
        matches!(self, HoursState::Open { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum ClosedReason {
    OutsideHours,
    Holiday(String),
    TemporaryClosure(String),
}

impl Schedule {
    pub fn validate(&self) -> Result<TimeZone, HoursError> {
        let tz = TimeZone::get(&self.timezone).map_err(|_| HoursError::UnknownTimeZone(self.timezone.clone()))?;
        for w in &self.windows {
            if w.start_minute >= w.end_minute || w.end_minute > 1440 {
                return Err(HoursError::InvalidWindow(format!("{} {}-{}", w.day.label(), w.start_minute, w.end_minute)));
            }
        }
        for c in &self.closures {
            if c.ends_at <= c.starts_at {
                return Err(HoursError::InvalidWindow(format!("closure '{}'", c.reason)));
            }
        }
        Ok(tz)
    }

    fn at_minute(date: civil::Date, minute: u16, tz: &TimeZone) -> Result<Timestamp, HoursError> {
        let (date, minute) =
            if minute >= 1440 { (date.tomorrow().map_err(|e| HoursError::Time(e.to_string()))?, minute - 1440) } else { (date, minute) };
        let dt = date.at((minute / 60) as i8, (minute % 60) as i8, 0, 0);
        // `to_zoned` uses "compatible" disambiguation: times inside a DST gap
        // move forward, ambiguous times pick the earlier instant.
        dt.to_zoned(tz.clone()).map(|z| z.timestamp()).map_err(|e| HoursError::Time(e.to_string()))
    }

    fn holiday_on(&self, date: civil::Date) -> Option<&Holiday> {
        self.holidays.iter().find(|h| h.date == date)
    }

    fn closure_at(&self, ts: Timestamp) -> Option<&Closure> {
        self.closures.iter().find(|c| c.starts_at <= ts && ts < c.ends_at)
    }

    /// Evaluate the schedule at instant `now`.
    pub fn evaluate(&self, now: Timestamp) -> Result<HoursState, HoursError> {
        let tz = self.validate()?;
        let local: Zoned = now.to_zoned(tz.clone());
        let date = local.date();

        if let Some(c) = self.closure_at(now) {
            return Ok(HoursState::Closed {
                reason: ClosedReason::TemporaryClosure(c.reason.clone()),
                next_open: self.next_open_after(now, &tz)?,
            });
        }
        if let Some(h) = self.holiday_on(date) {
            return Ok(HoursState::Closed { reason: ClosedReason::Holiday(h.name.clone()), next_open: self.next_open_after(now, &tz)? });
        }
        let day = Day::from_jiff(local.weekday());
        for w in self.windows.iter().filter(|w| w.day == day) {
            let start = Self::at_minute(date, w.start_minute, &tz)?;
            let end = Self::at_minute(date, w.end_minute, &tz)?;
            if start <= now && now < end {
                return Ok(HoursState::Open { closes_at: end });
            }
        }
        Ok(HoursState::Closed { reason: ClosedReason::OutsideHours, next_open: self.next_open_after(now, &tz)? })
    }

    /// The earliest instant strictly after `now` at which the schedule is open.
    fn next_open_after(&self, now: Timestamp, tz: &TimeZone) -> Result<Option<Timestamp>, HoursError> {
        let mut date = now.to_zoned(tz.clone()).date();
        for _ in 0..60 {
            if self.holiday_on(date).is_none() {
                let day = Day::from_jiff(date.weekday());
                let mut windows: Vec<&Window> = self.windows.iter().filter(|w| w.day == day).collect();
                windows.sort_by_key(|w| w.start_minute);
                for w in windows {
                    let start = Self::at_minute(date, w.start_minute, tz)?;
                    let end = Self::at_minute(date, w.end_minute, tz)?;
                    if end <= now {
                        continue;
                    }
                    let mut candidate = start.max(now);
                    // Skip past any temporary closures overlapping this window.
                    while let Some(c) = self.closure_at(candidate) {
                        candidate = c.ends_at;
                    }
                    if candidate < end && candidate > now {
                        return Ok(Some(candidate));
                    }
                }
            }
            date = date.checked_add(1.day()).map_err(|e| HoursError::Time(e.to_string()))?;
        }
        Ok(None)
    }

    /// Human-readable description suitable for speaking to a caller.
    pub fn describe(&self) -> String {
        if self.windows.is_empty() {
            return "No regular support hours are configured.".into();
        }
        let mut parts = Vec::new();
        for d in Day::ALL {
            let ws: Vec<String> = self
                .windows
                .iter()
                .filter(|w| w.day == d)
                .map(|w| format!("{} to {}", fmt_minute(w.start_minute), fmt_minute(w.end_minute)))
                .collect();
            if !ws.is_empty() {
                parts.push(format!("{} {}", d.label(), ws.join(" and ")));
            }
        }
        format!("{} ({} time)", parts.join("; "), friendly_zone(&self.timezone))
    }
}

fn fmt_minute(m: u16) -> String {
    let m = m % 1440;
    let (h, min) = (m / 60, m % 60);
    let (h12, ampm) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    if m == 0 {
        return "midnight".into();
    }
    if m == 720 {
        return "noon".into();
    }
    if min == 0 { format!("{h12} {ampm}") } else { format!("{h12}:{min:02} {ampm}") }
}

fn friendly_zone(tz: &str) -> &str {
    match tz {
        "America/New_York" | "America/Detroit" | "America/Toronto" => "Eastern",
        "America/Chicago" => "Central",
        "America/Denver" => "Mountain",
        "America/Phoenix" => "Arizona",
        "America/Los_Angeles" => "Pacific",
        "Europe/London" => "UK",
        "UTC" | "Etc/UTC" => "UTC",
        other => other,
    }
}

/// Resolve the effective schedule using override precedence:
/// agent → customer → organization.
pub fn resolve<'a>(agent: Option<&'a Schedule>, customer: Option<&'a Schedule>, org: Option<&'a Schedule>) -> Option<&'a Schedule> {
    agent.or(customer).or(org)
}

/// Builder helpers for weekday ranges, e.g. demonstration schedules.
pub fn weekday_windows(days: &[Day], start: (u16, u16), end: (u16, u16)) -> Vec<Window> {
    days.iter().map(|d| Window { day: *d, start_minute: start.0 * 60 + start.1, end_minute: end.0 * 60 + end.1 }).collect()
}

pub const MON_FRI: [Day; 5] = [Day::Monday, Day::Tuesday, Day::Wednesday, Day::Thursday, Day::Friday];

#[cfg(test)]
mod tests {
    use super::*;

    fn essentials() -> Schedule {
        Schedule {
            name: "Essentials".into(),
            timezone: "America/New_York".into(),
            windows: weekday_windows(&MON_FRI, (8, 0), (17, 0)),
            holidays: vec![],
            closures: vec![],
        }
    }

    fn standard() -> Schedule {
        let mut windows = weekday_windows(&MON_FRI, (7, 0), (19, 0));
        windows.extend(weekday_windows(&[Day::Saturday], (8, 0), (12, 0)));
        Schedule { name: "Standard".into(), timezone: "America/New_York".into(), windows, holidays: vec![], closures: vec![] }
    }

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn open_during_weekday_hours() {
        // Wed 2027-01-13 10:00 EST == 15:00 UTC
        let st = essentials().evaluate(ts("2027-01-13T15:00:00Z")).unwrap();
        assert_eq!(st, HoursState::Open { closes_at: ts("2027-01-13T22:00:00Z") });
    }

    #[test]
    fn closed_on_weekend_with_next_open_monday() {
        // Sat 2027-01-16 12:00 UTC
        let st = essentials().evaluate(ts("2027-01-16T12:00:00Z")).unwrap();
        assert_eq!(st, HoursState::Closed { reason: ClosedReason::OutsideHours, next_open: Some(ts("2027-01-18T13:00:00Z")) });
    }

    #[test]
    fn saturday_coverage_on_standard_plan() {
        // Sat 2027-01-16 09:00 EST = 14:00 UTC
        assert!(standard().evaluate(ts("2027-01-16T14:00:00Z")).unwrap().is_open());
        // Sat 12:30 EST is closed (noon close)
        assert!(!standard().evaluate(ts("2027-01-16T17:30:00Z")).unwrap().is_open());
    }

    #[test]
    fn daylight_saving_transition_is_respected() {
        // US DST begins Sunday 2027-03-14. 12:30 UTC is 07:30 EST on Mon Mar 8
        // (closed) but 08:30 EDT on Mon Mar 15 (open).
        let s = essentials();
        assert!(!s.evaluate(ts("2027-03-08T12:30:00Z")).unwrap().is_open());
        assert!(s.evaluate(ts("2027-03-15T12:30:00Z")).unwrap().is_open());
        // Next open across the DST boundary: Fri Mar 12 18:00 EST → Mon Mar 15 08:00 EDT = 12:00 UTC
        match s.evaluate(ts("2027-03-12T23:00:00Z")).unwrap() {
            HoursState::Closed { next_open, .. } => assert_eq!(next_open, Some(ts("2027-03-15T12:00:00Z"))),
            other => panic!("expected closed, got {other:?}"),
        }
    }

    #[test]
    fn fall_back_transition() {
        // US DST ends Sunday 2027-11-07. Mon Nov 8 08:00 EST = 13:00 UTC.
        let s = essentials();
        assert!(!s.evaluate(ts("2027-11-08T12:30:00Z")).unwrap().is_open());
        assert!(s.evaluate(ts("2027-11-08T13:00:00Z")).unwrap().is_open());
    }

    #[test]
    fn holiday_closes_the_day() {
        let mut s = essentials();
        s.holidays.push(Holiday { date: civil::date(2027, 1, 18), name: "MLK Day".into() });
        let st = s.evaluate(ts("2027-01-18T15:00:00Z")).unwrap();
        assert_eq!(st, HoursState::Closed { reason: ClosedReason::Holiday("MLK Day".into()), next_open: Some(ts("2027-01-19T13:00:00Z")) });
    }

    #[test]
    fn temporary_closure() {
        let mut s = essentials();
        s.closures.push(Closure {
            starts_at: ts("2027-01-13T14:00:00Z"),
            ends_at: ts("2027-01-13T16:00:00Z"),
            reason: "Team training".into(),
        });
        match s.evaluate(ts("2027-01-13T15:00:00Z")).unwrap() {
            HoursState::Closed { reason, next_open } => {
                assert_eq!(reason, ClosedReason::TemporaryClosure("Team training".into()));
                assert_eq!(next_open, Some(ts("2027-01-13T16:00:00Z")));
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn rejects_bad_zone_and_windows() {
        let mut s = essentials();
        s.timezone = "Mars/Olympus".into();
        assert!(s.evaluate(Timestamp::now()).is_err());
        let mut s = essentials();
        s.windows[0].end_minute = 0;
        assert!(s.validate().is_err());
    }

    #[test]
    fn description() {
        let d = standard().describe();
        assert!(d.contains("Monday 7 AM to 7 PM"), "{d}");
        assert!(d.contains("Saturday 8 AM to noon"), "{d}");
        assert!(d.contains("Eastern"));
    }

    #[test]
    fn override_precedence() {
        let org = essentials();
        let cust = standard();
        assert_eq!(resolve(None, Some(&cust), Some(&org)).unwrap().name, "Standard");
        assert_eq!(resolve(None, None, Some(&org)).unwrap().name, "Essentials");
    }
}
