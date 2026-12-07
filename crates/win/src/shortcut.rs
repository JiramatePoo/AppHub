//! `.lnk` shortcuts through IShellLinkW + IPersistFile. Joins the caller's COM apartment, or makes one for the call
//! (App Hub 1.3.0's install called it before COM was set up: CO_E_NOTINITIALIZED, every self-update rolled back).

use crate::wide::wz;
use crate::{Result, WinError};
use std::path::Path;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{Interface, PCWSTR};

/// Creates or overwrites a shortcut at `lnk` that starts `target` (no arguments) with the given description.
pub fn create(lnk: &Path, target: &Path, description: &str) -> Result<()> {
    let e = |e: windows::core::Error| WinError(e.code().0 as u32);
    let t = wz(&target.to_string_lossy());
    let dir = wz(&target
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default());
    let d = wz(description);
    let l = wz(&lnk.to_string_lossy());
    // Balanced on drop; a no-op when the thread already has an apartment (STA or MTA: both work for IShellLinkW).
    let _com = crate::tasks::Com::init();
    // SAFETY: COM initialised (above or by the caller); all strings NUL-terminated and alive across the calls.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(e)?;
        link.SetPath(PCWSTR(t.as_ptr())).map_err(e)?;
        link.SetWorkingDirectory(PCWSTR(dir.as_ptr())).map_err(e)?;
        link.SetDescription(PCWSTR(d.as_ptr())).map_err(e)?;
        link.SetIconLocation(PCWSTR(t.as_ptr()), 0).map_err(e)?;
        let pf: IPersistFile = link.cast().map_err(e)?;
        pf.Save(PCWSTR(l.as_ptr()), true).map_err(e)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn works_on_a_thread_without_com() {
        let dir = std::env::temp_dir().join(format!("apphub-lnk-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lnk = dir.join("test.lnk");
        let target = crate::paths::system_dir().join("notepad.exe");
        // A fresh thread has no COM apartment, like the install code path of 1.3.0.
        let r = std::thread::spawn(move || create(&lnk, &target, "test").map(|_| lnk.exists()))
            .join()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r, Ok(true));
    }
}
