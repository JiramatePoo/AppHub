//! Crash check: unexpected shutdowns (Kernel-Power 41, EventLog 6008), blue screens (BugCheck / WER 1001) and app
//! crashes/hangs (Application Error 1000, Application Hang 1002) since the last check. The last-check time lives in
//! HKLM (admin-only): a user-writable store could hide crashes. Migrates the old script's value once.

use crate::util::{Config, roundtrip_to_unix};
use apphub_core::time::{iso_utc, now_unix};
use apphub_engine::{Needs, Step, StepCtx, StepResult};
use apphub_win::events::{self, Event};
use apphub_win::reg::{self, Root};

pub struct Crashes {
    pub cfg: Config,
}

const KEY: &str = r"SOFTWARE\AppHub";
const OLD_KEY: &str = r"SOFTWARE\MaintenanceRoutine";

/// Last check time (Unix seconds) from AppHub's key, else from the old script's round-trip text.
fn last_check() -> Option<i64> {
    if let Some(s) = reg::get_string(Root::LocalMachine, KEY, "LastCrashCheckUtc")
        && let Ok(t) = s.parse()
    {
        return Some(t);
    }
    reg::get_string(Root::LocalMachine, OLD_KEY, "LastCrashCheck").and_then(|s| roundtrip_to_unix(&s))
}

/// Start of the window to search: last check, or `first_days` back; never in the future or more than 90 days back.
pub fn window_start(last: Option<i64>, now: i64, first_days: u32) -> (i64, bool) {
    let first = now - first_days as i64 * 86_400;
    match last {
        Some(t) if t <= now && t >= now - 90 * 86_400 => (t, false),
        _ => (first, true),
    }
}

fn top_apps(apps: &[Event]) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for a in apps {
        let name = if a.first_data.is_empty() {
            "unknown".to_string()
        } else {
            a.first_data.clone()
        };
        match counts.iter_mut().find(|(n, _)| *n == name) {
            Some(c) => c.1 += 1,
            None => counts.push((name, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let more = if counts.len() > 3 { ", ..." } else { "" };
    let top: Vec<String> = counts.iter().take(3).map(|(n, c)| format!("{n} x{c}")).collect();
    format!(" App crashes: {}{more}.", top.join(", "))
}

impl Step for Crashes {
    fn id(&self) -> &'static str {
        "crashes"
    }
    fn title(&self) -> String {
        "Crash check".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: false,
        }
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let now = now_unix();
        let (since, first) = window_start(last_check(), now, self.cfg.crash_first_days);
        let t = events::since(&iso_utc(since));
        let sys = events::query(
            "System",
            &format!(
                "*[System[(Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='EventLog'] and EventID=6008) or (Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting'] and EventID=1001)] and System[{t}]]"
            ),
            500,
        );
        let apps = events::query(
            "Application",
            &format!(
                "*[System[((Provider[@Name='Application Error'] and EventID=1000) or (Provider[@Name='Application Hang'] and EventID=1002)) and {t}]]"
            ),
            500,
        );
        let (sys, apps) = match (sys, apps) {
            (Ok(s), Ok(a)) => (s, a),
            (Err(e), _) | (_, Err(e)) => return StepResult::warn(format!("Couldn't read the event log ({e}).")),
        };
        if !ctx.dry_run() {
            if let Err(e) = reg::set_string(Root::LocalMachine, KEY, "LastCrashCheckUtc", &now.to_string()) {
                // The next check would report the same crashes again.
                apphub_core::log::warn(&format!("crash check: couldn't save the check time ({e})"));
            }
            // Migration done: the old value is no longer needed.
            let _ = reg::delete_value(Root::LocalMachine, OLD_KEY, "LastCrashCheck");
        }
        let bsods = sys.iter().filter(|e| e.id == 1001).count();
        let shutdowns = sys.len() - bsods;
        let span = if first {
            format!("last {} days", self.cfg.crash_first_days)
        } else {
            format!("since {}", iso_utc(since))
        };
        let app_text = if apps.is_empty() {
            String::new()
        } else {
            top_apps(&apps)
        };
        if bsods + shutdowns > 0 {
            let latest = sys.iter().map(|e| e.time.as_str()).max().unwrap_or("");
            StepResult::warn(format!(
                "{}, {} ({span}, latest {latest}).{app_text}",
                apphub_core::names::count(bsods as u64, "blue screen"),
                apphub_core::names::count(shutdowns as u64, "unexpected shutdown")
            ))
            .with_change(format!(
                "{} new",
                apphub_core::names::count((bsods + shutdowns) as u64, "crash event")
            ))
        } else {
            StepResult::ok(format!("No blue screens or unexpected shutdowns ({span}).{app_text}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_796_601_600;

    #[test]
    fn window_rules() {
        assert_eq!(window_start(None, NOW, 7), (NOW - 7 * 86_400, true));
        assert_eq!(window_start(Some(NOW - 3600), NOW, 7), (NOW - 3600, false));
        assert!(
            window_start(Some(NOW + 3600), NOW, 7).1,
            "future value (clock moved back)"
        );
        assert!(window_start(Some(NOW - 100 * 86_400), NOW, 7).1, "too old");
    }

    #[test]
    fn app_summary() {
        let ev = |n: &str| Event {
            provider: "Application Error".into(),
            id: 1000,
            time: String::new(),
            first_data: n.into(),
        };
        let s = top_apps(&[ev("a.exe"), ev("b.exe"), ev("a.exe"), ev("c.exe"), ev("d.exe")]);
        assert_eq!(s, " App crashes: a.exe x2, b.exe x1, c.exe x1, ....");
    }
}
