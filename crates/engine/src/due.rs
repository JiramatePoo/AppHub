//! Per-step schedule (D2): each step has an interval in hours; last-run times are stored as UTC seconds.
//!
//! "Every day" must also hold when today's sign-in is a few minutes earlier than yesterday's, so a step is due once
//! `interval - tolerance` has passed (tolerance = a quarter of the interval, at most 4 hours). Clock changes: a last run
//! slightly in the future (clock moved back) is not due, so a step never runs twice in a day; a last run more than one
//! interval (at least a day) in the future means the clock was wrong before, and the step is due once. Garbage times
//! (any i64 from the registry) never overflow.

/// Default interval for every step: every 8 hours (owner's choice 2026-12-08, was daily; each step's interval is a
/// setting).
pub const DEFAULT_INTERVAL_HOURS: u32 = 8;

const HOUR: i64 = 3600;

/// True when a step with `interval_hours` and last run `last_utc` should run at `now_utc`.
pub fn is_due(last_utc: Option<i64>, interval_hours: u32, now_utc: i64) -> bool {
    let Some(last) = last_utc else { return true };
    let interval = interval_hours.max(1) as i64 * HOUR;
    let tolerance = (interval / 4).min(4 * HOUR);
    if last > now_utc {
        // A day at least: a clock that was a few hours fast must not rerun every 8-hour step right away.
        return last.saturating_sub(now_utc) > interval.max(24 * HOUR);
    }
    now_utc.saturating_sub(last) >= interval - tolerance
}

/// When a step becomes due (the moment `is_due` turns true); `None` = due now (never run).
pub fn next_due(last_utc: Option<i64>, interval_hours: u32) -> Option<i64> {
    let last = last_utc?;
    let interval = interval_hours.max(1) as i64 * HOUR;
    let tolerance = (interval / 4).min(4 * HOUR);
    Some(last.saturating_add(interval - tolerance))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_due_matches_is_due() {
        for hours in [8u32, 24, 48, 72, 168, 720] {
            let n = next_due(Some(T0), hours).unwrap();
            assert!(!is_due(Some(T0), hours, n - 1), "{hours}");
            assert!(is_due(Some(T0), hours, n), "{hours}");
        }
        assert_eq!(next_due(None, 24), None);
        assert_eq!(next_due(Some(T0), 24), Some(T0 + 20 * HOUR));
        assert_eq!(
            next_due(Some(T0), 8),
            Some(T0 + 6 * HOUR),
            "8 hours: due after 6 (quarter tolerance)"
        );
    }

    const DAY: i64 = 24 * HOUR;
    const T0: i64 = 1_796_601_600; // 2026-12-07T00:00:00Z

    #[test]
    fn never_run_is_due() {
        assert!(is_due(None, 24, T0));
    }

    #[test]
    fn daily_tolerates_an_earlier_sign_in_but_not_a_second_one() {
        let yesterday_8_05 = T0 - DAY + 8 * HOUR + 5 * 60;
        assert!(
            is_due(Some(yesterday_8_05), 24, T0 + 8 * HOUR),
            "08:00 today after 08:05 yesterday"
        );
        let today_8 = T0 + 8 * HOUR;
        assert!(
            !is_due(Some(today_8), 24, T0 + 20 * HOUR),
            "second sign-in the same day"
        );
    }

    #[test]
    fn three_days_and_weekly() {
        assert!(!is_due(Some(T0), 72, T0 + 2 * DAY));
        assert!(is_due(Some(T0), 72, T0 + 3 * DAY));
        assert!(!is_due(Some(T0), 168, T0 + 6 * DAY));
        assert!(is_due(Some(T0), 168, T0 + 7 * DAY - 2 * HOUR));
    }

    #[test]
    fn every_8_hours() {
        assert!(!is_due(Some(T0), 8, T0 + 5 * HOUR), "sign-in 5 hours later");
        assert!(is_due(Some(T0), 8, T0 + 6 * HOUR));
    }

    #[test]
    fn clock_moved_back_a_little_never_reruns() {
        assert!(!is_due(Some(T0 + HOUR), 24, T0));
    }

    #[test]
    fn last_run_far_in_the_future_means_a_wrong_clock_before() {
        assert!(is_due(Some(T0 + 400 * DAY), 24, T0));
        assert!(
            !is_due(Some(T0 + 10 * HOUR), 8, T0),
            "10 h fast clock: not a reason to rerun 8-hour steps"
        );
        assert!(is_due(Some(T0 + 25 * HOUR), 8, T0));
    }

    #[test]
    fn garbage_times_do_not_overflow() {
        assert!(
            is_due(Some(i64::MAX), 8, T0),
            "far future: wrong clock before, due once"
        );
        assert!(is_due(Some(i64::MIN), 8, T0));
        assert_eq!(next_due(Some(i64::MAX), 8), Some(i64::MAX));
    }

    #[test]
    fn defaults_follow_d2() {
        assert!(is_due(Some(T0), 0, T0 + HOUR), "interval 0 is treated as 1 hour");
    }
}
