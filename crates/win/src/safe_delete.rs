//! Deletion without link tricks (port of the reviewed `RoutineSafeDelete`, security review 2026-11-15).
//!
//! Every delete goes through a handle opened WITHOUT following the last path component, and only after that same
//! handle's real path is proven to be inside the root, so a junction swapped in at any moment cannot redirect it.
//! Reparse points and hard-linked files are left alone; the root is refused when it is itself a link or redirected.
//! Only objects whose creation AND (for files) write time are before the cutoff are deleted; folders only when empty.

use crate::wide::{from_wide, wz};
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::*;

const DELETE: u32 = 0x0001_0000;
const READ_ATTR: u32 = 0x80;
const FILE_DISPOSITION_FLAG_DELETE: u32 = 0x1;
const FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE: u32 = 0x10;
/// FileDispositionInfoEx (Windows 10 1809+).
const FILE_DISPOSITION_INFO_EX_CLASS: i32 = 21;

struct H(HANDLE);
impl Drop for H {
    fn drop(&mut self) {
        // SAFETY: owned handle.
        unsafe { CloseHandle(self.0) };
    }
}

/// `\\?\` form of an absolute path, so paths over MAX_PATH work without the process being long-path aware.
fn verbatim(path: &str) -> String {
    if path.starts_with(r"\\?\") {
        path.to_string()
    } else if let Some(unc) = path.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{unc}")
    } else {
        format!(r"\\?\{path}")
    }
}

fn open(path: &str, access: u32) -> Option<H> {
    let p = wz(&verbatim(path));
    // SAFETY: NUL-terminated path; OPEN_REPARSE_POINT keeps the last component unfollowed.
    let h = unsafe {
        CreateFileW(
            p.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            null_mut(),
        )
    };
    (h != INVALID_HANDLE_VALUE).then_some(H(h))
}

fn final_path(h: &H) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    // SAFETY: buffer sized; flags 0 = normalized DOS path with \\?\ prefix.
    let n = unsafe { GetFinalPathNameByHandleW(h.0, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
    (n > 0 && n < buf.len()).then(|| from_wide(&buf[..n]))
}

/// `path` with every 8.3 short component expanded (the path must exist). Keeps the `\\?\` handling of `verbatim`.
fn long_name(path: &str) -> Option<String> {
    let p = wz(&verbatim(path));
    let mut buf = vec![0u16; 1024];
    // SAFETY: NUL-terminated input; buffer length passed; a result >= length means too small (then refused).
    let n = unsafe { GetLongPathNameW(p.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let s = from_wide(&buf[..n]);
    Some(match s.strip_prefix(r"\\?\UNC\") {
        Some(unc) => format!(r"\\{unc}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(),
    })
}

fn info(h: &H) -> Option<BY_HANDLE_FILE_INFORMATION> {
    // SAFETY: zeroed POD struct filled by the call.
    unsafe {
        let mut i: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        (GetFileInformationByHandle(h.0, &mut i) != 0).then_some(i)
    }
}

fn ft(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

/// Real path (`\\?\C:\...`) of `root`, or `None` when it is missing, a reparse point, or resolves elsewhere
/// (a folder above it is a junction).
pub fn root_real(root: &Path) -> Option<String> {
    let full = std::path::absolute(root).ok()?;
    // 8.3 short names (C:\Users\RUNNER~1\..., common in %TEMP%) expand first: the real path always has long names
    // (CI failure 2026-12-07). A junction above the root still resolves elsewhere and is refused.
    let full = long_name(&full.to_string_lossy())?;
    let want = format!(r"\\?\{}", full.trim_end_matches('\\'));
    let h = open(&full, READ_ATTR)?;
    let i = info(&h)?;
    if i.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    let f = final_path(&h)?;
    f.eq_ignore_ascii_case(&want).then_some(f)
}

/// Deletes the object at `path` only when it is inside `root_real` (by its real path), not a reparse point, a single
/// hard link, and older than `cutoff` (FILETIME UTC: creation for folders, creation and write for files).
/// Returns the bytes freed (0 for folders), or `None` when it was left alone.
pub fn delete(path: &Path, root_real: &str, cutoff: u64) -> Option<u64> {
    let h = open(&path.to_string_lossy(), DELETE | READ_ATTR)?;
    let f = final_path(&h)?;
    let prefix = format!("{root_real}\\");
    if f.len() <= prefix.len() || !f[..prefix.len()].eq_ignore_ascii_case(&prefix) {
        return None;
    }
    let i = info(&h)?;
    if i.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    let dir = i.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    if !dir && i.nNumberOfLinks != 1 {
        return None;
    }
    if ft(i.ftCreationTime) >= cutoff || (!dir && ft(i.ftLastWriteTime) >= cutoff) {
        return None;
    }
    let flags: u32 = FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE;
    // SAFETY: handle opened with DELETE access; flags buffer is 4 bytes as the class expects.
    let ok =
        unsafe { SetFileInformationByHandle(h.0, FILE_DISPOSITION_INFO_EX_CLASS, (&flags as *const u32).cast(), 4) };
    if ok == 0 {
        return None;
    }
    Some(if dir {
        0
    } else {
        (i.nFileSizeHigh as u64) << 32 | i.nFileSizeLow as u64
    })
}

/// FILETIME (UTC) of now minus `days`.
pub fn cutoff_days_ago(days: f64) -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let secs = (now - days * 86_400.0).max(0.0);
    ((secs + 11_644_473_600.0) * 10_000_000.0) as u64
}

/// Result of cleaning one folder tree.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Cleaned {
    pub bytes: u64,
    pub skipped: u32,
}

/// Deletes old files under `root` (and then empty old folders, deepest first). Never descends into reparse points or
/// into folders created after the cutoff (an installer copying old-dated files into a new folder). In a dry run,
/// counts what would go.
pub fn remove_old_files(root: &Path, cutoff: u64, dry_run: bool, cancelled: &dyn Fn() -> bool) -> Cleaned {
    let mut out = Cleaned::default();
    let Some(real) = root_real(root) else { return out };
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        if cancelled() {
            return out;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.filter_map(|e| e.ok()) {
            let Ok(md) = e.metadata() else { continue };
            use std::os::windows::fs::MetadataExt;
            let attrs = md.file_attributes();
            if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue;
            }
            let created = md.creation_time();
            if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                if created < cutoff {
                    stack.push(e.path());
                    dirs.push(e.path());
                }
                continue;
            }
            if dry_run {
                if created < cutoff && md.last_write_time() < cutoff {
                    out.bytes += md.len();
                }
                continue;
            }
            match delete(&e.path(), &real, cutoff) {
                Some(n) => out.bytes += n,
                None => out.skipped += 1,
            }
        }
    }
    if !dry_run {
        dirs.sort_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
        for d in dirs {
            let _ = delete(&d, &real, cutoff);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("apphub-sd-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn junction(link: &Path, target: &Path) {
        let s = Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            s.status.success(),
            "mklink /J failed: {}",
            String::from_utf8_lossy(&s.stdout)
        );
    }

    /// Everything is "old" when the cutoff is in the future.
    fn future() -> u64 {
        cutoff_days_ago(-1.0)
    }

    #[test]
    fn deletes_old_files_and_empty_folders() {
        let r = tmp("basic");
        std::fs::create_dir_all(r.join("a").join("b")).unwrap();
        std::fs::write(r.join("a").join("b").join("f.txt"), b"12345").unwrap();
        std::fs::write(r.join("top.txt"), b"xy").unwrap();
        let c = remove_old_files(&r, future(), false, &|| false);
        assert_eq!(c.bytes, 7);
        assert!(!r.join("a").exists(), "empty old folders removed");
        assert!(r.exists(), "root itself stays");
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn short_name_root_works() {
        let r = tmp("a long folder name for short names");
        std::fs::write(r.join("f.txt"), b"123").unwrap();
        let w = wz(&r.to_string_lossy());
        let mut buf = vec![0u16; 1024];
        // SAFETY: NUL-terminated input, sized buffer.
        let n = unsafe { GetShortPathNameW(w.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
        let short = from_wide(&buf[..n]);
        if n == 0 || short.eq_ignore_ascii_case(&r.to_string_lossy()) {
            let _ = std::fs::remove_dir_all(r);
            return; // 8.3 names off on this volume: nothing to test.
        }
        let c = remove_old_files(Path::new(&short), future(), false, &|| false);
        assert_eq!(c.bytes, 3, "root given as {short}");
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn new_files_stay() {
        let r = tmp("new");
        std::fs::write(r.join("fresh.txt"), b"x").unwrap();
        let c = remove_old_files(&r, cutoff_days_ago(1.0), false, &|| false);
        assert_eq!(c.bytes, 0);
        assert!(r.join("fresh.txt").exists());
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn dry_run_changes_nothing() {
        let r = tmp("dry");
        std::fs::write(r.join("f.txt"), b"123").unwrap();
        let c = remove_old_files(&r, future(), true, &|| false);
        assert_eq!(c.bytes, 3);
        assert!(r.join("f.txt").exists());
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn junction_inside_root_is_not_followed() {
        let r = tmp("junction-in");
        let outside = tmp("junction-target");
        std::fs::write(outside.join("precious.txt"), b"keep").unwrap();
        junction(&r.join("link"), &outside);
        remove_old_files(&r, future(), false, &|| false);
        assert!(
            outside.join("precious.txt").exists(),
            "target of a junction must survive"
        );
        let _ = std::fs::remove_dir_all(r);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn redirected_root_is_refused() {
        let outside = tmp("redirect-target");
        std::fs::write(outside.join("precious.txt"), b"keep").unwrap();
        let base = tmp("redirect-base");
        let root = base.join("root-link");
        junction(&root, &outside);
        assert_eq!(root_real(&root), None);
        let c = remove_old_files(&root, future(), false, &|| false);
        assert_eq!(c, Cleaned::default());
        assert!(outside.join("precious.txt").exists());
        // A folder ABOVE the root is a junction: the root's real path differs, also refused.
        std::fs::create_dir(outside.join("sub")).unwrap();
        assert_eq!(root_real(&root.join("sub")), None);
        let _ = std::fs::remove_dir_all(base);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn hard_linked_files_are_left_alone() {
        let r = tmp("hardlink");
        let outside = tmp("hardlink-target");
        std::fs::write(outside.join("data.bin"), b"keep").unwrap();
        std::fs::hard_link(outside.join("data.bin"), r.join("alias.bin")).unwrap();
        let c = remove_old_files(&r, future(), false, &|| false);
        assert_eq!(c.skipped, 1);
        assert!(r.join("alias.bin").exists());
        assert_eq!(std::fs::read(outside.join("data.bin")).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(r);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn swapped_in_junction_cannot_redirect_a_delete() {
        // Race simulation: the walk saw a real folder, then it was replaced by a junction to an outside folder before
        // the delete. The handle-based check resolves the real path and refuses.
        let r = tmp("swap");
        let outside = tmp("swap-target");
        std::fs::write(outside.join("victim.txt"), b"keep").unwrap();
        let real = root_real(&r).unwrap();
        junction(&r.join("dir"), &outside);
        assert_eq!(delete(&r.join("dir").join("victim.txt"), &real, future()), None);
        assert!(outside.join("victim.txt").exists());
        let _ = std::fs::remove_dir_all(r);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn read_only_locked_and_thai_names() {
        let r = tmp("ro");
        let ro = r.join("ไฟล์อ่านอย่างเดียว.txt");
        std::fs::write(&ro, b"abc").unwrap();
        let mut p = std::fs::metadata(&ro).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&ro, p).unwrap();
        let locked = r.join("locked.txt");
        std::fs::write(&locked, b"zz").unwrap();
        // Opened without FILE_SHARE_DELETE: the delete must be skipped, not fail the run.
        use std::os::windows::fs::OpenOptionsExt;
        let _hold = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&locked)
            .unwrap();
        let c = remove_old_files(&r, future(), false, &|| false);
        assert!(!ro.exists(), "read-only files are deleted (IGNORE_READONLY)");
        assert!(locked.exists());
        assert_eq!(c.skipped, 1);
        drop(_hold);
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn long_paths_over_260_chars() {
        let r = tmp("long");
        let mut deep = r.clone();
        for _ in 0..12 {
            deep = deep.join("a_fairly_long_folder_name_here");
        }
        let res = std::fs::create_dir_all(&deep);
        if res.is_err() {
            // Long path support off on this machine: nothing to test.
            let _ = std::fs::remove_dir_all(r);
            return;
        }
        std::fs::write(deep.join("f.txt"), b"1").unwrap();
        let c = remove_old_files(&r, future(), false, &|| false);
        assert_eq!(c.bytes, 1);
        let _ = std::fs::remove_dir_all(r);
    }
}
