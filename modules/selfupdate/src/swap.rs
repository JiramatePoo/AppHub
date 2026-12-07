//! Replaces the installed exe with verified bytes (elevated). A running exe cannot be overwritten but can be renamed:
//! `AppHub.exe` → `AppHub.old.exe`, new file in, then the start check (`--post-update`, which also re-registers the
//! tasks and the uninstall entry). If anything fails, the old exe is moved back.

use apphub_win::files;
use std::path::Path;

pub const NEW: &str = "AppHub.exe.new";
pub const OLD: &str = "AppHub.old.exe";

/// `check` runs the new exe and says whether it started correctly.
pub fn swap(
    dir: &Path,
    exe_name: &str,
    bytes: &[u8],
    check: impl Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let target = dir.join(exe_name);
    let new = dir.join(NEW);
    let old = dir.join(OLD);
    std::fs::write(&new, bytes).map_err(|e| format!("Couldn't write the new version ({e})."))?;
    // Read back: catches a partial write or an antivirus that changed or removed the file.
    if std::fs::read(&new).ok().as_deref() != Some(bytes) {
        let _ = std::fs::remove_file(&new);
        return Err(
            "The new version couldn't be saved intact (antivirus software might have blocked it). Nothing changed."
                .into(),
        );
    }
    if old.exists() && std::fs::remove_file(&old).is_err() {
        let _ = std::fs::remove_file(&new);
        return Err(
            "Another App Hub window is still open. Close all App Hub windows (or restart your PC), then try again."
                .into(),
        );
    }
    if let Err(e) = files::replace(&target, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(format!(
            "Couldn't move the installed version aside ({e}). Nothing changed."
        ));
    }
    if let Err(e) = files::replace(&new, &target) {
        let back = files::replace(&old, &target);
        let _ = std::fs::remove_file(&new);
        return Err(format!(
            "Couldn't move the new version in ({e}); {}",
            if back.is_ok() {
                "the installed version is back."
            } else {
                "Repair needed: select Install or repair in Settings."
            }
        ));
    }
    if let Err(e) = check(&target) {
        let back = files::replace(&old, &target);
        return Err(format!(
            "The new version failed its start check ({e}); {}",
            if back.is_ok() {
                "the previous version is back."
            } else {
                "Repair needed: select Install or repair in Settings."
            }
        ));
    }
    // The old exe may still be running (this helper, the user window): deleted at the next restart or elevated start.
    if std::fs::remove_file(&old).is_err() {
        let _ = files::delete_on_reboot(&old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("apphub-swap-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("AppHub.exe"), b"old").unwrap();
        d
    }

    #[test]
    fn success_replaces_and_cleans_up() {
        let d = dir("ok");
        swap(&d, "AppHub.exe", b"new", |p| {
            assert_eq!(std::fs::read(p).unwrap(), b"new");
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::read(d.join("AppHub.exe")).unwrap(), b"new");
        assert!(!d.join(OLD).exists() && !d.join(NEW).exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn failed_start_check_restores_the_old_exe() {
        let d = dir("fail");
        let e = swap(&d, "AppHub.exe", b"broken", |_| Err("exit 3".into())).unwrap_err();
        assert!(e.contains("previous version is back"), "{e}");
        assert_eq!(std::fs::read(d.join("AppHub.exe")).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn locked_old_copy_changes_nothing() {
        let d = dir("locked");
        std::fs::create_dir(d.join(OLD)).unwrap(); // a folder cannot be removed with remove_file
        let e = swap(&d, "AppHub.exe", b"new", |_| Ok(())).unwrap_err();
        assert!(e.contains("still open"), "{e}");
        assert_eq!(std::fs::read(d.join("AppHub.exe")).unwrap(), b"old");
        assert!(!d.join(NEW).exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
