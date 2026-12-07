//! Self-update (ADR 0008): manual check against GitHub Releases, Ed25519-signed manifest, verified swap with
//! rollback. The user window only shows the check; every change happens in the admin window, which checks again
//! itself (it never trusts what the user window found).
#![forbid(unsafe_code)]

pub mod manifest;
pub mod release;
pub mod swap;
pub mod version;

use apphub_core::{layout, log};
use apphub_ui::{BannerKind, Ctx, Node, Waker};
use apphub_win::{dialog, instance, reg};
use release::Release;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use version::Version;

/// Release signing public key (Ed25519, hex). The private half lives only in GitHub Actions secrets and the owner's
/// offline copy (ADR 0008). A new key ships in a release signed with the old one.
pub const PUBLIC_KEY_HEX: &str = "3785d4eb9ce84a639a679e9bbc7fc2bd9b05a2b41edf5963048a5fa14a066103";

pub const ACT_CHECK: u32 = 9001;
/// In the user window the main window handles this id (opens the admin page); in the admin window it updates.
pub const ACT_UPDATE: u32 = 9002;
const ACT_FROM_FILE: u32 = 9003;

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
    Done(Result<String, String>),
}

pub struct UpdatePage {
    admin: bool,
    waker: Option<Waker>,
    rx: Option<Receiver<Msg>>,
    busy: Option<&'static str>,
    found: Option<Result<Option<Release>, String>>,
    message: Option<(BannerKind, String)>,
}

impl UpdatePage {
    pub fn new(admin: bool) -> Self {
        Self {
            admin,
            waker: None,
            rx: None,
            busy: None,
            found: None,
            message: None,
        }
    }

    pub fn set_waker(&mut self, w: Waker) {
        self.waker = Some(w);
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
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
        let Some(m) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return;
        };
        self.rx = None;
        self.busy = None;
        match m {
            Msg::Checked(r) => self.found = Some(r),
            Msg::Done(Ok(s)) => {
                self.found = None;
                self.message = Some((BannerKind::Info, s));
            }
            Msg::Done(Err(e)) => self.message = Some((BannerKind::Error, e)),
        }
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if self.admin {
            v.push(Node::Text(format!("Installed version {}", apphub_core::VERSION)));
        }
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        if let Some(b) = self.busy {
            v.push(Node::Muted(b.into()));
        }
        let idle = self.busy.is_none();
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
                    label: if self.admin {
                        format!("Update now to {}", r.version)
                    } else {
                        "Update now (admin window)".into()
                    },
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
        if self.admin {
            v.push(Node::Button {
                id: ACT_FROM_FILE,
                label: "Update from folder...".into(),
                primary: false,
                enabled: idle,
                icon: Some(apphub_ui::Icon::FolderOpen),
            });
            v.push(Node::Muted(
                "Update from folder: a folder with AppHub.exe, AppHub.manifest.json and AppHub.manifest.sig from an \
                 AppHub release. The same signature and version checks apply."
                    .into(),
            ));
        }
        v
    }

    /// Returns `true` when the id belonged to this page.
    pub fn action(&mut self, id: u32, ctx: &mut Ctx) -> bool {
        match id {
            ACT_CHECK => self.check(),
            ACT_UPDATE if self.admin => {
                let Some(r) = self.found().cloned() else { return true };
                if self.busy.is_none()
                    && ctx.confirm(
                        "Update App Hub?",
                        &format!(
                            "Update App Hub from {} to {}?\n\nThe new version is downloaded, its signature and contents \
                             are checked, then it replaces the installed one. Other App Hub windows keep running the \
                             old version until you open them again.",
                            apphub_core::VERSION,
                            r.version
                        ),
                    )
                {
                    log::info(&format!("selfupdate: update to {} confirmed", r.tag));
                    self.message = None;
                    self.run("Downloading and checking the new version...", move || {
                        Msg::Done(release::download(&r).and_then(|f| install(&f, Some(&r.tag))))
                    });
                }
            }
            ACT_FROM_FILE if self.admin => {
                if self.busy.is_some() {
                    return true;
                }
                let Some(dir) = dialog::pick_folder(ctx.hwnd(), "Folder with the App Hub release files") else {
                    return true;
                };
                match read_folder(&dir) {
                    Err(e) => self.message = Some((BannerKind::Error, e)),
                    Ok(f) => {
                        let version = manifest::check_signature(&f.manifest, &f.sig, &public_key())
                            .and_then(|_| manifest::parse(&f.manifest))
                            .map(|m| m.version.to_string());
                        match version {
                            Err(e) => self.message = Some((BannerKind::Error, format!("Not installed: {e}."))),
                            Ok(ver) => {
                                if ctx.confirm(
                                    "Update App Hub?",
                                    &format!(
                                        "Update App Hub from {} to {ver} from this folder?",
                                        apphub_core::VERSION
                                    ),
                                ) {
                                    log::info(&format!("selfupdate: update from folder to {ver} confirmed"));
                                    self.message = None;
                                    self.run("Checking and installing...", move || Msg::Done(install(&f, None)));
                                }
                            }
                        }
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

/// Reads the three files from a folder into memory (size-capped) so the bytes checked are the bytes installed.
fn read_folder(dir: &Path) -> Result<release::Files, String> {
    let read = |name: &str, max: usize| -> Result<Vec<u8>, String> {
        let p = dir.join(name);
        let len = std::fs::metadata(&p)
            .map_err(|_| format!("{name} is missing in that folder."))?
            .len();
        if len > max as u64 {
            return Err(format!("{name} is larger than expected."));
        }
        std::fs::read(&p).map_err(|e| format!("Could not read {name} ({e})."))
    };
    Ok(release::Files {
        manifest: read(release::MANIFEST, manifest::MAX_MANIFEST)?,
        sig: read(release::SIG, manifest::MAX_SIG)?,
        exe: read(release::EXE, manifest::MAX_EXE)?,
    })
}

/// Verifies and installs (elevated, admin window only).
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
    if instance::admin_running("Auto") {
        return Err("The auto-run is working: update again when it has finished.".into());
    }
    log::info(&format!("selfupdate: verified {} ({} bytes)", m.version, m.size));
    swap::swap(&layout::install_dir(), layout::EXE_NAME, &f.exe, start_check).map_err(|e| {
        log::error(&format!("selfupdate: {e}"));
        e
    })?;
    log::info(&format!("selfupdate: now at {}", m.version));
    Ok(format!(
        "Updated to {}. Close App Hub windows and open App Hub again to use it.",
        m.version
    ))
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
