//! Per-step schedule (D2): each step has an interval in days; last-run times are stored as UTC seconds.
//!
//! "Every day" must also hold when today's sign-in is a few minutes earlier than yesterday's, so a step is due once
//! `interval - tolerance` has passed (tolerance = a quarter of the interval, at most 4 hours). Clock changes: a last run
//! slightly in the future (clock moved back) is not due, so a step never runs twice in a day; a last run more than one
//! interval in the future means the clock was wrong before, and the step is due once.

/// D2 default intervals (days) per step id; unknown ids run every day.
/// Default interval for every step: daily (owner's choice 2026-12-07; each step's interval is a setting).
pub const DEFAULT_INTERVAL_DAYS: u32 = 1;

const HOUR: i64 = 3600;

/// True when a step with `interval_days` and last run `last_utc` should run at `now_utc`.
pub fn is_due(last_utc: Option<i64>, interval_days: u32, now_utc: i64) -> bool {
    let Some(last) = last_utc else { return true };
    let interval = interval_days.max(1) as i64 * 24 * HOUR;
    let tolerance = (interval / 4).min(4 * HOUR);
    if last > now_utc {
        return last - now_utc > interval;
    }
    now_utc - last >= interval - tolerance
}

/// When a step becomes due (the moment `is_due` turns true); `None` = due now (never run).
pub fn next_due(last_utc: Option<i64>, interval_days: u32) -> Option<i64> {
    let last = last_utc?;
    let interval = interval_days.max(1) as i64 * 24 * HOUR;
    let tolerance = (interval / 4).min(4 * HOUR);
    Some(last + interval - tolerance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_due_matches_is_due() {
        for days in [1u32, 2, 3, 7, 30] {
            let n = next_due(Some(T0), days).unwrap();
            assert!(!is_due(Some(T0), days, n - 1), "{days}");
            assert!(is_due(Some(T0), days, n), "{days}");
        }
        assert_eq!(next_due(None, 1), None);
        assert_eq!(next_due(Some(T0), 1), Some(T0 + 20 * HOUR));
    }

    const DAY: i64 = 24 * HOUR;
    const T0: i64 = 1_796_601_600; // 2026-12-07T00:00:00Z

    #[test]
    fn never_run_is_due() {
        assert!(is_due(None, 1, T0));
    }

    #[test]
    fn daily_tolerates_an_earlier_sign_in_but_not_a_second_one() {
        let yesterday_8_05 = T0 - DAY + 8 * HOUR + 5 * 60;
        assert!(
            is_due(Some(yesterday_8_05), 1, T0 + 8 * HOUR),
            "08:00 today after 08:05 yesterday"
        );
        let today_8 = T0 + 8 * HOUR;
        assert!(!is_due(Some(today_8), 1, T0 + 20 * HOUR), "second sign-in the same day");
    }

    #[test]
    fn three_days_and_weekly() {
        assert!(!is_due(Some(T0), 3, T0 + 2 * DAY));
        assert!(is_due(Some(T0), 3, T0 + 3 * DAY));
        assert!(!is_due(Some(T0), 7, T0 + 6 * DAY));
        assert!(is_due(Some(T0), 7, T0 + 7 * DAY - 2 * HOUR));
    }

    #[test]
    fn clock_moved_back_a_little_never_reruns() {
        assert!(!is_due(Some(T0 + HOUR), 1, T0));
    }

    #[test]
    fn last_run_far_in_the_future_means_a_wrong_clock_before() {
        assert!(is_due(Some(T0 + 400 * DAY), 1, T0));
    }

    #[test]
    fn defaults_follow_d2() {
        assert!(is_due(Some(T0), 0, T0 + DAY), "interval 0 is treated as 1 day");
    }
}
