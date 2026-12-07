//! Windows Update policies App Hub can set (through the elevated admin helper): "never include drivers" and "stay on the current Windows version".
//! Microsoft documents both for Pro/Enterprise/Education; Home support is tested on the PC (Step 8) and recorded in
//! HKLM. When AppHub created the policy key itself, removing the last value removes the key (absent vs 0, C8).

use apphub_win::reg::{self, Root};
use apphub_win::{Result, WinError};

pub const KEY: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";
const STATE: &str = r"SOFTWARE\Microsoft\WindowsUpdate\UpdatePolicy\PolicyState";
const APPHUB: &str = r"SOFTWARE\AppHub";

pub fn drivers_excluded() -> bool {
    reg::get_dword(Root::LocalMachine, KEY, "ExcludeWUDriversInQualityUpdate") == Some(1)
}

/// The version AppHub holds, when the hold is set.
pub fn feature_hold() -> Option<String> {
    (reg::get_dword(Root::LocalMachine, KEY, "TargetReleaseVersion") == Some(1))
        .then(|| reg::get_string(Root::LocalMachine, KEY, "TargetReleaseVersionInfo").unwrap_or_default())
}

/// This Windows version (`26H2`).
pub fn current_version() -> String {
    reg::get_string(
        Root::LocalMachine,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "DisplayVersion",
    )
    .unwrap_or_default()
}

/// Set when the Step 8 test showed Home ignores the version hold: the control is then hidden.
pub fn feature_hold_unsupported() -> bool {
    reg::get_dword(Root::LocalMachine, APPHUB, "FeatureHoldUnsupported") == Some(1)
}

fn before_write() {
    if reg::key_missing(Root::LocalMachine, KEY)
        && let Err(e) = reg::set_dword(Root::LocalMachine, APPHUB, "CreatedWuPolicyKey", 1)
    {
        apphub_core::log::warn(&format!(
            "updates: couldn't note that App Hub created the policy key ({e})"
        ));
    }
}

fn after_remove() {
    let created = reg::get_dword(Root::LocalMachine, APPHUB, "CreatedWuPolicyKey") == Some(1);
    if created && reg::value_count(Root::LocalMachine, KEY) == Some(0) {
        if let Err(e) = reg::delete_tree(Root::LocalMachine, KEY) {
            apphub_core::log::warn(&format!("updates: couldn't remove the empty policy key ({e})"));
        }
        let _ = reg::delete_value(Root::LocalMachine, APPHUB, "CreatedWuPolicyKey");
    }
}

pub fn set_drivers_excluded(on: bool) -> Result<()> {
    if on {
        before_write();
        reg::set_dword(Root::LocalMachine, KEY, "ExcludeWUDriversInQualityUpdate", 1)
    } else {
        reg::delete_value(Root::LocalMachine, KEY, "ExcludeWUDriversInQualityUpdate")?;
        after_remove();
        Ok(())
    }
}

/// Holds Windows on its current feature version (ProductVersion + TargetReleaseVersion + TargetReleaseVersionInfo).
pub fn set_feature_hold(on: bool) -> Result<()> {
    if on {
        let v = current_version();
        if v.is_empty() {
            return Err(WinError(0x8007_0490));
        }
        before_write();
        reg::set_string(Root::LocalMachine, KEY, "ProductVersion", "Windows 11")?;
        reg::set_dword(Root::LocalMachine, KEY, "TargetReleaseVersion", 1)?;
        reg::set_string(Root::LocalMachine, KEY, "TargetReleaseVersionInfo", &v)
    } else {
        for n in ["TargetReleaseVersion", "TargetReleaseVersionInfo", "ProductVersion"] {
            reg::delete_value(Root::LocalMachine, KEY, n)?;
        }
        after_remove();
        Ok(())
    }
}

/// What Windows Update itself reports as applied (`UpdatePolicy\PolicyState`), as `name=value` text; used to verify
/// that this edition reads a policy.
pub fn policy_state() -> Vec<String> {
    let mut out = Vec::new();
    for name in [
        "ExcludeWUDrivers",
        "ExcludeWUDriversInQualityUpdate",
        "ProductVersion",
        "TargetReleaseVersion",
        "TargetReleaseVersionInfo",
        "TargetProductVersion",
    ] {
        if let Some(d) = reg::get_dword(Root::LocalMachine, STATE, name) {
            out.push(format!("{name}={d}"));
        } else if let Some(s) = reg::get_string(Root::LocalMachine, STATE, name) {
            out.push(format!("{name}={s}"));
        }
    }
    out
}
