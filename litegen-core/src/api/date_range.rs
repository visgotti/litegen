//! The `from` and `to` that narrow a list or a report to a time: what they may
//! say, and the moments they mean.

use axum::response::Response;
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};

use super::handlers::management::bad_request;

/// The first and the last moment of a range, each itself included. `None` is
/// no bound.
pub type TimeRange = (Option<DateTime<Utc>>, Option<DateTime<Utc>>);

/// A day's last moment. The databases keep whole seconds (SQLite) or
/// microseconds (Postgres), so no row is later in its day.
const LAST_MOMENT: NaiveTime = match NaiveTime::from_hms_micro_opt(23, 59, 59, 999_999) {
    Some(time) => time,
    None => panic!("not a time of day"),
};

/// Read `from` and `to`: each a day (`2026-10-01`, in UTC), which `from` takes
/// from its first moment and `to` through its last, or an RFC 3339 time.
/// Anything else is a 400 `invalid_date`, and so is a `from` after its `to`:
/// a bound that was dropped would answer everything as if it were that range.
pub fn parse_range(from: Option<&str>, to: Option<&str>) -> Result<TimeRange, Response> {
    let range = (moment("from", from, NaiveTime::MIN)?, moment("to", to, LAST_MOMENT)?);
    match range {
        (Some(from), Some(to)) if from > to => Err(bad_request("invalid_date", "from must not be after to")),
        _ => Ok(range),
    }
}

/// `said` as a moment: a day's is its time `at`. Blank says nothing.
fn moment(name: &str, said: Option<&str>, at: NaiveTime) -> Result<Option<DateTime<Utc>>, Response> {
    let Some(s) = said.map(str::trim).filter(|s| !s.is_empty()) else { return Ok(None) };
    if let Ok(time) = DateTime::parse_from_rfc3339(s) {
        return Ok(Some(time.with_timezone(&Utc)));
    }
    match NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        Ok(day) => Ok(Some(day.and_time(at).and_utc())),
        Err(_) => Err(bad_request("invalid_date", &format!("{name} must be a day (2026-10-01) or an RFC 3339 time (2026-10-01T09:30:00Z)"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(from: &str, to: &str) -> Option<(Option<String>, Option<String>)> {
        let said = |t: Option<DateTime<Utc>>| t.map(|t| t.to_rfc3339());
        parse_range(Some(from), Some(to)).ok().map(|(from, to)| (said(from), said(to)))
    }

    #[test]
    fn a_day_is_all_of_it_and_a_time_is_itself() {
        let some = |s: &str| Some(s.to_string());
        assert_eq!(range("2026-10-01", "2026-10-01"), Some((some("2026-10-01T00:00:00+00:00"), some("2026-10-01T23:59:59.999999+00:00"))));
        assert_eq!(range("2026-10-01T12:00:00+02:00", "2026-10-01T10:00:00Z"), Some((some("2026-10-01T10:00:00+00:00"), some("2026-10-01T10:00:00+00:00"))));
        assert_eq!(range(" ", ""), Some((None, None)));
        assert_eq!(parse_range(None, None).ok(), Some((None, None)));
        for (from, to) in [("yesterday", ""), ("", "2026-02-30"), ("2026-10-01T10:00", ""), ("2026-10-02", "2026-10-01")] {
            assert_eq!(range(from, to), None, "{from:?} to {to:?}");
        }
    }
}
