//! Apps (docs/PLAN.md C5.4): Search | Installed. The user window installs, uninstalls and rolls back
//! through a queue that runs one item at a time (Windows Installer runs one MSI at a time), with a result per item and
//! retry (ADR 0009: winget refuses per-user packages elevated; installers for all users show their own Windows prompt).
//! Install queues and set files are built and chosen inside the window that runs them, never passed in from outside.
#![forbid(unsafe_code)]

use apphub_core::log;
use apphub_ui::{BannerKind, Ctx, Node, Waker};
use apphub_win::{process, system, tasks::Com};
use apphub_winget::args::{self, PinKind};
use apphub_winget::rows::{self, ListRow, SearchRow};
use apphub_winget::{Outcome, classify, codes::mentions_restart, run};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const TAB_SEARCH: u32 = 10;
const TAB_INSTALLED: u32 = 11;
pub const SEARCH_BOX: u32 = 100;
const SEARCH_GO: u32 = 101;
const RUN_QUEUE: u32 = 102;
const CLEAR_QUEUE: u32 = 103;
const REFRESH: u32 = 107;
const ADD_RESULT: u32 = 1000;
const UNINSTALL: u32 = 2000;
const ROLLBACK: u32 = 3000;
const ROLL_TO: u32 = 4000;
const RETRY: u32 = 5000;
const SETTINGS_UNINSTALL: u32 = 6000;
const UPDATE: u32 = 7000;
const RANGE: u32 = 1000;
const SORT_SEARCH: u32 = 9100;
const S_BEST: u32 = 9101;
const S_NAME: u32 = 9102;
const S_SOURCE: u32 = 9103;
const SORT_INSTALLED: u32 = 9110;
const I_AZ: u32 = 9111;
const I_ZA: u32 = 9112;
const I_UPDATES: u32 = 9113;
const I_SOURCE: u32 = 9114;
/// Sortable lists: (settings list name, [(action id, settings key, label)]); the first option is the default.
type SortOpts = &'static [(u32, &'static str, &'static str)];
const SORT_LISTS: [(&str, SortOpts); 2] = [
    (
        "apps_search",
        &[
            (S_BEST, "best", "Best match"),
            (S_NAME, "name", "Name (A to Z)"),
            (S_SOURCE, "source", "Source"),
        ],
    ),
    (
        "apps_installed",
        &[
            (I_AZ, "name_az", "Name (A to Z)"),
            (I_ZA, "name_za", "Name (Z to A)"),
            (I_UPDATES, "updates", "Updates first"),
            (I_SOURCE, "source", "Source"),
        ],
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Search,
    Installed,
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
    Run(Vec<(usize, Action)>),
}

enum Msg {
    Search(Result<Vec<SearchRow>, String>),
    List(Result<Vec<ListRow>, String>),
    Versions(String, Vec<String>),
    Item(usize, QState),
    /// A restart is needed before the rest can install: the queue stops here.
    Paused(String),
    QueueDone,
}

fn winget_run(a: &[String], limit: u64) -> Result<run::Output, String> {
    let wg = run::winget()
        .map_err(|_| "winget isn't available. Update App Installer from the Microsoft Store".to_string())?;
    let o = run::run(&wg, a, Duration::from_secs(limit), false, &|| false).map_err(|e| format!("{e:?}"))?;
    if o.still_running {
        return Err("the installer is still running. Wait for it to finish, then retry".into());
    }
    Ok(o)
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
                    QState::Failed(
                        "the installer failed its security check (hash mismatch), so it wasn't installed".into(),
                    ),
                    None,
                ),
                Outcome::InUse => (QState::Failed("the app is in use. Close it and try again".into()), None),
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
            0x8A15_007D => Err("installed for your account only. Change it from the main App Hub window".into()),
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
                    Err(_) => Err("Type up to 100 characters".into()),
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
    queue: Vec<QItem>,
    running: bool,
    busy: Option<&'static str>,
    message: Option<(BannerKind, String)>,
    jobs: Option<Sender<Job>>,
    rx: Option<Receiver<Msg>>,
    sort_search: u32,
    sort_installed: u32,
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
            queue: Vec::new(),
            running: false,
            busy: None,
            message: None,
            jobs: None,
            rx: None,
            sort_search: S_BEST,
            sort_installed: I_AZ,
            arp: Vec::new(),
        }
    }

    /// Saved sort keys of this page's lists: (list, option).
    pub fn sort_keys(&self) -> Vec<(&'static str, &'static str)> {
        SORT_LISTS
            .iter()
            .map(|(list, opts)| {
                let sel = self.sort_of(list);
                (*list, opts.iter().find(|o| o.0 == sel).map_or(opts[0].1, |o| o.1))
            })
            .collect()
    }

    /// Restores a saved sort option (unknown keys are ignored).
    pub fn set_sort_key(&mut self, list: &str, key: &str) {
        if let Some((_, opts)) = SORT_LISTS.iter().find(|(l, _)| *l == list)
            && let Some(o) = opts.iter().find(|o| o.1 == key)
        {
            self.set_sort_of(list, o.0);
        }
    }

    fn sort_node(&self, list: &str, button: u32) -> Node {
        let opts = SORT_LISTS.iter().find(|(l, _)| *l == list).map_or(&[][..], |(_, o)| *o);
        Node::Sort {
            id: button,
            options: opts.iter().map(|o| (o.0, o.2.to_string())).collect(),
            selected: self.sort_of(list),
            buttons: Vec::new(),
        }
    }

    fn sort_of(&self, list: &str) -> u32 {
        if list == "apps_search" {
            self.sort_search
        } else {
            self.sort_installed
        }
    }

    fn set_sort_of(&mut self, list: &str, id: u32) {
        if list == "apps_search" {
            self.sort_search = id;
        } else {
            self.sort_installed = id;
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
                    if let Err(e) = &r {
                        log::warn(&format!("apps: search failed: {e}"));
                    }
                    self.results = Some(r);
                    self.busy = None;
                }
                Msg::List(r) => {
                    if let Err(e) = &r {
                        log::warn(&format!("apps: couldn't list installed apps: {e}"));
                    }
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
                Msg::Item(i, st) => {
                    if let Some(q) = self.queue.get_mut(i) {
                        q.state = st;
                    }
                }
                Msg::Paused(why) => {
                    self.message = Some((
                        BannerKind::Warn,
                        format!("Queue paused: {why}. Restart your PC, then select Run queue."),
                    ))
                }
                Msg::QueueDone => {
                    self.running = false;
                    self.installed = None; // stale after installs
                }
            }
        }
        // The Installed tab never waits on a list nobody asked for (after a queue run, or a search that was busy
        // when the tab opened).
        if self.tab == Tab::Installed && self.installed.is_none() {
            self.ensure_installed();
        }
    }

    /// Adds an install of winget package `id` to the queue (another page asked, e.g. Performance for PawnIO); the user
    /// starts the queue as usual.
    pub fn queue_install(&mut self, name: &str, id: &str) {
        self.enqueue(
            name.to_string(),
            Action::Install {
                id: id.to_string(),
                source: "winget".into(),
                version: None,
            },
        );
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
            items: vec![(TAB_SEARCH, "Search".into()), (TAB_INSTALLED, "Installed".into())],
            selected: match self.tab {
                Tab::Search => TAB_SEARCH,
                Tab::Installed => TAB_INSTALLED,
            },
        });
        if let Some(b) = self.busy {
            v.push(Node::Muted(format!("{b}…")));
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
                    button: Some((SEARCH_GO, "Search".into(), idle && !self.query.trim().is_empty())),
                });
                match &self.results {
                    Some(Ok(r)) if r.is_empty() => v.push(Node::Muted("No results.".into())),
                    Some(Ok(r)) => {
                        v.push(self.sort_node("apps_search", SORT_SEARCH));
                        // Display order only: buttons keep the row's index in `r`.
                        let keys: Vec<String> = r
                            .iter()
                            .map(|x| match self.sort_search {
                                S_NAME => x.name.to_lowercase(),
                                S_SOURCE => format!("{}\u{1}{}", x.source.to_lowercase(), x.name.to_lowercase()),
                                _ => String::new(), // winget's own order (stable sort keeps it)
                            })
                            .collect();
                        for i in apphub_core::names::order_by(&keys, false) {
                            let s = &r[i];
                            let b = vec![(ADD_RESULT + i as u32, "Add to queue".into(), rows::is_safe_id(&s.id))];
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
                let refresh = (REFRESH, "Refresh".to_string(), idle);
                if !matches!(&self.installed, Some(Ok(_))) {
                    v.push(item(String::new(), vec![refresh.clone()]));
                }
                match &self.installed {
                    Some(Ok(l)) => {
                        // Refresh and Sort by on one row.
                        let mut sort = self.sort_node("apps_installed", SORT_INSTALLED);
                        if let Node::Sort { buttons, .. } = &mut sort {
                            buttons.push(refresh);
                        }
                        v.push(sort);
                        let keys: Vec<String> = l
                            .iter()
                            .map(|x| {
                                let name = apphub_core::names::short_app_name(&x.name).to_lowercase();
                                match self.sort_installed {
                                    I_UPDATES => format!("{}\u{1}{name}", u8::from(x.available.is_empty())),
                                    // Not from winget last.
                                    I_SOURCE => format!(
                                        "{}\u{1}{}\u{1}{name}",
                                        u8::from(x.source.is_empty()),
                                        x.source.to_lowercase()
                                    ),
                                    _ => name,
                                }
                            })
                            .collect();
                        for i in apphub_core::names::order_by(&keys, self.sort_installed == I_ZA) {
                            let r = &l[i];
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
                                b.push((ROLLBACK + i as u32, "Roll back…".into(), idle && !protected));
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
                                    v.push(Node::Muted("Loading versions…".into()));
                                }
                                for (j, ver) in vers.iter().filter(|x| **x != r.version).take(8).enumerate() {
                                    v.push(item(
                                        format!("   Uninstalls, installs {ver}, then blocks updates. Some app settings might not carry over."),
                                        vec![(ROLL_TO + j as u32, format!("Roll back to {ver}"), idle)],
                                    ));
                                }
                            }
                        }
                    }
                    Some(Err(e)) => v.push(Node::Banner(BannerKind::Warn, format!("Couldn't list apps: {e}"))),
                    None => v.push(Node::Muted("Loading installed apps…".into())),
                }
            }
        }
        // The queue shows only while it holds something (owner 2026-12-07).
        if !self.queue.is_empty() {
            v.push(Node::Header {
                text: "Install queue".into(),
                dim: false,
            });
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
                    QState::Running => ("running…".to_string(), false),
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
        match id {
            S_BEST | S_NAME | S_SOURCE => {
                self.sort_search = id;
                return true;
            }
            I_AZ | I_ZA | I_UPDATES | I_SOURCE => {
                self.sort_installed = id;
                return true;
            }
            _ => {}
        }
        let idx = |base: u32| (id >= base && id < base + RANGE).then(|| (id - base) as usize);
        match id {
            TAB_SEARCH => self.tab = Tab::Search,
            TAB_INSTALLED => {
                self.tab = Tab::Installed;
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
                        "{}: {}.\n\nInstallers might open their own windows.",
                        apphub_core::names::count(items.len() as u64, "item"),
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
                    if let Err(e) = process::shell_open("ms-settings:appsfeatures", "", None) {
                        log::warn(&format!("apps: couldn't open Settings > Apps ({e})"));
                        self.message = Some((BannerKind::Error, format!("Couldn't open Settings ({e}).")));
                    }
                } else {
                    return false;
                }
            }
        }
        true
    }
}
