//! Restore point before any install of the run (installs declare `after: ["restore_point"]`). Windows itself skips a
//! new point within 24 h of the last one; `SRSetRestorePointW` then returns TRUE with the previous sequence number.
//! Afterwards only the newest `keep` restore points stay (setting "Restore points to keep", 0 = no limit): Windows has no
//! count limit of its own, only the System Protection disk space.

use apphub_engine::{Needs, Step, StepCtx, StepResult};
use apphub_win::{system, tasks::Com, wmi::Wmi};

pub struct RestorePoint {
    /// Restore points to keep (0 = no limit).
    pub keep: u32,
}

/// Every restore point: (sequence number, creation time in Unix seconds). `None` when WMI can't be read.
fn points() -> Option<Vec<(i64, i64)>> {
    let w = Wmi::connect(r"root\default").ok()?;
    Some(
        w.query("SELECT SequenceNumber, CreationTime FROM SystemRestore")
            .ok()?
            .iter()
            .filter_map(|o| {
                Some((
                    o.num("SequenceNumber")?,
                    crate::util::cim_to_unix(&o.text("CreationTime")?)?,
                ))
            })
            .collect(),
    )
}

/// Sequence numbers to delete so that the newest `keep` stay (oldest first). `keep` 0 = none.
pub fn to_remove(seqs: &[i64], keep: u32) -> Vec<i64> {
    if keep == 0 {
        return Vec::new();
    }
    let mut s: Vec<i64> = seqs.to_vec();
    s.sort_unstable();
    s.dedup();
    let extra = s.len().saturating_sub(keep as usize);
    s.truncate(extra);
    s
}

impl RestorePoint {
    /// Deletes the oldest points beyond `keep`. Returns a sentence for the step text, `None` when nothing was to do.
    fn prune(&self, dry: bool) -> Option<(String, bool)> {
        if self.keep == 0 {
            return None;
        }
        let Some(all) = points() else {
            return Some(("Couldn't list the restore points, so none were deleted.".into(), false));
        };
        let seqs: Vec<i64> = all.iter().map(|(s, _)| *s).collect();
        let old = to_remove(&seqs, self.keep);
        if old.is_empty() {
            return None;
        }
        let n = apphub_core::names::count(old.len() as u64, "older restore point");
        if dry {
            return Some((format!("Would delete {n} (keeps {}).", self.keep), true));
        }
        let mut failed = Vec::new();
        let mut removed = 0u64;
        for seq in &old {
            match u32::try_from(*seq)
                .map_err(|_| apphub_win::WinError(87))
                .and_then(system::remove_restore_point)
            {
                Ok(()) => removed += 1,
                Err(e) => failed.push(format!("{seq} ({e})")),
            }
        }
        apphub_core::log::info(&format!(
            "restore_point: kept {}, deleted {removed} of {:?}",
            self.keep, old
        ));
        let done = apphub_core::names::count(removed, "older restore point");
        if failed.is_empty() {
            Some((format!("Deleted {done} (keeps {}).", self.keep), true))
        } else {
            Some((format!("Deleted {done}; couldn't delete {}.", failed.join(", ")), false))
        }
    }
}

/// Adds the prune sentence to a successful result (a failed delete turns it into a warning).
fn with_prune(mut r: StepResult, prune: Option<(String, bool)>, deleted_change: bool) -> StepResult {
    let Some((text, ok)) = prune else { return r };
    r.summary = format!("{} {text}", r.summary);
    if !ok {
        r.status = apphub_engine::Status::Warn;
    } else if deleted_change && text.starts_with("Deleted") {
        r = r.with_change(text.trim_end_matches('.').to_string());
    }
    r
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
        let dry = ctx.dry_run();
        let before = points().and_then(|p| p.into_iter().max_by_key(|(seq, _)| *seq));
        let now = apphub_core::time::now_unix();
        if let Some((_, when)) = before
            && now - when < 24 * 3600
            && when <= now
        {
            let r = StepResult::ok(format!(
                "A recent restore point exists ({}).",
                apphub_core::time::iso_utc(when)
            ));
            return with_prune(r, self.prune(dry), !dry);
        }
        let state = match protection {
            Some(true) => "on",
            _ => "unknown",
        };
        if dry {
            let r = StepResult::ok(format!("Would create a restore point (System Protection: {state})."));
            return with_prune(r, self.prune(true), false);
        }
        ctx.progress(None, "Creating a restore point…");
        match system::create_restore_point("App Hub (before updates)") {
            Ok(seq) if before.is_none_or(|(old, _)| seq != old) => {
                let r = StepResult::ok("Restore point created.").with_change("Restore point created");
                ctx.progress(None, "Deleting older restore points…");
                with_prune(r, self.prune(false), true)
            }
            // Not created / failed: nothing is deleted, so the safety net never shrinks without a new point.
            Ok(_) => StepResult::warn("Windows didn't create a restore point (it limits how often they're made)."),
            Err(e) => StepResult::failed(format!("Couldn't create a restore point ({e})")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest() {
        assert_eq!(to_remove(&[5, 1, 3, 4, 2], 3), vec![1, 2]);
        assert_eq!(to_remove(&[1, 2, 3], 3), Vec::<i64>::new(), "exact limit");
        assert_eq!(to_remove(&[1, 2], 15), Vec::<i64>::new());
        assert_eq!(to_remove(&[], 15), Vec::<i64>::new());
        assert_eq!(to_remove(&[1, 2, 3], 0), Vec::<i64>::new(), "0 = no limit");
        assert_eq!(to_remove(&[2, 2, 1, 3], 2), vec![1], "duplicates counted once");
    }
}
