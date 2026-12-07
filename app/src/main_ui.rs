//! The normal-rights window: navigation over the modules. Admin pages open the elevated window (ADR 0007).

use apphub_core::admin::{self, OpenError, Opened};
use apphub_core::layout;
use apphub_core::mode::Page;
use apphub_ui::{App, BannerKind, Ctx, Node};
use apphub_win::{process, token};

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
const ACT_OPEN_ADMIN: u32 = 1;
const ACT_REPAIR: u32 = 2;

pub struct MainUi {
    selected: usize,
    message: Option<(BannerKind, String)>,
}

impl MainUi {
    pub fn new() -> Self {
        Self {
            selected: 0,
            message: None,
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
}

fn coming(step: &str) -> Node {
    Node::Muted(format!("This page arrives in {step} of the plan (docs/PLAN.md)."))
}

impl App for MainUi {
    fn title(&self) -> String {
        format!("AppHub · {}", NAV[self.selected])
    }

    fn nav(&self) -> Vec<String> {
        NAV.iter().map(|s| s.to_string()).collect()
    }

    fn selected(&self) -> usize {
        self.selected
    }

    fn select(&mut self, index: usize, _ctx: &mut Ctx) {
        if index < NAV.len() {
            self.selected = index;
            self.message = None;
        }
    }

    fn content(&self) -> Vec<Node> {
        let mut v = vec![Node::Title(NAV[self.selected].to_string())];
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        if let Some(page) = self.admin_page() {
            v.push(Node::Text(format!(
                "{} changes need administrator rights. They happen in a separate admin window, which opens without a \
                 prompt and changes nothing until you click inside it.",
                page.title()
            )));
            v.push(Node::Button {
                id: ACT_OPEN_ADMIN,
                label: format!("Open {} (admin)", page.title()),
                primary: true,
                enabled: true,
            });
            v.push(coming(match page {
                Page::Maintenance => "Steps 6-7",
                Page::Updates => "Step 8",
                Page::Apps => "Step 9",
                Page::Startup => "Step 10",
            }));
            return v;
        }
        match self.selected {
            0 => v.push(coming("Step 10")),
            1 => v.push(coming("Step 3")),
            6 => v.push(coming("Step 10")),
            7 => {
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
                v.push(Node::Gap(8));
                v.push(Node::Button {
                    id: ACT_REPAIR,
                    label: "Install / repair…".into(),
                    primary: false,
                    enabled: true,
                });
            }
            _ => {}
        }
        v
    }

    fn action(&mut self, id: u32, _ctx: &mut Ctx) {
        match id {
            ACT_OPEN_ADMIN => {
                let Some(page) = self.admin_page() else { return };
                self.message = Some(match admin::open(page) {
                    Ok(Opened::Task) => (BannerKind::Ok, format!("{} admin window requested.", page.title())),
                    Ok(Opened::Prompt) => (
                        BannerKind::Info,
                        "Admin window requested through a Windows prompt.".into(),
                    ),
                    Err(OpenError::Cancelled) => (BannerKind::Info, "Cancelled at the Windows prompt.".into()),
                    Err(OpenError::NotInstalled) => (
                        BannerKind::Warn,
                        "AppHub is not installed yet. Use Settings > Install / repair first.".into(),
                    ),
                    Err(OpenError::Failed(e)) => (BannerKind::Error, format!("Could not open the admin window: {e}")),
                });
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
            _ => {}
        }
    }
}
