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

/// Writes `bytes` to `path` atomically: a temp file next to it, then a POSIX-semantics rename over the target
/// (`FileRenameInfoEx`, Windows 10 1607+), which succeeds even while readers hold the old file open with delete
/// sharing (Rust's `std::fs::read` does); falls back to `MoveFileExW` with three retries. Used for the run state the
/// user window reads (ADR 0011). A reader that opened without delete sharing can still block it: callers treat a
/// failure as "skip this update", never as fatal.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let os = |e: std::io::Error| WinError(e.raw_os_error().unwrap_or(0) as u32);
    std::fs::write(&tmp, bytes).map_err(os)?;
    if posix_rename(&tmp, path).is_ok() {
        return Ok(());
    }
    let mut last = Ok(());
    for i in 0..3 {
        last = replace(&tmp, path);
        if last.is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(20 << i));
    }
    let _ = std::fs::remove_file(&tmp);
    last
}

fn posix_rename(from: &Path, to: &Path) -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileRenameInfoEx,
        SetFileInformationByHandle,
    };
    const REPLACE_IF_EXISTS: u32 = 0x1;
    const POSIX_SEMANTICS: u32 = 0x2;
    let f = std::fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(from)
        .map_err(|e| WinError(e.raw_os_error().unwrap_or(0) as u32))?;
    let name: Vec<u16> = to.to_string_lossy().encode_utf16().collect();
    // FILE_RENAME_INFO ends in a variable-length name: allocate it in u64 units (alignment of the HANDLE field).
    let head = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let size = head + name.len() * 2 + 2;
    let mut buf = vec![0u64; size.div_ceil(8)];
    let info = buf.as_mut_ptr() as *mut FILE_RENAME_INFO;
    // SAFETY: buf is zeroed, aligned and large enough for the header plus the name and a NUL; the handle is open with
    // DELETE access for the duration of the call.
    unsafe {
        (*info).Anonymous.Flags = REPLACE_IF_EXISTS | POSIX_SEMANTICS;
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
        if SetFileInformationByHandle(f.as_raw_handle(), FileRenameInfoEx, info.cast(), size as u32) == 0 {
            return Err(WinError::last());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("apphub-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn atomic_write_replaces_while_a_reader_holds_the_file() {
        let d = dir("atomic");
        let p = d.join("state");
        write_atomic(&p, b"one").unwrap();
        // std opens with read/write/delete sharing, like the user window's reader.
        let reader = std::fs::File::open(&p).unwrap();
        write_atomic(&p, b"two").unwrap();
        drop(reader);
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        // No temp files left behind.
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn atomic_write_fails_cleanly_when_a_reader_denies_delete_sharing() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = dir("locked");
        let p = d.join("state");
        write_atomic(&p, b"one").unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(1).open(&p).unwrap();
        assert!(write_atomic(&p, b"two").is_err());
        drop(lock);
        assert_eq!(std::fs::read(&p).unwrap(), b"one");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
