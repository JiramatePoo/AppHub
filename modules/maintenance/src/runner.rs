//! A maintenance run, elevated, without a window (ADR 0011): used by the admin helper (`--admin run-due`, ...; the
//! sign-in run is `run-auto`, ADR 0012). It checks the network (auto-run: waits up to 3 minutes), turns download steps into
//! "skipped: offline/metered", runs the engine and keeps the same side effects as always: admin log lines, HKLM
//! `LastRun\<id>` for ok/warn steps outside a dry run, run history, restart reasons. Every change of the state goes to
//! `publish` (the caller writes `run\state` and wakes windows); a stop request arrives as `run\stop` or via `cancel`.

use crate::run_state::{Kind, RowView, RunState};
use crate::settings::{interval_text, load_config};
use crate::{Config, all_steps};
use apphub_core::layout::{data_dir, run_dir};
use apphub_core::log;
use apphub_core::time::now_unix;
use apphub_engine::history;
use apphub_engine::{Cancel, Engine, Event, Needs, Skip, Status, Step, StepCtx, StepResult, due};
use apphub_ui::RowState;
use apphub_win::net::Net;
use apphub_win::power;
use apphub_win::reg::{self, Root};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

const LAST_RUN_KEY: &str = r"SOFTWARE\AppHub\LastRun";
/// Progress lines are written at most this often; starts, results and the end at once.
const PROGRESS_EVERY: Duration = Duration::from_millis(500);
/// Heartbeat while nothing else happens (readers call a run interrupted after 30 s without one).
const BEAT_EVERY: Duration = Duration::from_secs(5);

/// Last run time of a step (Unix seconds) from HKLM.
pub fn last_run(id: &str) -> Option<i64> {
    reg::get_string(Root::LocalMachine, LAST_RUN_KEY, id).and_then(|s| s.parse().ok())
}

/// Due now: turned on and its interval passed.
pub(crate) fn is_due_now(cfg: &Config, id: &str, now: i64) -> bool {
    let hours = cfg.interval(id);
    hours > 0 && due::is_due(last_run(id), hours, now)
}

/// Ids of the steps due now.
pub fn due_ids(cfg: &Config) -> Vec<&'static str> {
    let now = now_unix();
    all_steps(cfg)
        .iter()
        .map(|s| s.id())
        .filter(|id| is_due_now(cfg, id, now))
        .collect()
}

/// Row text outside a run: due state and schedule (no last-run time: owner 2026-12-07).
pub fn row_detail(cfg: &Config, id: &str, last: Option<i64>, now: i64) -> String {
    let hours = cfg.interval(id);
    if hours == 0 {
        return "Off".into();
    }
    let due = last.is_none() || is_due_now(cfg, id, now);
    format!("{} · {}", if due { "Due" } else { "Not due" }, interval_text(hours))
}

/// Earliest moment a turned-on step becomes due (now if one never ran); `None` when every step is off.
pub fn next_due(cfg: &Config) -> Option<i64> {
    let now = now_unix();
    all_steps(cfg)
        .iter()
        .filter(|s| cfg.interval(s.id()) > 0)
        .map(|s| due::next_due(last_run(s.id()), cfg.interval(s.id())).unwrap_or(now))
        .min()
}

/// The stop request file (written by the elevated `stop` action; users cannot write the folder).
pub fn stop_file() -> PathBuf {
    run_dir().join("stop")
}

/// A step that only reports a skip (network steps while offline or metered, steps not due).
struct SkipStep {
    id: &'static str,
    title: String,
    why: Skip,
}

impl Step for SkipStep {
    fn id(&self) -> &'static str {
        self.id
    }
    fn title(&self) -> String {
        self.title.clone()
    }
    fn needs(&self) -> Needs {
        Needs::default()
    }
    fn run(&self, _ctx: &StepCtx) -> StepResult {
        StepResult::skipped(self.why.clone())
    }
}

fn net_word(n: Net) -> Option<String> {
    match n {
        Net::Offline => Some("offline".into()),
        Net::Metered => Some("metered".into()),
        Net::Unmetered => None,
    }
}

/// Runs maintenance in this thread until it finishes. `all = false` runs only due steps. `Err` = nothing started
/// (nothing due). Needs a COM apartment on this thread (`tasks::Com::init_mta`).
pub fn run(kind: Kind, all: bool, cancel: Cancel, publish: &mut dyn FnMut(&RunState)) -> Result<RunState, String> {
    let cfg = load_config();
    let now = now_unix();
    let steps = all_steps(&cfg);
    let chosen: Vec<bool> = steps
        .iter()
        .map(|s| cfg.interval(s.id()) > 0 && (all || is_due_now(&cfg, s.id(), now)))
        .collect();
    if !chosen.iter().any(|d| *d) {
        return Err(if all {
            "Every step is turned off in Settings.".into()
        } else {
            "Nothing is due. To run every step anyway, select Run now on the Maintenance page.".into()
        });
    }
    let rows = steps
        .iter()
        .map(|s| RowView {
            id: s.id().to_string(),
            title: s.title(),
            state: RowState::Waiting,
            pct: None,
            detail: "Waiting".into(),
        })
        .collect();
    let mut st = RunState::new(kind, now, rows);
    log::info(&format!(
        "maintenance: {} run started ({} steps)",
        kind.word(),
        chosen.iter().filter(|d| **d).count()
    ));
    let mut out = |st: &mut RunState| {
        st.beat += 1;
        publish(st);
    };
    out(&mut st);
    let stop_requested = |cancel: &Cancel, st: &mut RunState| {
        if !cancel.is_cancelled() && stop_file().exists() {
            let _ = std::fs::remove_file(stop_file());
            log::info("maintenance: stop requested");
            cancel.cancel();
        }
        if cancel.is_cancelled() && !st.stopping {
            st.stopping = true;
            return true;
        }
        false
    };

    let needs_net = steps.iter().zip(&chosen).any(|(s, d)| *d && s.needs().network);
    let mut net = if needs_net {
        apphub_win::net::state()
    } else {
        Net::Unmetered
    };
    if kind == Kind::Auto && net == Net::Offline {
        // Signed in just now: the network may still be coming up. Wait up to 3 minutes.
        let until = Instant::now() + Duration::from_secs(180);
        while net == Net::Offline && Instant::now() < until && !cancel.is_cancelled() {
            st.net = net_word(net);
            stop_requested(&cancel, &mut st);
            out(&mut st);
            std::thread::sleep(BEAT_EVERY);
            net = apphub_win::net::state();
        }
    }
    st.net = net_word(net);
    out(&mut st);

    let off: Vec<&'static str> = steps
        .iter()
        .map(|s| s.id())
        .filter(|id| cfg.interval(id) == 0)
        .collect();
    let plan: Vec<Arc<dyn Step>> = steps
        .into_iter()
        .zip(chosen)
        .map(|(s, d)| -> Arc<dyn Step> {
            let why = if !d && off.contains(&s.id()) {
                Some(Skip::NotApplicable("turned off in Settings".into()))
            } else if !d {
                Some(Skip::NotDue)
            } else if s.needs().network && net == Net::Offline {
                Some(Skip::Offline)
            } else if s.needs().network && net == Net::Metered {
                Some(Skip::Metered)
            } else {
                None
            };
            match why {
                Some(w) => Arc::new(SkipStep {
                    id: s.id(),
                    title: s.title(),
                    why: w,
                }),
                None => s,
            }
        })
        .collect();
    let dry = kind == Kind::Dry;
    let h = match Engine::start_with(plan, dry, cancel.clone()) {
        Ok(h) => h,
        Err(e) => {
            log::error(&format!("maintenance: plan error {e:?}"));
            st.apply(&Event::Done, now_unix());
            out(&mut st);
            return Ok(st);
        }
    };
    let mut last_out = Instant::now();
    let mut last_stop_check = Instant::now();
    loop {
        // Checked on a timer, not only when no event came for a while: a step that prints progress all the time
        // (DISM, winget) used to hide a Stop until it finished.
        if last_stop_check.elapsed() >= PROGRESS_EVERY {
            last_stop_check = Instant::now();
            if stop_requested(&cancel, &mut st) {
                out(&mut st);
                last_out = Instant::now();
            }
        }
        match h.events.recv_timeout(PROGRESS_EVERY) {
            Ok(e) => {
                side_effects(&e, dry);
                st.apply(&e, now_unix());
                let done = e == Event::Done;
                let progress = matches!(e, Event::Progress { .. } | Event::Log { .. });
                if !progress || last_out.elapsed() >= PROGRESS_EVERY {
                    out(&mut st);
                    last_out = Instant::now();
                }
                if done {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if stop_requested(&cancel, &mut st) || last_out.elapsed() >= BEAT_EVERY {
                    out(&mut st);
                    last_out = Instant::now();
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                st.apply(&Event::Done, now_unix());
                break;
            }
        }
    }
    for why in power::pending_reasons() {
        if !st.restart.contains(&why) {
            st.restart.push(why);
        }
    }
    if !dry && let Err(e) = history::save(&data_dir().join("history"), &st.record(), 60) {
        log::error(&format!("maintenance: history not saved ({e})"));
    }
    log::info("maintenance: run finished");
    out(&mut st);
    Ok(st)
}

/// Admin log lines and `LastRun` (unchanged from the in-window run).
fn side_effects(e: &Event, dry: bool) {
    match e {
        Event::Log { id, text } => log::info(&format!("maintenance: {id}: {text}")),
        Event::Finished { id, result, elapsed } => {
            log::info(&format!(
                "maintenance: {id} {} ({:.0}s): {}",
                result.status.word(),
                elapsed.as_secs_f32(),
                result.summary
            ));
            if !dry
                && matches!(result.status, Status::Ok | Status::Warn)
                && let Err(e) = reg::set_string(Root::LocalMachine, LAST_RUN_KEY, id, &now_unix().to_string())
            {
                // Without it the step counts as never run and is due again at every sign-in.
                log::warn(&format!("maintenance: couldn't save the last-run time of {id} ({e})"));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_and_due_rules() {
        let mut c = Config::default();
        c.schedule.push(("dism_cleanup".into(), 0));
        assert_eq!(c.interval("dism_cleanup"), 0);
        assert!(!is_due_now(&c, "dism_cleanup", 1_796_601_600));
        assert_eq!(row_detail(&c, "dism_cleanup", None, 1_796_601_600), "Off");
    }
}
