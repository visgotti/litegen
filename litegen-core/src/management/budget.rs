//! Budget windows: parsing `budget_duration` and rolling a window forward.
//!
//! Durations follow LiteLLM's format: `<n>s`, `<n>m`, `<n>h`, `<n>d`, `<n>w`
//! or `<n>mo` (calendar months). Windows are anchored at the moment the budget
//! was set and roll forward in whole steps, so a `30d` budget set on the 3rd
//! always resets on the 3rd + k·30 days, no matter when the next request lands.
//! One of months resets on the day of the month it was set on, and on the last
//! day of a month without it. That day is kept beside the window's end
//! (`EntityLimits::budget_day`), which a February would have moved for good.
//!
//! And the budget of whoever has none of its own: the gateway's default.

use chrono::{DateTime, Datelike, Duration, Months, Utc};

use super::types::EntityLimits;

/// How far two amounts may lie apart and still be the same money: a
/// ten-thousandth of a cent. Prices add up in floating point, where ten times
/// $0.10 is a little less than $1, and a hundred times $0.04 a little more than $4.
pub(super) const HAIR: f64 = 0.000_001;

/// Whether what was `spent` has come to `budget`.
pub(super) fn reached(spent: f64, budget: f64) -> bool {
    spent + HAIR >= budget
}

/// A parsed budget window length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetWindow {
    Fixed(Duration),
    Months(u32),
}

/// Parse a `budget_duration` string. Returns a human-readable error for the
/// API to surface on a bad value.
pub fn parse_duration(s: &str) -> Result<BudgetWindow, String> {
    let s = s.trim();
    let err = || format!("invalid budget_duration '{s}': use <n>s, <n>m, <n>h, <n>d, <n>w or <n>mo, e.g. 30d");
    let (num, unit) = match s.find(|c: char| !c.is_ascii_digit()) {
        Some(0) | None => return Err(err()),
        Some(i) => s.split_at(i),
    };
    let n: i64 = num.parse().map_err(|_| err())?;
    if n <= 0 || n > 100_000 {
        return Err(err());
    }
    Ok(match unit {
        "s" => BudgetWindow::Fixed(Duration::seconds(n)),
        "m" => BudgetWindow::Fixed(Duration::minutes(n)),
        "h" => BudgetWindow::Fixed(Duration::hours(n)),
        "d" => BudgetWindow::Fixed(Duration::days(n)),
        "w" => BudgetWindow::Fixed(Duration::weeks(n)),
        "mo" => BudgetWindow::Months(u32::try_from(n).map_err(|_| err())?),
        _ => return Err(err()),
    })
}

impl BudgetWindow {
    /// `from` advanced by one window, of a budget set on the `day` of a month.
    fn after(&self, from: DateTime<Utc>, day: u32) -> DateTime<Utc> {
        match self {
            BudgetWindow::Fixed(d) => from + *d,
            BudgetWindow::Months(n) => match from.checked_add_months(Months::new(*n)) {
                Some(at) => (1..=day).rev().find_map(|day| at.with_day(day)).unwrap_or(at),
                None => from + Duration::days(30 * i64::from(*n)),
            },
        }
    }

    /// The first window end strictly after `now`, stepping from `reset_at`, of
    /// a budget set on the `day` of a month. Used when a window has lapsed —
    /// possibly several windows ago.
    fn next_after(&self, mut reset_at: DateTime<Utc>, day: u32, now: DateTime<Utc>) -> DateTime<Utc> {
        // Skip whole windows arithmetically for fixed lengths so a `1s` budget
        // idle for a year does not loop 31M times.
        if let BudgetWindow::Fixed(d) = self {
            let step = d.num_milliseconds().max(1);
            let behind = (now - reset_at).num_milliseconds();
            if behind >= 0 {
                let steps = behind / step + 1;
                return reset_at + Duration::milliseconds(step * steps);
            }
            return reset_at;
        }
        while reset_at <= now {
            reset_at = self.after(reset_at, day);
        }
        reset_at
    }
}

/// When a window that starts now should first reset, or None for a lifetime
/// budget. Errors on an unparseable duration.
pub fn initial_reset_at(duration: Option<&str>, now: DateTime<Utc>) -> Result<Option<DateTime<Utc>>, String> {
    match duration {
        None => Ok(None),
        Some(d) => Ok(Some(parse_duration(d)?.after(now, now.day()))),
    }
}

/// If the window ending at `reset_at` has lapsed by `now`, the end of the
/// window that contains `now`, and the day of the month its budget was set on:
/// the one `kept`, if any. None while the current window is still open, or for
/// a lifetime budget.
pub fn lapsed_window_next_reset(
    duration: Option<&str>,
    reset_at: Option<DateTime<Utc>>,
    kept: Option<u32>,
    now: DateTime<Utc>,
) -> Option<(DateTime<Utc>, u32)> {
    let (Some(d), Some(at)) = (duration, reset_at) else { return None };
    if at > now {
        return None;
    }
    let window = parse_duration(d).ok()?;
    // A short month moves an end to its 28th at the earliest. One that ends on
    // another day was begun by a server that keeps none.
    let day = kept.filter(|day| *day == at.day() || (28..*day).contains(&at.day())).unwrap_or(at.day());
    Some((window.next_after(at, day, now), day))
}

/// The budget the gateway's settings give whoever has no limits of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultBudget {
    pub max_usd: f64,
    /// The window's length; None never resets.
    pub duration: Option<String>,
}

impl DefaultBudget {
    /// Whether `limits` hold this budget.
    pub fn is_of(&self, limits: &EntityLimits) -> bool {
        limits.max_budget_usd == Some(self.max_usd) && limits.budget_duration == self.duration
    }

    /// `limits`, those of somebody who follows the default, with this as their
    /// budget. What they spent stays. A window of another length begins at
    /// `now`, and a budget that was raised can be reached again.
    pub fn over(&self, mut limits: EntityLimits, now: DateTime<Utc>) -> EntityLimits {
        if limits.budget_duration != self.duration {
            limits.budget_reset_at = initial_reset_at(self.duration.as_deref(), now).unwrap_or(None);
            limits.budget_day = Some(now.day());
            limits.budget_duration.clone_from(&self.duration);
        }
        if limits.max_budget_usd.is_none_or(|max| self.max_usd > max) {
            limits.hard_budget_alerted_at = None;
        }
        limits.max_budget_usd = Some(self.max_usd);
        limits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(y: i32, mo: u32, d: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, 0, 0).unwrap()
    }

    #[test]
    fn parses_every_unit() {
        assert_eq!(parse_duration("30s").unwrap(), BudgetWindow::Fixed(Duration::seconds(30)));
        assert_eq!(parse_duration("15m").unwrap(), BudgetWindow::Fixed(Duration::minutes(15)));
        assert_eq!(parse_duration("12h").unwrap(), BudgetWindow::Fixed(Duration::hours(12)));
        assert_eq!(parse_duration("30d").unwrap(), BudgetWindow::Fixed(Duration::days(30)));
        assert_eq!(parse_duration("2w").unwrap(), BudgetWindow::Fixed(Duration::weeks(2)));
        assert_eq!(parse_duration("1mo").unwrap(), BudgetWindow::Months(1));
        assert_eq!(parse_duration(" 7d ").unwrap(), BudgetWindow::Fixed(Duration::days(7)));
    }

    #[test]
    fn a_budget_is_reached_to_the_cent_and_not_before() {
        let ten_pictures = (0..10).fold(0.0, |spent, _| spent + 0.1);
        assert!(ten_pictures < 1.0 && reached(ten_pictures, 1.0), "{ten_pictures}");
        assert!(!reached(0.9999, 1.0) && !reached(0.0, 0.01), "something is left");
        assert!(reached(0.0, 0.0));
    }

    #[test]
    fn rejects_malformed_durations() {
        for bad in ["", "d", "30", "0d", "-1d", "30x", "1.5d", "30 d", "mo", "999999d"] {
            let e = parse_duration(bad).unwrap_err();
            assert!(e.contains("budget_duration"), "{bad}: {e}");
        }
    }

    #[test]
    fn month_windows_follow_the_calendar() {
        let from = |at: DateTime<Utc>| initial_reset_at(Some("1mo"), at).unwrap().unwrap();
        assert_eq!(from(t(2026, 1, 31, 0)), t(2026, 2, 28, 0));
        assert_eq!(from(t(2026, 3, 15, 9)), t(2026, 4, 15, 9));
    }

    /// The end of the window that contains `now`, for one that ended at `at`.
    fn next(duration: Option<&str>, at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        lapsed_window_next_reset(duration, at, None, now).map(|(ends, _)| ends)
    }

    #[test]
    fn a_month_window_ends_on_the_day_it_was_set_on() {
        // Each window's end, from the one before and the day that was kept with it.
        let ends = |duration: &str, set: DateTime<Utc>, windows: usize| {
            let (mut at, mut kept) = (initial_reset_at(Some(duration), set).unwrap().unwrap(), Some(set.day()));
            let mut all = vec![(at.month(), at.day())];
            while all.len() < windows {
                let (next, day) = lapsed_window_next_reset(Some(duration), Some(at), kept, at).unwrap();
                (at, kept) = (next, Some(day));
                all.push((at.month(), at.day()));
            }
            all
        };
        assert_eq!(ends("1mo", t(2026, 1, 31, 9), 6), [(2, 28), (3, 31), (4, 30), (5, 31), (6, 30), (7, 31)]);
        assert_eq!(ends("1mo", t(2028, 1, 30, 9), 3), [(2, 29), (3, 30), (4, 30)]);
        assert_eq!(ends("1mo", t(2026, 1, 28, 9), 3), [(2, 28), (3, 28), (4, 28)]);
        assert_eq!(ends("3mo", t(2026, 8, 31, 9), 4), [(11, 30), (2, 28), (5, 31), (8, 31)]);
        // Several at once.
        assert_eq!(lapsed_window_next_reset(Some("1mo"), Some(t(2026, 2, 28, 9)), Some(31), t(2026, 5, 1, 0)), Some((t(2026, 5, 31, 9), 31)));
        // One that has moved goes back to its day, and one that was begun on another keeps that.
        for (at, kept, next, day) in [
            (t(2026, 3, 28, 9), Some(31), t(2026, 4, 30, 9), 31),
            (t(2026, 3, 15, 9), Some(31), t(2026, 4, 15, 9), 15),
            (t(2026, 3, 31, 9), Some(15), t(2026, 4, 30, 9), 31),
            (t(2026, 1, 31, 9), None, t(2026, 2, 28, 9), 31),
        ] {
            assert_eq!(lapsed_window_next_reset(Some("1mo"), Some(at), kept, at), Some((next, day)), "from {at}, set on {kept:?}");
        }
    }

    #[test]
    fn initial_reset_is_one_window_out() {
        let now = t(2026, 10, 1, 0);
        assert_eq!(initial_reset_at(Some("1d"), now).unwrap(), Some(t(2026, 10, 2, 0)));
        assert_eq!(initial_reset_at(None, now).unwrap(), None);
        assert!(initial_reset_at(Some("nope"), now).is_err());
    }

    #[test]
    fn open_window_does_not_lapse() {
        let now = t(2026, 10, 1, 12);
        assert_eq!(next(Some("1d"), Some(t(2026, 10, 2, 0)), now), None);
        assert_eq!(next(None, Some(t(2026, 9, 1, 0)), now), None);
        assert_eq!(next(Some("1d"), None, now), None);
    }

    #[test]
    fn lapsed_window_rolls_to_the_window_containing_now() {
        // Window ended 2026-10-02 00:00; now is 3.5 days later → next end is 10-06.
        assert_eq!(next(Some("1d"), Some(t(2026, 10, 2, 0)), t(2026, 10, 5, 12)), Some(t(2026, 10, 6, 0)));
        // Landing exactly on a boundary starts the following window.
        assert_eq!(next(Some("1d"), Some(t(2026, 10, 2, 0)), t(2026, 10, 2, 0)), Some(t(2026, 10, 3, 0)));
        // Months step through the calendar.
        assert_eq!(next(Some("1mo"), Some(t(2026, 1, 15, 0)), t(2026, 4, 20, 0)), Some(t(2026, 5, 15, 0)));
    }

    #[test]
    fn tiny_windows_idle_for_long_do_not_loop() {
        let start = t(2020, 1, 1, 0);
        let now = t(2026, 1, 1, 0);
        let next = next(Some("1s"), Some(start), now).unwrap();
        assert!(next > now && next <= now + Duration::seconds(1));
    }
}
