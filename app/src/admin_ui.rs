//! The elevated admin window. It only shows pages; every change will need a click here (ADR 0007).

use apphub_core::log;
use apphub_core::mode::Page;
use apphub_ui::{App, BannerKind, Ctx, Node};

pub struct AdminUi {
    page: Page,
}

impl AdminUi {
    pub fn new(page: Page) -> Self {
        Self { page }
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

    fn content(&self) -> Vec<Node> {
        vec![
            Node::Title(self.page.title().to_string()),
            Node::Banner(
                BannerKind::Info,
                "This window runs with administrator rights. It changes nothing until you click a button here.".into(),
            ),
            Node::Muted("The tools for this page arrive in a later step of the plan (docs/PLAN.md).".into()),
        ]
    }

    fn action(&mut self, _id: u32, _ctx: &mut Ctx) {}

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
}
