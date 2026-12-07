//! Startup apps (docs/PLAN.md C5.5, ADR 0006). Run keys and Startup folders are turned on/off through the same
//! `Explorer\StartupApproved` values Settings and Task Manager use (12 bytes: first byte even = on, odd = off, then the
//! FILETIME it was turned off); the Run entry itself is never deleted. A missing value means on; an unreadable or
//! unexpected value is shown as "unknown" and only Settings is offered. Logon tasks use the Task Scheduler API.
//! Per-user entries are changed by the user window itself; machine-wide entries and logon tasks by the elevated admin
//! helper (ADR 0011), which finds the entry again in its own machine-only listing by a hash of its name.
#![forbid(unsafe_code)]

use apphub_core::action::{Action, StartupSource};
use apphub_core::admin::{Pending, Poll, Ticker};
use apphub_core::layout::{TASK_ADMIN, TASK_AUTO};
use apphub_core::log;
use apphub_ui::{BannerKind, Node, Waker};
use apphub_win::reg::{self, Root};
use apphub_win::{paths, process, tasks};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    RunUser,
    RunMachine,
    RunMachine32,
    FolderUser,
    FolderCommon,
    Task,
}

impl Source {
    fn word(self) -> &'static str {
        match self {
            Source::RunUser => "Registry (you)",
            Source::RunMachine => "Registry (all users)",
            Source::RunMachine32 => "Registry, 32-bit (all users)",
            Source::FolderUser => "Startup folder (you)",
            Source::FolderCommon => "Startup folder (all users)",
            Source::Task => "Scheduled task at sign-in",
        }
    }
    /// Changing it needs administrator rights.
    pub fn machine(self) -> bool {
        !matches!(self, Source::RunUser | Source::FolderUser)
    }
    /// (root, StartupApproved subkey) for Run/folder entries.
    fn approved(self) -> Option<(Root, String)> {
        Some(match self {
            Source::RunUser => (Root::CurrentUser, format!(r"{APPROVED}\Run")),
            Source::RunMachine => (Root::LocalMachine, format!(r"{APPROVED}\Run")),
            Source::RunMachine32 => (Root::LocalMachine, format!(r"{APPROVED}\Run32")),
            Source::FolderUser => (Root::CurrentUser, format!(r"{APPROVED}\StartupFolder")),
            Source::FolderCommon => (Root::LocalMachine, format!(r"{APPROVED}\StartupFolder")),
            Source::Task => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Value name, file name or task path.
    pub name: String,
    pub command: String,
    pub source: Source,
    /// `None`: the on/off marker has an unknown format (offer Settings only).
    pub enabled: Option<bool>,
    /// AppHub's own auto-run task: shown, not toggled here.
    pub protected: bool,
}

/// On/off from a StartupApproved value: missing = on; even first byte = on; odd = off; too short = unknown.
pub fn approved_state(data: Option<&[u8]>) -> Option<bool> {
    match data {
        None => Some(true),
        Some(d) if d.len() < 4 => None,
        Some(d) => Some(d[0] % 2 == 0),
    }
}

/// The 12 bytes Task Manager writes: `02 00 00 00` + zeros (on), `03 00 00 00` + FILETIME now (off).
pub fn approved_bytes(on: bool, now_filetime: u64) -> [u8; 12] {
    let mut b = [0u8; 12];
    b[0] = if on { 2 } else { 3 };
    if !on {
        b[4..].copy_from_slice(&now_filetime.to_le_bytes());
    }
    b
}

fn now_filetime() -> u64 {
    let s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (s + 11_644_473_600) * 10_000_000
}

fn approved_value(source: Source, name: &str) -> Option<Vec<u8>> {
    let (root, key) = source.approved()?;
    reg::get_binary(root, &key, name)
}

/// Lists every startup entry (user window).
pub fn list() -> Vec<Entry> {
    list_with(true)
}

/// Machine-wide entries only (elevated helper: never reads the user's HKCU or Startup folder, ADR 0003).
pub fn list_machine() -> Vec<Entry> {
    list_with(false)
}

fn list_with(user: bool) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut runs = vec![
        (Root::LocalMachine, RUN, Source::RunMachine),
        (Root::LocalMachine, RUN32, Source::RunMachine32),
    ];
    if user {
        runs.insert(0, (Root::CurrentUser, RUN, Source::RunUser));
    }
    for (root, key, source) in runs {
        for (name, ty, data) in reg::enum_values(root, key).unwrap_or_default() {
            if ty != 1 && ty != 2 {
                continue; // REG_SZ / REG_EXPAND_SZ only
            }
            let enabled = approved_state(approved_value(source, &name).as_deref());
            out.push(Entry {
                command: reg::data_to_string(&data),
                name,
                source,
                enabled,
                protected: false,
            });
        }
    }
    let mut folders = vec![(paths::common_startup(), Source::FolderCommon)];
    if user {
        folders.insert(0, (paths::user_startup(), Source::FolderUser));
    }
    for (dir, source) in folders {
        let Ok(dir) = dir else { continue };
        for e in std::fs::read_dir(&dir)
            .map(|r| r.filter_map(|e| e.ok()).collect::<Vec<_>>())
            .unwrap_or_default()
        {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let enabled = approved_state(approved_value(source, &name).as_deref());
            out.push(Entry {
                command: e.path().display().to_string(),
                name,
                source,
                enabled,
                protected: false,
            });
        }
    }
    {
        for t in tasks::on_mta(tasks::logon_tasks) {
            let protected = t.name == TASK_AUTO || t.name == TASK_ADMIN;
            out.push(Entry {
                name: t.path,
                command: t.command,
                source: Source::Task,
                enabled: Some(t.enabled),
                protected,
            });
        }
    }
    out
}

/// Turns an entry on or off. Returns a log line.
pub fn set(e: &Entry, on: bool) -> Result<String, String> {
    if e.protected {
        return Err("App Hub's auto-run is turned on/off in Maintenance".into());
    }
    if e.enabled.is_none() {
        return Err("Unknown on/off format. Use Settings > Apps > Startup".into());
    }
    let r = match e.source.approved() {
        Some((root, key)) => reg::set_binary(root, &key, &e.name, &approved_bytes(on, now_filetime())),
        None => tasks::on_mta(|| tasks::set_enabled(&e.name, on)),
    };
    r.map(|_| {
        format!(
            "startup: {} {} ({})",
            e.name,
            if on { "on" } else { "off" },
            e.source.word()
        )
    })
    .map_err(|x| x.to_string())
}

/// Admin-token source code of a machine-wide entry (`None` for per-user entries).
fn token_source(s: Source) -> Option<StartupSource> {
    match s {
        Source::RunMachine => Some(StartupSource::RunMachine),
        Source::RunMachine32 => Some(StartupSource::RunMachine32),
        Source::FolderCommon => Some(StartupSource::FolderCommon),
        Source::Task => Some(StartupSource::Task),
        Source::RunUser | Source::FolderUser => None,
    }
}

/// Identifies an entry in an admin token: first 16 bytes of SHA-256 of its name, hex (fixed length; any name).
pub fn machine_key(name: &str) -> String {
    apphub_win::hash::sha256(name.as_bytes())
        .map(|h| h[..16].iter().map(|b| format!("{b:02x}")).collect())
        .unwrap_or_default()
}

/// Elevated: turns a machine-wide entry on or off. The entry is found again in a fresh machine-only listing; exactly
/// one entry of that source must match the key.
pub fn admin_set(source: StartupSource, key: &str, on: bool) -> Result<String, String> {
    let found: Vec<Entry> = list_machine()
        .into_iter()
        .filter(|e| token_source(e.source) == Some(source) && machine_key(&e.name) == key)
        .collect();
    let [e] = found.as_slice() else {
        return Err(if found.is_empty() {
            "That startup entry no longer exists".into()
        } else {
            "More than one startup entry matched".into()
        });
    };
    let line = set(e, on)?;
    log::info(&line);
    Ok(format!("{} turned {}", e.name, if on { "on" } else { "off" }))
}

const TOGGLE: u32 = 1000;
const SETTINGS: u32 = 3000;
const REFRESH: u32 = 3001;
const SORT: u32 = 9100;
const SORT_NAME: u32 = 9101;
const SORT_STATUS: u32 = 9102;
const SORT_SOURCE: u32 = 9103;
/// Sort options: (action id, settings key, label). Windows' Startup apps sorts by Name and Status.
const SORTS: [(u32, &str, &str); 3] = [
    (SORT_NAME, "name", "Name"),
    (SORT_STATUS, "status", "Status"),
    (SORT_SOURCE, "source", "Source"),
];

pub struct StartupPage {
    entries: Option<Vec<Entry>>,
    message: Option<(BannerKind, String)>,
    pending: Option<Pending>,
    ticker: Option<Ticker>,
    waker: Option<Waker>,
    /// Sort option (one of the SORT_ ids).
    sort: u32,
}

impl Default for StartupPage {
    fn default() -> Self {
        Self::new()
    }
}

impl StartupPage {
    pub fn new() -> Self {
        Self {
            entries: None,
            message: None,
            pending: None,
            ticker: None,
            waker: None,
            sort: SORT_NAME,
        }
    }

    pub fn set_waker(&mut self, w: Waker) {
        self.waker = Some(w);
    }

    /// Collects the admin helper's answer.
    pub fn wake(&mut self) {
        if let Some(Poll::Done(r)) = self.pending.as_ref().map(Pending::poll) {
            self.pending = None;
            self.ticker = None;
            self.message = Some(match r {
                Ok(t) => (BannerKind::Ok, format!("{t}.")),
                Err(e) => (BannerKind::Error, e),
            });
            self.load();
        }
    }

    /// Reads the entries (registry, folders, Task Scheduler: fast enough for the UI thread).
    pub fn load(&mut self) {
        self.entries = Some(list());
    }

    pub fn loaded(&self) -> bool {
        self.entries.is_some()
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        if let Some(p) = &self.pending {
            v.push(Node::Muted(format!("{}...", p.label)));
        }
        v.push(Node::Item {
            text: String::new(),
            muted: true,
            buttons: vec![
                (REFRESH, "Refresh".into(), true),
                (SETTINGS, "Open Startup apps settings".into(), true),
            ],
        });
        let Some(list) = &self.entries else { return v };
        v.push(Node::Sort {
            id: SORT,
            options: SORTS.iter().map(|(id, _, l)| (*id, l.to_string())).collect(),
            selected: self.sort,
        });
        // Display order only: buttons keep the entry's index in `list`.
        let keys: Vec<String> = list
            .iter()
            .map(|e| {
                let name = display_name(&e.name).to_lowercase();
                match self.sort {
                    SORT_STATUS => {
                        let status = match e.enabled {
                            Some(true) => 0,
                            Some(false) => 1,
                            None => 2,
                        };
                        format!("{status}\u{1}{name}")
                    }
                    SORT_SOURCE => format!("{}\u{1}{name}", e.source.word()),
                    _ => name,
                }
            })
            .collect();
        for i in apphub_core::names::order_by(&keys, false) {
            let e = &list[i];
            let state = match e.enabled {
                Some(true) => "on",
                Some(false) => "off",
                None => "unknown format",
            };
            let can = e.enabled.is_some() && !e.protected;
            let label = if e.enabled == Some(true) { "Turn off" } else { "Turn on" };
            let buttons = if can {
                vec![(TOGGLE + i as u32, label.to_string(), self.pending.is_none())]
            } else {
                vec![]
            };
            let note = if e.protected {
                " · App Hub's own task: change the auto-run in Maintenance"
            } else {
                ""
            };
            v.push(Node::Entry {
                title: display_name(&e.name),
                detail: format!("{state} · {}{note} · {}", e.source.word(), e.command),
                icon: exe_of(&e.command),
                muted: e.enabled == Some(false),
                buttons,
            });
        }
        v
    }

    /// Saved sort key ("name", "status", "source").
    pub fn sort_key(&self) -> &'static str {
        SORTS.iter().find(|s| s.0 == self.sort).map_or("name", |s| s.1)
    }

    pub fn set_sort_key(&mut self, key: &str) {
        if let Some(s) = SORTS.iter().find(|s| s.1 == key) {
            self.sort = s.0;
        }
    }

    pub fn action(&mut self, id: u32) -> bool {
        match id {
            SORT_NAME | SORT_STATUS | SORT_SOURCE => self.sort = id,
            REFRESH => self.load(),
            SETTINGS => {
                let _ = process::shell_open("ms-settings:startupapps", "", None);
            }
            i if (TOGGLE..TOGGLE + 2000).contains(&i) => {
                let Some(e) = self
                    .entries
                    .as_ref()
                    .and_then(|l| l.get((i - TOGGLE) as usize))
                    .cloned()
                else {
                    return true;
                };
                let on = e.enabled != Some(true);
                if let Some(source) = token_source(e.source) {
                    if self.pending.is_some() {
                        return true;
                    }
                    let what = format!("Turning {} {}", e.name, if on { "on" } else { "off" });
                    match Pending::start(
                        Action::Startup {
                            source,
                            key: machine_key(&e.name),
                            on,
                        },
                        what.clone(),
                    ) {
                        Ok(p) => {
                            log::info(&format!("startup: asked the admin helper: {what}"));
                            self.message = None;
                            self.pending = Some(p);
                            if let Some(w) = self.waker {
                                self.ticker = Some(Ticker::start(move || w.wake()));
                            }
                        }
                        Err(x) => self.message = Some((BannerKind::Error, x.to_string())),
                    }
                    return true;
                }
                self.message = Some(match set(&e, on) {
                    Ok(line) => {
                        log::info(&line);
                        let w = if on { "on" } else { "off" };
                        (BannerKind::Ok, format!("{} turned {w}.", e.name))
                    }
                    Err(x) => (BannerKind::Error, format!("{}: {x}", e.name)),
                });
                self.load();
            }
            _ => return false,
        }
        true
    }
}

/// Title of an entry: a task's last path segment, a shortcut without `.lnk`, then the short app name.
pub fn display_name(name: &str) -> String {
    let n = name.rsplit('\\').next().unwrap_or(name);
    let n = n.strip_suffix(".lnk").or_else(|| n.strip_suffix(".LNK")).unwrap_or(n);
    apphub_core::names::short_app_name(n)
}

/// Program of a command line, for its icon: the quoted first part, or everything up to `.exe`. `None` for
/// shortcuts, relative names, `%VAR%` paths (not expanded here) and network paths.
pub fn exe_of(command: &str) -> Option<String> {
    let c = command.trim();
    let path = if let Some(rest) = c.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        let lower = c.to_ascii_lowercase();
        match lower.find(".exe") {
            Some(i) => &c[..i + 4],
            None => c.split(' ').next()?,
        }
    };
    let abs = path.as_bytes().get(1) == Some(&b':') && path.as_bytes().get(2) == Some(&b'\\');
    let lower = path.to_ascii_lowercase();
    (abs && !path.contains('%') && (lower.ends_with(".exe") || lower.ends_with(".ico"))).then(|| path.to_string())
}
#[cfg(test)]
mod tests {
    #[test]
    fn exe_and_names_for_rows() {
        use super::{display_name, exe_of};
        assert_eq!(
            exe_of(r#""C:\Program Files\A B\a.exe" --min"#),
            Some(r"C:\Program Files\A B\a.exe".into())
        );
        assert_eq!(
            exe_of(r"C:\Program Files\X\x.exe -s"),
            Some(r"C:\Program Files\X\x.exe".into())
        );
        assert_eq!(exe_of(r"C:\Tools\ไทย.EXE"), Some(r"C:\Tools\ไทย.EXE".into()));
        assert_eq!(exe_of(r"%windir%\system32\x.exe"), None);
        assert_eq!(exe_of(r"rundll32.exe shell32.dll,Foo"), None);
        assert_eq!(exe_of(r"C:\Users\a\Start Menu\x.lnk"), None);
        assert_eq!(exe_of(r"\\server\x.exe"), None);
        assert_eq!(exe_of(""), None);
        assert_eq!(
            display_name(r"\Microsoft\Office\Office Feature Updates"),
            "Office Feature Updates"
        );
        assert_eq!(display_name("Discord.lnk"), "Discord");
        assert_eq!(display_name("Steam 2.10.91.91 (x64)"), "Steam");
    }
    use super::*;

    #[test]
    fn marker_parity_matches_this_pc() {
        assert_eq!(approved_state(None), Some(true), "missing value = on");
        assert_eq!(approved_state(Some(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])), Some(true));
        assert_eq!(
            approved_state(Some(&[6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
            Some(true),
            "SecurityHealth here"
        );
        assert_eq!(approved_state(Some(&[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8])), Some(false));
        assert_eq!(approved_state(Some(&[7, 0, 0, 0])), Some(false));
        assert_eq!(approved_state(Some(&[2])), None, "too short: unknown");
    }

    #[test]
    fn bytes_like_task_manager() {
        assert_eq!(approved_bytes(true, 123), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let off = approved_bytes(false, 0x0102_0304_0506_0708);
        assert_eq!(off[0], 3);
        assert_eq!(&off[4..], &[8, 7, 6, 5, 4, 3, 2, 1]);
    }

    #[test]
    fn listing_this_pc_does_not_fail() {
        let l = list();
        assert!(l.iter().all(|e| !e.name.is_empty()));
        // The machine-only listing never contains per-user entries.
        assert!(list_machine().iter().all(|e| e.source.machine()));
    }

    #[test]
    fn keys_are_fixed_length_hex_and_differ() {
        let a = machine_key("SecurityHealth");
        let b = machine_key("\\Microsoft\\Windows\\อัปเดต");
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
        assert_ne!(a, b);
        assert!(token_source(Source::RunUser).is_none() && token_source(Source::FolderUser).is_none());
    }
}
