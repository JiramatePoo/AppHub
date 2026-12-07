//! Apps (docs/PLAN.md C5.4): Search | Installed | App sets. The user window installs, uninstalls and rolls back
//! through a queue that runs one item at a time (Windows Installer runs one MSI at a time), with a result per item and
//! retry (ADR 0009: winget refuses per-user packages elevated; installers for all users show their own Windows prompt).
//! Install queues and set files are built and chosen inside the window that runs them, never passed in from outside.
#![forbid(unsafe_code)]

pub mod sets;

use apphub_core::log;
use apphub_ui::{BannerKind, Ctx, Node, Waker};
use apphub_win::{dialog, process, system, tasks::Com};
use apphub_winget::args::{self, PinKind};
use apphub_winget::rows::{self, ListRow, SearchRow};
use apphub_winget::{Outcome, classify, codes::mentions_restart, run};
use sets::{AppSet, SetPin};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const TAB_SEARCH: u32 = 10;
const TAB_INSTALLED: u32 = 11;
const TAB_SETS: u32 = 12;
pub const SEARCH_BOX: u32 = 100;
const SEARCH_GO: u32 = 101;
const RUN_QUEUE: u32 = 102;
const CLEAR_QUEUE: u32 = 103;
const SAVE_SET: u32 = 104;
const OPEN_SET: u32 = 105;
const SET_ADD: u32 = 106;
const REFRESH: u32 = 107;
const ADD_RESULT: u32 = 1000;
const UNINSTALL: u32 = 2000;
const ROLLBACK: u32 = 3000;
const ROLL_TO: u32 = 4000;
const RETRY: u32 = 5000;
const SETTINGS_UNINSTALL: u32 = 6000;
const UPDATE: u32 = 7000;
const RANGE: u32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Search,
    Installed,
    Sets,
}

/// What one queue item does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Install {
        id: String,
        source: String,
        version: Option<String>,
    },
    Uninstall {
        id: String,
        source: String,
    },
    /// Restore point, uninstall, install the older version, then block upgrades.
    Rollback {
        id: String,
        source: String,
        version: String,
    },
    Pin {
        id: String,
        source: String,
        kind: PinKind,
    },
}

impl Action {
    fn key(&self) -> String {
        match self {
            Action::Install { id, .. } => format!("install:{id}"),
            Action::Uninstall { id, .. } => format!("uninstall:{id}"),
            Action::Rollback { id, .. } => format!("rollback:{id}"),
            Action::Pin { id, .. } => format!("pin:{id}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QState {
    Waiting,
    Running,
    Done(String),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct QItem {
    pub name: String,
    pub action: Action,
    pub state: QState,
}

enum Job {
    Search(String),
    List,
    Versions(String, String),
    Export(PathBuf, Vec<SetPin>),
    Run(Vec<(usize, Action)>),
}

enum Msg {
    Search(Result<Vec<SearchRow>, String>),
    List(Result<Vec<ListRow>, String>),
    Versions(String, Vec<String>),
    Exported(Result<String, String>),
    Item(usize, QState),
    /// A restart is needed before the rest can install: the queue stops here.
    Paused(String),
    QueueDone,
}

fn winget_run(a: &[String], limit: u64) -> Result<run::Output, String> {
    let wg =
        run::winget().map_err(|_| "winget not found: update App Installer from the Microsoft Store".to_string())?;
    run::run(&wg, a, Duration::from_secs(limit), false, &|| false).map_err(|e| format!("{e:?}"))
}

fn last_line(t: &str) -> String {
    t.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("no output")
        .to_string()
}

/// Runs one queue action; `Err(Some(reason))` with the restart text pauses the queue.
pub fn run_action(a: &Action) -> (QState, Option<String>) {
    let install = |id: &str, source: &str, version: Option<&str>| -> (QState, Option<String>) {
        let args = match args::install(id, source, version, None) {
            Ok(a) => a,
            Err(e) => return (QState::Failed(format!("{e:?}")), None),
        };
        match winget_run(&args, 60 * 60) {
            Ok(o) => match classify(o.code) {
                Outcome::Ok if mentions_restart(&o.text) => (QState::Done("installed, restart to finish".into()), None),
                Outcome::Ok | Outcome::AlreadyCurrent => (QState::Done("installed".into()), None),
                Outcome::OkRestart => (QState::Done("installed, restart to finish".into()), None),
                Outcome::RestartFirst => (
                    QState::Failed("restart first".into()),
                    Some("an installer needs a restart before it can continue".into()),
                ),
                Outcome::HashMismatch => (
                    QState::Failed("installer hash mismatch: not installed (never bypassed)".into()),
                    None,
                ),
                Outcome::InUse => (QState::Failed("in use: close the app and retry".into()), None),
                _ => (
                    QState::Failed(format!("{} (0x{:08X})", last_line(&o.text), o.code)),
                    None,
                ),
            },
            Err(e) => (QState::Failed(e), None),
        }
    };
    let uninstall = |id: &str, source: &str| -> Result<(), String> {
        let args = args::uninstall(id, source).map_err(|e| format!("{e:?}"))?;
        let o = winget_run(&args, 30 * 60)?;
        match o.code {
            0 => Ok(()),
            // A user-scope package while elevated: winget refuses (0x8A15007D, verified 2026-12-07).
            0x8A15_007D => Err("installed for your user only: change it from the normal App Hub window".into()),
            c => Err(format!("{} (0x{c:08X})", last_line(&o.text))),
        }
    };
    match a {
        Action::Install { id, source, version } => install(id, source, version.as_deref()),
        Action::Uninstall { id, source } => match uninstall(id, source) {
            Ok(()) => (QState::Done("uninstalled".into()), None),
            Err(e) => (QState::Failed(e), None),
        },
        Action::Rollback { id, source, version } => {
            let _com = Com::init_mta();
            let rp = match system::create_restore_point(&format!("App Hub roll back {id}")) {
                Ok(_) => "restore point ok",
                Err(_) => "no restore point",
            };
            if let Err(e) = uninstall(id, source) {
                return (QState::Failed(format!("uninstall: {e}")), None);
            }
            let (st, pause) = install(id, source, Some(version));
            if let QState::Failed(e) = st {
                return (
                    QState::Failed(format!("old version not installed: {e} (the app is now uninstalled)")),
                    pause,
                );
            }
            let pinned = args::pin_add(id, source, &PinKind::Blocking)
                .ok()
                .and_then(|a| winget_run(&a, 120).ok())
                .is_some_and(|o| o.code == 0);
            (
                QState::Done(format!(
                    "rolled back to {version}{}; {rp}",
                    if pinned {
                        ", blocked from upgrades"
                    } else {
                        ", pin failed"
                    }
                )),
                None,
            )
        }
        Action::Pin { id, source, kind } => match args::pin_add(id, source, kind)
            .map_err(|e| format!("{e:?}"))
            .and_then(|a| winget_run(&a, 120))
        {
            Ok(o) if o.code == 0 => (QState::Done("pinned".into()), None),
            Ok(o) => (QState::Failed(last_line(&o.text)), None),
            Err(e) => (QState::Failed(e), None),
        },
    }
}

fn worker(jobs: Receiver<Job>, tx: Sender<Msg>, waker: Waker) {
    std::thread::spawn(move || {
        let send = |m: Msg| {
            let ok = tx.send(m).is_ok();
            waker.wake();
            ok
        };
        for job in jobs {
            let alive = match job {
                Job::Search(q) => send(Msg::Search(match args::search(&q) {
                    Ok(a) => winget_run(&a, 120).map(|o| rows::parse_search(&o.text)),
                    Err(_) => Err("type a name (letters, numbers; up to 100 characters)".into()),
                })),
                Job::List => send(Msg::List(
                    winget_run(
                        &[
                            "list".into(),
                            "--accept-source-agreements".into(),
                            "--disable-interactivity".into(),
                        ],
                        300,
                    )
                    .map(|o| rows::parse_list(&o.text)),
                )),
                Job::Versions(id, source) => {
                    let v = args::show_versions(&id, &source)
                        .ok()
                        .and_then(|a| winget_run(&a, 120).ok())
                        .map(|o| rows::parse_versions(&o.text))
                        .unwrap_or_default();
                    send(Msg::Versions(id, v))
                }
                Job::Export(path, pins) => {
                    let tmp = apphub_core::layout::user_dir()
                        .unwrap_or_else(std::env::temp_dir)
                        .join("export.tmp.json");
                    let a: Vec<String> = [
                        "export",
                        "-o",
                        &tmp.to_string_lossy(),
                        "--accept-source-agreements",
                        "--disable-interactivity",
                    ]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                    let r = winget_run(&a, 300)
                        .and_then(|_| std::fs::read_to_string(&tmp).map_err(|e| format!("export file: {e}")))
                        .and_then(|t| sets::add_extras(&t, &pins))
                        .and_then(|t| {
                            std::fs::write(&path, t).map_err(|e| format!("cannot write {}: {e}", path.display()))
                        });
                    let _ = std::fs::remove_file(&tmp);
                    send(Msg::Exported(r.map(|_| path.display().to_string())))
                }
                Job::Run(items) => {
                    let mut alive = true;
                    for (i, a) in items {
                        alive &= send(Msg::Item(i, QState::Running));
                        let (st, pause) = run_action(&a);
                        log::info(&format!("apps: {} -> {st:?}", a.key()));
                        alive &= send(Msg::Item(i, st));
                        if let Some(why) = pause {
                            alive &= send(Msg::Paused(why));
                            break;
                        }
                    }
                    alive & send(Msg::QueueDone)
                }
            };
            if !alive {
                return;
            }
        }
    });
}

pub struct AppsPage {
    tab: Tab,
    query: String,
    results: Option<Result<Vec<SearchRow>, String>>,
    installed: Option<Result<Vec<ListRow>, String>>,
    versions: Option<(String, String, Vec<String>)>,
    set: Option<(PathBuf, AppSet)>,
    queue: Vec<QItem>,
    running: bool,
    busy: Option<&'static str>,
    message: Option<(BannerKind, String)>,
    jobs: Option<Sender<Job>>,
    rx: Option<Receiver<Msg>>,
    /// Icons of installed apps (Uninstall registry), read with each installed list.
    arp: Vec<apphub_winget::arp::ArpIcon>,
}

impl Default for AppsPage {
    fn default() -> Self {
        Self::new()
    }
}

impl AppsPage {
    pub fn new() -> Self {
        Self {
            tab: Tab::Search,
            query: String::new(),
            results: None,
            installed: None,
            versions: None,
            set: None,
            queue: Vec::new(),
            running: false,
            busy: None,
            message: None,
            jobs: None,
            rx: None,
            arp: Vec::new(),
        }
    }

    pub fn start(&mut self, waker: Waker) {
        let (jtx, jrx) = channel();
        let (tx, rx) = channel();
        worker(jrx, tx, waker);
        self.jobs = Some(jtx);
        self.rx = Some(rx);
    }

    fn send(&mut self, j: Job, what: &'static str) {
        if let Some(t) = &self.jobs
            && t.send(j).is_ok()
        {
            self.busy = Some(what);
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn wake(&mut self) {
        let Some(rx) = &self.rx else { return };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Search(r) => {
                    self.results = Some(r);
                    self.busy = None;
                }
                Msg::List(r) => {
                    self.arp = apphub_winget::arp::read();
                    self.installed = Some(r);
                    self.busy = None;
                }
                Msg::Versions(id, v) => {
                    if let Some(x) = &mut self.versions
                        && x.0 == id
                    {
                        x.2 = v;
                    }
                    self.busy = None;
                }
                Msg::Exported(r) => {
                    self.busy = None;
                    self.message = Some(match r {
                        Ok(p) => (
                            BannerKind::Ok,
                            format!("App set saved: {p}. It also works without App Hub: winget import -i \"{p}\""),
                        ),
                        Err(e) => (BannerKind::Error, format!("Could not save the app set: {e}")),
                    });
                }
                Msg::Item(i, st) => {
                    if let Some(q) = self.queue.get_mut(i) {
                        q.state = st;
                    }
                }
                Msg::Paused(why) => {
                    self.message = Some((
                        BannerKind::Warn,
                        format!("Queue paused: {why}. Restart, then press Run queue again."),
                    ))
                }
                Msg::QueueDone => {
                    self.running = false;
                    self.installed = None; // stale after installs
                }
            }
        }
    }

    fn enqueue(&mut self, name: String, action: Action) {
        let key = action.key();
        if self
            .queue
            .iter()
            .any(|q| q.action.key() == key && matches!(q.state, QState::Waiting | QState::Running))
        {
            return; // the same set opened twice, or a double click
        }
        self.queue.push(QItem {
            name,
            action,
            state: QState::Waiting,
        });
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        v.push(Node::Segmented {
            items: vec![
                (TAB_SEARCH, "Search".into()),
                (TAB_INSTALLED, "Installed".into()),
                (TAB_SETS, "App sets".into()),
            ],
            selected: match self.tab {
                Tab::Search => TAB_SEARCH,
                Tab::Installed => TAB_INSTALLED,
                Tab::Sets => TAB_SETS,
            },
        });
        if let Some(b) = self.busy {
            v.push(Node::Muted(format!("{b}...")));
        }
        let idle = self.busy.is_none() && !self.running;
        let item = |text: String, buttons: Vec<(u32, String, bool)>| Node::Item {
            text,
            muted: false,
            buttons,
        };
        match self.tab {
            Tab::Search => {
                v.push(Node::TextBox {
                    id: SEARCH_BOX,
                    initial: self.query.clone(),
                    width: 420,
                });
                v.push(item(
                    "Type a name and press Enter.".into(),
                    vec![(SEARCH_GO, "Search".into(), idle && !self.query.trim().is_empty())],
                ));
                match &self.results {
                    Some(Ok(r)) if r.is_empty() => v.push(Node::Muted("No results.".into())),
                    Some(Ok(r)) => {
                        for (i, s) in r.iter().enumerate() {
                            let b = vec![(
                                ADD_RESULT + i as u32,
                                "Add to install queue".into(),
                                rows::is_safe_id(&s.id),
                            )];
                            let short = apphub_core::names::short_app_name(&s.name);
                            let full = if short != s.name.trim() {
                                format!("{} · ", s.name)
                            } else {
                                String::new()
                            };
                            v.push(Node::Entry {
                                icon: apphub_winget::arp::find(&self.arp, &s.id, &s.name).map(str::to_string),
                                title: short,
                                detail: format!("{full}{} · {} · {}", s.id, s.version, s.source),
                                muted: false,
                                buttons: b,
                            });
                        }
                    }
                    Some(Err(e)) => v.push(Node::Banner(BannerKind::Warn, format!("Search failed: {e}"))),
                    None => {}
                }
            }
            Tab::Installed => {
                v.push(item("".into(), vec![(REFRESH, "Check again".into(), idle)]));
                match &self.installed {
                    Some(Ok(l)) => {
                        for (i, r) in l.iter().enumerate() {
                            let upd = if r.available.is_empty() {
                                String::new()
                            } else {
                                format!(" (update {})", r.available)
                            };
                            let mut b = Vec::new();
                            if r.managed() {
                                let protected = r.id.eq_ignore_ascii_case("Microsoft.AppInstaller");
                                if !r.available.is_empty() {
                                    // `winget install` of an installed app upgrades it (verified 2026-12-07, winget 1.29).
                                    b.push((
                                        UPDATE + i as u32,
                                        format!("Update to {}", r.available),
                                        idle && !protected,
                                    ));
                                }
                                b.push((UNINSTALL + i as u32, "Uninstall".into(), idle && !protected));
                                b.push((ROLLBACK + i as u32, "Roll back...".into(), idle && !protected));
                            } else {
                                b.push((SETTINGS_UNINSTALL + i as u32, "Uninstall in Settings".into(), true));
                            }
                            let short = apphub_core::names::short_app_name(&r.name);
                            let full = if short != r.name.trim() {
                                format!("{} · ", r.name)
                            } else {
                                String::new()
                            };
                            let source = if r.source.is_empty() {
                                "not from winget"
                            } else {
                                r.source.as_str()
                            };
                            v.push(Node::Entry {
                                icon: apphub_winget::arp::find(&self.arp, &r.id, &r.name).map(str::to_string),
                                title: short,
                                detail: format!("{} {}{upd} · {full}{source}", r.version, r.id),
                                muted: false,
                                buttons: b,
                            });
                            if let Some((id, _, vers)) = &self.versions
                                && id == &r.id
                            {
                                if vers.is_empty() {
                                    v.push(Node::Muted(
                                        "Loading versions (or no older version in winget)...".into(),
                                    ));
                                }
                                for (j, ver) in vers.iter().filter(|x| **x != r.version).take(8).enumerate() {
                                    v.push(item(
                                        format!("   Roll back to {ver}: uninstall, install {ver}, then block upgrades. Settings of some apps may not survive a downgrade."),
                                        vec![(ROLL_TO + j as u32, format!("Roll back to {ver}"), idle)],
                                    ));
                                }
                            }
                        }
                    }
                    Some(Err(e)) => v.push(Node::Banner(BannerKind::Warn, format!("Could not list apps: {e}"))),
                    None => v.push(Node::Muted("Loading installed apps...".into())),
                }
            }
            Tab::Sets => {
                v.push(Node::Text(
                    "An app set is a list of apps (and AppHub's pins) in winget's own format: save it here, open it on a new PC and install everything at once."
                        .into(),
                ));
                v.push(item(
                    "".into(),
                    vec![
                        (SAVE_SET, "Save set from this PC...".into(), idle),
                        (OPEN_SET, "Open set...".into(), idle),
                    ],
                ));
                if let Some((p, s)) = &self.set {
                    v.push(Node::Header {
                        text: format!("Set: {}", p.display()),
                        dim: false,
                    });
                    for pr in &s.problems {
                        v.push(Node::Banner(BannerKind::Warn, pr.clone()));
                    }
                    let installed: Vec<&str> = match &self.installed {
                        Some(Ok(l)) => l.iter().map(|r| r.id.as_str()).collect(),
                        _ => vec![],
                    };
                    for p in &s.packages {
                        let have = installed.iter().any(|i| i.eq_ignore_ascii_case(&p.id));
                        v.push(Node::Muted(format!(
                            "{} ({}){}{}",
                            p.id,
                            p.source,
                            p.version.as_deref().map(|x| format!(" {x}")).unwrap_or_default(),
                            if have { " · already installed" } else { "" }
                        )));
                    }
                    for pin in &s.pins {
                        v.push(Node::Muted(format!(
                            "Pin after install: {} {}{}",
                            pin.id,
                            pin.kind,
                            pin.range.as_deref().map(|r| format!(" {r}")).unwrap_or_default()
                        )));
                    }
                    v.push(item(
                        "".into(),
                        vec![(SET_ADD, "Add missing apps and pins to the queue".into(), idle)],
                    ));
                }
            }
        }
        {
            v.push(Node::Header {
                text: "Install queue".into(),
                dim: false,
            });
            if self.queue.is_empty() {
                v.push(Node::Muted(
                    "Empty. Add apps from Search, Installed or an app set.".into(),
                ));
            }
            for (i, q) in self.queue.iter().enumerate() {
                let what = match &q.action {
                    Action::Install { version, .. } => format!(
                        "Install{}",
                        version.as_deref().map(|x| format!(" {x}")).unwrap_or_default()
                    ),
                    Action::Uninstall { .. } => "Uninstall".into(),
                    Action::Rollback { version, .. } => format!("Roll back to {version}"),
                    Action::Pin { kind, .. } => format!("Pin ({kind:?})"),
                };
                let (state, retry) = match &q.state {
                    QState::Waiting => ("waiting".to_string(), false),
                    QState::Running => ("running...".to_string(), false),
                    QState::Done(s) => (s.clone(), false),
                    QState::Failed(e) => (format!("failed: {e}"), true),
                };
                let b = if retry {
                    vec![(RETRY + i as u32, "Retry".into(), !self.running)]
                } else {
                    vec![]
                };
                v.push(item(format!("{what}: {} · {state}", q.name), b));
            }
            let waiting = self.queue.iter().any(|q| q.state == QState::Waiting);
            v.push(item(
                "".into(),
                vec![
                    (RUN_QUEUE, "Run queue".into(), waiting && !self.running),
                    (CLEAR_QUEUE, "Clear finished".into(), !self.running),
                ],
            ));
        }
        v.push(Node::Muted(
            "Apps installed only for you change without admin rights; installers for all users may show a Windows prompt."
                .into(),
        ));
        v
    }

    pub fn text_changed(&mut self, id: u32, text: &str) {
        if id == SEARCH_BOX {
            self.query = text.to_string();
        }
    }

    fn ensure_installed(&mut self) {
        if self.installed.is_none() && self.busy.is_none() {
            self.send(Job::List, "Listing installed apps");
        }
    }

    /// Handles an action; false when the id is not the page's.
    pub fn action(&mut self, id: u32, ctx: &mut Ctx) -> bool {
        let idx = |base: u32| (id >= base && id < base + RANGE).then(|| (id - base) as usize);
        match id {
            TAB_SEARCH => self.tab = Tab::Search,
            TAB_INSTALLED => {
                self.tab = Tab::Installed;
                self.ensure_installed();
            }
            TAB_SETS => {
                self.tab = Tab::Sets;
                self.ensure_installed();
            }
            SEARCH_BOX | SEARCH_GO => {
                if self.busy.is_none() && !self.query.trim().is_empty() {
                    let q = self.query.clone();
                    self.send(Job::Search(q), "Searching");
                }
            }
            REFRESH => {
                self.installed = None;
                self.ensure_installed();
            }
            SAVE_SET => {
                if let Some(path) = dialog::pick_json(ctx.hwnd(), "Save app set", true, "App Hub app set.json") {
                    let pins = current_pins();
                    self.send(Job::Export(path, pins), "Saving the app set");
                }
            }
            OPEN_SET => {
                if let Some(path) = dialog::pick_json(ctx.hwnd(), "Open app set", false, "") {
                    match std::fs::read_to_string(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|t| sets::parse_set(&t))
                    {
                        Ok(s) => {
                            self.message = None;
                            self.set = Some((path, s));
                        }
                        Err(e) => self.message = Some((BannerKind::Error, e)),
                    }
                }
            }
            SET_ADD => {
                if let Some((_, s)) = self.set.clone() {
                    let installed: Vec<String> = match &self.installed {
                        Some(Ok(l)) => l.iter().map(|r| r.id.to_lowercase()).collect(),
                        _ => vec![],
                    };
                    for p in s.packages.iter().filter(|p| !installed.contains(&p.id.to_lowercase())) {
                        self.enqueue(
                            p.id.clone(),
                            Action::Install {
                                id: p.id.clone(),
                                source: p.source.clone(),
                                version: p.version.clone(),
                            },
                        );
                    }
                    // Pins last, so the Unity/App Installer blocks carry over after the installs.
                    for pin in &s.pins {
                        let kind = match pin.kind.as_str() {
                            "Blocking" => PinKind::Blocking,
                            "Gating" => PinKind::Gating(pin.range.clone().unwrap_or_default()),
                            _ => PinKind::Pinning,
                        };
                        self.enqueue(
                            pin.id.clone(),
                            Action::Pin {
                                id: pin.id.clone(),
                                source: pin.source.clone(),
                                kind,
                            },
                        );
                    }
                }
            }
            RUN_QUEUE => {
                let items: Vec<(usize, Action)> = self
                    .queue
                    .iter()
                    .enumerate()
                    .filter(|(_, q)| q.state == QState::Waiting)
                    .map(|(i, q)| (i, q.action.clone()))
                    .collect();
                if items.is_empty() {
                    return true;
                }
                let list: Vec<String> = items.iter().map(|(i, _)| self.queue[*i].name.clone()).collect();
                if ctx.confirm(
                    "Run the queue?",
                    &format!(
                        "{} item(s): {}.\n\nInstallers may show their own windows.",
                        items.len(),
                        list.join(", ")
                    ),
                ) {
                    self.running = true;
                    self.message = None;
                    if let Some(t) = &self.jobs {
                        let _ = t.send(Job::Run(items));
                    }
                }
            }
            CLEAR_QUEUE => self
                .queue
                .retain(|q| matches!(q.state, QState::Waiting | QState::Running)),
            _ => {
                if let Some(i) = idx(ADD_RESULT) {
                    if let Some(Ok(r)) = &self.results
                        && let Some(s) = r.get(i).cloned()
                    {
                        self.enqueue(
                            s.name.clone(),
                            Action::Install {
                                id: s.id,
                                source: s.source,
                                version: None,
                            },
                        );
                    }
                } else if let Some(i) = idx(UPDATE) {
                    if let Some(Ok(l)) = &self.installed
                        && let Some(r) = l.get(i).cloned()
                    {
                        self.enqueue(
                            r.name.clone(),
                            Action::Install {
                                id: r.id,
                                source: r.source,
                                version: None,
                            },
                        );
                    }
                } else if let Some(i) = idx(UNINSTALL) {
                    if let Some(Ok(l)) = &self.installed
                        && let Some(r) = l.get(i).cloned()
                        && ctx.confirm("Uninstall?", &format!("Uninstall {} ({})?", r.name, r.id))
                    {
                        self.enqueue(
                            r.name.clone(),
                            Action::Uninstall {
                                id: r.id,
                                source: r.source,
                            },
                        );
                    }
                } else if let Some(i) = idx(ROLLBACK) {
                    if let Some(Ok(l)) = &self.installed
                        && let Some(r) = l.get(i).cloned()
                    {
                        self.versions = Some((r.id.clone(), r.source.clone(), Vec::new()));
                        self.send(Job::Versions(r.id, r.source), "Loading versions");
                    }
                } else if let Some(j) = idx(ROLL_TO) {
                    if let Some((id, source, vers)) = self.versions.clone() {
                        let current = match &self.installed {
                            Some(Ok(l)) => l
                                .iter()
                                .find(|r| r.id == id)
                                .map(|r| r.version.clone())
                                .unwrap_or_default(),
                            _ => String::new(),
                        };
                        if let Some(ver) = vers.iter().filter(|x| **x != current).nth(j).cloned() {
                            self.enqueue(
                                id.clone(),
                                Action::Rollback {
                                    id,
                                    source,
                                    version: ver,
                                },
                            );
                            self.versions = None;
                        }
                    }
                } else if let Some(i) = idx(RETRY) {
                    if let Some(q) = self.queue.get_mut(i) {
                        q.state = QState::Waiting;
                    }
                } else if let Some(i) = idx(SETTINGS_UNINSTALL) {
                    let _ = i;
                    let _ = process::shell_open("ms-settings:appsfeatures", "", None);
                } else {
                    return false;
                }
            }
        }
        true
    }
}

/// The current winget pins as set entries (saved with an app set).
fn current_pins() -> Vec<SetPin> {
    let Ok(o) = winget_run(&args::pin_list(), 120) else {
        return Vec::new();
    };
    rows::parse_pins(&o.text)
        .into_iter()
        .filter(|p| rows::is_safe_id(&p.id))
        .map(|p| SetPin {
            id: p.id,
            source: if p.source.is_empty() { "winget".into() } else { p.source },
            kind: format!("{:?}", p.pin_type),
            range: (p.pin_type == rows::PinType::Gating).then_some(p.pinned_version),
        })
        .collect()
}
