//! Windows Update (WUA): only what Windows would install by itself, software only, feature updates skipped. Installs
//! one update at a time so a failure names the update. Never killed (an interrupted servicing operation is worse).

use crate::util::hex;
use apphub_engine::{Lock, Needs, Step, StepCtx, StepResult};
use apphub_win::{tasks::Com, wua};

pub struct WindowsUpdate;

impl Step for WindowsUpdate {
    fn id(&self) -> &'static str {
        "windows_update"
    }
    fn title(&self) -> String {
        "Windows Update".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: true,
        }
    }
    fn locks(&self) -> &[Lock] {
        // Downloads go through Delivery Optimization: its cache cleanup must not run at the same time.
        &[Lock::CbsServicing, Lock::DeliveryOptCache]
    }
    fn after(&self) -> &[&'static str] {
        &["restore_point"]
    }
    fn killable(&self) -> bool {
        false
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let _com = Com::init_mta();
        let pending_before = wua::reboot_required();
        ctx.progress(None, "Checking for updates…");
        let session = match wua::Session::new("AppHub") {
            Ok(s) => s,
            Err(e) => return StepResult::failed(format!("Windows Update isn't available ({e}).")),
        };
        let found = match session.search(wua::CRITERIA_SOFTWARE) {
            Ok(f) => f,
            Err(e) => {
                let why = wua::hint(e.0)
                    .map(|h| format!("{h} ({})", hex(e.0)))
                    .unwrap_or_else(|| hex(e.0));
                return StepResult::warn(format!("Couldn't check for updates: {why}."));
            }
        };
        let (skipped, todo): (Vec<_>, Vec<_>) = found.into_iter().partition(|u| u.feature_update);
        let note = if skipped.is_empty() {
            String::new()
        } else {
            format!(
                " Skipped (version jump): {}.",
                skipped.iter().map(|u| u.title.as_str()).collect::<Vec<_>>().join("; ")
            )
        };
        let restart_reason = |r: StepResult, reboot: bool| {
            if reboot || pending_before {
                r.with_restart("Windows Update: restart required to finish installing updates")
            } else {
                r
            }
        };
        if todo.is_empty() {
            return restart_reason(StepResult::ok(format!("You're up to date.{note}")), false);
        }
        if ctx.dry_run() {
            let names: Vec<String> = todo.iter().map(|u| wua::short_title(&u.title)).collect();
            return StepResult::ok(format!("Would install: {}.{note}", names.join("; ")));
        }
        let n = todo.len();
        let (mut ok, mut reboot, mut failed, mut changes) = (0, false, Vec::new(), Vec::new());
        for (i, u) in todo.iter().enumerate() {
            let name = wua::short_title(&u.title);
            ctx.progress(
                Some((i * 100 / n) as u8),
                format!("Installing {} of {n}: {name}", i + 1),
            );
            match session.install(u) {
                Ok(wua::InstallResult::Installed { reboot: r }) => {
                    ok += 1;
                    reboot |= r;
                    changes.push(format!("Windows: {name}"));
                }
                Ok(wua::InstallResult::DownloadFailed(hr)) => failed.push(format!("{name} (download {})", hex(hr))),
                Ok(wua::InstallResult::InstallFailed(hr)) => failed.push(format!("{name} ({})", hex(hr))),
                Err(e) => failed.push(format!("{name} ({})", wua::hint(e.0).unwrap_or("error"))),
            }
        }
        let msg = format!(
            "{ok} of {n} installed{}.",
            if reboot { ", restart required" } else { "" }
        );
        let mut r = if failed.is_empty() {
            StepResult::ok(format!("{msg}{note}"))
        } else {
            StepResult::warn(format!("{msg} Failed: {}.{note}", failed.join("; ")))
        };
        r.changes = changes;
        restart_reason(r, reboot)
    }
}
