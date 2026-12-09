//! Fixed names and places of an installed AppHub (ADR 0004).

use std::path::PathBuf;

pub const EXE_NAME: &str = "AppHub.exe";
pub const TASK_ADMIN: &str = "AppHub Admin";
pub const TASK_AUTO: &str = "AppHub Auto-run";
pub const HKLM_KEY: &str = r"SOFTWARE\AppHub";
pub const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\AppHub";
pub const SHORTCUT_NAME: &str = "App Hub.lnk";
/// Shortcut name before the display name became "App Hub" (removed by install and uninstall).
pub const OLD_SHORTCUT_NAME: &str = "AppHub.lnk";
pub const CLASS_MAIN: &str = "AppHubMain";
/// Class of the admin window of versions before ADR 0011 (install still closes one left running).
pub const CLASS_ADMIN: &str = "AppHubAdmin";
/// Window class of the sign-in window of App Hub 1.2.1 and earlier (gone since ADR 0012); install still closes old copies of it.
pub const CLASS_AUTO: &str = "AppHubAuto";

/// `C:\Program Files\AppHub`.
pub fn install_dir() -> PathBuf {
    apphub_win::paths::program_files()
        .unwrap_or_else(|_| PathBuf::from(r"C:\Program Files"))
        .join("AppHub")
}

/// `C:\Program Files\AppHub\AppHub.exe`.
pub fn installed_exe() -> PathBuf {
    install_dir().join(EXE_NAME)
}

/// `C:\ProgramData\AppHub` (admin-owned, checked by `secure_dir`).
pub fn data_dir() -> PathBuf {
    apphub_win::paths::program_data()
        .unwrap_or_else(|_| PathBuf::from(r"C:\ProgramData"))
        .join("AppHub")
}

/// Admin log folder (users may read).
pub fn admin_log_dir() -> PathBuf {
    data_dir().join("logs")
}

/// Admin action answers and the maintenance run state (admins write, users read; ADR 0011).
pub fn run_dir() -> PathBuf {
    data_dir().join("run")
}

/// CPU temperature written by the elevated sensors helper (ADR 0013): admins write, users read.
pub fn sensors_file() -> PathBuf {
    run_dir().join("sensors")
}

/// Private admin temp folder (admins only).
pub fn admin_temp_dir() -> PathBuf {
    data_dir().join("temp")
}

/// Per-user folder `%LOCALAPPDATA%\AppHub` (user-writable; never read by elevated code).
pub fn user_dir() -> Option<PathBuf> {
    apphub_win::paths::user_local_appdata().ok().map(|p| p.join("AppHub"))
}
