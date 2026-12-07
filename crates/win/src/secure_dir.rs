//! Admin-owned folders under `%ProgramData%\AppHub` (logs, private temp). A normal program can create
//! `C:\ProgramData\AppHub` before AppHub does (ProgramData lets users create folders) and keep control of it, or make it
//! a junction. So the folder is trusted only when it is a real directory owned by Administrators or SYSTEM; its DACL is
//! then compared with the expected one and set again when it differs (a folder made by an admin tool inherits
//! ProgramData's ACL, which lets users add files and junctions). Anything else is renamed aside, under a random name
//! (a predictable one could be blocked by pre-creating it), and recreated.

use crate::wide::wz;
use crate::{Result, WinError};
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
    SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
};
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
        if is_real_dir && owner_is_admin(dir) && fix_dacl(dir, sddl) {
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

/// The DACL part ("D:P(...)...") of an SDDL string.
fn dacl_part(sddl: &str) -> &str {
    sddl.find("D:").map_or("", |i| &sddl[i..])
}

/// True when `dir`'s DACL is the one in `sddl`, setting it (protected) first when it differs. False when it could not.
fn fix_dacl(dir: &Path, sddl: &str) -> bool {
    let p = wz(&dir.to_string_lossy());
    let want = dacl_part(sddl);
    // SAFETY: descriptors are allocated by the APIs and freed with LocalFree; strings NUL-terminated.
    unsafe {
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        if GetNamedSecurityInfoW(
            p.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut sd,
        ) == 0
        {
            let mut s: windows_sys::core::PWSTR = null_mut();
            let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut s,
                null_mut(),
            ) != 0;
            let have = if ok { crate::wide::from_pcwstr(s) } else { String::new() };
            if ok {
                LocalFree(s.cast());
            }
            LocalFree(sd);
            if have.eq_ignore_ascii_case(want) {
                return true;
            }
        }
        let s = wz(sddl);
        let mut want_sd: PSECURITY_DESCRIPTOR = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(s.as_ptr(), SDDL_REVISION_1, &mut want_sd, null_mut())
            == 0
        {
            return false;
        }
        let (mut present, mut defaulted) = (0, 0);
        let mut dacl: *mut ACL = null_mut();
        let got = GetSecurityDescriptorDacl(want_sd, &mut present, &mut dacl, &mut defaulted) != 0 && present != 0;
        let rc = if got {
            SetNamedSecurityInfoW(
                p.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                std::ptr::null(),
            )
        } else {
            1
        };
        LocalFree(want_sd);
        rc == 0
    }
}

fn move_aside(dir: &Path) -> Result<()> {
    let mut last = WinError(0);
    for _ in 0..4 {
        let mut r = [0u8; 8];
        crate::random::fill(&mut r);
        let tag: String = r.iter().map(|b| format!("{b:02x}")).collect();
        let aside = dir.with_extension(format!("untrusted-{tag}"));
        let (a, b) = (wz(&dir.to_string_lossy()), wz(&aside.to_string_lossy()));
        // SAFETY: NUL-terminated paths. MoveFileEx on a junction moves the link itself, not its target.
        if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_REPLACE_EXISTING) } != 0 {
            return Ok(());
        }
        last = WinError::last();
    }
    Err(last)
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
