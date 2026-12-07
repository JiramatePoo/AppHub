//! `.lnk` shortcuts through IShellLinkW + IPersistFile (requires an initialised COM apartment, see `tasks::Com`).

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
    // SAFETY: COM initialised by the caller; all strings NUL-terminated and alive across the calls.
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
