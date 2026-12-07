//! Admin-owned folders under `%ProgramData%\AppHub` (logs, private temp). A normal program can create
//! `C:\ProgramData\AppHub` before AppHub does (ProgramData lets users create folders) and keep control of it, or make it
//! a junction. So the folder is trusted only when it is a real directory owned by Administrators or SYSTEM with a
//! protected DACL; anything else is renamed aside and recreated.

use crate::wide::wz;
use crate::{Result, WinError};
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, GetFileAttributesW,
    INVALID_FILE_ATTRIBUTES, MOVEFILE_REPLACE_EXISTING, MoveFileExW,
};

/// SYSTEM + Administrators full, Users read/execute (logs readable by the normal UI).
pub const ADMIN_WRITE_USERS_READ: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
/// SYSTEM + Administrators only (private admin temp).
pub const ADMIN_ONLY: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// Makes sure `dir` is a trusted admin-owned directory with the given SDDL. Parent must already be trusted.
pub fn ensure(dir: &Path, sddl: &str) -> Result<()> {
    let p = wz(&dir.to_string_lossy());
    // SAFETY: NUL-terminated path.
    let attrs = unsafe { GetFileAttributesW(p.as_ptr()) };
    if attrs != INVALID_FILE_ATTRIBUTES {
        let is_real_dir = attrs & FILE_ATTRIBUTE_DIRECTORY != 0 && attrs & FILE_ATTRIBUTE_REPARSE_POINT == 0;
        if is_real_dir && owner_is_admin(dir) {
            return Ok(());
        }
        move_aside(dir)?;
    }
    create(dir, sddl)
}

fn create(dir: &Path, sddl: &str) -> Result<()> {
    let p = wz(&dir.to_string_lossy());
    let s = wz(sddl);
    // SAFETY: descriptor allocated by the API, freed with LocalFree.
    unsafe {
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(s.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) == 0 {
            return Err(WinError::last());
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let ok = CreateDirectoryW(p.as_ptr(), &sa);
        let e = GetLastError();
        LocalFree(sd);
        if ok == 0 && e != ERROR_ALREADY_EXISTS {
            return Err(WinError(e));
        }
        if ok == 0 {
            // Lost a race with another creator: check it again instead of trusting it.
            if !owner_is_admin(dir) {
                return Err(WinError(e));
            }
        }
    }
    Ok(())
}

fn move_aside(dir: &Path) -> Result<()> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let aside = dir.with_extension(format!("untrusted-{stamp}"));
    let (a, b) = (wz(&dir.to_string_lossy()), wz(&aside.to_string_lossy()));
    // SAFETY: NUL-terminated paths. MoveFileEx on a junction moves the link itself, not its target.
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_REPLACE_EXISTING) } == 0 {
        return Err(WinError::last());
    }
    Ok(())
}

/// True when the owner of `path` is BUILTIN\Administrators or SYSTEM.
pub fn owner_is_admin(path: &Path) -> bool {
    let p = wz(&path.to_string_lossy());
    // SAFETY: GetNamedSecurityInfoW allocates the descriptor; owner points inside it; freed with LocalFree.
    unsafe {
        let mut owner: PSID = null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        let rc = GetNamedSecurityInfoW(
            p.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut sd,
        );
        if rc != 0 {
            return false;
        }
        let mut s: windows_sys::core::PWSTR = null_mut();
        let ok = ConvertSidToStringSidW(owner, &mut s) != 0;
        let sid = if ok { crate::wide::from_pcwstr(s) } else { String::new() };
        if ok {
            LocalFree(s.cast());
        }
        LocalFree(sd);
        sid == "S-1-5-32-544" || sid == "S-1-5-18"
    }
}
