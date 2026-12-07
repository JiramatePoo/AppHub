//! Common dialogs (IFileOpenDialog). Requires a COM apartment on the calling thread (`tasks::Com`).

use std::path::PathBuf;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::core::PCWSTR;

/// Lets the user pick a JSON file to open (`save = false`) or a place to save one (`save = true`, with a suggested
/// name). Windows remembers the last folder per app. `None` when cancelled.
pub fn pick_json(owner: isize, title: &str, save: bool, suggested: &str) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FileSaveDialog, IFileDialog, IFileSaveDialog,
    };
    use windows::core::Interface;
    let t: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    let name: Vec<u16> = "App set (*.json)".encode_utf16().chain(Some(0)).collect();
    let spec: Vec<u16> = "*.json".encode_utf16().chain(Some(0)).collect();
    let ext: Vec<u16> = "json".encode_utf16().chain(Some(0)).collect();
    let sug: Vec<u16> = suggested.encode_utf16().chain(Some(0)).collect();
    let filters = [COMDLG_FILTERSPEC {
        pszName: PCWSTR(name.as_ptr()),
        pszSpec: PCWSTR(spec.as_ptr()),
    }];
    // SAFETY: COM initialised by the caller; strings outlive the dialog; the result string is freed.
    unsafe {
        let dlg: IFileDialog = if save {
            CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)
                .ok()?
                .cast()
                .ok()?
        } else {
            CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                .ok()?
                .cast()
                .ok()?
        };
        let opts = dlg.GetOptions().ok()?;
        dlg.SetOptions(
            opts | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | if save { FOS_OVERWRITEPROMPT } else { Default::default() },
        )
        .ok()?;
        dlg.SetTitle(PCWSTR(t.as_ptr())).ok()?;
        dlg.SetFileTypes(&filters).ok()?;
        dlg.SetDefaultExtension(PCWSTR(ext.as_ptr())).ok()?;
        if save && !suggested.is_empty() {
            dlg.SetFileName(PCWSTR(sug.as_ptr())).ok()?;
        }
        dlg.Show(Some(HWND(owner as *mut _))).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// Lets the user pick a folder. `None` when cancelled or on error.
pub fn pick_folder(owner: isize, title: &str) -> Option<PathBuf> {
    let t: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    // SAFETY: COM initialised by the caller; the returned path string is freed with CoTaskMemFree.
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dlg.GetOptions().ok()?;
        dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        dlg.SetTitle(PCWSTR(t.as_ptr())).ok()?;
        dlg.Show(Some(HWND(owner as *mut _))).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}
