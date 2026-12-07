//! Home dashboard (docs/PLAN.md C5.0): cheap reads only. Last maintenance run (history), restart needed (+ Restart
//! now), drives (free space now, health from the last run), pending updates and blocks (cached by the Updates page,
//! with their age; no winget or Windows Update call here), auto-run state and how many steps are due.
#![forbid(unsafe_code)]

use apphub_core::layout::{TASK_AUTO, data_dir, user_dir};
use apphub_core::time::{iso_utc, now_unix};
use apphub_engine::history;
use apphub_ui::{BannerKind, Ctx, Node};
use apphub_win::{power, system, tasks};

pub const GO_UPDATES: u32 = 900;
pub const GO_MAINTENANCE: u32 = 901;
const RESTART: u32 = 902;
const REFRESH: u32 = 903;

/// Cached counts written by the Updates page (user window) after each check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdatesCache {
    pub when: i64,
    pub apps: usize,
    pub windows: usize,
    pub blocks: usize,
}

fn cache_path() -> Option<std::path::PathBuf> {
    user_dir().map(|d| d.join("updates-cache.txt"))
}

/// Writes the cache (user window only: never from elevated code into the user's folder).
pub fn write_updates_cache(c: &UpdatesCache) {
    if let Some(p) = cache_path() {
        let _ = std::fs::create_dir_all(p.parent().unwrap_or(&p));
        let _ = std::fs::write(
            p,
            format!(
                "when={}\napps={}\nwindows={}\nblocks={}\n",
                c.when, c.apps, c.windows, c.blocks
            ),
        );
    }
}

pub fn parse_cache(text: &str) -> Option<UpdatesCache> {
    let mut c = UpdatesCache::default();
    for l in text.lines() {
        let (k, v) = l.split_once('=')?;
        let n: i64 = v.trim().parse().ok()?;
        match k.trim() {
            "when" => c.when = n,
            "apps" => c.apps = n.max(0) as usize,
            "windows" => c.windows = n.max(0) as usize,
            "blocks" => c.blocks = n.max(0) as usize,
            _ => {}
        }
    }
    (c.when > 0).then_some(c)
}

fn age(t: i64) -> String {
    let s = (now_unix() - t).max(0);
    match s {
        s if s < 120 => "just now".into(),
        s if s < 7200 => format!("{} ago", apphub_core::names::count((s / 60) as u64, "minute")),
        s if s < 172_800 => format!("{} ago", apphub_core::names::count((s / 3600) as u64, "hour")),
        s => format!("{} ago", apphub_core::names::count((s / 86_400) as u64, "day")),
    }
}

pub struct HomePage {
    message: Option<(BannerKind, String)>,
    /// Snapshot taken when the page is shown (cheap, but not every repaint).
    nodes: Vec<Node>,
}

impl HomePage {
    pub fn new() -> Self {
        Self {
            message: None,
            nodes: Vec::new(),
        }
    }

    /// Reads everything (registry, two small files, Task Scheduler state): call when the page is shown.
    pub fn refresh(&mut self) {
        let mut v = Vec::new();
        let item = |text: String, buttons: Vec<(u32, String, bool)>| Node::Item {
            text,
            muted: false,
            buttons,
        };
        v.push(Node::Button {
            id: REFRESH,
            label: "Refresh".into(),
            primary: false,
            enabled: true,
            icon: Some(apphub_ui::Icon::Refresh),
        });

        let reasons = power::pending_reasons();
        if !reasons.is_empty() {
            v.push(Node::Banner(
                BannerKind::Warn,
                format!("Restart needed: {}.", reasons.join("; ")),
            ));
            v.push(item(
                "Save your work first. App Hub never restarts by itself.".into(),
                vec![(RESTART, "Restart now".into(), true)],
            ));
        }

        v.push(Node::Header {
            text: "Maintenance".into(),
            dim: false,
        });
        let runs = history::load_recent(&data_dir().join("history"), 1);
        match runs.first() {
            Some(r) => {
                let changes = r.changes().len();
                let freed = r.freed_bytes();
                v.push(item(
                    format!(
                        "Last run {} ({}): {} · {}{}",
                        age(r.end_utc),
                        r.kind,
                        r.overall(),
                        apphub_core::names::count(changes as u64, "change"),
                        if freed > 0 {
                            format!(" · freed {}", apphub_maintenance::format_size(freed))
                        } else {
                            String::new()
                        }
                    ),
                    vec![(GO_MAINTENANCE, "Open Maintenance".into(), true)],
                ));
                if let Some(d) = r.steps.iter().find(|s| s.id == "drive_health") {
                    v.push(Node::Muted(format!("Drive health at that run: {}", d.result.summary)));
                }
            }
            None => v.push(item(
                "No maintenance run yet.".into(),
                vec![(GO_MAINTENANCE, "Open Maintenance".into(), true)],
            )),
        }
        let auto = tasks::on_mta(|| tasks::enabled(TASK_AUTO));
        let due = apphub_maintenance::runner::due_ids(&apphub_maintenance::settings::load_config()).len();
        v.push(Node::Text(match auto {
            Some(true) => format!(
                "Auto-run: on · {} due at the next sign-in.",
                apphub_core::names::count(due as u64, "step")
            ),
            Some(false) => format!("Auto-run: off · {} due.", apphub_core::names::count(due as u64, "step")),
            None => "Auto-run: not installed. Select Install or repair in Settings.".into(),
        }));

        v.push(Node::Header {
            text: "Drives".into(),
            dim: false,
        });
        for d in system::fixed_drives() {
            let pct = d.free * 100 / d.total.max(1);
            let text = format!(
                "{}: {} free of {} ({pct}%)",
                d.letter,
                apphub_maintenance::format_size(d.free),
                apphub_maintenance::format_size(d.total)
            );
            v.push(if pct < 10 {
                Node::Banner(BannerKind::Warn, text)
            } else {
                Node::Text(text)
            });
        }

        v.push(Node::Header {
            text: "Updates".into(),
            dim: false,
        });
        let cache = cache_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| parse_cache(&t));
        v.push(item(
            match cache {
                Some(c) => format!(
                    "{}, {}, {} · checked {} ({})",
                    apphub_core::names::count(c.apps as u64, "app update"),
                    apphub_core::names::count(c.windows as u64, "Windows update"),
                    apphub_core::names::count(c.blocks as u64, "block"),
                    age(c.when),
                    iso_utc(c.when)
                ),
                None => "Not checked yet.".into(),
            },
            vec![(GO_UPDATES, "Open Updates".into(), true)],
        ));
        self.nodes = v;
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        v.extend(self.nodes.iter().cloned());
        v
    }

    /// Handles the page's own actions; navigation ids (`GO_*`) are left to the window.
    pub fn action(&mut self, id: u32, ctx: &mut Ctx) -> bool {
        match id {
            REFRESH => self.refresh(),
            RESTART => {
                if ctx.confirm(
                    "Restart now?",
                    "Save your work in any open apps first.\n\nRestart your PC now?",
                ) {
                    apphub_core::log::info("home: restart requested by the user");
                    if let Err(e) = power::restart_now() {
                        self.message = Some((BannerKind::Error, format!("Couldn't restart ({e}).")));
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

impl Default for HomePage {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_round_trip_and_garbage() {
        let c = UpdatesCache {
            when: 1_796_601_600,
            apps: 2,
            windows: 1,
            blocks: 10,
        };
        let text = format!(
            "when={}\napps={}\nwindows={}\nblocks={}\n",
            c.when, c.apps, c.windows, c.blocks
        );
        assert_eq!(parse_cache(&text), Some(c));
        assert_eq!(parse_cache("garbage"), None);
        assert_eq!(parse_cache("apps=1"), None, "no time: not trusted");
    }
}
