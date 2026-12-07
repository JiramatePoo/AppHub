//! The elevated admin window. It only shows pages; every change needs a click here (ADR 0007).

use apphub_apps::AppsPage;
use apphub_core::log;
use apphub_core::mode::Page;
use apphub_maintenance::page::{self as maint, Kind};
use apphub_selfupdate::UpdatePage;
use apphub_startup::StartupPage;
use apphub_ui::{App, BannerKind, Ctx, Node, Waker};
use apphub_updates::UpdatesPage;

pub struct AdminUi {
    page: Page,
    maint: maint::Page,
    message: Option<String>,
    updates: UpdatesPage,
    updates_started: bool,
    apps: AppsPage,
    apps_started: bool,
    startup: StartupPage,
    update: UpdatePage,
    update_checked: bool,
    waker: Option<Waker>,
}

impl AdminUi {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            maint: maint::Page::new(maint::load_config(), false),
            message: None,
            updates: UpdatesPage::new(true),
            updates_started: false,
            apps: AppsPage::new(true),
            apps_started: false,
            startup: StartupPage::new(true),
            update: UpdatePage::new(true),
            update_checked: false,
            waker: None,
        }
    }
}

impl AdminUi {
    fn ensure_updates(&mut self) {
        // The admin window checks GitHub itself; it never acts on what the user window found.
        if self.page == Page::Update && !self.update_checked && self.waker.is_some() {
            self.update.check();
            self.update_checked = true;
        }
        if self.page == Page::Startup && !self.startup.loaded() {
            self.startup.load();
        }
        if self.page == Page::Updates
            && !self.updates_started
            && let Some(w) = self.waker
        {
            self.updates.start(w);
            self.updates_started = true;
        }
        if self.page == Page::Apps
            && !self.apps_started
            && let Some(w) = self.waker
        {
            self.apps.start(w);
            self.apps_started = true;
        }
    }
}

impl App for AdminUi {
    fn title(&self) -> String {
        format!("App Hub admin · {}", self.page.title())
    }

    fn nav(&self) -> Vec<String> {
        Page::ALL.iter().map(|p| p.title().to_string()).collect()
    }

    fn nav_icon(&self, index: usize) -> Option<apphub_ui::Icon> {
        use apphub_ui::Icon;
        Page::ALL.get(index).map(|p| match p {
            Page::Maintenance => Icon::Build,
            Page::Updates => Icon::SystemUpdate,
            Page::Apps => Icon::Apps,
            Page::Startup => Icon::RocketLaunch,
            Page::Update => Icon::Download,
        })
    }

    fn selected(&self) -> usize {
        Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0)
    }

    fn select(&mut self, index: usize, _ctx: &mut Ctx) {
        if let Some(p) = Page::ALL.get(index) {
            self.page = *p;
            self.ensure_updates();
        }
    }

    fn started(&mut self, waker: Waker) {
        self.maint.set_waker(waker);
        self.update.set_waker(waker);
        self.waker = Some(waker);
        self.ensure_updates();
    }

    fn wake(&mut self, _ctx: &mut Ctx) {
        self.maint.wake();
        self.updates.wake();
        self.apps.wake();
        self.update.wake();
    }

    fn text_changed(&mut self, id: u32, text: &str) {
        self.apps.text_changed(id, text);
    }

    fn content(&self) -> Vec<Node> {
        let mut v = vec![Node::Title(self.page.title().to_string())];
        if let Some(m) = &self.message {
            v.push(Node::Banner(BannerKind::Warn, m.clone()));
        }
        match self.page {
            Page::Maintenance => v.extend(self.maint.nodes()),
            Page::Updates => v.extend(self.updates.nodes()),
            Page::Apps => v.extend(self.apps.nodes()),
            Page::Startup => v.extend(self.startup.nodes()),
            Page::Update => v.extend(self.update.nodes()),
        }
        v
    }

    fn action(&mut self, id: u32, ctx: &mut Ctx) {
        self.message = None;
        match self.page {
            Page::Maintenance => {
                self.maint.action(id, ctx);
            }
            Page::Updates => {
                self.updates.action(id);
            }
            Page::Apps => {
                self.apps.action(id, ctx);
            }
            Page::Startup => {
                self.startup.action(id);
            }
            Page::Update => {
                self.update.action(id, ctx);
            }
        }
    }

    fn forwarded(&mut self, data: &str, _ctx: &mut Ctx) {
        match Page::parse(data) {
            Some(p) => {
                log::info(&format!("admin: switched to forwarded page {}", p.id()));
                self.page = p;
                self.ensure_updates();
            }
            None => log::warn(&format!(
                "admin: refused forwarded page id {:?}",
                data.chars().take(64).collect::<String>()
            )),
        }
    }

    fn can_close(&mut self, _ctx: &mut Ctx) -> bool {
        if self.update.is_busy() {
            self.message = Some("App Hub is updating itself: wait until it has finished.".into());
            return false;
        }
        if self.maint.is_running() || self.apps.is_running() {
            self.message = Some("A maintenance run is in progress: closing now would cut off installs. Press Stop and wait, or let it finish.".into());
            return false;
        }
        true
    }
}

/// The auto-run window: the Maintenance page running the due steps, then "What changed". Opens minimized without
/// taking focus; flashes its taskbar button once when done; the user closes it.
pub struct AutoUi {
    maint: maint::Page,
    done: bool,
    /// Signed in with nothing due: the window only says so (and when the next run is); it never starts a run.
    nothing_due: bool,
    flashed: bool,
}

impl AutoUi {
    pub fn new(nothing_due: bool) -> Self {
        Self {
            maint: maint::Page::new(maint::load_config(), true),
            done: nothing_due,
            nothing_due,
            flashed: false,
        }
    }
}

impl App for AutoUi {
    fn title(&self) -> String {
        if self.nothing_due {
            "App Hub · Nothing due".into()
        } else if self.done {
            "App Hub · What changed".into()
        } else {
            "App Hub · Maintenance running".into()
        }
    }

    fn started(&mut self, waker: Waker) {
        self.maint.set_waker(waker);
        if self.nothing_due {
            waker.wake(); // flash once from `wake`, which has the window context
        } else {
            self.maint.start(Kind::Auto, false);
        }
    }

    fn wake(&mut self, ctx: &mut Ctx) {
        if self.nothing_due {
            if !self.flashed {
                self.flashed = true;
                ctx.flash();
            }
            return;
        }
        if self.maint.wake() {
            self.done = true;
            ctx.flash();
        }
    }

    fn content(&self) -> Vec<Node> {
        let mut v = vec![Node::Title(if self.done {
            "What changed".into()
        } else {
            "Maintenance after sign-in".into()
        })];
        if self.nothing_due {
            let next = maint::next_due(&maint::load_config());
            v.push(Node::Text(match next {
                Some(t) => format!(
                    "Nothing is due at this sign-in. Next maintenance: {} (at the first sign-in after that).",
                    maint::until_text(t, apphub_core::time::now_unix())
                ),
                None => "Nothing is due: every step is turned off in Settings.".into(),
            }));
        }
        v.extend(self.maint.nodes());
        v
    }

    fn action(&mut self, id: u32, ctx: &mut Ctx) {
        self.maint.action(id, ctx);
    }

    fn can_close(&mut self, _ctx: &mut Ctx) -> bool {
        !self.maint.is_running()
    }
}
