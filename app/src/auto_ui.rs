//! The sign-in auto-run window (`--auto`, elevated, shown without taking focus): runs the due steps through the same
//! runner as the admin helper, shows the rows live and then "What changed"; flashes its taskbar button once when done.
//! It also publishes the run state, so a main window opened meanwhile follows the same run (ADR 0011).

use crate::admin_action::publish_state;
use apphub_core::log;
use apphub_engine::Cancel;
use apphub_maintenance::page::{ACT_RESTART, ACT_STOP, idle_rows, run_nodes, until_text};
use apphub_maintenance::run_state::{Kind, RunState};
use apphub_maintenance::{runner, settings};
use apphub_ui::{App, BannerKind, Ctx, Node, RowState, Waker};
use apphub_win::instance::{self, Claim};
use apphub_win::power;
use std::sync::mpsc::{Receiver, channel};

enum Msg {
    State(Box<RunState>),
    /// The run could not start (nothing due after all, or a manual run is going).
    NotStarted(String),
}

pub struct AutoUi {
    state: Option<RunState>,
    rx: Option<Receiver<Msg>>,
    cancel: Cancel,
    /// Signed in with nothing due: the window only says so (and when the next run is); it never starts a run.
    nothing_due: bool,
    message: Option<(BannerKind, String)>,
    flashed: bool,
}

impl AutoUi {
    pub fn new(nothing_due: bool) -> Self {
        Self {
            state: None,
            rx: None,
            cancel: Cancel::default(),
            nothing_due,
            message: None,
            flashed: false,
        }
    }

    fn running(&self) -> bool {
        self.rx.is_some() && self.state.as_ref().is_none_or(|s| s.running)
    }
}

impl App for AutoUi {
    fn title(&self) -> String {
        if self.nothing_due {
            "App Hub · Nothing due".into()
        } else if self.running() {
            "App Hub · Maintenance running".into()
        } else {
            "App Hub · What changed".into()
        }
    }

    fn started(&mut self, waker: Waker) {
        if self.nothing_due {
            waker.wake(); // flash once from `wake`, which has the window context
            return;
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let cancel = self.cancel.clone();
        std::thread::spawn(move || {
            // One run at a time, shared with runs started from the main window.
            let guard = instance::claim_admin("Run");
            if matches!(guard, Ok(Claim::First(_))) {
                // A stale stop request never stops this run (see admin_action::run_maintenance).
                let _ = std::fs::remove_file(apphub_maintenance::runner::stop_file());
            }
            let _guard = match guard {
                Ok(Claim::First(g)) => Some(g),
                Ok(Claim::AlreadyRunning) => {
                    log::info("auto: a maintenance run is already going");
                    let _ = tx.send(Msg::NotStarted(
                        "A maintenance run started from App Hub is already in progress. It continues there.".into(),
                    ));
                    waker.wake();
                    return;
                }
                Err(e) => {
                    log::warn(&format!("auto: single instance unavailable ({e}); running anyway"));
                    None
                }
            };
            let _com = apphub_win::tasks::Com::init_mta();
            let r = runner::run(Kind::Auto, false, cancel, &mut |st: &RunState| {
                publish_state(st);
                let _ = tx.send(Msg::State(Box::new(st.clone())));
                waker.wake();
            });
            if let Err(e) = r {
                let _ = tx.send(Msg::NotStarted(e));
                waker.wake();
            }
        });
    }

    fn wake(&mut self, ctx: &mut Ctx) {
        if self.nothing_due {
            if !self.flashed {
                self.flashed = true;
                ctx.flash();
            }
            return;
        }
        let msgs: Vec<Msg> = self.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for m in msgs {
            match m {
                Msg::State(s) => self.state = Some(*s),
                Msg::NotStarted(t) => {
                    self.message = Some((BannerKind::Info, t));
                    self.rx = None;
                }
            }
        }
        let done = self.state.as_ref().is_some_and(|s| !s.running) || (self.rx.is_none() && self.message.is_some());
        if done && !self.flashed {
            self.flashed = true;
            ctx.flash();
        }
    }

    fn content(&self) -> Vec<Node> {
        let running = self.running();
        let mut v = vec![Node::Title(if running {
            "Maintenance after sign-in".into()
        } else {
            "What changed".into()
        })];
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        if self.nothing_due {
            let next = runner::next_due(&settings::load_config());
            v.push(Node::Text(match next {
                Some(t) => format!(
                    "Nothing is due at this sign-in. Next maintenance: {} (at the first sign-in after that).",
                    until_text(t, apphub_core::time::now_unix())
                ),
                None => "Nothing is due. Every step is turned off in Settings.".into(),
            }));
        }
        match &self.state {
            Some(s) => run_nodes(s, Some(true), &mut v),
            None => {
                v.push(Node::Header {
                    text: "Steps".into(),
                    dim: false,
                });
                for r in idle_rows(&settings::load_config()) {
                    v.push(Node::StepRow {
                        title: r.title,
                        state: RowState::Waiting,
                        detail: r.detail,
                        pct: None,
                    });
                }
            }
        }
        v
    }

    fn action(&mut self, id: u32, ctx: &mut Ctx) {
        match id {
            ACT_STOP => {
                log::info("auto: stop requested");
                self.cancel.cancel();
            }
            ACT_RESTART
                if !self.running()
                    && ctx.confirm(
                        "Restart now?",
                        "Save your work in any open apps first.\n\nRestart your PC now?",
                    ) =>
            {
                log::info("maintenance: restart requested by the user");
                if let Err(e) = power::restart_now() {
                    self.message = Some((BannerKind::Error, format!("Couldn't restart ({e}).")));
                }
            }
            _ => {}
        }
    }

    fn can_close(&mut self, _ctx: &mut Ctx) -> bool {
        if self.running() {
            self.message = Some((
                BannerKind::Info,
                "Maintenance is running. Closing now could interrupt installs. Select Stop and wait, or let it finish."
                    .into(),
            ));
            return false;
        }
        true
    }
}
