//! Step engine (docs/PLAN.md C4.2). A step declares what it touches (`locks`) and what must finish first (`after`);
//! the engine runs every step on its own thread as soon as both allow it. This replaces the old script's fixed three
//! phases with the same result: Windows Update and DISM never together (CbsServicing), Store and winget never together
//! (AppPackages), Delivery Optimization cleanup never during a Windows Update download, Defender scan after the
//! signature update.
//!
//! Release builds use `panic = "abort"`: a panicking step ends the process, so steps must return `StepResult::failed`
//! instead of panicking. (Debug builds and tests catch the panic and report the step as failed.)
#![forbid(unsafe_code)]

pub mod due;
pub mod history;
mod run;

pub use run::{Engine, Event, Handle, PlanError};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

/// Shared resources two steps must not use at the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lock {
    /// Component servicing: Windows Update installs, DISM.
    CbsServicing,
    /// App package installs: winget, Microsoft Store.
    AppPackages,
    /// Windows Installer runs one MSI at a time.
    MsiInstall,
    /// Delivery Optimization cache (Windows Update downloads use it).
    DeliveryOptCache,
    Audio,
    /// Defender engine (signature update, scan).
    Defender,
}

/// What a step needs to be able to run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Needs {
    pub admin: bool,
    pub network: bool,
}

/// Why a step did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    NotDue,
    Offline,
    Metered,
    /// The step itself decided (e.g. "System Protection is off").
    NotApplicable(String),
}

impl std::fmt::Display for Skip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Skip::NotDue => write!(f, "not due"),
            Skip::Offline => write!(f, "offline"),
            Skip::Metered => write!(f, "metered connection"),
            Skip::NotApplicable(r) => write!(f, "{r}"),
        }
    }
}

/// Final state of a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Failed,
    Skipped(Skip),
    Cancelled,
}

impl Status {
    pub fn word(&self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Failed => "failed",
            Status::Skipped(_) => "skipped",
            Status::Cancelled => "cancelled",
        }
    }
}

/// What a step reports. `changes` feed the "What changed" summary; `restart` names why a restart is needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepResult {
    pub status: Status,
    pub summary: String,
    pub changes: Vec<String>,
    pub restart: Option<String>,
    pub freed_bytes: u64,
}

impl StepResult {
    pub fn ok(summary: impl Into<String>) -> Self {
        Self {
            status: Status::Ok,
            summary: summary.into(),
            changes: Vec::new(),
            restart: None,
            freed_bytes: 0,
        }
    }
    pub fn warn(summary: impl Into<String>) -> Self {
        Self {
            status: Status::Warn,
            ..Self::ok(summary)
        }
    }
    pub fn failed(summary: impl Into<String>) -> Self {
        Self {
            status: Status::Failed,
            ..Self::ok(summary)
        }
    }
    pub fn skipped(why: Skip) -> Self {
        let s = why.to_string();
        Self {
            status: Status::Skipped(why),
            ..Self::ok(s)
        }
    }
    pub fn cancelled() -> Self {
        Self {
            status: Status::Cancelled,
            ..Self::ok("cancelled")
        }
    }
    pub fn with_change(mut self, c: impl Into<String>) -> Self {
        self.changes.push(c.into());
        self
    }
    pub fn with_restart(mut self, why: impl Into<String>) -> Self {
        self.restart = Some(why.into());
        self
    }
    pub fn with_freed(mut self, bytes: u64) -> Self {
        self.freed_bytes = bytes;
        self
    }
}

/// Cooperative cancel flag shared by the engine and its steps.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Given to a running step.
#[derive(Debug, Clone)]
pub struct StepCtx {
    id: &'static str,
    tx: Sender<Event>,
    cancel: Cancel,
    dry_run: bool,
}

impl StepCtx {
    /// A context outside the engine (tools, single-step tests); events go to `tx`.
    pub fn detached(id: &'static str, tx: Sender<Event>, dry_run: bool) -> Self {
        Self {
            id,
            tx,
            cancel: Cancel::default(),
            dry_run,
        }
    }
    /// Reports progress; `pct = None` means unknown (indeterminate bar).
    pub fn progress(&self, pct: Option<u8>, text: impl Into<String>) {
        let _ = self.tx.send(Event::Progress {
            id: self.id,
            pct: pct.map(|p| p.min(100)),
            text: text.into(),
        });
    }
    /// Adds a line to the run log.
    pub fn log(&self, text: impl Into<String>) {
        let _ = self.tx.send(Event::Log {
            id: self.id,
            text: text.into(),
        });
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
    /// True in a dry run: report what would happen, change nothing.
    pub fn dry_run(&self) -> bool {
        self.dry_run
    }
    pub fn cancel_token(&self) -> &Cancel {
        &self.cancel
    }
}

/// One unit of maintenance work (docs/PLAN.md C4.2).
pub trait Step: Send + Sync {
    fn id(&self) -> &'static str;
    fn title(&self) -> String;
    fn needs(&self) -> Needs {
        Needs::default()
    }
    fn locks(&self) -> &[Lock] {
        &[]
    }
    /// Ids of steps that must finish first (any outcome). Ids not in the current run count as finished.
    fn after(&self) -> &[&'static str] {
        &[]
    }
    fn run(&self, ctx: &StepCtx) -> StepResult;
    /// False for installs and DISM: never stopped, only left running when the user cancels.
    fn killable(&self) -> bool {
        true
    }
}
