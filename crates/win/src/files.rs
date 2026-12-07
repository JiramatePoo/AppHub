//! File operations used by install/uninstall. (The link-safe delete for cleanup arrives in Step 6.)

use crate::wide::wz;
use crate::{Result, WinError};
use std::path::Path;
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_DELAY_UNTIL_REBOOT, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

/// Schedules `path` (a file or an empty folder) for deletion at the next restart. Needs admin rights.
pub fn delete_on_reboot(path: &Path) -> Result<()> {
    let p = wz(&path.to_string_lossy());
    // SAFETY: NUL-terminated path; null destination = delete.
    if unsafe { MoveFileExW(p.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) } == 0 {
        return Err(WinError::last());
    }
    Ok(())
}

/// Bytes a file really takes on disk (cloud placeholders, sparse and compressed files report less than their size).
pub fn on_disk_size(path: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::{GetCompressedFileSizeW, INVALID_FILE_SIZE};
    let p = wz(&format!(r"\\?\{}", path.to_string_lossy()));
    let mut high = 0u32;
    // SAFETY: NUL-terminated path; high part out pointer valid. Never opens the file (no hydration of placeholders).
    let low = unsafe { GetCompressedFileSizeW(p.as_ptr(), &mut high) };
    if low == INVALID_FILE_SIZE && WinError::last().0 != 0 {
        return None;
    }
    Some((high as u64) << 32 | low as u64)
}

/// Moves a file or folder to the Recycle Bin (never a permanent delete), without UI.
pub fn recycle(path: &Path) -> Result<()> {
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW,
    };
    // Double-NUL-terminated list with one path.
    let mut from: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: struct initialised; pFrom is double-NUL terminated and outlives the call.
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 || op.fAnyOperationsAborted != 0 {
        return Err(WinError(rc as u32));
    }
    Ok(())
}

/// Moves `from` over `to`, replacing it, flushed to disk before returning.
pub fn replace(from: &Path, to: &Path) -> Result<()> {
    let (a, b) = (wz(&from.to_string_lossy()), wz(&to.to_string_lossy()));
    // SAFETY: NUL-terminated paths.
    if unsafe {
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(WinError::last());
    }
    Ok(())
}
