//! Updates (docs/PLAN.md C5.3): one list of everything that can update, grouped by source, plus a Blocked list with every
//! active block and its undo, all in the user window. Changes split by where they run:
//! - winget pins are per user: run by this window itself (also correct under Administrator Protection);
//! - Windows Update hide/unhide, policies and auto-run exclusions are machine-wide: sent to the elevated admin helper
//!   (ADR 0011), which runs `admin.rs`.
//!
//! Loading and pin changes run on a worker thread; the page is rebuilt when they report back.
#![forbid(unsafe_code)]

pub mod admin;
pub mod policy;

use apphub_core::action::Action;
use apphub_core::admin::{Pending, Poll, Ticker};
use apphub_core::log;
use apphub_ui::{BannerKind, Node, Waker};
use apphub_win::reg::{self, Root};
use apphub_win::{process, tasks::Com, wua};
use apphub_winget::args::{self, PinKind};
use apphub_winget::{PinRow, PinType, UpgradeRow, rows, run};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const A_BLOCK: u32 = 1000;
const A_PIN: u32 = 2000;
const A_GATE: u32 = 3000;
const A_UNPIN: u32 = 4000;
const A_EXCLUDE: u32 = 5000;
const A_INCLUDE: u32 = 6000;
const A_HIDE: u32 = 7000;
const A_UNHIDE: u32 = 8000;
const A_DRIVERS: u32 = 9001;
const A_HOLD: u32 = 9002;
const A_REFRESH: u32 = 9003;
const A_STORE: u32 = 9004;
const A_WU_SETTINGS: u32 = 9005;
const SORT_APPS: u32 = 9100;
const U_AZ: u32 = 9101;
const U_ZA: u32 = 9102;
type SortOpts = &'static [(u32, &'static str, &'static str)];
const SORT_LISTS: [(&str, SortOpts); 1] = [(
    "updates_apps",
    &[(U_AZ, "name_az", "Name (A to Z)"), (U_ZA, "name_za", "Name (Z to A)")],
)];
const RANGE: u32 = 1000;

/// One Windows update as listed.
#[derive(Debug, Clone)]
pub struct WuItem {
    pub id: String,
    pub title: String,
    pub mandatory: bool,
    pub driver: bool,
}

/// Everything the page shows.
#[derive(Debug, Clone, Default)]
pub struct Data {
    pub apps: Vec<UpgradeRow>,
    pub apps_error: Option<String>,
    pub pins: Vec<PinRow>,
    pub wu: Vec<WuItem>,
    pub wu_hidden: Vec<WuItem>,
    pub wu_error: Option<String>,
    pub excluded: Vec<String>,
    /// The Windows Update part is still being checked.
    pub wu_pending: bool,
}

enum Msg {
    Loaded(Box<Data>),
    Done(Result<String, String>),
}

/// Work items sent to the worker.
enum Job {
    Load,
    Winget(Vec<String>, String),
}

/// winget part of the page (fast: about 3 s).
fn load_apps() -> Data {
    let mut d = Data {
        wu_pending: true,
        ..Data::default()
    };
    match run::winget() {
        Ok(wg) => {
            let lim = Duration::from_secs(5 * 60);
            match run::run(&wg, &args::upgrade_list_including_pinned(), lim, true, &|| false) {
                Ok(o) => {
                    let l = rows::parse_upgrade(&o.text);
                    if l.rows.is_empty()
                        && o.code != 0
                        && apphub_winget::classify(o.code) != apphub_winget::Outcome::NoMatch
                    {
                        d.apps_error = Some(format!("winget: {}", l.last_line));
                    }
                    d.apps = l.rows;
                }
                Err(e) => d.apps_error = Some(format!("{e:?}")),
            }
            if let Ok(o) = run::run(&wg, &args::pin_list(), lim, true, &|| false) {
                d.pins = rows::parse_pins(&o.text);
            }
        }
        Err(_) => d.apps_error = Some("winget isn't available (App Installer is missing)".into()),
    }
    d.excluded = reg::get_multi(Root::LocalMachine, r"SOFTWARE\AppHub", "ExcludedApps").unwrap_or_default();
    d
}

/// Windows Update part (slow: searches take 10-30 s unelevated).
fn load_wu(d: &mut Data) {
    let _com = Com::init_mta();
    d.wu_pending = false;
    match wua::Session::new("AppHub") {
        Ok(s) => {
            let item = |u: &wua::Update, driver: bool| WuItem {
                id: u.id.clone(),
                title: wua::short_title(&u.title),
                mandatory: u.mandatory,
                driver,
            };
            match s.search("IsInstalled=0 and IsHidden=0 and Type='Software'") {
                Ok(v) => d.wu.extend(v.iter().map(|u| item(u, false))),
                Err(e) => d.wu_error = Some(wua::hint(e.0).map(String::from).unwrap_or_else(|| e.to_string())),
            }
            if let Ok(v) = s.search("IsInstalled=0 and IsHidden=0 and Type='Driver'") {
                d.wu.extend(v.iter().map(|u| item(u, true)));
            }
            if let Ok(v) = s.search("IsInstalled=0 and IsHidden=1") {
                d.wu_hidden.extend(v.iter().map(|u| item(u, false)));
            }
        }
        Err(e) => d.wu_error = Some(e.to_string()),
    }
}

fn worker(jobs: Receiver<Job>, tx: Sender<Msg>, waker: Waker) {
    std::thread::spawn(move || {
        for job in jobs {
            let msg = match job {
                Job::Load => {
                    let mut d = load_apps();
                    if tx.send(Msg::Loaded(Box::new(d.clone()))).is_err() {
                        return;
                    }
                    waker.wake();
                    load_wu(&mut d);
                    Msg::Loaded(Box::new(d))
                }
                Job::Winget(a, what) => Msg::Done(match run::winget() {
                    Ok(wg) => match run::run(&wg, &a, Duration::from_secs(120), true, &|| false) {
                        Ok(o) if o.code == 0 => Ok(what),
                        Ok(o) => Err(format!("{what}: {}", o.text.lines().last().unwrap_or("").trim())),
                        Err(e) => Err(format!("{what}: {e:?}")),
                    },
                    Err(_) => Err("winget isn't available".into()),
                }),
            };
            if tx.send(msg).is_err() {
                return;
            }
            waker.wake();
        }
    });
}

pub struct UpdatesPage {
    data: Option<Data>,
    busy: bool,
    /// A change (pin, hide) is running: row buttons are disabled until it reports back.
    job: bool,
    jobs: Option<Sender<Job>>,
    rx: Option<Receiver<Msg>>,
    message: Option<(BannerKind, String)>,
    /// A machine-wide change sent to the admin helper (ADR 0011).
    pending: Option<Pending>,
    ticker: Option<Ticker>,
    waker: Option<Waker>,
    sort_apps: u32,
    /// The change in flight is a setting: its new state shows in place, so no success banner (no page jump).
    quiet: bool,
    /// Icons of installed apps (Uninstall registry), read with each check.
    arp: Vec<apphub_winget::arp::ArpIcon>,
}

impl Default for UpdatesPage {
    fn default() -> Self {
        Self::new()
    }
}

impl UpdatesPage {
    pub fn new() -> Self {
        Self {
            data: None,
            busy: false,
            job: false,
            jobs: None,
            rx: None,
            message: None,
            pending: None,
            ticker: None,
            waker: None,
            quiet: false,
            sort_apps: U_AZ,
            arp: Vec::new(),
        }
    }

    /// Sends a machine-wide change to the admin helper; the page waits for its answer and reloads.
    fn ask(&mut self, action: Action, label: String) {
        if self.pending.is_some() {
            return;
        }
        match Pending::start(action, label.clone()) {
            Ok(p) => {
                log::info(&format!("updates: asked the admin helper: {label}"));
                self.pending = Some(p);
                self.job = true;
                if let Some(w) = self.waker {
                    self.ticker = Some(Ticker::start(move || w.wake()));
                }
            }
            Err(e) => {
                self.quiet = false;
                self.message = Some((BannerKind::Error, e.to_string()));
            }
        }
    }

    /// Starts the worker and the first load.
    pub fn start(&mut self, waker: Waker) {
        self.waker = Some(waker);
        let (jtx, jrx) = channel();
        let (tx, rx) = channel();
        worker(jrx, tx, waker);
        self.jobs = Some(jtx);
        self.rx = Some(rx);
        self.send(Job::Load);
    }

    fn send(&mut self, j: Job) {
        if let Some(t) = &self.jobs {
            self.busy = t.send(j).is_ok();
        }
    }

    /// Collects worker results.
    pub fn wake(&mut self) {
        if let Some(Poll::Done(r)) = self.pending.as_ref().map(Pending::poll) {
            let label = self.pending.take().map(|p| p.label).unwrap_or_default();
            self.ticker = None;
            self.job = false;
            let quiet = std::mem::take(&mut self.quiet);
            match r {
                Ok(_) if quiet => self.message = None,
                Ok(t) => self.message = Some((BannerKind::Ok, format!("{t}."))),
                Err(e) => {
                    log::warn(&format!("updates: {label}: {e}"));
                    self.message = Some((BannerKind::Error, e));
                }
            }
            // Policy changes (drivers, version hold) don't change the lists: no 10-30 s reload for them.
            if !quiet {
                self.send(Job::Load);
            }
        }
        let Some(rx) = &self.rx else { return };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Loaded(d) => {
                    if let Some(e) = &d.apps_error {
                        log::warn(&format!("updates: couldn't check app updates: {e}"));
                    }
                    if let Some(e) = d.wu_error.as_ref().filter(|_| !d.wu_pending) {
                        log::warn(&format!("updates: couldn't check Windows Update: {e}"));
                    }
                    self.busy = d.wu_pending;
                    self.arp = apphub_winget::arp::read();
                    self.data = Some(*d);
                }
                Msg::Done(r) => {
                    self.job = false;
                    match r {
                        Ok(w) => {
                            log::info(&format!("updates: {w}"));
                            self.message = Some((BannerKind::Ok, format!("{w}.")));
                        }
                        Err(e) => {
                            log::warn(&format!("updates: {e}"));
                            self.message = Some((BannerKind::Error, e));
                        }
                    }
                    self.send(Job::Load);
                }
            }
        }
    }

    fn pin_word(t: PinType) -> &'static str {
        match t {
            PinType::Blocking => "blocked",
            PinType::Pinning => "pinned (skipped by update all)",
            PinType::Gating => "kept within",
        }
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        let status = match &self.pending {
            Some(p) => format!("{}…", p.label),
            None if self.busy => "Checking for updates…".into(),
            None => String::new(),
        };
        v.push(Node::Item {
            text: status,
            muted: true,
            buttons: vec![(A_REFRESH, "Check for updates".into(), !self.busy)],
        });
        let Some(d) = &self.data else { return v };
        // Row buttons wait only for a change in flight, not for the slow Windows Update part.
        let b = |id: u32, label: &str, enabled: bool| (id, label.to_string(), enabled && !self.job);
        let item = |text: String, buttons: Vec<(u32, String, bool)>| Node::Item {
            text,
            muted: false,
            buttons,
        };
        let note = |text: &str| Node::Item {
            text: text.into(),
            muted: true,
            buttons: vec![],
        };

        // Blocked: every active block in one place, with its undo.
        v.push(Node::Header {
            text: "Blocked".into(),
            dim: false,
        });
        let drivers = policy::drivers_excluded();
        let hold = policy::feature_hold();
        if d.pins.is_empty() && d.wu_hidden.is_empty() && !drivers && hold.is_none() {
            v.push(note("Nothing is blocked."));
        }
        for (i, p) in d.pins.iter().enumerate() {
            let range = if p.pin_type == PinType::Gating {
                format!(" {}", p.pinned_version)
            } else {
                String::new()
            };
            let installed = if p.version.is_empty() { " (not installed)" } else { "" };
            let undo = vec![b(A_UNPIN + i as u32, "Remove pin", true)];
            v.push(item(
                format!(
                    "{} ({}): {}{range}{installed}",
                    p.name,
                    p.id,
                    Self::pin_word(p.pin_type)
                ),
                undo,
            ));
        }
        for (i, u) in d.wu_hidden.iter().enumerate() {
            let undo = vec![b(A_UNHIDE + i as u32, "Unhide", true)];
            v.push(item(format!("Windows update hidden: {}", u.title), undo));
        }
        if drivers {
            v.push(item(
                "Policy: drivers aren't installed through Windows Update.".into(),
                vec![],
            ));
        }
        if let Some(h) = &hold {
            v.push(item(format!("Policy: Windows stays on version {h}."), vec![]));
        }

        v.push(Node::Header {
            text: "App updates (winget)".into(),
            dim: false,
        });
        if let Some(e) = &d.apps_error {
            v.push(Node::Banner(
                BannerKind::Warn,
                format!("Couldn't check for app updates: {e}"),
            ));
        } else if d.apps.is_empty() {
            v.push(note("All apps are up to date."));
        }
        if !d.apps.is_empty() {
            v.push(self.sort_node("updates_apps", SORT_APPS));
        }
        let keys: Vec<String> = d
            .apps
            .iter()
            .map(|a| apphub_core::names::short_app_name(&a.name).to_lowercase())
            .collect();
        for i in apphub_core::names::order_by(&keys, self.sort_apps == U_ZA) {
            let a = &d.apps[i];
            let pin = d.pins.iter().find(|p| p.id.eq_ignore_ascii_case(&a.id));
            let state = pin
                .map(|p| format!(" [{}]", Self::pin_word(p.pin_type)))
                .unwrap_or_default();
            let mut buttons = Vec::new();
            if a.usable() {
                buttons.push(b(
                    A_BLOCK + i as u32,
                    "Block",
                    pin.is_none_or(|p| p.pin_type != PinType::Blocking),
                ));
                buttons.push(b(A_PIN + i as u32, "Pin", pin.is_none()));
                let major = a
                    .version
                    .trim_start_matches(['>', '<', ' '])
                    .split('.')
                    .next()
                    .unwrap_or("");
                if !major.is_empty() && major.chars().all(|c| c.is_ascii_digit()) {
                    buttons.push(b(A_GATE + i as u32, &format!("Keep {major}.*"), true));
                }
                let ex = d.excluded.iter().any(|x| x.eq_ignore_ascii_case(&a.id));
                let valid = apphub_core::action::valid_package_id(&a.id);
                buttons.push(b(A_EXCLUDE + i as u32, "Exclude", !ex && valid));
            }
            let short = apphub_core::names::short_app_name(&a.name);
            let full = if short != a.name.trim() {
                format!("{} · ", a.name)
            } else {
                String::new()
            };
            v.push(Node::Entry {
                icon: apphub_winget::arp::find(&self.arp, &a.id, &a.name).map(str::to_string),
                title: short,
                detail: format!("{} → {}{state} · {full}{} · {}", a.version, a.available, a.id, a.source),
                muted: false,
                buttons,
            });
        }

        v.push(Node::Header {
            text: "Windows updates".into(),
            dim: false,
        });
        if d.wu_pending {
            v.push(note("Checking for updates…"));
        } else if let Some(e) = &d.wu_error {
            v.push(Node::Banner(
                BannerKind::Warn,
                format!("Couldn't check for Windows updates: {e}"),
            ));
        } else if d.wu.is_empty() {
            v.push(note("You're up to date."));
        }
        for (i, u) in d.wu.iter().enumerate() {
            let kind = if u.driver { "driver" } else { "update" };
            let mand = if u.mandatory { ", required: can't be hidden" } else { "" };
            let buttons = vec![b(A_HIDE + i as u32, "Hide", !u.mandatory)];
            v.push(item(format!("{} ({kind}{mand})", u.title), buttons));
        }

        v
    }

    /// Settings > Updates: Windows Update policies and links (owner 2026-12-07: everything configurable lives in
    /// Settings). Works before the Updates page has loaded: the policies are read from the registry here.
    pub fn settings_nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        let b = |id: u32, label: &str, enabled: bool| (id, label.to_string(), enabled && !self.job);
        let item = |text: String, buttons: Vec<(u32, String, bool)>| Node::Item {
            text,
            muted: false,
            buttons,
        };
        let drivers = policy::drivers_excluded();
        let hold = policy::feature_hold();
        v.push(Node::Header {
            text: "Windows Update".into(),
            dim: false,
        });
        let drivers_btn = vec![b(
            A_DRIVERS,
            if drivers { "Include drivers" } else { "Exclude drivers" },
            true,
        )];
        let dtext = if drivers {
            "excluded"
        } else {
            "included (Windows default)"
        };
        v.push(item(format!("Drivers through Windows Update: {dtext}."), drivers_btn));
        if !policy::feature_hold_unsupported() {
            let text = match &hold {
                Some(h) => format!("Windows version: held at {h}."),
                None => format!(
                    "Windows version: gets new versions (now {}).",
                    policy::current_version()
                ),
            };
            let btn = vec![b(
                A_HOLD,
                if hold.is_some() {
                    "Allow new versions"
                } else {
                    "Stay on this version"
                },
                true,
            )];
            v.push(item(text, btn));
        }
        v.push(item(
            "Pause updates: in Windows Update settings.".into(),
            vec![b(A_WU_SETTINGS, "Open Windows Update", true)],
        ));
        v.push(Node::Header {
            text: "Microsoft Store".into(),
            dim: false,
        });
        v.push(item(
            "Store apps can't be blocked one at a time; Store updates pause all together.".into(),
            vec![b(A_STORE, "Open Store downloads", true)],
        ));
        v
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

    fn sort_of(&self, _list: &str) -> u32 {
        self.sort_apps
    }

    fn set_sort_of(&mut self, _list: &str, id: u32) {
        self.sort_apps = id;
    }

    /// Lets Settings send policy changes before the Updates page was opened (the wait needs the wake-up).
    pub fn set_waker(&mut self, w: Waker) {
        self.waker = Some(w);
    }

    fn policy_action(&mut self, id: u32) {
        match id {
            A_STORE => {
                if let Err(e) = process::shell_open("ms-windows-store://downloadsandupdates", "", None) {
                    log::warn(&format!("updates: couldn't open the Microsoft Store ({e})"));
                    self.message = Some((BannerKind::Error, format!("Couldn't open the Microsoft Store ({e}).")));
                }
            }
            A_WU_SETTINGS => {
                if let Err(e) = process::shell_open("ms-settings:windowsupdate", "", None) {
                    log::warn(&format!("updates: couldn't open Windows Update settings ({e})"));
                    self.message = Some((
                        BannerKind::Error,
                        format!("Couldn't open Windows Update settings ({e})."),
                    ));
                }
            }
            A_DRIVERS => {
                let on = !policy::drivers_excluded();
                let what = if on { "Excluding drivers" } else { "Including drivers" };
                self.quiet = self.pending.is_none();
                self.ask(Action::Drivers(on), what.into());
            }
            A_HOLD => {
                let on = policy::feature_hold().is_none();
                let what = if on {
                    "Holding this Windows version"
                } else {
                    "Allowing new Windows versions"
                };
                self.quiet = self.pending.is_none();
                self.ask(Action::Hold(on), what.into());
            }
            _ => {}
        }
    }

    /// Handles an action id; returns false when it is not one of the page's.
    pub fn action(&mut self, id: u32) -> bool {
        self.message = None;
        if matches!(id, U_AZ | U_ZA) {
            self.sort_apps = id;
            return true;
        }
        // Settings actions need no loaded data.
        if matches!(id, A_DRIVERS | A_HOLD | A_STORE | A_WU_SETTINGS) {
            self.policy_action(id);
            return true;
        }
        let Some(d) = self.data.clone() else {
            return id == A_REFRESH;
        };
        let idx = |base: u32| (id >= base && id < base + RANGE).then(|| (id - base) as usize);
        let wg = |s: &mut Self, a: Result<Vec<String>, args::ArgError>, what: String| match a {
            // A second click before the repaint disabled the buttons: one change at a time.
            Ok(_) if s.job => {}
            Ok(a) => {
                s.job = true;
                s.send(Job::Winget(a, what))
            }
            Err(e) => s.message = Some((BannerKind::Error, format!("{what}: {e:?}"))),
        };
        match id {
            A_REFRESH => self.send(Job::Load),
            _ => {
                if let Some(i) = idx(A_BLOCK) {
                    let Some(a) = d.apps.get(i) else { return true };
                    wg(
                        self,
                        args::pin_add(&a.id, &a.source, &PinKind::Blocking),
                        format!("Blocked {}", a.name),
                    );
                } else if let Some(i) = idx(A_PIN) {
                    let Some(a) = d.apps.get(i) else { return true };
                    wg(
                        self,
                        args::pin_add(&a.id, &a.source, &PinKind::Pinning),
                        format!("Pinned {}", a.name),
                    );
                } else if let Some(i) = idx(A_GATE) {
                    let Some(a) = d.apps.get(i) else { return true };
                    let major = a
                        .version
                        .trim_start_matches(['>', '<', ' '])
                        .split('.')
                        .next()
                        .unwrap_or("")
                        .to_string();
                    wg(
                        self,
                        args::pin_add(&a.id, &a.source, &PinKind::Gating(format!("{major}.*"))),
                        format!("{} kept within {major}.*", a.name),
                    );
                } else if let Some(i) = idx(A_UNPIN) {
                    let Some(p) = d.pins.get(i) else { return true };
                    let src = if p.source.is_empty() {
                        "winget"
                    } else {
                        p.source.as_str()
                    };
                    wg(
                        self,
                        args::pin_remove(&p.id, src),
                        format!("Removed the pin of {}", p.name),
                    );
                } else if let Some(u) = idx(A_HIDE).and_then(|i| d.wu.get(i)) {
                    self.ask(Action::Hide(u.id.to_ascii_lowercase()), format!("Hiding {}", u.title));
                } else if let Some(u) = idx(A_UNHIDE).and_then(|i| d.wu_hidden.get(i)) {
                    self.ask(
                        Action::Unhide(u.id.to_ascii_lowercase()),
                        format!("Unhiding {}", u.title),
                    );
                } else if let Some(a) = idx(A_EXCLUDE).and_then(|i| d.apps.get(i)) {
                    self.ask(
                        Action::Exclude(a.id.clone()),
                        format!("Excluding {} from the auto-run", a.name),
                    );
                } else if let Some(x) = idx(A_INCLUDE).and_then(|i| d.excluded.get(i)) {
                    self.ask(
                        Action::Include(x.clone()),
                        format!("Including {x} in the auto-run again"),
                    );
                } else if idx(A_HIDE)
                    .or(idx(A_UNHIDE))
                    .or(idx(A_EXCLUDE))
                    .or(idx(A_INCLUDE))
                    .is_some()
                {
                    // The row vanished with a reload: nothing to do.
                } else {
                    return false;
                }
            }
        }
        true
    }
}
