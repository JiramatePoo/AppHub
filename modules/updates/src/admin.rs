//! Machine-wide Updates changes, run by the elevated admin helper (ADR 0011). Every function checks its argument again
//! and reads current state from the system itself; nothing the user window saw is trusted.

use crate::policy;
use apphub_core::action::{valid_package_id, valid_update_id};
use apphub_core::log;
use apphub_win::reg::{self, Root};
use apphub_win::{tasks::Com, wua};

const KEY: &str = r"SOFTWARE\AppHub";
const VALUE: &str = "ExcludedApps";

fn excluded() -> Vec<String> {
    reg::get_multi(Root::LocalMachine, KEY, VALUE).unwrap_or_default()
}

const MAX_EXCLUDED: usize = 500;

/// Adds a winget id to the auto-run exclusions (idempotent).
pub fn exclude(id: &str) -> Result<String, String> {
    if !valid_package_id(id) {
        return Err("Not a winget package ID".into());
    }
    let mut list = excluded();
    if !list.iter().any(|x| x.eq_ignore_ascii_case(id)) {
        // Bounded: any program can send this without a prompt (ADR 0011); a few hundred apps is far more than a PC has.
        if list.len() >= MAX_EXCLUDED {
            return Err(format!("Too many excluded apps (at most {MAX_EXCLUDED})"));
        }
        list.push(id.to_string());
        reg::set_multi(Root::LocalMachine, KEY, VALUE, &list).map_err(|e| e.to_string())?;
    }
    log::info(&format!("updates: {id} excluded from the auto-run"));
    Ok(format!("{id} excluded from the auto-run"))
}

/// Removes an id that is already in the exclusions (nothing else can be removed).
pub fn include(id: &str) -> Result<String, String> {
    let mut list = excluded();
    let before = list.len();
    list.retain(|x| !x.eq_ignore_ascii_case(id));
    if list.len() == before {
        return Err(format!("{id} isn't excluded"));
    }
    reg::set_multi(Root::LocalMachine, KEY, VALUE, &list).map_err(|e| e.to_string())?;
    log::info(&format!("updates: {id} included in the auto-run again"));
    Ok(format!("{id} included in the auto-run again"))
}

/// Hides or unhides a Windows update found again by its id in a fresh Windows Update search.
pub fn set_hidden(id: &str, hide: bool) -> Result<String, String> {
    if !valid_update_id(id) {
        return Err("Not a Windows Update ID".into());
    }
    let _com = Com::init_mta();
    let what = if hide { "hidden" } else { "unhidden" };
    wua::Session::new("AppHub")
        .and_then(|s| s.set_hidden_by_id(id, hide))
        .map_err(|e| format!("{e} (required updates can't be hidden)"))?;
    log::info(&format!("updates: Windows update {id} {what}"));
    Ok(format!("Windows update {what}"))
}

fn after_policy(r: apphub_win::Result<()>, what: &str) -> Result<String, String> {
    r.map_err(|e| format!("{what}: {e}"))?;
    log::info(&format!(
        "updates: {what}; Windows Update policy state now {:?}",
        policy::policy_state()
    ));
    Ok(what.to_string())
}

pub fn drivers(on: bool) -> Result<String, String> {
    after_policy(
        policy::set_drivers_excluded(on),
        if on {
            "Drivers excluded from Windows Update"
        } else {
            "Drivers included again"
        },
    )
}

pub fn hold(on: bool) -> Result<String, String> {
    after_policy(
        policy::set_feature_hold(on),
        if on {
            "Windows version hold set"
        } else {
            "Windows version hold removed"
        },
    )
}
