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

/// One restore point: (creation time in Unix seconds, sequence number). Ordered oldest first by time, then number:
/// sequence numbers are not documented to only grow, creation times are what "newest" means to the user.
type Point = (i64, i64);

/// Every restore point. `None` when WMI can't be read.
fn points() -> Option<Vec<Point>> {
    let w = Wmi::connect(r"root\default").ok()?;
    Some(
        w.query("SELECT SequenceNumber, CreationTime FROM SystemRestore")
            .ok()?
            .iter()
            .filter_map(|o| {
                Some((
                    crate::util::cim_to_unix(&o.text("CreationTime")?)?,
                    o.num("SequenceNumber")?,
                ))
            })
            .collect(),
    )
}

/// Sequence numbers to delete (oldest first) so that the newest `keep` stay; `keep` 0 = none. `protect` (the point
/// this run just made) is never deleted, whatever the clock says.
pub fn to_remove(points: &[Point], keep: u32, protect: Option<i64>) -> Vec<i64> {
    if keep == 0 {
        return Vec::new();
    }
    let mut p: Vec<Point> = points.to_vec();
    p.sort_unstable();
    p.dedup_by_key(|x| x.1);
    let extra = p.len().saturating_sub(keep as usize);
    p.truncate(extra);
    p.into_iter()
        .map(|(_, seq)| seq)
        .filter(|s| Some(*s) != protect)
        .collect()
}

/// `SRRemoveRestorePoint` answers ERROR_INVALID_DATA for a point that no longer exists (Windows dropped it meanwhile).
const GONE: u32 = 13;

/// What a prune did, for the step text.
#[derive(Debug, Default, PartialEq, Eq)]
struct Pruned {
    /// Points to delete were found (dry run: would be deleted).
    planned: usize,
    removed: u64,
    failed: u64,
    first_error: Option<String>,
    stopped: bool,
    list_failed: bool,
}

impl RestorePoint {
    /// Deletes the oldest points beyond `keep`. `extra_new`: a point that is about to be made counts too (dry run).
    fn prune(&self, ctx: &StepCtx, dry: bool, protect: Option<i64>, extra_new: bool) -> Pruned {
        let mut out = Pruned::default();
        if self.keep == 0 {
            return out;
        }
        let Some(all) = points() else {
            out.list_failed = true;
            return out;
        };
        let keep = if extra_new {
            self.keep.saturating_sub(1).max(1)
        } else {
            self.keep
        };
        let old = to_remove(&all, keep, protect);
        out.planned = old.len();
        if dry || old.is_empty() {
            return out;
        }
        for (i, seq) in old.iter().enumerate() {
            if ctx.cancelled() {
                out.stopped = true;
                break;
            }
            ctx.progress(
                Some((i * 100 / old.len()) as u8),
                format!("Deleting older restore points ({} of {})…", i + 1, old.len()),
            );
            match u32::try_from(*seq)
                .map_err(|_| apphub_win::WinError(87))
                .and_then(system::remove_restore_point)
            {
                Ok(()) => out.removed += 1,
                Err(apphub_win::WinError(GONE)) => {}
                Err(e) => {
                    out.failed += 1;
                    out.first_error.get_or_insert_with(|| e.to_string());
                    apphub_core::log::warn(&format!("restore_point: couldn't delete {seq} ({e})"));
                }
            }
        }
        apphub_core::log::info(&format!(
            "restore_point: keep {}, deleted {} of {:?}",
            self.keep, out.removed, old
        ));
        out
    }

    /// Adds what the prune did to the step result.
    fn with_prune(&self, mut r: StepResult, p: Pruned, dry: bool) -> StepResult {
        let count = |n: u64| apphub_core::names::count(n, "older restore point");
        let keeping = format!("keeping the newest {}", self.keep);
        let text = if p.list_failed {
            Some("Couldn't list the restore points, so none were deleted.".to_string())
        } else if p.planned == 0 {
            None
        } else if dry {
            Some(format!("Would delete {} ({keeping}).", count(p.planned as u64)))
        } else if p.failed > 0 {
            let err = p.first_error.clone().unwrap_or_default();
            Some(if p.removed == 0 {
                format!("Couldn't delete {} ({err}).", count(p.failed))
            } else {
                format!(
                    "Deleted {}; couldn't delete {} more ({err}).",
                    count(p.removed),
                    p.failed
                )
            })
        } else if p.stopped {
            Some(format!("Stopped after deleting {}.", count(p.removed)))
        } else if p.removed > 0 {
            Some(format!("Deleted {} ({keeping}).", count(p.removed)))
        } else {
            None
        };
        if let Some(t) = text {
            r.summary = format!("{} {t}", r.summary);
        }
        if p.list_failed || p.failed > 0 {
            r.status = apphub_engine::Status::Warn;
        }
        if !dry && p.removed > 0 {
            r = r.with_change(format!("Deleted {}", count(p.removed)));
        }
        r
    }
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
        let listed = points();
        // Newest by creation time (what Windows' 24 h rule and the user mean by "recent").
        let before = listed.as_ref().and_then(|p| p.iter().copied().max());
        let now = apphub_core::time::now_unix();
        if let Some((when, _)) = before
            && now - when < 24 * 3600
            && when <= now
        {
            let r = StepResult::ok(format!(
                "A recent restore point exists ({}).",
                apphub_core::time::iso_utc(when)
            ));
            // A point from the last day exists, so the newest `keep` still include a fresh one.
            return self.with_prune(r, self.prune(ctx, dry, None, false), dry);
        }
        let state = match protection {
            Some(true) => "on",
            _ => "unknown",
        };
        if dry {
            let r = StepResult::ok(format!("Would create a restore point (System Protection: {state})."));
            return self.with_prune(r, self.prune(ctx, true, None, true), true);
        }
        ctx.progress(None, "Creating a restore point…");
        match system::create_restore_point("App Hub (before updates)") {
            // Created when the number differs from the newest before; with no list before, Windows' answer can't be
            // told apart from a skip, so nothing is deleted then.
            Ok(seq) if before.is_none_or(|(_, old)| seq != old) => {
                let r = StepResult::ok("Restore point created.").with_change("Restore point created");
                if listed.is_none() {
                    return r;
                }
                self.with_prune(r, self.prune(ctx, false, Some(seq), false), false)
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
        // (time, seq)
        let p = [(50, 5), (10, 1), (30, 3), (40, 4), (20, 2)];
        assert_eq!(to_remove(&p, 3, None), vec![1, 2]);
        assert_eq!(to_remove(&p[..3], 3, None), Vec::<i64>::new(), "exact limit");
        assert_eq!(to_remove(&p, 15, None), Vec::<i64>::new());
        assert_eq!(to_remove(&[], 15, None), Vec::<i64>::new());
        assert_eq!(to_remove(&p, 0, None), Vec::<i64>::new(), "0 = no limit");
        assert_eq!(
            to_remove(&[(1, 2), (1, 2), (0, 1), (3, 3)], 2, None),
            vec![1],
            "duplicates counted once"
        );
    }

    #[test]
    fn order_is_by_creation_time_and_the_new_point_is_protected() {
        // Sequence numbers restarted: the newest point (time 90) has the lowest number.
        let p = [(10, 50), (20, 51), (90, 1)];
        assert_eq!(to_remove(&p, 2, None), vec![50]);
        // A wrong clock made the point just created look oldest: it is still kept.
        assert_eq!(to_remove(&[(1, 9), (50, 7), (60, 8)], 2, Some(9)), Vec::<i64>::new());
    }

    #[test]
    fn prune_texts() {
        let rp = RestorePoint { keep: 15 };
        let base = || StepResult::ok("Restore point created.");
        let t = |p: Pruned, dry: bool| rp.with_prune(base(), p, dry);

        let r = t(
            Pruned {
                planned: 3,
                removed: 3,
                ..Default::default()
            },
            false,
        );
        assert_eq!(
            r.summary,
            "Restore point created. Deleted 3 older restore points (keeping the newest 15)."
        );
        assert_eq!(r.status, apphub_engine::Status::Ok);
        assert_eq!(r.changes, vec!["Deleted 3 older restore points".to_string()]);

        let r = t(
            Pruned {
                planned: 1,
                ..Default::default()
            },
            true,
        );
        assert_eq!(
            r.summary,
            "Restore point created. Would delete 1 older restore point (keeping the newest 15)."
        );
        assert!(r.changes.is_empty());

        let e = || Some("Windows error 5 (0x00000005)".to_string());
        let r = t(
            Pruned {
                planned: 4,
                removed: 3,
                failed: 1,
                first_error: e(),
                ..Default::default()
            },
            false,
        );
        assert_eq!(
            r.summary,
            "Restore point created. Deleted 3 older restore points; couldn't delete 1 more (Windows error 5 (0x00000005))."
        );
        assert_eq!(r.status, apphub_engine::Status::Warn);
        assert_eq!(r.changes.len(), 1, "what was deleted is still listed");

        let r = t(
            Pruned {
                planned: 2,
                failed: 2,
                first_error: e(),
                ..Default::default()
            },
            false,
        );
        assert_eq!(
            r.summary,
            "Restore point created. Couldn't delete 2 older restore points (Windows error 5 (0x00000005))."
        );
        assert!(r.changes.is_empty());

        let r = t(
            Pruned {
                planned: 2,
                removed: 0,
                ..Default::default()
            },
            false,
        );
        assert_eq!(
            r.status,
            apphub_engine::Status::Ok,
            "points Windows dropped meanwhile are not failures"
        );
        assert_eq!(
            r.summary, "Restore point created.",
            "both were already gone (code 13): nothing to report"
        );

        let r = t(
            Pruned {
                planned: 5,
                removed: 1,
                stopped: true,
                ..Default::default()
            },
            false,
        );
        assert_eq!(
            r.summary,
            "Restore point created. Stopped after deleting 1 older restore point."
        );

        let r = t(
            Pruned {
                list_failed: true,
                ..Default::default()
            },
            false,
        );
        assert_eq!(r.status, apphub_engine::Status::Warn);
        assert!(
            r.summary
                .ends_with("Couldn't list the restore points, so none were deleted.")
        );

        assert_eq!(t(Pruned::default(), false).summary, "Restore point created.");
    }
}
