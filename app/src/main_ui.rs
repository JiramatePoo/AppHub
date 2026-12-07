//! The normal-rights window: navigation over every module. Machine-wide changes go to the elevated admin helper
//! without a separate window or prompt (ADR 0011); the pages wait for its answers.

use apphub_apps::AppsPage;
use apphub_core::layout;
use apphub_core::settings::{self, Settings};
use apphub_diskspace::DiskPage;
use apphub_home::HomePage;
use apphub_launcher::{Launcher, Outcome};
use apphub_selfupdate::UpdatePage;
use apphub_startup::StartupPage;
use apphub_ui::{App, BannerKind, Ctx, Node, Waker};
use apphub_updates::UpdatesPage;
use apphub_win::{dialog, process, token};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const NAV: [&str; 8] = [
    "Home",
    "Claude Code",
    "Maintenance",
    "Updates",
    "Apps",
    "Startup apps",
    "Disk space",
    "Settings",
];
const PAGE_CLAUDE: usize = 1;
const PAGE_SETTINGS: usize = 7;
const ACT_REPAIR: u32 = 2;
const ACT_ADD_ROOT: u32 = 3;
const ACT_REMOVE_ROOT: u32 = 100; // + root index
/// Settings sub-pages (connected buttons on top).
const TAB_GENERAL: u32 = 50;
const TAB_CLAUDE: u32 = 51;
const TAB_MAINT: u32 = 52;
const TAB_UPDATES: u32 = 53;

pub struct MainUi {
    selected: usize,
    message: Option<(BannerKind, String)>,
    settings: Settings,
    launcher: Launcher,
    waker: Option<Waker>,
    elevated: bool,
    maint: apphub_maintenance::page::Page,
    updates: UpdatesPage,
    updates_started: bool,
    apps: AppsPage,
    apps_started: bool,
    home: HomePage,
    startup: StartupPage,
    disk: DiskPage,
    update: UpdatePage,
    /// Settings sub-page (one of the TAB_ ids).
    settings_tab: u32,
    /// Set when the user restarts into an updated App Hub (the caller starts the new exe after the window closed).
    restart: Arc<AtomicBool>,
}

impl MainUi {
    pub fn new(restart: Arc<AtomicBool>) -> Self {
        let settings = settings::load();
        let selected = settings
            .last_page
            .as_deref()
            .and_then(|p| NAV.iter().position(|n| *n == p))
            .unwrap_or(0);
        let launcher = Launcher::new(&settings.roots);
        let mut ui = Self {
            selected,
            message: None,
            settings,
            launcher,
            waker: None,
            elevated: token::is_elevated(),
            maint: apphub_maintenance::page::Page::new(),
            updates: UpdatesPage::new(),
            updates_started: false,
            apps: AppsPage::new(),
            apps_started: false,
            home: HomePage::new(),
            startup: StartupPage::new(),
            disk: DiskPage::new(),
            update: UpdatePage::new(),
            settings_tab: TAB_GENERAL,
            restart,
        };
        // Saved sort choices of the lists.
        for (list, opt) in ui.settings.sorts.clone() {
            if list == "startup" {
                ui.startup.set_sort_key(&opt);
            }
            ui.apps.set_sort_key(&list, &opt);
            ui.updates.set_sort_key(&list, &opt);
            ui.disk.set_sort_key(&list, &opt);
        }
        ui
    }

    /// Remembers changed sort choices in the user settings file.
    fn sync_sorts(&mut self) {
        let mut keys = vec![("startup", self.startup.sort_key())];
        keys.extend(self.apps.sort_keys());
        keys.extend(self.updates.sort_keys());
        keys.extend(self.disk.sort_keys());
        let mut changed = false;
        for (list, opt) in keys {
            changed |= self.settings.set_sort(list, opt);
        }
        if changed {
            self.save();
        }
    }

    /// Starts the Updates page's worker the first time the page is shown (no winget/WU calls on every start).
    fn ensure_updates(&mut self) {
        if self.selected == 0 {
            self.home.refresh();
        }
        if self.selected == 2 || (self.selected == PAGE_SETTINGS && self.settings_tab == TAB_MAINT) {
            self.maint.load();
        }
        if self.selected == 5 && !self.startup.loaded() {
            self.startup.load();
        }
        if self.selected == 3
            && !self.updates_started
            && let Some(w) = self.waker
        {
            self.updates.start(w);
            self.updates_started = true;
        }
        if self.selected == 4
            && !self.apps_started
            && let Some(w) = self.waker
        {
            self.apps.start(w);
            self.apps_started = true;
        }
    }

    fn save(&mut self) {
        if let Err(e) = settings::save(&self.settings) {
            self.message = Some((BannerKind::Error, format!("Couldn't save settings: {e}")));
        }
    }

    fn reload_launcher(&mut self) {
        self.launcher = Launcher::new(&self.settings.roots);
        if let Some(w) = self.waker {
            self.launcher.start_icons(w);
        }
    }

    /// Settings: everything configurable, by sub-page (owner 2026-12-07).
    fn settings_nodes(&self, v: &mut Vec<Node>) {
        v.push(Node::Segmented {
            items: vec![
                (TAB_GENERAL, "General".into()),
                (TAB_CLAUDE, "Claude Code".into()),
                (TAB_MAINT, "Maintenance".into()),
                (TAB_UPDATES, "Updates".into()),
            ],
            selected: self.settings_tab,
        });
        match self.settings_tab {
            TAB_CLAUDE => self.folder_nodes(v),
            TAB_MAINT => v.extend(self.maint.settings_view()),
            TAB_UPDATES => v.extend(self.updates.settings_nodes()),
            _ => self.general_nodes(v),
        }
    }

    fn folder_nodes(&self, v: &mut Vec<Node>) {
        v.push(Node::Header {
            text: "Project folders".into(),
            dim: false,
        });
        if self.settings.roots.is_empty() {
            v.push(Node::Muted("No project folders yet. Only General is shown.".into()));
        }
        for (i, r) in self.settings.roots.iter().enumerate() {
            let state = if r.is_dir() { "" } else { "  (not found)" };
            v.push(Node::Text(format!("{}{state}", r.display())));
            v.push(Node::Button {
                id: ACT_REMOVE_ROOT + i as u32,
                label: "Remove".into(),
                primary: false,
                enabled: true,
                icon: Some(apphub_ui::Icon::Delete),
            });
        }
        v.push(Node::Button {
            id: ACT_ADD_ROOT,
            label: "Add folder…".into(),
            primary: false,
            enabled: true,
            icon: Some(apphub_ui::Icon::Add),
        });
        for p in &self.settings.problems {
            v.push(Node::Banner(BannerKind::Warn, format!("Settings file: {p}")));
        }
    }

    fn general_nodes(&self, v: &mut Vec<Node>) {
        v.push(Node::Header {
            text: "About".into(),
            dim: false,
        });
        let installed = layout::installed_exe();
        v.push(Node::Text(format!("Version {}", apphub_core::VERSION)));
        v.push(Node::Text(if installed.exists() {
            format!("Installed in {}", layout::install_dir().display())
        } else {
            "App Hub isn't installed, so changes that need admin rights are unavailable. Select Install or repair."
                .into()
        }));
        v.push(Node::Text(if token::admin_protection_on() {
            "Administrator protection is on, so each change that needs admin rights shows a Windows prompt.".into()
        } else {
            "App Hub's own changes that need admin rights run without a prompt.".into()
        }));
        if let Some(p) = apphub_core::log::path() {
            v.push(Node::Muted(format!("Log file: {}", p.display())));
        }
        v.push(Node::Button {
            id: ACT_REPAIR,
            label: "Install or repair".into(),
            primary: false,
            enabled: true,
            icon: Some(apphub_ui::Icon::Build),
        });
        v.push(Node::Header {
            text: "Updates".into(),
            dim: false,
        });
        v.extend(self.update.nodes());
    }
}

impl App for MainUi {
    fn title(&self) -> String {
        format!("App Hub · {}", NAV[self.selected])
    }

    fn nav(&self) -> Vec<String> {
        NAV.iter().map(|s| s.to_string()).collect()
    }

    fn nav_icon(&self, index: usize) -> Option<apphub_ui::Icon> {
        use apphub_ui::Icon;
        [
            Icon::Home,
            Icon::Terminal,
            Icon::Build,
            Icon::SystemUpdate,
            Icon::Apps,
            Icon::RocketLaunch,
            Icon::HardDrive,
            Icon::Settings,
        ]
        .get(index)
        .copied()
    }

    fn selected(&self) -> usize {
        self.selected
    }

    fn select(&mut self, index: usize, _ctx: &mut Ctx) {
        if index < NAV.len() && index != self.selected {
            self.selected = index;
            self.message = None;
            self.settings.last_page = Some(NAV[index].to_string());
            self.save();
            self.ensure_updates();
        }
    }

    fn started(&mut self, waker: Waker) {
        self.waker = Some(waker);
        self.launcher.start_icons(waker);
        self.disk.set_waker(waker);
        self.update.set_waker(waker);
        self.maint.set_waker(waker);
        self.updates.set_waker(waker);
        self.startup.set_waker(waker);
        self.ensure_updates();
    }

    fn wake(&mut self, _ctx: &mut Ctx) {
        self.launcher.wake();
        self.updates.wake();
        self.apps.wake();
        self.disk.wake();
        self.update.wake();
        self.maint.wake();
        self.startup.wake();
    }

    fn text_changed(&mut self, id: u32, text: &str) {
        self.apps.text_changed(id, text);
    }

    fn content(&self) -> Vec<Node> {
        let mut v = vec![Node::Title(NAV[self.selected].to_string())];
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        match self.selected {
            2 => v.extend(self.maint.nodes()),
            3 => v.extend(self.updates.nodes()),
            4 => v.extend(self.apps.nodes()),
            5 => v.extend(self.startup.nodes()),
            PAGE_CLAUDE => {
                if self.elevated {
                    v.push(Node::Banner(
                        BannerKind::Warn,
                        "AppHub is running as administrator, so Claude Code would start with admin rights. Start \
                         AppHub normally (Start menu) to open projects."
                            .into(),
                    ));
                }
                v.extend(self.launcher.nodes());
            }
            PAGE_SETTINGS => self.settings_nodes(&mut v),
            0 => v.extend(self.home.nodes()),
            6 => v.extend(self.disk.nodes()),
            _ => {}
        }
        v
    }

    fn context_menu(&self, tile: u32) -> Vec<(u32, String)> {
        self.launcher.context_menu(tile)
    }

    fn action(&mut self, id: u32, ctx: &mut Ctx) {
        self.page_action(id, ctx);
        self.sync_sorts();
    }
}

impl MainUi {
    fn page_action(&mut self, id: u32, ctx: &mut Ctx) {
        if self.selected == 2 && self.maint.action(id, ctx) {
            return;
        }
        if self.selected == 3 && self.updates.action(id) {
            return;
        }
        if self.selected == 4 && self.apps.action(id, ctx) {
            return;
        }
        if self.selected == 5 && self.startup.action(id) {
            return;
        }
        if self.selected == 6 && self.disk.action(id, ctx) {
            return;
        }
        if self.selected == PAGE_SETTINGS {
            match id {
                TAB_GENERAL | TAB_CLAUDE | TAB_MAINT | TAB_UPDATES => {
                    self.settings_tab = id;
                    self.message = None;
                    self.ensure_updates();
                    return;
                }
                _ => {}
            }
            let handled = match self.settings_tab {
                TAB_MAINT => self.maint.action(id, ctx),
                TAB_UPDATES => self.updates.action(id),
                TAB_GENERAL => self.update.action(id, ctx),
                _ => false,
            };
            if handled {
                if self.settings_tab == TAB_GENERAL && self.update.restart_requested() {
                    self.restart.store(true, Ordering::Relaxed);
                    ctx.close();
                }
                return;
            }
        }
        if self.selected == 0 {
            if self.home.action(id, ctx) {
                return;
            }
            let target = match id {
                apphub_home::GO_UPDATES => Some(3),
                apphub_home::GO_MAINTENANCE => Some(2),
                _ => None,
            };
            if let Some(t) = target {
                self.select(t, ctx);
                return;
            }
        }
        if Launcher::handles(id) {
            if self.elevated {
                return;
            }
            if self.launcher.action(id) == Outcome::Launched {
                ctx.close();
            }
            return;
        }
        match id {
            ACT_REPAIR => {
                // A separate non-elevated copy runs the UAC + install flow and restarts AppHub afterwards; the install
                // closes this window first.
                let exe = apphub_win::paths::current_exe();
                self.message = Some(match process::spawn(&exe, &["--install"]) {
                    Ok(()) => (
                        BannerKind::Info,
                        "Installer started. Select Yes in the Windows prompt.".into(),
                    ),
                    Err(e) => (BannerKind::Error, format!("Couldn't start the installer: {e}")),
                });
            }
            ACT_ADD_ROOT => {
                if let Some(p) = dialog::pick_folder(ctx.hwnd(), "Add a project folder") {
                    let dup = self
                        .settings
                        .roots
                        .iter()
                        .any(|r| r.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy()));
                    if !dup {
                        self.settings.roots.push(p);
                        self.save();
                        self.reload_launcher();
                    }
                }
            }
            i if (ACT_REMOVE_ROOT..ACT_REMOVE_ROOT + 1000).contains(&i) => {
                let idx = (i - ACT_REMOVE_ROOT) as usize;
                if idx < self.settings.roots.len() {
                    self.settings.roots.remove(idx);
                    self.save();
                    self.reload_launcher();
                }
            }
            _ => {}
        }
    }
}
