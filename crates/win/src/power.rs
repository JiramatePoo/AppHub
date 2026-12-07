//! Restart: why one is needed, and restarting now (only after the user confirms; AppHub never restarts by itself).

use crate::reg::{self, Root};
use crate::{Result, WinError};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, LUID};
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Shutdown::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Reasons Windows itself records for a pending restart (each is a documented or long-standing marker).
pub fn pending_reasons() -> Vec<String> {
    let mut out = Vec::new();
    if reg::key_exists(
        Root::LocalMachine,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending",
    ) {
        out.push("Windows servicing (updates) waits for a restart".into());
    }
    if reg::key_exists(
        Root::LocalMachine,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
    ) {
        out.push("Windows Update waits for a restart".into());
    }
    if has_pending_renames() {
        out.push("files are waiting to be replaced at restart".into());
    }
    out
}

fn has_pending_renames() -> bool {
    // REG_MULTI_SZ value; any content means a pending rename/delete.
    reg::get_multi(
        Root::LocalMachine,
        r"SYSTEM\CurrentControlSet\Control\Session Manager",
        "PendingFileRenameOperations",
    )
    .is_some_and(|v| v.iter().any(|s| !s.is_empty()))
}

/// Restarts the PC now (planned, application: installation). Needs SeShutdownPrivilege (enabled here).
pub fn restart_now() -> Result<()> {
    // SAFETY: token handle closed; privilege struct sized for one entry.
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
            return Err(WinError::last());
        }
        let mut luid = LUID {
            LowPart: 0,
            HighPart: 0,
        };
        let name: Vec<u16> = "SeShutdownPrivilege".encode_utf16().chain(Some(0)).collect();
        LookupPrivilegeValueW(std::ptr::null(), name.as_ptr(), &mut luid);
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        AdjustTokenPrivileges(token, 0, &tp, 0, null_mut(), null_mut());
        CloseHandle(token);
        let reason = SHTDN_REASON_MAJOR_APPLICATION | SHTDN_REASON_MINOR_INSTALLATION | SHTDN_REASON_FLAG_PLANNED;
        if ExitWindowsEx(EWX_REBOOT, reason) == 0 {
            return Err(WinError(GetLastError()));
        }
    }
    Ok(())
}
