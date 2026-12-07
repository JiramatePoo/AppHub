//! App updates through winget: list (pinned apps excluded by winget itself), then one exact upgrade per row with its
//! source and version; App Installer last (updating winget can end the run); cut-off ids and excluded apps skipped.
//! Never killed. Outcomes from the verified exit code list.

use apphub_engine::{Lock, Needs, Step, StepCtx, StepResult};
use apphub_winget::{Outcome, args, classify, codes::mentions_restart, rows, run};
use std::time::Duration;

pub struct WingetApps {
    pub excluded: Vec<String>,
}

impl Step for WingetApps {
    fn id(&self) -> &'static str {
        "winget"
    }
    fn title(&self) -> String {
        "App updates (winget)".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: true,
        }
    }
    fn locks(&self) -> &[Lock] {
        &[Lock::AppPackages, Lock::MsiInstall]
    }
    fn after(&self) -> &[&'static str] {
        &["restore_point"]
    }
    fn killable(&self) -> bool {
        false
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let Ok(wg) = run::winget() else {
            return StepResult::failed("winget isn't available. Get App Installer from the Microsoft Store.");
        };
        ctx.progress(None, "Checking for app updates…");
        let listed = match run::run(&wg, &args::upgrade_list(), Duration::from_secs(10 * 60), true, &|| {
            ctx.cancelled()
        }) {
            Ok(o) => o,
            Err(e) => return StepResult::failed(format!("Couldn't run winget ({e:?})")),
        };
        let list = rows::parse_upgrade(&listed.text);
        if list.rows.is_empty() {
            // No rows because the listing failed (offline, source error) is not "up to date".
            if listed.code != 0 && classify(listed.code) != Outcome::NoMatch {
                return StepResult::warn(format!("Couldn't check for app updates (winget: {}).", list.last_line));
            }
            let pins = if list.pinned > 0 {
                format!(
                    " {} not checked.",
                    apphub_core::names::count(list.pinned as u64, "pinned app")
                )
            } else {
                String::new()
            };
            return StepResult::ok(format!("All apps are up to date.{pins}"));
        }
        let mut queue: Vec<&rows::UpgradeRow> = list
            .rows
            .iter()
            .filter(|r| !self.excluded.iter().any(|x| x.eq_ignore_ascii_case(&r.id)))
            .collect();
        queue.sort_by_key(|r| r.id == "Microsoft.AppInstaller");
        let excluded = list.rows.len() - queue.len();
        if ctx.dry_run() {
            let names: Vec<String> = queue
                .iter()
                .map(|r| format!("{} {} -> {}", r.name, r.version, r.available))
                .collect();
            return StepResult::ok(format!("Would update: {}.", names.join("; ")));
        }
        let n = queue.len();
        let (mut ok, mut fails, mut changes, mut restart) = (0, Vec::new(), Vec::new(), None);
        let mut user_only: Vec<String> = Vec::new();
        for (i, r) in queue.iter().enumerate() {
            if ctx.cancelled() {
                fails.push(format!("{}: skipped (stopped)", r.name));
                continue;
            }
            ctx.progress(
                Some((i * 100 / n.max(1)) as u8),
                format!("{} ({} of {n})", r.name, i + 1),
            );
            let Ok(a) = args::upgrade_one(r) else {
                fails.push(format!(
                    "{}: unusual ID, so it can't update automatically. Update it manually",
                    r.name
                ));
                continue;
            };
            let out = match run::run(&wg, &a, Duration::from_secs(60 * 60), false, &|| false) {
                Ok(o) => o,
                Err(e) => {
                    fails.push(format!("{}: {e:?}", r.name));
                    continue;
                }
            };
            if out.still_running {
                // Its installer still runs: starting the next one would fail (MSI 1618) or collide.
                fails.push(format!(
                    "{}: still installing after 4 hours; the other apps are left for the next run",
                    r.name
                ));
                break;
            }
            match classify(out.code) {
                Outcome::Ok if mentions_restart(&out.text) => {
                    ok += 1;
                    restart = Some(format!("winget: {} needs a restart to finish", r.name));
                    changes.push(format!("{} {} -> {}", r.name, r.version, r.available));
                }
                Outcome::Ok => {
                    ok += 1;
                    changes.push(format!("{} {} -> {}", r.name, r.version, r.available));
                }
                Outcome::OkRestart => {
                    ok += 1;
                    restart = Some(format!("winget: {} needs a restart to finish", r.name));
                    changes.push(format!("{} {} -> {}", r.name, r.version, r.available));
                }
                Outcome::AlreadyCurrent | Outcome::Pinned => ok += 1,
                Outcome::RestartFirst => {
                    restart = Some(format!("winget: restart, then update {} again", r.name));
                    fails.push(format!("{}: restart, then run again", r.name));
                }
                Outcome::InUse => fails.push(format!("{}: the app is in use. Close it and run again", r.name)),
                Outcome::VersionGone => {
                    fails.push(format!("{}: that version is no longer offered. Check again", r.name))
                }
                Outcome::HashMismatch => fails.push(format!(
                    "{}: the installer failed its security check (hash mismatch), so it wasn't installed",
                    r.name
                )),
                Outcome::UserScope => user_only.push(r.name.clone()),
                _ => fails.push(format!(
                    "{}: {} ({})",
                    r.name,
                    out.text.lines().last().unwrap_or("no output").trim(),
                    crate::util::hex(out.code)
                )),
            }
        }
        let skipped = if excluded > 0 {
            format!(" {excluded} excluded.")
        } else {
            String::new()
        };
        let user_note = if user_only.is_empty() {
            String::new()
        } else {
            format!(
                " Installed for your account only (update them from Apps in the main window): {}.",
                user_only.join(", ")
            )
        };
        let msg = format!("{ok} of {n} updated.{skipped}{user_note}");
        let mut res = if fails.is_empty() {
            StepResult::ok(msg)
        } else {
            StepResult::warn(format!("{msg} Needs a look: {}.", fails.join("; ")))
        };
        res.changes = changes;
        res.restart = restart;
        res
    }
}
