//! Process token facts: elevation, user SID, signed-in session user, Administrator Protection mode.

use crate::reg::{self, Root};
use crate::wide::from_pcwstr;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

struct Token(HANDLE);
impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: handle owned by this struct.
        unsafe { CloseHandle(self.0) };
    }
}

fn open_token(process: HANDLE) -> Option<Token> {
    let mut h: HANDLE = null_mut();
    // SAFETY: valid process handle (pseudo handle or opened with query rights).
    (unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut h) } != 0).then_some(Token(h))
}

/// True when `process` runs with an elevated token.
pub fn process_is_elevated(process: HANDLE) -> bool {
    let Some(t) = open_token(process) else { return false };
    let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut len = 0u32;
    // SAFETY: buffer of the right size for TokenElevation.
    let ok = unsafe {
        GetTokenInformation(
            t.0,
            TokenElevation,
            (&mut e as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    ok != 0 && e.TokenIsElevated != 0
}

/// True when this process is elevated.
pub fn is_elevated() -> bool {
    // SAFETY: pseudo handle, no close needed.
    process_is_elevated(unsafe { GetCurrentProcess() })
}

/// String SID of this process's user (`S-1-5-21-...`).
pub fn user_sid() -> Option<String> {
    // SAFETY: pseudo handle.
    let t = open_token(unsafe { GetCurrentProcess() })?;
    let mut len = 0u32;
    // SAFETY: first call asks for the size; second fills an 8-byte aligned buffer of that size.
    unsafe {
        GetTokenInformation(t.0, TokenUser, null_mut(), 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if GetTokenInformation(t.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) == 0 {
            return None;
        }
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: windows_sys::core::PWSTR = null_mut();
        if ConvertSidToStringSidW(tu.User.Sid, &mut s) == 0 {
            return None;
        }
        let out = from_pcwstr(s);
        LocalFree(s.cast());
        Some(out)
    }
}

/// `DOMAIN\user` of the user signed in to this process's session (the person at the screen). Under Administrator
/// Protection this differs from the elevated process's own user, so tasks are always registered for this account.
pub fn session_user() -> Option<String> {
    let q = |class: WTS_INFO_CLASS| -> Option<String> {
        let mut p: windows_sys::core::PWSTR = null_mut();
        let mut n = 0u32;
        // SAFETY: WTS allocates the buffer; freed with WTSFreeMemory.
        unsafe {
            if WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, class, &mut p, &mut n) == 0 {
                return None;
            }
            let s = from_pcwstr(p);
            WTSFreeMemory(p.cast());
            Some(s)
        }
    };
    let user = q(WTSUserName)?;
    if user.is_empty() {
        return None;
    }
    let domain = q(WTSDomainName).unwrap_or_default();
    Some(if domain.is_empty() {
        user
    } else {
        format!("{domain}\\{user}")
    })
}

/// UAC mode from `TypeOfAdminApprovalMode`: 2 = Administrator Protection (ADR 0007).
pub fn admin_protection_on() -> bool {
    reg::get_dword(
        Root::LocalMachine,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        "TypeOfAdminApprovalMode",
    ) == Some(2)
}
