//! Updates (docs/PLAN.md C5.3): one list of everything that can update, grouped by source, plus a Blocked list with every
//! active block and its undo. View in the user window; changes split by where they belong:
//! - winget pins are per user: changed from the user window (also correct under Administrator Protection);
//! - Windows Update hide/unhide, policies and auto-run exclusions are machine-wide: admin window only.
//!
//! Loading and every change run on a worker thread; the page is rebuilt when they report back.
#![forbid(unsafe_code)]

pub mod policy;

use apphub_core::log;
use apphub_core::time::iso_utc;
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
    pub history: Vec<wua::HistoryEntry>,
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
    Hide(String, bool, String),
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
        Err(_) => d.apps_error = Some("winget not found (App Installer missing)".into()),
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
            d.history = s.history(15).unwrap_or_default();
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
                    Err(_) => Err("winget not found".into()),
                }),
                Job::Hide(id, hide, what) => {
                    let _com = Com::init_mta();
                    Msg::Done(
                        wua::Session::new("AppHub")
                            .and_then(|s| s.set_hidden_by_id(&id, hide))
                            .map(|_| what.clone())
                            .map_err(|e| format!("{what}: {e} (mandatory updates cannot be hidden)")),
                    )
                }
            };
            if tx.send(msg).is_err() {
                return;
            }
            waker.wake();
        }
    });
}

pub struct UpdatesPage {
    admin: bool,
    data: Option<Data>,
    busy: bool,
    /// A change (pin, hide) is running: row buttons are disabled until it reports back.
    job: bool,
    jobs: Option<Sender<Job>>,
    rx: Option<Receiver<Msg>>,
    message: Option<(BannerKind, String)>,
}

impl UpdatesPage {
    pub fn new(admin: bool) -> Self {
        Self {
            admin,
            data: None,
            busy: false,
            job: false,
            jobs: None,
            rx: None,
            message: None,
        }
    }

    /// Starts the worker and the first load.
    pub fn start(&mut self, waker: Waker) {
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
        let Some(rx) = &self.rx else { return };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Loaded(d) => {
                    self.busy = d.wu_pending;
                    if !d.wu_pending && !self.admin {
                        // Home shows these counts without calling winget or Windows Update itself.
                        apphub_home::write_updates_cache(&apphub_home::UpdatesCache {
                            when: apphub_core::time::now_unix(),
                            apps: d.apps.len(),
                            windows: d.wu.len(),
                            blocks: d.pins.len() + d.wu_hidden.len() + d.excluded.len(),
                        });
                    }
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
        let status = if self.busy {
            "Checking winget and Windows Update..."
        } else {
            ""
        };
        v.push(Node::Item {
            text: status.into(),
            muted: true,
            buttons: vec![(A_REFRESH, "Check again".into(), !self.busy)],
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
        if d.pins.is_empty() && d.wu_hidden.is_empty() && d.excluded.is_empty() && !drivers && hold.is_none() {
            v.push(note("Nothing is blocked."));
        }
        for (i, p) in d.pins.iter().enumerate() {
            let range = if p.pin_type == PinType::Gating {
                format!(" {}", p.pinned_version)
            } else {
                String::new()
            };
            let installed = if p.version.is_empty() { " (not installed)" } else { "" };
            let undo = if self.admin {
                vec![]
            } else {
                vec![b(A_UNPIN + i as u32, "Remove pin", true)]
            };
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
            let undo = if self.admin {
                vec![b(A_UNHIDE + i as u32, "Unhide", true)]
            } else {
                vec![]
            };
            v.push(item(format!("Windows update hidden: {}", u.title), undo));
        }
        for (i, x) in d.excluded.iter().enumerate() {
            let undo = if self.admin {
                vec![b(A_INCLUDE + i as u32, "Include again", true)]
            } else {
                vec![]
            };
            v.push(item(format!("Excluded from the auto-run: {x}"), undo));
        }
        if drivers {
            v.push(item(
                "Policy: drivers are never installed through Windows Update.".into(),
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
                format!("Could not check app updates: {e}"),
            ));
        } else if d.apps.is_empty() {
            v.push(note("All apps are up to date."));
        }
        for (i, a) in d.apps.iter().enumerate() {
            let pin = d.pins.iter().find(|p| p.id.eq_ignore_ascii_case(&a.id));
            let state = pin
                .map(|p| format!(" [{}]", Self::pin_word(p.pin_type)))
                .unwrap_or_default();
            let mut buttons = Vec::new();
            if self.admin {
                let ex = d.excluded.iter().any(|x| x.eq_ignore_ascii_case(&a.id));
                buttons.push(b(A_EXCLUDE + i as u32, "Exclude from auto-run", !ex && a.usable()));
            } else if a.usable() {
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
            }
            v.push(item(
                format!("{} {} → {} ({}){state}", a.name, a.version, a.available, a.source),
                buttons,
            ));
        }

        v.push(Node::Header {
            text: "Windows updates".into(),
            dim: false,
        });
        if d.wu_pending {
            v.push(note("Checking Windows Update..."));
        } else if let Some(e) = &d.wu_error {
            v.push(Node::Banner(
                BannerKind::Warn,
                format!("Could not check Windows Update: {e}"),
            ));
        } else if d.wu.is_empty() {
            v.push(note("No pending Windows updates."));
        }
        for (i, u) in d.wu.iter().enumerate() {
            let kind = if u.driver { "driver" } else { "update" };
            let mand = if u.mandatory {
                ", mandatory: cannot be hidden"
            } else {
                ""
            };
            let buttons = if self.admin {
                vec![b(A_HIDE + i as u32, "Hide", !u.mandatory)]
            } else {
                vec![]
            };
            v.push(item(format!("{} ({kind}{mand})", u.title), buttons));
        }

        v.push(Node::Header {
            text: "Policies and settings".into(),
            dim: false,
        });
        let drivers_btn = if self.admin {
            vec![b(
                A_DRIVERS,
                if drivers {
                    "Include drivers again"
                } else {
                    "Never include drivers"
                },
                true,
            )]
        } else {
            vec![]
        };
        let dtext = if drivers {
            "never included"
        } else {
            "included (Windows default)"
        };
        v.push(item(format!("Drivers through Windows Update: {dtext}."), drivers_btn));
        if !policy::feature_hold_unsupported() {
            let text = match &hold {
                Some(h) => format!("Windows version: held at {h}."),
                None => format!(
                    "Windows version: follows new versions (now {}).",
                    policy::current_version()
                ),
            };
            let btn = if self.admin {
                vec![b(
                    A_HOLD,
                    if hold.is_some() {
                        "Allow new versions"
                    } else {
                        "Stay on this version"
                    },
                    true,
                )]
            } else {
                vec![]
            };
            v.push(item(text, btn));
        }
        v.push(item(
            "Pause all Windows updates: in Settings (Windows offers no supported way for apps).".into(),
            vec![b(A_WU_SETTINGS, "Open Windows Update", true)],
        ));
        v.push(item(
            "Microsoft Store apps cannot be blocked one by one; Store updates can only be paused all together.".into(),
            vec![b(A_STORE, "Open Store downloads", true)],
        ));

        if !d.history.is_empty() {
            v.push(Node::Header {
                text: "Windows Update history".into(),
                dim: false,
            });
            for h in &d.history {
                let r = match h.result {
                    2 => "installed",
                    3 => "installed with errors",
                    4 => "failed",
                    5 => "cancelled",
                    _ => "in progress",
                };
                v.push(note(&format!("{} · {r} · {}", iso_utc(h.unix), h.title)));
            }
        }
        if !self.admin {
            v.push(note(
                "Hiding Windows updates, policies and auto-run exclusions are changed in the admin window.",
            ));
        }
        v
    }

    fn set_excluded(&mut self, list: Vec<String>, what: String) {
        match reg::set_multi(Root::LocalMachine, r"SOFTWARE\AppHub", "ExcludedApps", &list) {
            Ok(()) => {
                log::info(&format!("updates: {what}"));
                self.message = Some((BannerKind::Ok, format!("{what}.")));
            }
            Err(e) => self.message = Some((BannerKind::Error, format!("{what}: {e}"))),
        }
        self.send(Job::Load);
    }

    /// Handles an action id; returns false when it is not one of the page's.
    pub fn action(&mut self, id: u32) -> bool {
        self.message = None;
        let Some(d) = self.data.clone() else {
            return id == A_REFRESH;
        };
        let idx = |base: u32| (id >= base && id < base + RANGE).then(|| (id - base) as usize);
        let wg = |s: &mut Self, a: Result<Vec<String>, args::ArgError>, what: String| match a {
            Ok(a) => {
                s.job = true;
                s.send(Job::Winget(a, what))
            }
            Err(e) => s.message = Some((BannerKind::Error, format!("{what}: {e:?}"))),
        };
        match id {
            A_REFRESH => self.send(Job::Load),
            A_STORE => {
                let _ = process::shell_open("ms-windows-store://downloadsandupdates", "", None);
            }
            A_WU_SETTINGS => {
                let _ = process::shell_open("ms-settings:windowsupdate", "", None);
            }
            A_DRIVERS if self.admin => {
                let on = !policy::drivers_excluded();
                let r = policy::set_drivers_excluded(on);
                self.after_policy(
                    r,
                    if on {
                        "Drivers excluded from Windows Update"
                    } else {
                        "Drivers included again"
                    },
                );
            }
            A_HOLD if self.admin => {
                let on = policy::feature_hold().is_none();
                let r = policy::set_feature_hold(on);
                self.after_policy(
                    r,
                    if on {
                        "Windows version hold set"
                    } else {
                        "Windows version hold removed"
                    },
                );
            }
            _ => {
                if let Some(i) = idx(A_BLOCK).filter(|_| !self.admin) {
                    let a = &d.apps[i.min(d.apps.len().saturating_sub(1))];
                    wg(
                        self,
                        args::pin_add(&a.id, &a.source, &PinKind::Blocking),
                        format!("Blocked {}", a.name),
                    );
                } else if let Some(i) = idx(A_PIN).filter(|_| !self.admin) {
                    let a = &d.apps[i.min(d.apps.len().saturating_sub(1))];
                    wg(
                        self,
                        args::pin_add(&a.id, &a.source, &PinKind::Pinning),
                        format!("Pinned {}", a.name),
                    );
                } else if let Some(i) = idx(A_GATE).filter(|_| !self.admin) {
                    let a = &d.apps[i.min(d.apps.len().saturating_sub(1))];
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
                } else if let Some(i) = idx(A_UNPIN).filter(|_| !self.admin) {
                    let p = &d.pins[i.min(d.pins.len().saturating_sub(1))];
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
                } else if let Some(i) = idx(A_HIDE).filter(|_| self.admin) {
                    let u = &d.wu[i.min(d.wu.len().saturating_sub(1))];
                    self.job = true;
                    self.send(Job::Hide(u.id.clone(), true, format!("Hid {}", u.title)));
                } else if let Some(i) = idx(A_UNHIDE).filter(|_| self.admin) {
                    let u = &d.wu_hidden[i.min(d.wu_hidden.len().saturating_sub(1))];
                    self.job = true;
                    self.send(Job::Hide(u.id.clone(), false, format!("Unhid {}", u.title)));
                } else if let Some(i) = idx(A_EXCLUDE).filter(|_| self.admin) {
                    let a = &d.apps[i.min(d.apps.len().saturating_sub(1))];
                    let mut list = d.excluded.clone();
                    list.push(a.id.clone());
                    self.set_excluded(list, format!("{} excluded from the auto-run", a.name));
                } else if let Some(i) = idx(A_INCLUDE).filter(|_| self.admin) {
                    let mut list = d.excluded.clone();
                    let x = list.remove(i.min(list.len().saturating_sub(1)));
                    self.set_excluded(list, format!("{x} included in the auto-run again"));
                } else {
                    return false;
                }
            }
        }
        true
    }

    fn after_policy(&mut self, r: apphub_win::Result<()>, what: &str) {
        match r {
            Ok(()) => {
                log::info(&format!(
                    "updates: {what}; Windows Update policy state now {:?}",
                    policy::policy_state()
                ));
                self.message = Some((BannerKind::Ok, format!("{what}.")));
            }
            Err(e) => self.message = Some((BannerKind::Error, format!("{what}: {e}"))),
        }
    }
}
