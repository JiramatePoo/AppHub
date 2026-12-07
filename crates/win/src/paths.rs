//! System folders resolved from the OS, never from environment variables (which a caller can poison).

use crate::wide::{from_pcwstr, from_wide};
use crate::{Result, WinError};
use std::path::PathBuf;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::MAX_PATH;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::SystemInformation::{GetSystemDirectoryW, GetSystemWindowsDirectoryW};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::core::GUID;

/// `C:\Windows\System32`.
pub fn system_dir() -> PathBuf {
    let mut buf = [0u16; MAX_PATH as usize];
    // SAFETY: buffer of MAX_PATH chars.
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    PathBuf::from(from_wide(&buf[..n as usize]))
}

/// `C:\Windows` (system-wide, also on terminal servers).
pub fn windows_dir() -> PathBuf {
    let mut buf = [0u16; MAX_PATH as usize];
    // SAFETY: buffer of MAX_PATH chars.
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    PathBuf::from(from_wide(&buf[..n as usize]))
}

/// Full path of the running exe (long paths supported).
pub fn current_exe() -> PathBuf {
    let mut buf: Vec<u16> = vec![0; 512];
    loop {
        // SAFETY: buffer valid for its length.
        let n = unsafe { GetModuleFileNameW(null_mut(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n < buf.len() - 1 || buf.len() >= 32 * 1024 {
            return PathBuf::from(from_wide(&buf[..n]));
        }
        buf.resize(buf.len() * 2, 0);
    }
}

fn known(id: &GUID) -> Result<PathBuf> {
    let mut p: windows_sys::core::PWSTR = null_mut();
    // SAFETY: out pointer freed with CoTaskMemFree even on failure (documented).
    unsafe {
        let hr = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as _, null_mut(), &mut p);
        let s = from_pcwstr(p);
        CoTaskMemFree(p.cast());
        if hr < 0 {
            return Err(WinError(hr as u32));
        }
        Ok(PathBuf::from(s))
    }
}

/// `C:\Program Files` (64-bit).
pub fn program_files() -> Result<PathBuf> {
    known(&FOLDERID_ProgramFiles)
}

/// `C:\ProgramData`.
pub fn program_data() -> Result<PathBuf> {
    known(&FOLDERID_ProgramData)
}

/// All-users Start menu Programs folder (admin-write only).
pub fn common_programs() -> Result<PathBuf> {
    known(&FOLDERID_CommonPrograms)
}

/// Current user's `%LOCALAPPDATA%`. User-writable: never read behaviour from here in elevated code.
pub fn user_local_appdata() -> Result<PathBuf> {
    known(&FOLDERID_LocalAppData)
}

/// Current user's Desktop (follows OneDrive redirection and localized names). User-writable.
pub fn user_desktop() -> Result<PathBuf> {
    known(&FOLDERID_Desktop)
}

/// Current user's profile folder (`C:\Users\name`). User-writable.
pub fn user_profile() -> Result<PathBuf> {
    known(&FOLDERID_Profile)
}

/// Current user's Startup folder. User-writable.
pub fn user_startup() -> Result<PathBuf> {
    known(&FOLDERID_Startup)
}

/// All-users Startup folder (admin-write only).
pub fn common_startup() -> Result<PathBuf> {
    known(&FOLDERID_CommonStartup)
}

/// Current user's Start menu Programs folder. User-writable.
pub fn user_programs() -> Result<PathBuf> {
    known(&FOLDERID_Programs)
}
