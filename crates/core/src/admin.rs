//! Admin actions from the normal window (ADR 0011, built on ADR 0007): the user window starts the "AppHub Admin" task
//! with one action token and no prompt (a normal UAC prompt when Administrator Protection is on or the task fails).
//! The elevated helper answers through files in `%ProgramData%\AppHub\run` (admins write, users read) and wakes the
//! window; the window also polls while it waits.

use crate::action::{Action, Request};
use crate::layout::{TASK_ADMIN, installed_exe, run_dir};
use crate::log;
use apphub_win::{process, tasks, token};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// How the action was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// Through the task: no prompt.
    Task,
    /// Through UAC (Administrator Protection on, or task unavailable).
    Prompt,
}

/// Why the action could not be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// The user said No at the UAC prompt.
    Cancelled,
    /// App Hub is not installed in Program Files (admin actions only ever run the installed copy).
    NotInstalled,
    Failed(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Cancelled => write!(f, "cancelled at the Windows prompt"),
            OpenError::NotInstalled => write!(f, "App Hub is not installed (use Settings > Install / repair)"),
            OpenError::Failed(e) => write!(f, "could not start the admin task: {e}"),
        }
    }
}

/// A fresh request id (not a secret: results are readable by every user; it only pairs answers with questions).
fn new_id() -> u64 {
    // Random (system RNG): another program must not guess a pending id and answer for it. Time/pid/counter only as a
    // fallback if the RNG ever fails.
    let mut b = [0u8; 8];
    if apphub_win::random::fill(&mut b) {
        return u64::from_le_bytes(b).max(1);
    }
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    (t ^ (std::process::id() as u64).rotate_left(40) ^ n.rotate_left(20)).max(1)
}

/// Starts one admin action. Returns its request id (the result arrives in `result_path(id)`).
pub fn request(action: Action) -> Result<u64, OpenError> {
    let exe = installed_exe();
    if !exe.exists() {
        return Err(OpenError::NotInstalled);
    }
    let req = Request { action, id: new_id() };
    let token = req.to_token();
    if !token::admin_protection_on() {
        match tasks::on_mta(|| tasks::run(TASK_ADMIN, &token)) {
            Ok(()) => {
                log::info(&format!("admin: task started for {token}"));
                return Ok(req.id);
            }
            Err(e) => log::warn(&format!("admin: task start failed ({e}); falling back to a UAC prompt")),
        }
    } else {
        log::info("admin: Administrator Protection is on; using a UAC prompt");
    }
    match process::start_elevated(&exe, &["--admin", &token]) {
        Ok(()) => Ok(req.id),
        Err(e) if e.0 == 1223 => Err(OpenError::Cancelled),
        Err(e) => Err(OpenError::Failed(e.to_string())),
    }
}

/// For requests the user didn't click and that repeat every few seconds (the sensors lease, ADR 0013): through the
/// task only, never a UAC prompt (a failed task would otherwise prompt every 20 s), and no success log line.
/// `Failed` carries a short reason for the page.
pub fn request_background(action: Action) -> Result<u64, OpenError> {
    if !installed_exe().exists() {
        return Err(OpenError::NotInstalled);
    }
    if token::admin_protection_on() {
        return Err(OpenError::Failed("Administrator Protection is on".into()));
    }
    let req = Request { action, id: new_id() };
    let token = req.to_token();
    match tasks::on_mta(|| tasks::run(TASK_ADMIN, &token)) {
        Ok(()) => Ok(req.id),
        Err(e) => {
            log::warn(&format!("admin: background task start failed ({e})"));
            Err(OpenError::Failed("the admin task isn't available".into()))
        }
    }
}

/// Result file of request `id`.
pub fn result_path(id: u64) -> PathBuf {
    run_dir().join(format!("result-{id:016x}"))
}

/// Answer of a one-shot admin action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The helper started and is working on it.
    Running,
    Ok(String),
    Error(String),
}

impl Outcome {
    pub fn render(&self) -> String {
        let one_line = |s: &str| s.replace(['\r', '\n', '\t'], " ");
        match self {
            Outcome::Running => "running\n".into(),
            Outcome::Ok(t) => format!("ok\t{}\n", one_line(t)),
            Outcome::Error(t) => format!("error\t{}\n", one_line(t)),
        }
    }

    pub fn parse(text: &str) -> Option<Outcome> {
        let line = text.lines().next()?;
        let (kind, rest) = line.split_once('\t').unwrap_or((line, ""));
        let rest: String = rest.chars().take(500).collect();
        match kind {
            "running" => Some(Outcome::Running),
            "ok" => Some(Outcome::Ok(rest)),
            "error" => Some(Outcome::Error(rest)),
            _ => None,
        }
    }
}

/// Reads the answer to request `id` (None: nothing yet).
pub fn read_result(id: u64) -> Option<Outcome> {
    std::fs::read(result_path(id))
        .ok()
        .and_then(|b| Outcome::parse(&String::from_utf8_lossy(&b)))
}

/// Seconds a request may stay without any answer before the window reports that the task did not start.
pub fn start_timeout_secs(action: &Action) -> u64 {
    match action {
        Action::Hide(_) | Action::Unhide(_) | Action::SelfUpdate(_) => 300,
        // Right at sign-in Task Scheduler and Defender are busy.
        Action::RunAuto => 180,
        // Task Scheduler can take a while at sign-in or on a busy PC.
        _ => 60,
    }
}

/// A request the window is waiting for.
#[derive(Debug)]
pub struct Pending {
    pub id: u64,
    /// What the window shows while waiting ("Hiding update...").
    pub label: String,
    started: std::time::Instant,
    start_timeout: std::time::Duration,
}

/// Where a pending request stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    /// No answer yet (the helper may still be starting).
    Waiting,
    /// The helper is working on it.
    Running,
    Done(Result<String, String>),
}

/// Longest a started action may report "running" before the window gives up (a helper that died says nothing).
const RUNNING_LIMIT_SECS: u64 = 15 * 60;

impl Pending {
    /// Starts `action`; `label` is shown while it runs.
    pub fn start(action: Action, label: impl Into<String>) -> Result<Pending, OpenError> {
        let start_timeout = std::time::Duration::from_secs(start_timeout_secs(&action));
        let id = request(action)?;
        Ok(Pending {
            id,
            label: label.into(),
            started: std::time::Instant::now(),
            start_timeout,
        })
    }

    /// Reads the answer (cheap: one small file).
    pub fn poll(&self) -> Poll {
        let p = self.poll_inner();
        if let Poll::Done(r) = &p {
            match r {
                Ok(t) => crate::log::info(&format!("admin: {}: {t}", self.label)),
                Err(e) => crate::log::warn(&format!("admin: {}: {e}", self.label)),
            }
        }
        p
    }

    fn poll_inner(&self) -> Poll {
        let waited = self.started.elapsed();
        match read_result(self.id) {
            Some(Outcome::Ok(t)) => Poll::Done(Ok(t)),
            Some(Outcome::Error(t)) => Poll::Done(Err(t)),
            Some(Outcome::Running) if waited.as_secs() > RUNNING_LIMIT_SECS => Poll::Done(Err(
                "The admin task stopped answering. Try again, or restart your PC.".into(),
            )),
            Some(Outcome::Running) => Poll::Running,
            None if waited > self.start_timeout => Poll::Done(Err(
                "The admin task didn't start. Try again, or select Install or repair in Settings > General.".into(),
            )),
            None => Poll::Waiting,
        }
    }
}

/// Wakes the window every second while it waits for an admin answer or follows a run (the helper's own wake-up can
/// be lost, e.g. under Administrator Protection or when the window opened mid-run). Stops when dropped.
#[derive(Debug)]
pub struct Ticker(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Ticker {
    pub fn start(wake: impl Fn() + Send + 'static) -> Ticker {
        let alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let a = alive.clone();
        std::thread::spawn(move || {
            while a.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if a.load(Ordering::Relaxed) {
                    wake();
                }
            }
        });
        Ticker(alive)
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_round_trip_and_one_line() {
        for o in [
            Outcome::Running,
            Outcome::Ok("done".into()),
            Outcome::Error("bad\nthing\twith tabs".into()),
        ] {
            let back = Outcome::parse(&o.render()).unwrap();
            match (&o, &back) {
                (Outcome::Error(_), Outcome::Error(t)) => assert_eq!(t, "bad thing with tabs"),
                _ => assert_eq!(o, back),
            }
        }
        assert_eq!(Outcome::parse("garbage"), None);
        assert_eq!(Outcome::parse(""), None);
    }

    #[test]
    fn ids_differ() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        assert_ne!(a, 0);
    }
}
