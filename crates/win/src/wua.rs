//! Windows Update Agent (COM). Same rules as the old script: only what Windows would install by itself
//! (`BrowseOnly=0`), software only (no drivers), feature updates ("Upgrades" category) skipped. Needs a COM apartment
//! (MTA on worker threads); calls are synchronous and can take long.

use crate::{Result, WinError};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::UpdateAgent::*;
use windows::core::BSTR;

/// "Upgrades" classification (feature updates such as 26H2 -> 27H2).
pub const UPGRADES_CATEGORY: &str = "3689bdc8-b205-4af4-8d4b-a63924c5e9d5";
/// Search criteria for the maintenance run.
pub const CRITERIA_SOFTWARE: &str = "IsInstalled=0 and IsHidden=0 and BrowseOnly=0 and Type='Software'";

fn err(e: windows::core::Error) -> WinError {
    WinError(e.code().0 as u32)
}

/// One pending update.
pub struct Update {
    raw: IUpdate,
    pub title: String,
    pub feature_update: bool,
    pub downloaded: bool,
    /// `UpdateID` (GUID text): stable identity for hide/unhide from another thread or process.
    pub id: String,
    pub mandatory: bool,
    pub hidden: bool,
}

/// One entry of Windows Update's own history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub title: String,
    /// Unix seconds (from the OLE automation date WUA reports).
    pub unix: i64,
    /// 2 succeeded, 3 succeeded with errors, 4 failed, 5 aborted.
    pub result: i32,
}

/// Result of installing one update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallResult {
    Installed { reboot: bool },
    DownloadFailed(u32),
    InstallFailed(u32),
}

/// A Windows Update session.
pub struct Session(IUpdateSession);

impl Session {
    pub fn new(client_id: &str) -> Result<Self> {
        // SAFETY: COM initialised by the caller.
        unsafe {
            let s: IUpdateSession = CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER).map_err(err)?;
            let _ = s.SetClientApplicationID(&BSTR::from(client_id));
            Ok(Session(s))
        }
    }

    /// Updates matching `criteria`.
    pub fn search(&self, criteria: &str) -> Result<Vec<Update>> {
        // SAFETY: valid session; collections indexed within Count.
        unsafe {
            let searcher = self.0.CreateUpdateSearcher().map_err(err)?;
            let result = searcher.Search(&BSTR::from(criteria)).map_err(err)?;
            let coll = result.Updates().map_err(err)?;
            let n = coll.Count().map_err(err)?;
            let mut out = Vec::new();
            for i in 0..n {
                let u = coll.get_Item(i).map_err(err)?;
                let title = u.Title().map(|b| String::from_utf16_lossy(&b)).unwrap_or_default();
                let mut feature = title.contains("Feature update");
                if let Ok(cats) = u.Categories() {
                    for c in 0..cats.Count().unwrap_or(0) {
                        if let Ok(cat) = cats.get_Item(c)
                            && cat
                                .CategoryID()
                                .map(|b| String::from_utf16_lossy(&b).eq_ignore_ascii_case(UPGRADES_CATEGORY))
                                .unwrap_or(false)
                        {
                            feature = true;
                        }
                    }
                }
                let downloaded = u.IsDownloaded().map(|b| b.as_bool()).unwrap_or(false);
                let id = u
                    .Identity()
                    .and_then(|i| i.UpdateID())
                    .map(|b| String::from_utf16_lossy(&b))
                    .unwrap_or_default();
                let mandatory = u.IsMandatory().map(|b| b.as_bool()).unwrap_or(false);
                let hidden = u.IsHidden().map(|b| b.as_bool()).unwrap_or(false);
                out.push(Update {
                    raw: u,
                    title,
                    feature_update: feature,
                    downloaded,
                    id,
                    mandatory,
                    hidden,
                });
            }
            Ok(out)
        }
    }

    /// Downloads (when needed) and installs one update.
    pub fn install(&self, u: &Update) -> Result<InstallResult> {
        // SAFETY: valid session and update; a fresh one-item collection per call.
        unsafe {
            if !u.raw.EulaAccepted().map(|b| b.as_bool()).unwrap_or(true) {
                let _ = u.raw.AcceptEula();
            }
            let coll: IUpdateCollection =
                CoCreateInstance(&UpdateCollection, None, CLSCTX_INPROC_SERVER).map_err(err)?;
            coll.Add(&u.raw).map_err(err)?;
            if !u.raw.IsDownloaded().map(|b| b.as_bool()).unwrap_or(false) {
                let dl = self.0.CreateUpdateDownloader().map_err(err)?;
                dl.SetUpdates(&coll).map_err(err)?;
                let r = dl.Download().map_err(err)?;
                let code = r.ResultCode().map_err(err)?;
                if code != orcSucceeded && code != orcSucceededWithErrors {
                    let hr = r.GetUpdateResult(0).and_then(|x| x.HResult()).unwrap_or(0);
                    return Ok(InstallResult::DownloadFailed(hr as u32));
                }
            }
            let ins = self.0.CreateUpdateInstaller().map_err(err)?;
            ins.SetUpdates(&coll).map_err(err)?;
            let r = ins.Install().map_err(err)?;
            let code = r.ResultCode().map_err(err)?;
            if code == orcSucceeded || code == orcSucceededWithErrors {
                Ok(InstallResult::Installed {
                    reboot: r.RebootRequired().map(|b| b.as_bool()).unwrap_or(false),
                })
            } else {
                let hr = r.GetUpdateResult(0).and_then(|x| x.HResult()).unwrap_or(0);
                Ok(InstallResult::InstallFailed(hr as u32))
            }
        }
    }

    /// Hides or unhides an update (admin only; mandatory updates refuse with an error).
    pub fn set_hidden(&self, u: &Update, hidden: bool) -> Result<()> {
        // SAFETY: valid update.
        unsafe { u.raw.SetIsHidden(VARIANT_BOOL::from(hidden)).map_err(err) }
    }

    /// Hides or unhides the update with this `UpdateID` (found again by search). `Err(0x80070490)` = not found.
    pub fn set_hidden_by_id(&self, update_id: &str, hidden: bool) -> Result<()> {
        if update_id.is_empty() || !update_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            return Err(WinError(0x8007_0057));
        }
        let found = self.search(&format!("UpdateID='{update_id}'"))?;
        let u = found.first().ok_or(WinError(0x8007_0490))?;
        self.set_hidden(u, hidden)
    }

    /// The newest `max` entries of Windows Update's history.
    pub fn history(&self, max: i32) -> Result<Vec<HistoryEntry>> {
        // SAFETY: valid session; collection indexed within Count.
        unsafe {
            let s = self.0.CreateUpdateSearcher().map_err(err)?;
            let total = s.GetTotalHistoryCount().map_err(err)?;
            let n = total.min(max);
            if n <= 0 {
                return Ok(Vec::new());
            }
            let coll = s.QueryHistory(0, n).map_err(err)?;
            let mut out = Vec::new();
            for i in 0..coll.Count().map_err(err)? {
                let e = coll.get_Item(i).map_err(err)?;
                let title = e.Title().map(|b| String::from_utf16_lossy(&b)).unwrap_or_default();
                let date = e.Date().unwrap_or(0.0);
                let unix = ((date - 25_569.0) * 86_400.0) as i64;
                let result = e.ResultCode().map(|c| c.0).unwrap_or(0);
                out.push(HistoryEntry { title, unix, result });
            }
            Ok(out)
        }
    }
}

/// True when Windows reports a pending restart (Windows Update's own flag).
pub fn reboot_required() -> bool {
    // SAFETY: COM initialised by the caller.
    unsafe {
        CoCreateInstance::<_, ISystemInformation>(&SystemInformation, None, CLSCTX_INPROC_SERVER)
            .and_then(|s| s.RebootRequired())
            .map(|b| b.as_bool())
            .unwrap_or(false)
    }
}

/// Plain words for the update errors people actually hit (from the old script).
pub fn hint(hr: u32) -> Option<&'static str> {
    Some(match hr {
        0x8024_402C => "offline or proxy blocked",
        0x8007_2EE7 => "offline (name not resolved)",
        0x8007_2EFD => "offline",
        0x8024_0016 => "another install is running",
        0x8024_001E => "Windows Update service is shutting down",
        0x8024_0438 => "Windows Update service unreachable",
        _ => return None,
    })
}

/// Title without "(Version …)" and "- Current Channel…" noise.
pub fn short_title(t: &str) -> String {
    let mut s = t.to_string();
    if let Some(i) = s.find(" (Version ")
        && let Some(j) = s[i..].find(')')
    {
        s.replace_range(i..i + j + 1, "");
    }
    if let Some(i) = s.find(" - Current Channel") {
        s.truncate(i);
    }
    s.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_shortened() {
        assert_eq!(
            short_title(
                "Security Intelligence Update for Microsoft Defender Antivirus - KB2267602 (Version 1.441.12.0) - Current Channel (Broad)"
            ),
            "Security Intelligence Update for Microsoft Defender Antivirus - KB2267602"
        );
        assert_eq!(short_title("2026-12 Cumulative Update"), "2026-12 Cumulative Update");
    }

    #[test]
    fn hints() {
        assert_eq!(hint(0x8024_402C), Some("offline or proxy blocked"));
        assert_eq!(hint(1), None);
    }
}
