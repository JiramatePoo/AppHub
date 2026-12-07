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
