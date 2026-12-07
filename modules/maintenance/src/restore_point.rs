//! Restore point before any install of the run (installs declare `after: ["restore_point"]`). Windows itself skips a
//! new point within 24 h of the last one; `SRSetRestorePointW` then returns TRUE with the previous sequence number.

use apphub_engine::{Needs, Step, StepCtx, StepResult};
use apphub_win::{system, tasks::Com, wmi::Wmi};

pub struct RestorePoint;

/// Newest restore point (sequence number, creation time in Unix seconds).
fn newest() -> Option<(i64, i64)> {
    let w = Wmi::connect(r"root\default").ok()?;
    w.query("SELECT SequenceNumber, CreationTime FROM SystemRestore")
        .ok()?
        .iter()
        .filter_map(|o| {
            Some((
                o.num("SequenceNumber")?,
                crate::util::cim_to_unix(&o.text("CreationTime")?)?,
            ))
        })
        .max_by_key(|(seq, _)| *seq)
}

impl Step for RestorePoint {
    fn id(&self) -> &'static str {
        "restore_point"
    }
    fn title(&self) -> String {
        "Restore point".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: false,
        }
    }
    fn killable(&self) -> bool {
        false
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let _com = Com::init_mta();
        let letter = apphub_win::paths::windows_dir()
            .to_string_lossy()
            .chars()
            .next()
            .unwrap_or('C');
        let protection = system::system_protection_on(letter);
        if protection == Some(false) {
            return StepResult::warn(format!(
                "System Protection is off for {letter}:, so no restore point was made. To turn it on, search Start for 'Create a restore point', select {letter}:, then Configure."
            ));
        }
        let before = newest();
        let now = apphub_core::time::now_unix();
        if let Some((_, when)) = before
            && now - when < 24 * 3600
            && when <= now
        {
            return StepResult::ok(format!(
                "A recent restore point exists ({}).",
                apphub_core::time::iso_utc(when)
            ));
        }
        let state = match protection {
            Some(true) => "on",
            _ => "unknown",
        };
        if ctx.dry_run() {
            return StepResult::ok(format!("Would create a restore point (System Protection: {state})."));
        }
        ctx.progress(None, "Creating a restore point…");
        match system::create_restore_point("App Hub (before updates)") {
            Ok(seq) if before.is_none_or(|(old, _)| seq != old) => {
                StepResult::ok("Restore point created.").with_change("Restore point created")
            }
            Ok(_) => StepResult::warn("Windows didn't create a restore point (it limits how often they're made)."),
            Err(e) => StepResult::failed(format!("Couldn't create a restore point ({e})")),
        }
    }
}
