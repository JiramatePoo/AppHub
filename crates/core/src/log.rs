//! Append-only line log with UTC timestamps. User modes log to `%LOCALAPPDATA%\AppHub\logs\apphub.log`; elevated modes
//! to `%ProgramData%\AppHub\logs\admin.log` (admin-owned folder, checked before use). Rotates at 1 MB (one `.1` file).

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static TARGET: Mutex<Option<PathBuf>> = Mutex::new(None);
const MAX_BYTES: u64 = 1024 * 1024;

/// Sets the log file for this process. Creating the folder is the caller's job (secure for admin logs).
pub fn init(file: PathBuf) {
    if let Ok(mut t) = TARGET.lock() {
        *t = Some(file);
    }
}

/// Current log file, if any.
pub fn path() -> Option<PathBuf> {
    TARGET.lock().ok().and_then(|t| t.clone())
}

/// Writes one line: `2026-12-07T10:00:00Z [level] text`. Newlines in `text` are escaped.
pub fn line(level: &str, text: &str) {
    let Some(file) = path() else { return };
    let clean = text.replace('\r', "\\r").replace('\n', "\\n");
    rotate(&file);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&file) {
        let _ = writeln!(
            f,
            "{} [{}] pid={} {}",
            crate::time::now_iso(),
            level,
            std::process::id(),
            clean
        );
    }
}

pub fn info(text: &str) {
    line("info", text);
}

pub fn warn(text: &str) {
    line("warn", text);
}

pub fn error(text: &str) {
    line("error", text);
}

fn rotate(file: &Path) {
    if std::fs::metadata(file).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(file, file.with_extension("log.1"));
    }
}
