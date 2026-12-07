//! The normal-rights window: navigation over the modules. Admin pages open the elevated window (ADR 0007).

use apphub_apps::AppsPage;
use apphub_core::admin::{self, OpenError, Opened};
use apphub_core::layout;
use apphub_core::mode::Page;
use apphub_core::settings::{self, Settings};
use apphub_diskspace::DiskPage;
use apphub_home::HomePage;
use apphub_launcher::{Launcher, Outcome};
use apphub_selfupdate::UpdatePage;
use apphub_startup::StartupPage;
use apphub_ui::{App, BannerKind, Ctx, Node, Waker};
use apphub_updates::UpdatesPage;
use apphub_win::{dialog, process, token};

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
const ACT_OPEN_ADMIN: u32 = 1;
const ACT_REPAIR: u32 = 2;
const ACT_ADD_ROOT: u32 = 3;
const ACT_REMOVE_ROOT: u32 = 100; // + root index

pub struct MainUi {
    selected: usize,
    message: Option<(BannerKind, String)>,
    settings: Settings,
    launcher: Launcher,
    waker: Option<Waker>,
    elevated: bool,
    updates: UpdatesPage,
    updates_started: bool,
    apps: AppsPage,
    apps_started: bool,
    home: HomePage,
    startup: StartupPage,
    disk: DiskPage,
    update: UpdatePage,
}

impl MainUi {
    pub fn new() -> Self {
        let settings = settings::load();
        let selected = settings
            .last_page
            .as_deref()
            .and_then(|p| NAV.iter().position(|n| *n == p))
            .unwrap_or(0);
        let launcher = Launcher::new(&settings.roots);
        Self {
            selected,
            message: None,
            settings,
            launcher,
            waker: None,
            elevated: token::is_elevated(),
            updates: UpdatesPage::new(false),
            updates_started: false,
            apps: AppsPage::new(false),
            apps_started: false,
            home: HomePage::new(),
            startup: StartupPage::new(false),
            disk: DiskPage::new(),
            update: UpdatePage::new(false),
        }
    }

    /// Starts the Updates page's worker the first time the page is shown (no winget/WU calls on every start).
    fn ensure_updates(&mut self) {
        if self.selected == 0 {
            self.home.refresh();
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

    fn admin_page(&self) -> Option<Page> {
        match self.selected {
            2 => Some(Page::Maintenance),
            3 => Some(Page::Updates),
            4 => Some(Page::Apps),
            5 => Some(Page::Startup),
            _ => None,
        }
    }

    fn open_admin(&mut self, page: Page) {
        self.message = Some(match admin::open(page) {
            Ok(Opened::Task) => (BannerKind::Ok, format!("{} admin window requested.", page.title())),
            Ok(Opened::Prompt) => (
                BannerKind::Info,
                "Admin window requested through a Windows prompt.".into(),
            ),
            Err(OpenError::Cancelled) => (BannerKind::Info, "Cancelled at the Windows prompt.".into()),
            Err(OpenError::NotInstalled) => (
                BannerKind::Warn,
                "App Hub is not installed yet. Use Settings > Install / repair first.".into(),
            ),
            Err(OpenError::Failed(e)) => (BannerKind::Error, format!("Could not open the admin window: {e}")),
        });
    }

    fn save(&mut self) {
        if let Err(e) = settings::save(&self.settings) {
            self.message = Some((BannerKind::Error, format!("Could not save settings: {e}")));
        }
    }

    fn reload_launcher(&mut self) {
        self.launcher = Launcher::new(&self.settings.roots);
        if let Some(w) = self.waker {
            self.launcher.start_icons(w);
        }
    }

    fn settings_nodes(&self, v: &mut Vec<Node>) {
        v.push(Node::Header {
            text: "Project folders for Claude Code".into(),
            dim: false,
        });
        if self.settings.roots.is_empty() {
            v.push(Node::Muted("No project folders: only General is shown.".into()));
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

        v.push(Node::Header {
            text: "App Hub".into(),
            dim: false,
        });
        let installed = layout::installed_exe();
        v.push(Node::Text(format!("Version {}", apphub_core::VERSION)));
        v.push(Node::Text(if installed.exists() {
            format!("Installed in {}", layout::install_dir().display())
        } else {
            "Not installed in Program Files: admin pages are unavailable until you install.".into()
        }));
        v.push(Node::Text(if token::admin_protection_on() {
            "Administrator Protection is on: admin pages open through a Windows prompt.".into()
        } else {
            "Administrator Protection is off: admin pages open without a prompt.".into()
        }));
        if let Some(p) = apphub_core::log::path() {
            v.push(Node::Muted(format!("Log: {}", p.display())));
        }
        v.push(Node::Button {
            id: ACT_REPAIR,
            label: "Install / repair…".into(),
            primary: false,
            enabled: true,
            icon: Some(apphub_ui::Icon::Build),
        });
        v.push(Node::Header {
            text: "Updates for App Hub".into(),
            dim: false,
        });
        v.push(Node::Muted(
            "App Hub checks only when you press the button. Updates are installed in the admin window.".into(),
        ));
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
        self.ensure_updates();
    }

    fn wake(&mut self, _ctx: &mut Ctx) {
        self.launcher.wake();
        self.updates.wake();
        self.apps.wake();
        self.disk.wake();
        self.update.wake();
    }

    fn text_changed(&mut self, id: u32, text: &str) {
        self.apps.text_changed(id, text);
    }

    fn content(&self) -> Vec<Node> {
        let mut v = vec![Node::Title(NAV[self.selected].to_string())];
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        if let Some(page) = self.admin_page() {
            v.push(Node::Text(if page == Page::Apps {
                "Apps installed for you change here. Apps installed for all users can also be changed in the admin \
                 window, which opens without a prompt and changes nothing until you click inside it."
                    .to_string()
            } else {
                format!(
                    "{} changes need administrator rights. They happen in a separate admin window, which opens \
                     without a prompt and changes nothing until you click inside it.",
                    page.title()
                )
            }));
            v.push(Node::Button {
                id: ACT_OPEN_ADMIN,
                label: format!("Open {} (admin)", page.title()),
                primary: page != Page::Apps,
                enabled: true,
                icon: Some(apphub_ui::Icon::OpenInNew),
            });
            match page {
                Page::Updates => v.extend(self.updates.nodes()),
                Page::Maintenance => v.push(Node::Muted(
                    "Run maintenance, see what changed and turn the auto-run on or off in the admin window.".into(),
                )),
                Page::Apps => v.extend(self.apps.nodes()),
                Page::Startup => v.extend(self.startup.nodes()),
                Page::Update => v.extend(self.update.nodes()),
            }
            return v;
        }
        match self.selected {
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
            if id == apphub_selfupdate::ACT_UPDATE {
                self.open_admin(Page::Update);
                return;
            }
            if self.update.action(id, ctx) {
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
            ACT_OPEN_ADMIN => {
                if let Some(page) = self.admin_page() {
                    self.open_admin(page);
                }
            }
            ACT_REPAIR => {
                // A separate non-elevated copy runs the UAC + install flow and restarts AppHub afterwards; the install
                // closes this window first.
                let exe = apphub_win::paths::current_exe();
                self.message = Some(match process::spawn(&exe, &["--install"]) {
                    Ok(()) => (
                        BannerKind::Info,
                        "Installer started: confirm the Windows prompt.".into(),
                    ),
                    Err(e) => (BannerKind::Error, format!("Could not start the installer: {e}")),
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
