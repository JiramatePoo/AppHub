//! The Maintenance page in the user window (ADR 0011): step rows, live progress of a run (manual or sign-in auto-run)
//! read from `%ProgramData%\AppHub\run\state`, "What changed", restart reasons with Restart now, one Run now button;
//! the options are in `settings_view` (shown in Settings > Maintenance). Every change goes to the elevated admin helper as an action token; the page waits for
//! its answer (`apphub_core::admin::Pending`) and follows the run through the state file.
//!
//! At sign-in (`--auto`) the main window opens on this page and `signin` asks for the due steps (ADR 0012).

use crate::run_state::{Kind, Liveness, RunState};
use crate::settings::{INTERVALS, NUMBERS, interval_text, load_config, number_get, step_choice};
use crate::{Config, all_steps, format_size};
use apphub_core::action::Action;
use apphub_core::admin::{Pending, Poll, Ticker};
use apphub_core::layout::{TASK_AUTO, run_dir};
use apphub_core::log;
use apphub_core::time::{iso_utc, now_unix};
use apphub_engine::history::StepRecord;
use apphub_engine::{Skip, Status};
use apphub_ui::{BannerKind, Ctx, Icon, Node, RowState, Waker};
use apphub_win::{power, tasks};

pub const ACT_RUN_DUE: u32 = 200;
pub const ACT_RUN_ALL: u32 = 201;
pub const ACT_DRY: u32 = 202;
pub const ACT_STOP: u32 = 203;
pub const ACT_RESTART: u32 = 204;
pub const ACT_AUTO_TOGGLE: u32 = 205;
const ACT_DEFAULTS: u32 = 206;
/// Settings buttons: `ACT_SET + 2*i` = lower, `+ 1` = raise; i = step index, then the `NUMBERS` rows.
const ACT_SET: u32 = 300;
const ACT_SET_END: u32 = 399;
/// + index into `Config::excluded_apps`.
const ACT_INCLUDE: u32 = 400;
const ACT_INCLUDE_END: u32 = 499;

/// "What changed" stays on the page this long after a run ended.
const SUMMARY_SECS: i64 = 12 * 3600;

/// The current run state file, if any.
pub fn read_state() -> Option<RunState> {
    std::fs::read(run_dir().join("state"))
        .ok()
        .and_then(|b| RunState::parse(&String::from_utf8_lossy(&b)))
}

/// "in about 5 hours", "in about 20 minutes", "now".
pub fn until_text(at: i64, now: i64) -> String {
    let s = at - now;
    if s <= 60 {
        "now".into()
    } else if s < 2 * 3600 {
        format!("in about {} minutes", (s + 59) / 60)
    } else if s < 48 * 3600 {
        format!("in about {} hours", (s + 1800) / 3600)
    } else {
        format!("in about {} days", (s + 43_200) / 86_400)
    }
}

/// Rows of a run plus, when it ended, "What changed". `stop` = id of an enabled Stop button while running.
pub fn run_nodes(st: &RunState, stop: Option<bool>, v: &mut Vec<Node>) {
    // The sign-in run waits up to 3 minutes for the network before any step starts.
    let waiting = st.running && st.rows.iter().all(|r| r.state == RowState::Waiting);
    match st.net.as_deref() {
        Some("offline") if waiting => v.push(Node::Muted("Waiting for a network connection…".into())),
        Some("offline") => v.push(Node::Banner(
            BannerKind::Info,
            "You're offline, so steps that download are skipped.".into(),
        )),
        Some("metered") => v.push(Node::Banner(
            BannerKind::Info,
            "You're on a metered connection, so steps that download are skipped.".into(),
        )),
        _ => {}
    }
    if st.running {
        if st.stopping {
            v.push(Node::Banner(
                BannerKind::Info,
                "Stopping. Installs that already started will finish first.".into(),
            ));
        }
        if let Some(enabled) = stop {
            v.push(Node::Button {
                id: ACT_STOP,
                label: "Stop".into(),
                primary: false,
                enabled: enabled && !st.stopping,
                icon: Some(Icon::Close),
            });
        }
    } else {
        summary_nodes(st, v);
    }
    v.push(Node::Header {
        text: if st.running {
            format!("Running ({})", st.kind.noun())
        } else {
            "Steps of that run".into()
        },
        dim: false,
    });
    for r in &st.rows {
        v.push(Node::StepRow {
            title: r.title.clone(),
            state: r.state,
            detail: r.detail.clone(),
            pct: r.pct,
        });
    }
}

fn summary_nodes(st: &RunState, v: &mut Vec<Node>) {
    let changes: Vec<String> = st
        .records
        .iter()
        .flat_map(|r| r.result.changes.iter().cloned())
        .collect();
    let freed: u64 = st.records.iter().map(|r| r.result.freed_bytes).sum();
    let problems: Vec<&StepRecord> = st
        .records
        .iter()
        .filter(|r| matches!(r.result.status, Status::Failed | Status::Warn))
        .collect();
    let skipped: Vec<String> = st
        .records
        .iter()
        .filter_map(|r| match &r.result.status {
            Status::Skipped(Skip::NotDue) => None,
            Status::Skipped(s) => Some(format!("{}: {s}", r.title)),
            _ => None,
        })
        .collect();
    let took = (st.end_utc - st.start_utc).max(0);
    let head = if st.kind == Kind::Dry {
        "Test run finished"
    } else {
        "What changed"
    };
    v.push(Node::Header {
        text: format!("{head} ({} min {} s, {})", took / 60, took % 60, iso_utc(st.end_utc)),
        dim: false,
    });
    if changes.is_empty() {
        v.push(Node::Muted("Nothing changed.".into()));
    }
    for c in &changes {
        v.push(Node::Text(format!("• {c}")));
    }
    if freed > 0 {
        v.push(Node::Text(format!("• Space freed: {}", format_size(freed))));
    }
    for p in &problems {
        v.push(Node::Text(format!(
            "• Needs attention: {}: {}",
            p.title, p.result.summary
        )));
    }
    for s in &skipped {
        v.push(Node::Muted(format!("Skipped: {s}")));
    }
    if !st.restart.is_empty() {
        v.push(Node::Banner(
            BannerKind::Warn,
            format!("Restart required: {}.", st.restart.join("; ")),
        ));
        v.push(Node::Button {
            id: ACT_RESTART,
            label: "Restart now".into(),
            primary: true,
            enabled: true,
            icon: Some(Icon::Refresh),
        });
    }
}

/// What a pending admin request was for (to refresh the right data when it answers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Run,
    /// The sign-in run (`signin`): "already in progress" is information, not an error.
    SignIn,
    Stop,
    Auto,
    Setting,
}

pub struct Page {
    cfg: Config,
    state: Option<RunState>,
    live: Liveness,
    /// The run in the state file is going and its heartbeat moves.
    alive: bool,
    message: Option<(BannerKind, String)>,
    /// Auto-run task state, read when the page is loaded and after a change (never while painting).
    auto_on: Option<bool>,
    /// The sign-in task still runs with highest privileges (registered by App Hub 1.2.1 or earlier): the new exe
    /// refuses that `--auto`, so Settings offers Install or repair (ADR 0012).
    auto_old: bool,
    /// `load` ran at least once (before it, `auto_on` = None means unknown, not missing).
    loaded: bool,
    pending: Option<(Pending, Asked)>,
    ticker: Option<Ticker>,
    waker: Option<Waker>,
}

impl Default for Page {
    fn default() -> Self {
        Self::new()
    }
}

impl Page {
    pub fn new() -> Self {
        Self {
            cfg: Config::default(),
            state: None,
            live: Liveness::default(),
            alive: false,
            message: None,
            auto_on: None,
            auto_old: false,
            loaded: false,
            pending: None,
            ticker: None,
            waker: None,
        }
    }

    pub fn set_waker(&mut self, w: Waker) {
        self.waker = Some(w);
    }

    /// Reads settings, the auto-run task state and the run state (when the page is shown).
    pub fn load(&mut self) {
        self.cfg = load_config();
        self.auto_on = tasks::on_mta(|| tasks::enabled(TASK_AUTO));
        self.auto_old = tasks::on_mta(|| tasks::runs_highest(TASK_AUTO)) == Some(true);
        if self.auto_old {
            log::warn(
                "maintenance: the sign-in task is from an older App Hub (runs elevated); Install or repair fixes it",
            );
        }
        self.loaded = true;
        self.refresh();
    }

    /// Sign-in (`--auto`, after `load`): asks the admin helper for the due steps; nothing due = says when the next run
    /// is. No check of the state file here: a run cut off by the last sign-out leaves it at `running`, and the
    /// helper's "Run" mutex is the real one-run-at-a-time check.
    pub fn signin(&mut self) {
        if crate::runner::due_ids(&self.cfg).is_empty() {
            log::info("auto: nothing is due");
            let text = match crate::runner::next_due(&self.cfg) {
                Some(t) => format!(
                    "Nothing is due at this sign-in. Next maintenance: {} (at the first sign-in after that).",
                    until_text(t, now_unix())
                ),
                None => "Nothing is due. Every step is turned off in Settings.".into(),
            };
            self.message = Some((BannerKind::Info, text));
        } else {
            self.ask(Action::RunAuto, "Starting the due steps", Asked::SignIn);
        }
    }

    /// A run (manual or auto) is going and alive.
    pub fn is_running(&self) -> bool {
        self.alive
    }

    fn refresh(&mut self) {
        self.state = read_state();
        let alive = self.state.as_ref().is_some_and(|s| self.live.alive(s));
        self.alive = alive;
        let watch = self.pending.is_some() || alive;
        match (watch, &self.ticker, self.waker) {
            (true, None, Some(w)) => self.ticker = Some(Ticker::start(move || w.wake())),
            (false, Some(_), _) => self.ticker = None,
            _ => {}
        }
    }

    /// Called on every wake-up of the window (helper answers, ticker, workers).
    pub fn wake(&mut self) {
        if let Some((p, asked)) = &self.pending {
            let asked = *asked;
            match p.poll() {
                Poll::Waiting | Poll::Running => {}
                Poll::Done(r) => {
                    self.pending = None;
                    // A settings change shows its new value in place: a banner (or a "Saving" line) above the
                    // options moved the whole page on every −/+ (owner 2026-12-07). Errors still show.
                    self.message = match r {
                        Ok(t) if matches!(asked, Asked::Run | Asked::SignIn) => Some((BannerKind::Info, t)),
                        Err(e) if asked == Asked::SignIn && e.contains("already in progress") => {
                            Some((BannerKind::Info, "Maintenance is already running.".into()))
                        }
                        Ok(_) if matches!(asked, Asked::Auto | Asked::Setting) => None,
                        Ok(t) => Some((BannerKind::Ok, format!("{t}."))),
                        Err(e) => Some((BannerKind::Error, e)),
                    };
                    if matches!(asked, Asked::Auto | Asked::Setting) {
                        self.cfg = load_config();
                        self.auto_on = tasks::on_mta(|| tasks::enabled(TASK_AUTO));
                    }
                }
            }
        }
        self.refresh();
    }

    fn ask(&mut self, action: Action, label: &str, asked: Asked) {
        if self.pending.is_some() {
            return;
        }
        self.message = None;
        match Pending::start(action, label) {
            Ok(p) => {
                log::info(&format!("maintenance: asked the admin helper: {label}"));
                self.pending = Some((p, asked));
            }
            Err(e) => self.message = Some((BannerKind::Error, e.to_string())),
        }
        self.refresh();
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        if let Some((p, asked)) = &self.pending
            && !matches!(asked, Asked::Auto | Asked::Setting)
        {
            v.push(Node::Muted(format!("{}…", p.label)));
        }
        let busy = self.pending.is_some();
        let now = now_unix();
        let run = self.state.as_ref();
        let running = run.is_some_and(|s| s.running);
        let alive = self.alive;
        if running && !alive {
            v.push(Node::Banner(
                BannerKind::Warn,
                "The last run stopped answering (interrupted, or the PC restarted while it ran). Select Run now to \
                 run again."
                    .into(),
            ));
        }
        if alive {
            if let Some(s) = run {
                run_nodes(s, Some(!busy), &mut v);
            }
        } else {
            // One button (owner 2026-12-07): runs every step that is on. Due-only runs stay the sign-in auto-run's job.
            v.push(Node::Button {
                id: ACT_RUN_ALL,
                label: "Run now".into(),
                primary: true,
                enabled: !busy,
                icon: Some(Icon::PlayArrow),
            });
            if let Some(s) = run.filter(|s| !s.running && now - s.end_utc < SUMMARY_SECS) {
                summary_nodes(s, &mut v);
            }
            v.push(Node::Header {
                text: "Steps".into(),
                dim: false,
            });
            for s in all_steps(&self.cfg) {
                v.push(Node::StepRow {
                    title: s.title(),
                    state: RowState::Waiting,
                    // No due state or schedule on the page (owner 2026-12-07); a step that is off says so.
                    detail: if self.cfg.interval(s.id()) == 0 {
                        "Off".into()
                    } else {
                        String::new()
                    },
                    pct: None,
                });
            }
        }
        v
    }

    /// The sign-in auto-run task could not be found (Settings then offers Install or repair).
    pub fn auto_task_missing(&self) -> bool {
        self.loaded && (self.auto_on.is_none() || self.auto_old)
    }

    /// Settings > Maintenance: every maintenance option, grouped (owner 2026-12-07: everything configurable lives in
    /// Settings). Shows this page's own status (answers of the admin helper) on top.
    pub fn settings_view(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        let busy = self.pending.is_some() || self.alive;
        if self.alive {
            v.push(Node::Muted("Settings are locked while maintenance runs.".into()));
        }
        self.auto_nodes(&mut v, busy);
        self.settings_nodes(&mut v, busy);
        v
    }

    fn auto_nodes(&self, v: &mut Vec<Node>, busy: bool) {
        v.push(Node::Header {
            text: "Auto-run".into(),
            dim: false,
        });
        v.push(Node::Text(match self.auto_on {
            Some(_) if self.auto_old => {
                "The auto-run task is from an older App Hub, so nothing runs at sign-in. Select Install or repair in \
                 Settings > General."
                    .into()
            }
            Some(true) => "On. When you sign in, App Hub opens on the Maintenance page and runs the due steps.".into(),
            Some(false) => "Off.".into(),
            None => "The auto-run task is missing. Select Install or repair in Settings > General.".into(),
        }));
        if let Some(on) = self.auto_on {
            v.push(Node::Button {
                id: ACT_AUTO_TOGGLE,
                label: if on {
                    "Turn auto-run off".into()
                } else {
                    "Turn auto-run on".into()
                },
                primary: false,
                enabled: !busy,
                icon: Some(Icon::Schedule),
            });
        }
    }

    fn settings_nodes(&self, v: &mut Vec<Node>, busy: bool) {
        let buttons = |i: usize, choices: &[u32], cur: u32| {
            let b = ACT_SET + 2 * i as u32;
            vec![
                (b, "−".to_string(), !busy && step_choice(choices, cur, false) != cur),
                (b + 1, "+".to_string(), !busy && step_choice(choices, cur, true) != cur),
            ]
        };
        let header = |v: &mut Vec<Node>, text: &str| {
            v.push(Node::Header {
                text: text.into(),
                dim: false,
            })
        };
        header(v, "Schedule");
        let steps = all_steps(&self.cfg);
        for (i, s) in steps.iter().enumerate() {
            v.push(Node::Item {
                text: format!("{}: {}", s.title(), interval_text(self.cfg.interval(s.id()))),
                muted: self.cfg.interval(s.id()) == 0,
                buttons: buttons(i, &INTERVALS, self.cfg.interval(s.id())),
            });
        }
        // Number settings by group (indexes into NUMBERS: 0 volume, 1 temp age, 2 free space, 3 heat, 4 wear,
        // 5 restore points kept).
        for (title, ids) in [
            ("Sound", &[0usize][..]),
            ("Cleanup", &[1, 5][..]),
            ("Warnings", &[2, 3, 4][..]),
        ] {
            header(v, title);
            for &j in ids {
                if let Some(n) = NUMBERS.get(j) {
                    v.push(Node::Item {
                        text: format!("{}: {}", n.label, n.show(number_get(&self.cfg, j))),
                        muted: false,
                        buttons: buttons(steps.len() + j, n.choices, number_get(&self.cfg, j)),
                    });
                }
            }
        }
        header(v, "Exclusions");
        if self.cfg.excluded_apps.is_empty() {
            v.push(Node::Muted("No apps are excluded from maintenance updates.".into()));
        }
        for (i, x) in self.cfg.excluded_apps.iter().enumerate().take(100) {
            v.push(Node::Item {
                text: format!("{x}: never updated by maintenance"),
                muted: false,
                buttons: vec![(ACT_INCLUDE + i as u32, "Include".into(), !busy)],
            });
        }
        v.push(Node::Gap(8));
        v.push(Node::Button {
            id: ACT_DEFAULTS,
            label: "Reset to defaults".into(),
            primary: false,
            enabled: !busy,
            icon: None,
        });
    }

    /// The absolute new value for a −/+ press (sent as such, so a repeated request changes nothing more).
    fn setting_target(&self, id: u32) -> Option<(String, u32, String)> {
        let k = ((id - ACT_SET) / 2) as usize;
        let up = (id - ACT_SET) % 2 == 1;
        let steps = all_steps(&self.cfg);
        if let Some(s) = steps.get(k) {
            let cur = self.cfg.interval(s.id());
            let new = step_choice(&INTERVALS, cur, up);
            if new == cur {
                return None;
            }
            return Some((
                s.id().to_string(),
                new,
                format!("{}: {}", s.title(), interval_text(new)),
            ));
        }
        let j = k.checked_sub(steps.len())?;
        let n = NUMBERS.get(j)?;
        let cur = number_get(&self.cfg, j);
        let new = step_choice(n.choices, cur, up);
        if new == cur {
            return None;
        }
        Some((n.id.to_string(), new, format!("{}: {}", n.label, n.show(new))))
    }

    /// Handles page actions; returns true when the id was one of the page's.
    pub fn action(&mut self, id: u32, ctx: &mut Ctx) -> bool {
        match id {
            ACT_RUN_DUE => self.ask(Action::RunDue, "Starting the due steps", Asked::Run),
            ACT_RUN_ALL => self.ask(Action::RunAll, "Starting every step", Asked::Run),
            ACT_DRY => self.ask(Action::Dry, "Starting a test run", Asked::Run),
            ACT_STOP => self.ask(Action::Stop, "Asking the run to stop", Asked::Stop),
            ACT_AUTO_TOGGLE => {
                let on = !self.auto_on.unwrap_or(false);
                let what = if on {
                    "Turning the auto-run on"
                } else {
                    "Turning the auto-run off"
                };
                self.ask(Action::Auto(on), what, Asked::Auto);
            }
            ACT_SET..=ACT_SET_END => {
                if let Some((sid, value, what)) = self.setting_target(id) {
                    self.ask(
                        Action::Set { id: sid, value },
                        &format!("Saving {what}"),
                        Asked::Setting,
                    );
                }
            }
            ACT_INCLUDE..=ACT_INCLUDE_END => {
                if let Some(x) = self.cfg.excluded_apps.get((id - ACT_INCLUDE) as usize).cloned() {
                    self.ask(
                        Action::Include(x.clone()),
                        &format!("Including {x} in maintenance updates again"),
                        Asked::Setting,
                    );
                }
            }
            ACT_DEFAULTS => {
                if ctx.confirm(
                    "Reset settings?",
                    "Set every step back to every 8 hours and every number back to its default (volume 10%, keep 15 restore points)?",
                ) {
                    self.ask(Action::Defaults, "Resetting the settings", Asked::Setting);
                }
            }
            ACT_RESTART => {
                if ctx.confirm(
                    "Restart now?",
                    "Save your work in any open apps first.\n\nRestart your PC now?",
                ) {
                    log::info("maintenance: restart requested by the user");
                    if let Err(e) = power::restart_now() {
                        self.message = Some((BannerKind::Error, format!("Couldn't restart ({e}).")));
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn until_text_rounds() {
        assert_eq!(until_text(100, 100), "now");
        assert_eq!(until_text(100 + 20 * 60, 100), "in about 20 minutes");
        assert_eq!(until_text(100 + 20 * 3600, 100), "in about 20 hours");
        assert_eq!(until_text(100 + 3 * 86_400, 100), "in about 3 days");
    }

    #[test]
    fn setting_buttons_send_absolute_values() {
        let p = Page::new();
        // Step 0 (restore point) is every 8 hours by default: "−" sends 0 (off), "+" sends 24.
        assert_eq!(p.setting_target(ACT_SET).map(|t| t.1), Some(0));
        assert_eq!(p.setting_target(ACT_SET + 1).map(|t| t.1), Some(24));
        let n = all_steps(&Config::default()).len() as u32;
        // First number (volume 10): "+" sends 15.
        assert_eq!(
            p.setting_target(ACT_SET + 2 * n + 1).map(|t| (t.0, t.1)),
            Some(("target_volume".into(), 15))
        );
        assert_eq!(p.setting_target(ACT_SET + 2 * (n + 40)), None);
    }
}
