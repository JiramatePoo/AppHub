//! Microsoft Store apps through the `store` CLI (`store updates --apply true`; dry run `--apply false`, which only
//! lists). Fallback when the CLI is missing or fails: the documented MDM update scan (Store then updates in the
//! background).

use apphub_engine::{Lock, Needs, Step, StepCtx, StepResult};
use apphub_win::{child, package, tasks::Com, wmi::Wmi};
use std::time::Duration;

pub struct Store;

/// Store CLI output: app names from the box-drawn table (`│ Name │ Publisher │ Version │ Date │`) and the other
/// meaningful lines (prompts, "Checking for updates" and box borders removed).
pub fn parse_store_output(text: &str) -> (Vec<String>, Vec<String>) {
    let mut apps = Vec::new();
    let mut other = Vec::new();
    for raw in text.lines() {
        let l = raw.trim_matches(|c: char| c.is_whitespace());
        let l = l.rsplit('\r').next().unwrap_or(l).trim();
        if l.is_empty() {
            continue;
        }
        if let Some(rest) = l.strip_prefix('\u{2502}') {
            let first = rest.split('\u{2502}').next().unwrap_or("").trim();
            if !first.is_empty() && first != "Name" {
                apps.push(first.to_string());
            }
            continue;
        }
        let is_border = l.chars().next().is_some_and(|c| ('\u{2500}'..='\u{257F}').contains(&c));
        let noise = l.starts_with("Checking for updates")
            || l.contains("[y/n]")
            || l.contains("non-interactive")
            || l.contains("Store-managed updates")
            || l.contains("can be installed together");
        if !is_border && !noise {
            other.push(l.to_string());
        }
    }
    (apps, other)
}

fn mdm_scan() -> Result<(), String> {
    let _com = Com::init_mta();
    let w = Wmi::connect(r"root\cimv2\mdm\dmmap").map_err(|e| e.to_string())?;
    let objs = w
        .query("SELECT * FROM MDM_EnterpriseModernAppManagement_AppManagement01")
        .map_err(|e| e.to_string())?;
    let path = objs
        .first()
        .and_then(|o| o.text("__PATH"))
        .ok_or("no MDM app management instance")?;
    w.call(&path, "UpdateScanMethod").map_err(|e| e.to_string())
}

impl Step for Store {
    fn id(&self) -> &'static str {
        "store"
    }
    fn title(&self) -> String {
        "Microsoft Store apps".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: true,
        }
    }
    fn locks(&self) -> &[Lock] {
        &[Lock::AppPackages]
    }
    fn after(&self) -> &[&'static str] {
        &["restore_point"]
    }
    fn killable(&self) -> bool {
        false
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let why = match package::file_in_newest("Microsoft.WindowsStore_8wekyb3d8bbwe", "store.exe") {
            Some(store) => {
                ctx.progress(
                    None,
                    if ctx.dry_run() {
                        "Checking for Microsoft Store updates…"
                    } else {
                        "Checking for and installing Microsoft Store updates…"
                    },
                );
                let args = ["updates", "--apply", if ctx.dry_run() { "false" } else { "true" }];
                match child::run(
                    &store,
                    &args,
                    Duration::from_secs(30 * 60),
                    true,
                    &|| false,
                    &mut |_| {},
                ) {
                    Ok(e) if e.timed_out => {
                        return StepResult::warn(
                            "The Microsoft Store didn't finish in 30 minutes, so App Hub stopped it. Open Microsoft Store > Downloads to finish.",
                        );
                    }
                    Ok(e) => {
                        let (apps, other) = parse_store_output(&e.text);
                        let mut text = if apps.is_empty() {
                            other.join("; ")
                        } else {
                            format!(
                                "{}{}",
                                if ctx.dry_run() { "Available: " } else { "Updated: " },
                                apps.join(", ")
                            )
                        };
                        if text.chars().count() > 300 {
                            text = text.chars().take(300).collect::<String>() + "...";
                        }
                        if e.code == Some(0) {
                            let mut r = StepResult::ok(if text.is_empty() { "Done.".into() } else { text });
                            if !ctx.dry_run() {
                                r.changes = apps.iter().map(|a| format!("Store: {a}")).collect();
                            }
                            return r;
                        }
                        format!(
                            "Store CLI exit {}: {text}",
                            crate::util::hex(e.code.unwrap_or(u32::MAX))
                        )
                    }
                    Err(e) => format!("Store CLI: {e}"),
                }
            }
            None => "Store CLI not found".into(),
        };
        if ctx.dry_run() {
            return StepResult::ok(format!("Would start the Microsoft Store update check ({why})."));
        }
        match mdm_scan() {
            Ok(()) => StepResult::ok(format!(
                "Microsoft Store update check started. Apps update in the background ({why})."
            )),
            Err(e) => StepResult::warn(format!("Microsoft Store updates didn't start: {why}; check: {e}.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_capture_no_updates() {
        let (apps, other) = parse_store_output(include_str!("../tests/fixtures/store_none.txt"));
        assert!(apps.is_empty());
        assert_eq!(other, vec!["No updates found."]);
    }

    #[test]
    fn box_table_names() {
        let (apps, other) = parse_store_output(include_str!("../tests/fixtures/store_two_synthetic.txt"));
        assert_eq!(apps, vec!["Netflix", "ไลน์ (LINE)"]);
        assert!(other.is_empty(), "{other:?}");
    }
}
