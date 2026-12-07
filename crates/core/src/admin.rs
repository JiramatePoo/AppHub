//! Opening admin pages from the normal UI (ADR 0007): through the "AppHub Admin" task without a prompt, or through a
//! normal UAC prompt when Administrator Protection is on or the task cannot be used.

use crate::layout::{TASK_ADMIN, installed_exe};
use crate::log;
use crate::mode::Page;
use apphub_win::{process, tasks, token};

/// How the admin window was requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// Through the task: no prompt.
    Task,
    /// Through UAC (Administrator Protection on, or task unavailable).
    Prompt,
}

/// Why the admin window could not be requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// The user said No at the UAC prompt.
    Cancelled,
    /// AppHub is not installed in Program Files (the admin modes only ever run the installed copy).
    NotInstalled,
    Failed(String),
}

/// Asks for the admin window of `page`.
pub fn open(page: Page) -> Result<Opened, OpenError> {
    let exe = installed_exe();
    if !exe.exists() {
        return Err(OpenError::NotInstalled);
    }
    if !token::admin_protection_on() {
        let _com = tasks::Com::init();
        match tasks::run(TASK_ADMIN, page.id()) {
            Ok(()) => {
                log::info(&format!("admin: task started for page {}", page.id()));
                return Ok(Opened::Task);
            }
            Err(e) => log::warn(&format!("admin: task start failed ({e}); falling back to a UAC prompt")),
        }
    } else {
        log::info("admin: Administrator Protection is on; using a UAC prompt");
    }
    match process::start_elevated(&exe, &["--admin", page.id()]) {
        Ok(()) => Ok(Opened::Prompt),
        Err(e) if e.0 == 1223 => Err(OpenError::Cancelled),
        Err(e) => Err(OpenError::Failed(e.to_string())),
    }
}
