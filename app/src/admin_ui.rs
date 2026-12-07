//! The elevated admin window. It only shows pages; every change needs a click here (ADR 0007).

use apphub_core::log;
use apphub_core::mode::Page;
use apphub_maintenance::page::{self as maint, Kind};
use apphub_ui::{App, BannerKind, Ctx, Node, Waker};

pub struct AdminUi {
    page: Page,
    maint: maint::Page,
    message: Option<String>,
}

impl AdminUi {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            maint: maint::Page::new(maint::load_config(), false),
            message: None,
        }
    }
}

impl App for AdminUi {
    fn title(&self) -> String {
        format!("AppHub admin · {}", self.page.title())
    }

    fn nav(&self) -> Vec<String> {
        Page::ALL.iter().map(|p| p.title().to_string()).collect()
    }

    fn selected(&self) -> usize {
        Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0)
    }

    fn select(&mut self, index: usize, _ctx: &mut Ctx) {
        if let Some(p) = Page::ALL.get(index) {
            self.page = *p;
        }
    }

    fn started(&mut self, waker: Waker) {
        self.maint.set_waker(waker);
    }

    fn wake(&mut self, _ctx: &mut Ctx) {
        self.maint.wake();
    }

    fn content(&self) -> Vec<Node> {
        let mut v = vec![Node::Title(self.page.title().to_string())];
        if let Some(m) = &self.message {
            v.push(Node::Banner(BannerKind::Warn, m.clone()));
        }
        match self.page {
            Page::Maintenance => v.extend(self.maint.nodes()),
            _ => {
                v.push(Node::Banner(
                    BannerKind::Info,
                    "This window runs with administrator rights. It changes nothing until you click a button here."
                        .into(),
                ));
                v.push(Node::Muted(
                    "The tools for this page arrive in a later step of the plan (docs/PLAN.md).".into(),
                ));
            }
        }
        v
    }

    fn action(&mut self, id: u32, ctx: &mut Ctx) {
        self.message = None;
        if self.page == Page::Maintenance {
            self.maint.action(id, ctx);
        }
    }

    fn forwarded(&mut self, data: &str, _ctx: &mut Ctx) {
        match Page::parse(data) {
            Some(p) => {
                log::info(&format!("admin: switched to forwarded page {}", p.id()));
                self.page = p;
            }
            None => log::warn(&format!(
                "admin: refused forwarded page id {:?}",
                data.chars().take(64).collect::<String>()
            )),
        }
    }

    fn can_close(&mut self, _ctx: &mut Ctx) -> bool {
        if self.maint.is_running() {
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
}

impl AutoUi {
    pub fn new() -> Self {
        Self {
            maint: maint::Page::new(maint::load_config(), true),
            done: false,
        }
    }
}

impl App for AutoUi {
    fn title(&self) -> String {
        if self.done {
            "AppHub · What changed".into()
        } else {
            "AppHub · Maintenance running".into()
        }
    }

    fn started(&mut self, waker: Waker) {
        self.maint.set_waker(waker);
        self.maint.start(Kind::Auto, false);
    }

    fn wake(&mut self, ctx: &mut Ctx) {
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
