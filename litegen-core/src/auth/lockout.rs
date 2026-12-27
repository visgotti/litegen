//! When to stop checking passwords for an email.
//!
//! Failures count by the email and the address they come from, so a stranger's guesses don't keep an account's owner
//! out. They also count by the email alone, with a much higher limit, so guesses spread over many addresses stop too.
//! Only the failures since the last right password count, and only for a quarter of an hour.

use chrono::{DateTime, Duration, Utc};

/// Failures from one address that lock the email out for that address.
pub const MAX_FROM_ADDRESS: usize = 5;
/// Failures from all addresses together that lock the email out for everyone.
pub const MAX_FOR_EMAIL: usize = 100;
/// How long a failure counts.
pub const WINDOW: Duration = Duration::minutes(15);

/// One password about to be checked, or checked, for an email. It counts as a failure until `passed` says otherwise,
/// so checks still running count: guesses made side by side get no more of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordCheck {
    pub id: String,
    pub email: String,
    /// Where the request came from (an IPv6 address by its /64), when that is known.
    pub address: Option<String>,
    pub at: DateTime<Utc>,
    pub passed: bool,
}

/// How long until a password for an email may be checked again from `address`, given the `others` for that email in the
/// window; `None` when it may be now.
pub fn wait(others: &[PasswordCheck], address: Option<&str>, now: DateTime<Utc>) -> Option<Duration> {
    let until = |scope: Vec<&PasswordCheck>, max: usize| {
        let since = scope.iter().filter(|c| c.passed).map(|c| c.at).max();
        let mut failed: Vec<_> = scope.iter().filter(|c| !c.passed && Some(c.at) > since && now - c.at < WINDOW).map(|c| c.at).collect();
        failed.sort_unstable();
        // Free again once so many of the oldest stop counting that fewer than `max` are left.
        failed.len().checked_sub(max).map(|spare| failed[spare] + WINDOW - now)
    };
    let from_here = others.iter().filter(|c| c.address.as_deref() == address).collect();
    until(from_here, MAX_FROM_ADDRESS).max(until(others.iter().collect(), MAX_FOR_EMAIL))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: Option<&str> = Some("203.0.113.5");

    /// Checks from `address`, one a second, the last `ago` before now.
    fn checks(now: DateTime<Utc>, address: Option<&str>, n: usize, passed: bool, ago: Duration) -> Vec<PasswordCheck> {
        (0..n)
            .map(|i| PasswordCheck {
                id: format!("{address:?}-{i}"),
                email: "p@example.com".into(),
                address: address.map(str::to_string),
                at: now - ago - Duration::seconds(i as i64),
                passed,
            })
            .collect()
    }

    #[test]
    fn five_failures_from_an_address_lock_it_out_until_the_oldest_stops_counting() {
        let now = Utc::now();
        let minute = Duration::minutes(1);
        assert_eq!(wait(&checks(now, HOME, 4, false, minute), HOME, now), None);
        let five = checks(now, HOME, 5, false, minute);
        assert_eq!(wait(&five, HOME, now), Some(WINDOW - minute - Duration::seconds(4)));
        assert_eq!(wait(&five, Some("198.51.100.7"), now), None, "another address");
        assert_eq!(wait(&five, None, now), None, "an unknown address is one of its own");
        assert!(wait(&checks(now, None, 5, false, minute), None, now).is_some());
        assert_eq!(wait(&checks(now, HOME, 9, false, WINDOW), HOME, now), None, "too old to count");
    }

    #[test]
    fn a_hundred_failures_from_anywhere_lock_the_email_out_everywhere() {
        let now = Utc::now();
        let spread = |n: usize| (0..n).flat_map(|i| checks(now, Some(&format!("198.51.100.{i}")), 4, false, Duration::minutes(2))).collect::<Vec<_>>();
        assert_eq!(wait(&spread(24), HOME, now), None);
        assert!(wait(&spread(25), HOME, now).is_some());
    }

    #[test]
    fn only_failures_since_the_last_right_password_count() {
        let now = Utc::now();
        let mut seen = checks(now, HOME, 5, false, Duration::minutes(5));
        seen.extend(checks(now, HOME, 1, true, Duration::minutes(4)));
        assert_eq!(wait(&seen, HOME, now), None);
        seen.extend(checks(now, HOME, 5, false, Duration::minutes(1)));
        assert!(wait(&seen, HOME, now).is_some());
        // Someone else's right password, from their own address, frees no one's.
        seen.extend(checks(now, Some("198.51.100.7"), 1, true, Duration::zero()));
        assert!(wait(&seen, HOME, now).is_some());
    }
}
