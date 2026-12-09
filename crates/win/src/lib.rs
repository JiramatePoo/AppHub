//! Safe wrappers over the Win32 calls AppHub needs. All `unsafe` for system calls lives here or in `apphub-ui`.
//!
//! Rules (ADR 0003, 0007): functions used by elevated code never read user-writable state unless their name says so
//! (`user_*`), and every path handed to another process is absolute and quoted by the caller.

pub mod child;
pub mod cpu;
pub mod dialog;
pub mod env;
pub mod events;
pub mod files;
pub mod gpu;
pub mod hash;
pub mod http;
pub mod instance;
pub mod net;
pub mod package;
pub mod paths;
pub mod pawnio;
pub mod pdh;
pub mod power;
pub mod process;
pub mod random;
pub mod reg;
pub mod safe_delete;
pub mod secure_dir;
pub mod shortcut;
pub mod spawn;
pub mod storage;
pub mod system;
pub mod tasks;
pub mod token;
pub mod wide;
pub mod window;
pub mod wmi;
pub mod wua;

/// Win32 error code wrapper used by the safe functions in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinError(pub u32);

impl WinError {
    /// The calling thread's last error.
    pub fn last() -> Self {
        // SAFETY: GetLastError has no preconditions.
        Self(unsafe { windows_sys::Win32::Foundation::GetLastError() })
    }
}

impl std::fmt::Display for WinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Windows error {} (0x{:08X})", self.0, self.0)
    }
}

impl std::error::Error for WinError {}

pub type Result<T> = std::result::Result<T, WinError>;
