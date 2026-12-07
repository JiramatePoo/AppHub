//! The Maintenance page (admin window and auto-run window): step rows with live progress, run due / run all / dry run /
//! stop, "What changed" after a run, restart reasons with Restart now, auto-run on/off, recent history.
//!
//! The run happens on a worker thread: it checks the network (auto-run: waits up to 3 minutes), turns download steps
//! into "skipped: offline/metered" when needed, starts the engine and forwards its events through a channel, waking
//! the window for each one.

use crate::{Config, all_steps, format_size};
use apphub_core::layout::{TASK_AUTO, data_dir};
use apphub_core::log;
use apphub_core::time::{iso_utc, now_unix};
use apphub_engine::history::{self, RunRecord, StepRecord};
use apphub_engine::{Cancel, Engine, Event, Needs, Skip, Status, Step, StepCtx, StepResult, due};
use apphub_ui::{BannerKind, Ctx, Node, RowState, Waker};
use apphub_win::net::Net;
use apphub_win::reg::{self, Root};
use apphub_win::{power, tasks};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub const ACT_RUN_DUE: u32 = 200;
pub const ACT_RUN_ALL: u32 = 201;
pub const ACT_DRY: u32 = 202;
pub const ACT_STOP: u32 = 203;
pub const ACT_RESTART: u32 = 204;
pub const ACT_AUTO_TOGGLE: u32 = 205;

const LAST_RUN_KEY: &str = r"SOFTWARE\AppHub\LastRun";

/// What started the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Manual,
    Auto,
    Dry,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Manual => "manual",
            Kind::Auto => "auto",
            Kind::Dry => "dry",
        }
    }
}

enum Msg {
    Net(Net),
    Started(Cancel),
    Engine(Event),
}

#[derive(PartialEq)]
enum Phase {
    Idle,
    Running,
    Done,
}

struct Row {
    id: &'static str,
    title: String,
    state: RowState,
    detail: String,
    pct: Option<u8>,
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

pub struct Page {
    cfg: Config,
    kind: Kind,
    rows: Vec<Row>,
    phase: Phase,
    rx: Option<Receiver<Msg>>,
    cancel: Option<Cancel>,
    waker: Option<Waker>,
    records: Vec<StepRecord>,
    start_utc: i64,
    started: Option<Instant>,
    net_note: Option<String>,
    restart: Vec<String>,
    message: Option<(BannerKind, String)>,
    /// Auto-run task state, read when the page is created and after a change (never while painting).
    auto_on: Option<bool>,
}

/// Last run time of a step (Unix seconds) from HKLM.
pub fn last_run(id: &str) -> Option<i64> {
    reg::get_string(Root::LocalMachine, LAST_RUN_KEY, id).and_then(|s| s.parse().ok())
}

/// Ids of the steps due now.
pub fn due_ids(cfg: &Config) -> Vec<&'static str> {
    let now = now_unix();
    all_steps(cfg)
        .iter()
        .map(|s| s.id())
        .filter(|id| due::is_due(last_run(id), due::default_interval_days(id), now))
        .collect()
}

/// Maintenance settings from HKLM (admin-write only); defaults where unset.
pub fn load_config() -> Config {
    let mut c = Config::default();
    let k = r"SOFTWARE\AppHub";
    if let Some(v) = reg::get_dword(Root::LocalMachine, k, "TargetVolume") {
        c.target_volume = v.min(100) as u8;
    }
    if let Some(list) = reg::get_multi(Root::LocalMachine, k, "ExcludedApps") {
        c.excluded_apps = list;
    }
    c
}

impl Page {
    pub fn new(cfg: Config, auto: bool) -> Self {
        let now = now_unix();
        let rows = all_steps(&cfg)
            .iter()
            .map(|s| {
                let last = last_run(s.id());
                let is_due = due::is_due(last, due::default_interval_days(s.id()), now);
                let detail = match last {
                    Some(t) => format!("{} · last run {}", if is_due { "Due" } else { "Not due" }, iso_utc(t)),
                    None => "Due · never run".into(),
                };
                Row {
                    id: s.id(),
                    title: s.title(),
                    state: RowState::Waiting,
                    detail,
                    pct: None,
                }
            })
            .collect();
        Self {
            cfg,
            kind: if auto { Kind::Auto } else { Kind::Manual },
            rows,
            phase: Phase::Idle,
            rx: None,
            cancel: None,
            waker: None,
            records: Vec::new(),
            start_utc: 0,
            started: None,
            net_note: None,
            restart: Vec::new(),
            message: None,
            auto_on: tasks::on_mta(|| tasks::enabled(TASK_AUTO)),
        }
    }

    pub fn set_waker(&mut self, w: Waker) {
        self.waker = Some(w);
    }

    pub fn is_running(&self) -> bool {
        self.phase == Phase::Running
    }

    /// Starts a run. `all = false` runs only due steps.
    pub fn start(&mut self, kind: Kind, all: bool) {
        if self.phase == Phase::Running {
            return;
        }
        let Some(waker) = self.waker else { return };
        let now = now_unix();
        let steps = all_steps(&self.cfg);
        let due: Vec<bool> = steps
            .iter()
            .map(|s| all || due::is_due(last_run(s.id()), due::default_interval_days(s.id()), now))
            .collect();
        if !due.iter().any(|d| *d) {
            self.message = Some((
                BannerKind::Info,
                "Nothing is due. Use \"Run everything now\" to run all steps.".into(),
            ));
            return;
        }
        self.kind = kind;
        self.phase = Phase::Running;
        self.records.clear();
        self.restart.clear();
        self.message = None;
        self.net_note = None;
        self.start_utc = now;
        self.started = Some(Instant::now());
        for r in &mut self.rows {
            r.state = RowState::Waiting;
            r.pct = None;
            r.detail = "Waiting".into();
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let auto = kind == Kind::Auto;
        let dry = kind == Kind::Dry;
        log::info(&format!(
            "maintenance: {} run started ({} steps)",
            kind.word(),
            due.iter().filter(|d| **d).count()
        ));
        std::thread::spawn(move || {
            let _com = tasks::Com::init_mta();
            let needs_net = steps.iter().zip(&due).any(|(s, d)| *d && s.needs().network);
            let mut net = if needs_net {
                apphub_win::net::state()
            } else {
                Net::Unmetered
            };
            if auto && net == Net::Offline {
                // Signed in just now: the network may still be coming up. Wait up to 3 minutes.
                let until = Instant::now() + Duration::from_secs(180);
                while net == Net::Offline && Instant::now() < until {
                    let _ = tx.send(Msg::Net(net));
                    waker.wake();
                    std::thread::sleep(Duration::from_secs(5));
                    net = apphub_win::net::state();
                }
            }
            let _ = tx.send(Msg::Net(net));
            let plan: Vec<Arc<dyn Step>> = steps
                .into_iter()
                .zip(due)
                .map(|(s, d)| -> Arc<dyn Step> {
                    let why = if !d {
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
            match Engine::start(plan, dry) {
                Ok(h) => {
                    let _ = tx.send(Msg::Started(h.cancel.clone()));
                    for e in h.events.iter() {
                        let done = e == Event::Done;
                        if tx.send(Msg::Engine(e)).is_err() {
                            return;
                        }
                        waker.wake();
                        if done {
                            return;
                        }
                    }
                }
                Err(e) => {
                    log::error(&format!("maintenance: plan error {e:?}"));
                    let _ = tx.send(Msg::Engine(Event::Done));
                    waker.wake();
                }
            }
        });
    }

    pub fn stop(&mut self) {
        if let Some(c) = &self.cancel {
            c.cancel();
            self.message = Some((
                BannerKind::Info,
                "Stopping: installs that already started finish first.".into(),
            ));
        }
    }

    /// Collects worker events. Returns true when the run just finished (the auto window then flashes).
    pub fn wake(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        let mut finished = false;
        for m in msgs {
            match m {
                Msg::Net(Net::Offline) => self.net_note = Some("Offline: download steps are skipped.".into()),
                Msg::Net(Net::Metered) => {
                    self.net_note = Some("Metered connection: download steps are skipped.".into())
                }
                Msg::Net(Net::Unmetered) => self.net_note = None,
                Msg::Started(c) => self.cancel = Some(c),
                Msg::Engine(e) => finished |= self.on_event(e),
            }
        }
        finished
    }

    fn row(&mut self, id: &str) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.id == id)
    }

    fn on_event(&mut self, e: Event) -> bool {
        match e {
            Event::Started { id } => {
                if let Some(r) = self.row(id) {
                    r.state = RowState::Running;
                    r.detail = "Running...".into();
                }
            }
            Event::Progress { id, pct, text } => {
                if let Some(r) = self.row(id) {
                    r.pct = pct;
                    r.detail = text;
                }
            }
            Event::Log { id, text } => log::info(&format!("maintenance: {id}: {text}")),
            Event::Finished { id, result, elapsed } => {
                let dry = self.kind == Kind::Dry;
                if let Some(r) = self.row(id) {
                    r.state = match result.status {
                        Status::Ok => RowState::Ok,
                        Status::Warn => RowState::Warn,
                        Status::Failed => RowState::Failed,
                        Status::Skipped(_) | Status::Cancelled => RowState::Skipped,
                    };
                    r.pct = None;
                    r.detail = match &result.status {
                        Status::Skipped(s) => format!("Skipped: {s}"),
                        Status::Cancelled => "Stopped".into(),
                        _ => result.summary.clone(),
                    };
                }
                log::info(&format!(
                    "maintenance: {id} {} ({:.0}s): {}",
                    result.status.word(),
                    elapsed.as_secs_f32(),
                    result.summary
                ));
                if !dry && matches!(result.status, Status::Ok | Status::Warn) {
                    let _ = reg::set_string(Root::LocalMachine, LAST_RUN_KEY, id, &now_unix().to_string());
                }
                if let Some(why) = &result.restart {
                    self.restart.push(why.clone());
                }
                let title = self
                    .rows
                    .iter()
                    .find(|r| r.id == id)
                    .map(|r| r.title.clone())
                    .unwrap_or_default();
                self.records.push(StepRecord {
                    id: id.to_string(),
                    title,
                    seconds: elapsed.as_secs(),
                    result,
                });
            }
            Event::Done => {
                self.phase = Phase::Done;
                self.cancel = None;
                for why in power::pending_reasons() {
                    if !self.restart.contains(&why) {
                        self.restart.push(why);
                    }
                }
                if self.kind != Kind::Dry {
                    let rec = RunRecord {
                        start_utc: self.start_utc,
                        end_utc: now_unix(),
                        kind: self.kind.word().into(),
                        steps: self.records.clone(),
                    };
                    if let Err(e) = history::save(&data_dir().join("history"), &rec, 60) {
                        log::error(&format!("maintenance: history not saved ({e})"));
                    }
                }
                log::info("maintenance: run finished");
                return true;
            }
        }
        false
    }

    fn summary_nodes(&self, v: &mut Vec<Node>) {
        let changes: Vec<String> = self
            .records
            .iter()
            .flat_map(|r| r.result.changes.iter().cloned())
            .collect();
        let freed: u64 = self.records.iter().map(|r| r.result.freed_bytes).sum();
        let problems: Vec<&StepRecord> = self
            .records
            .iter()
            .filter(|r| matches!(r.result.status, Status::Failed | Status::Warn))
            .collect();
        let skipped: Vec<String> = self
            .records
            .iter()
            .filter_map(|r| match &r.result.status {
                Status::Skipped(Skip::NotDue) => None,
                Status::Skipped(s) => Some(format!("{}: {s}", r.title)),
                _ => None,
            })
            .collect();
        let took = self.started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let head = if self.kind == Kind::Dry {
            "Dry run finished"
        } else {
            "What changed"
        };
        v.push(Node::Header {
            text: format!("{head} ({} min {} s)", took / 60, took % 60),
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
            v.push(Node::Text(format!("• Needs a look: {}: {}", p.title, p.result.summary)));
        }
        for s in &skipped {
            v.push(Node::Muted(format!("Skipped: {s}")));
        }
        if !self.restart.is_empty() {
            v.push(Node::Banner(
                BannerKind::Warn,
                format!("Restart needed: {}.", self.restart.join("; ")),
            ));
            v.push(Node::Button {
                id: ACT_RESTART,
                label: "Restart now".into(),
                primary: true,
                enabled: true,
            });
        }
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        if let Some(n) = &self.net_note {
            v.push(Node::Banner(BannerKind::Info, n.clone()));
        }
        if self.phase == Phase::Done {
            self.summary_nodes(&mut v);
        }
        if self.phase == Phase::Running {
            v.push(Node::Button {
                id: ACT_STOP,
                label: "Stop".into(),
                primary: false,
                enabled: self.cancel.is_some(),
            });
        } else {
            v.push(Node::Button {
                id: ACT_RUN_DUE,
                label: "Run due steps".into(),
                primary: true,
                enabled: true,
            });
            v.push(Node::Button {
                id: ACT_RUN_ALL,
                label: "Run everything now".into(),
                primary: false,
                enabled: true,
            });
            v.push(Node::Button {
                id: ACT_DRY,
                label: "Dry run (change nothing)".into(),
                primary: false,
                enabled: true,
            });
        }
        v.push(Node::Header {
            text: "Steps".into(),
            dim: false,
        });
        for r in &self.rows {
            v.push(Node::StepRow {
                title: r.title.clone(),
                state: r.state,
                detail: r.detail.clone(),
                pct: r.pct,
            });
        }
        v.push(Node::Header {
            text: "Auto-run".into(),
            dim: false,
        });
        let on = self.auto_on;
        v.push(Node::Text(match on {
            Some(true) => {
                "On: due steps run 2 minutes after you sign in; the window stays open with what changed.".into()
            }
            Some(false) => "Off.".into(),
            None => "The auto-run task is missing: use Settings > Install / repair.".into(),
        }));
        if let Some(on) = on {
            v.push(Node::Button {
                id: ACT_AUTO_TOGGLE,
                label: if on {
                    "Turn auto-run off".into()
                } else {
                    "Turn auto-run on".into()
                },
                primary: false,
                enabled: self.phase != Phase::Running,
            });
        }
        let recent = history::load_recent(&data_dir().join("history"), 5);
        if !recent.is_empty() {
            v.push(Node::Header {
                text: "History".into(),
                dim: false,
            });
            for r in recent {
                v.push(Node::Muted(format!(
                    "{} · {} · {} · {} change(s){}",
                    iso_utc(r.start_utc),
                    r.kind,
                    r.overall(),
                    r.changes().len(),
                    if r.freed_bytes() > 0 {
                        format!(" · freed {}", format_size(r.freed_bytes()))
                    } else {
                        String::new()
                    }
                )));
            }
        }
        v
    }

    /// Handles page actions; returns true when the id was one of the page's.
    pub fn action(&mut self, id: u32, ctx: &mut Ctx) -> bool {
        match id {
            ACT_RUN_DUE => self.start(Kind::Manual, false),
            ACT_RUN_ALL => self.start(Kind::Manual, true),
            ACT_DRY => self.start(Kind::Dry, true),
            ACT_STOP => self.stop(),
            ACT_RESTART => {
                if self.phase == Phase::Running {
                    return true;
                }
                if ctx.confirm(
                    "Restart now?",
                    "Save your work in every open app first.\n\nRestart the PC now?",
                ) {
                    log::info("maintenance: restart requested by the user");
                    if let Err(e) = power::restart_now() {
                        self.message = Some((BannerKind::Error, format!("Could not restart ({e}).")));
                    }
                }
            }
            ACT_AUTO_TOGGLE => {
                let on = self.auto_on.unwrap_or(false);
                let r = tasks::on_mta(|| tasks::set_enabled(TASK_AUTO, !on));
                self.auto_on = tasks::on_mta(|| tasks::enabled(TASK_AUTO));
                match r {
                    Ok(()) => log::info(&format!(
                        "maintenance: auto-run turned {}",
                        if on { "off" } else { "on" }
                    )),
                    Err(e) => self.message = Some((BannerKind::Error, format!("Could not change the auto-run ({e})."))),
                }
            }
            _ => return false,
        }
        true
    }
}
