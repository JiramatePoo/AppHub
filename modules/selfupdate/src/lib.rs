//! Self-update (ADR 0008): manual check against GitHub Releases, Ed25519-signed manifest, verified swap with
//! rollback. The user window checks and asks; the elevated admin helper (ADR 0011) checks GitHub again itself (it
//! never trusts what the user window found), downloads, verifies and swaps.
#![forbid(unsafe_code)]

pub mod manifest;
pub mod release;
pub mod swap;
pub mod version;

use apphub_core::action::Action;
use apphub_core::admin::{Pending, Poll, Ticker};
use apphub_core::{layout, log};
use apphub_ui::{BannerKind, Ctx, Node, Waker};
use apphub_win::reg;
use release::Release;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use version::Version;

/// Release signing public key (Ed25519, hex). The private half lives only in GitHub Actions secrets and the owner's
/// offline copy (ADR 0008). A new key ships in a release signed with the old one.
pub const PUBLIC_KEY_HEX: &str = "3785d4eb9ce84a639a679e9bbc7fc2bd9b05a2b41edf5963048a5fa14a066103";

pub const ACT_CHECK: u32 = 9001;
pub const ACT_UPDATE: u32 = 9002;
/// "Restart App Hub" after an update: the main window closes and the new version starts (see `restart_requested`).
pub const ACT_RESTART_APP: u32 = 9004;

pub fn public_key() -> [u8; 32] {
    manifest::unhex(PUBLIC_KEY_HEX)
        .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
        .unwrap_or([0; 32])
}

pub fn current() -> Version {
    Version::parse(apphub_core::VERSION).unwrap_or(Version {
        nums: [0, 0, 0],
        pre: None,
    })
}

fn windows_build() -> u32 {
    reg::get_string(
        reg::Root::LocalMachine,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "CurrentBuildNumber",
    )
    .and_then(|s| s.parse().ok())
    .unwrap_or(u32::MAX)
}

enum Msg {
    Checked(Result<Option<Release>, String>),
}

pub struct UpdatePage {
    waker: Option<Waker>,
    rx: Option<Receiver<Msg>>,
    busy: Option<&'static str>,
    found: Option<Result<Option<Release>, String>>,
    message: Option<(BannerKind, String)>,
    pending: Option<Pending>,
    ticker: Option<Ticker>,
    /// The new version is installed: offer to restart into it.
    updated: bool,
    restart: bool,
}

impl Default for UpdatePage {
    fn default() -> Self {
        Self::new()
    }
}

impl UpdatePage {
    pub fn new() -> Self {
        Self {
            waker: None,
            rx: None,
            busy: None,
            found: None,
            message: None,
            pending: None,
            ticker: None,
            updated: false,
            restart: false,
        }
    }

    /// The user pressed "Restart App Hub": the main window closes and starts the installed exe again.
    pub fn restart_requested(&self) -> bool {
        self.restart
    }

    pub fn set_waker(&mut self, w: Waker) {
        self.waker = Some(w);
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some() || self.pending.is_some()
    }

    /// The release the last check found, if newer than this version.
    pub fn found(&self) -> Option<&Release> {
        match &self.found {
            Some(Ok(Some(r))) => Some(r),
            _ => None,
        }
    }

    fn run(&mut self, label: &'static str, job: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, rx) = channel();
        let w = self.waker;
        std::thread::spawn(move || {
            let _ = tx.send(job());
            if let Some(w) = w {
                w.wake();
            }
        });
        self.rx = Some(rx);
        self.busy = Some(label);
    }

    pub fn check(&mut self) {
        if self.busy.is_none() {
            self.message = None;
            self.run("Checking GitHub for a newer version...", || {
                let cur = current();
                Msg::Checked(release::latest(&cur).map(|r| r.filter(|r| r.version > cur)))
            });
        }
    }

    pub fn wake(&mut self) {
        if let Some(Poll::Done(r)) = self.pending.as_ref().map(Pending::poll) {
            self.pending = None;
            self.ticker = None;
            match r {
                Ok(t) => {
                    self.found = None;
                    self.updated = true;
                    self.message = Some((BannerKind::Ok, t));
                }
                Err(e) => self.message = Some((BannerKind::Error, e)),
            }
        }
        let Some(m) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.rx = None;
        self.busy = None;
        let Msg::Checked(r) = m;
        self.found = Some(r);
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        if let Some(b) = self.busy {
            v.push(Node::Muted(b.into()));
        }
        if let Some(p) = &self.pending {
            v.push(Node::Muted(format!("{}...", p.label)));
        }
        if self.updated {
            v.push(Node::Button {
                id: ACT_RESTART_APP,
                label: "Restart App Hub".into(),
                primary: true,
                enabled: true,
                icon: Some(apphub_ui::Icon::Refresh),
            });
        }
        let idle = self.busy.is_none() && self.pending.is_none();
        match &self.found {
            None => {}
            Some(Err(e)) => v.push(Node::Banner(BannerKind::Warn, e.clone())),
            Some(Ok(None)) => v.push(Node::Text("App Hub is up to date.".into())),
            Some(Ok(Some(r))) => {
                v.push(Node::Text(format!("Version {} is available.", r.version)));
                if !r.notes.trim().is_empty() {
                    v.push(Node::Muted(r.notes.trim().into()));
                }
                v.push(Node::Button {
                    id: ACT_UPDATE,
                    label: format!("Update now to {}", r.version),
                    primary: true,
                    enabled: idle,
                    icon: Some(apphub_ui::Icon::Download),
                });
            }
        }
        v.push(Node::Button {
            id: ACT_CHECK,
            label: "Check for updates".into(),
            primary: false,
            enabled: idle,
            icon: Some(apphub_ui::Icon::Refresh),
        });
        v
    }

    /// Returns `true` when the id belonged to this page.
    pub fn action(&mut self, id: u32, ctx: &mut Ctx) -> bool {
        match id {
            ACT_CHECK => self.check(),
            ACT_RESTART_APP => self.restart = true,
            ACT_UPDATE => {
                let Some(r) = self.found().cloned() else { return true };
                if self.busy.is_none()
                    && self.pending.is_none()
                    && ctx.confirm(
                        "Update App Hub?",
                        &format!(
                            "Update App Hub from {} to {}?\n\nThe new version is downloaded, its signature and contents \
                             are checked, then it replaces the installed one. Restart App Hub afterwards to use it.",
                            apphub_core::VERSION,
                            r.version
                        ),
                    )
                {
                    log::info(&format!("selfupdate: update to {} requested", r.tag));
                    self.message = None;
                    match Pending::start(Action::SelfUpdate(r.tag.clone()), format!("Updating to {}", r.version)) {
                        Ok(p) => {
                            self.pending = Some(p);
                            if let Some(w) = self.waker {
                                self.ticker = Some(Ticker::start(move || w.wake()));
                            }
                        }
                        Err(e) => self.message = Some((BannerKind::Error, e.to_string())),
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

/// Elevated (admin helper): installs release `tag`. Checks GitHub itself; the tag must be the newest release and
/// newer than this version, then download, verify, swap.
pub fn admin_update(tag: &str) -> Result<String, String> {
    let cur = current();
    let r = release::latest(&cur)?
        .filter(|r| r.version > cur)
        .ok_or_else(|| "No newer App Hub release was found.".to_string())?;
    if r.tag != tag {
        return Err(format!("The newest release is {}, not {tag}: check again.", r.tag));
    }
    log::info(&format!("selfupdate: installing {}", r.tag));
    release::download(&r).and_then(|f| install(&f, Some(&r.tag)))
}

/// Verifies and installs (elevated admin helper only).
fn install(f: &release::Files, tag: Option<&str>) -> Result<String, String> {
    let m = manifest::verify(
        &f.manifest,
        &f.sig,
        &f.exe,
        &public_key(),
        tag,
        &current(),
        windows_build(),
    )
    .map_err(|e| {
        log::warn(&format!("selfupdate: refused: {e}"));
        format!("Not installed: {e}.")
    })?;
    if apphub_core::install::maintenance_running() {
        return Err("Maintenance is running: update again when it has finished.".into());
    }
    log::info(&format!("selfupdate: verified {} ({} bytes)", m.version, m.size));
    swap::swap(&layout::install_dir(), layout::EXE_NAME, &f.exe, start_check).map_err(|e| {
        log::error(&format!("selfupdate: {e}"));
        e
    })?;
    log::info(&format!("selfupdate: now at {}", m.version));
    Ok(format!("Updated to {}. Restart App Hub to use it.", m.version))
}

/// Runs `AppHub.exe --post-update` (re-registers tasks and the uninstall entry) and waits up to 2 minutes.
fn start_check(exe: &Path) -> Result<(), String> {
    let mut child = std::process::Command::new(exe)
        .arg("--post-update")
        .spawn()
        .map_err(|e| format!("could not start: {e}"))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(format!("exit code {}", s.code().unwrap_or(-1))),
            Ok(None) if start.elapsed() > Duration::from_secs(120) => {
                let _ = child.kill();
                return Err("no answer within 2 minutes".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(e.to_string()),
        }
    }
}
