//! Cleanup: Temp files older than `temp_age_days` (setting, default 1) (user Temp and Windows\Temp), the thumbnail cache (files in use
//! skipped), Recycle Bin. All deletes through the link-safe delete (`apphub_win::safe_delete`).

use crate::util::format_size;
use apphub_engine::{Needs, Step, StepCtx, StepResult};
use apphub_win::{paths, safe_delete, system};

pub struct Cleanup {
    pub temp_age_days: u32,
}

impl Step for Cleanup {
    fn id(&self) -> &'static str {
        "cleanup"
    }
    fn title(&self) -> String {
        "Temporary files, thumbnails, Recycle Bin".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: false,
        }
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let dry = ctx.dry_run();
        let stop = || ctx.cancelled();
        let (mut parts, mut notes, mut freed) = (Vec::new(), Vec::new(), 0u64);
        let days = self.temp_age_days.max(1);
        let day_ago = safe_delete::cutoff_days_ago(days as f64);

        ctx.progress(
            Some(5),
            format!(
                "Deleting temporary files older than {}…",
                apphub_core::names::count(days as u64, "day")
            ),
        );
        let profile = paths::user_profile().ok();
        let mut temp = 0u64;
        match &profile {
            Some(p) => temp += safe_delete::remove_old_files(&p.join(r"AppData\Local\Temp"), day_ago, dry, &stop).bytes,
            None => notes.push("your temporary files were skipped (profile folder not found)".to_string()),
        }
        temp += safe_delete::remove_old_files(&paths::windows_dir().join("Temp"), day_ago, dry, &stop).bytes;
        parts.push(format!("temp {}", format_size(temp)));
        freed += temp;
        if ctx.cancelled() {
            return StepResult::cancelled();
        }

        ctx.progress(Some(60), "Emptying the Recycle Bin…");
        let rb = system::recycle_bin_size();
        if rb > 0 {
            if dry {
                parts.push(format!("Recycle Bin {}", format_size(rb)));
                freed += rb;
            } else {
                match system::empty_recycle_bin() {
                    Ok(()) => {
                        parts.push(format!("Recycle Bin {}", format_size(rb)));
                        freed += rb;
                    }
                    Err(e) => notes.push(format!("Recycle Bin: {e}")),
                }
            }
        }

        ctx.progress(Some(80), "Clearing the thumbnail cache…");
        // Explorer keeps a few open: those are skipped quietly (expected).
        let (mut thumbs, mut locked) = (0u64, 0u32);
        if let Some(p) = &profile {
            let dir = p.join(r"AppData\Local\Microsoft\Windows\Explorer");
            let real = safe_delete::root_real(&dir);
            let cut = safe_delete::cutoff_days_ago(-1.0 / 1440.0); // now + 1 minute: every existing file
            for e in std::fs::read_dir(&dir)
                .map(|r| r.filter_map(|e| e.ok()).collect::<Vec<_>>())
                .unwrap_or_default()
            {
                let name = e.file_name().to_string_lossy().to_lowercase();
                if !(name.starts_with("thumbcache_") && name.ends_with(".db")) {
                    continue;
                }
                if dry {
                    thumbs += e.metadata().map(|m| m.len()).unwrap_or(0);
                    continue;
                }
                match real.as_deref().and_then(|r| safe_delete::delete(&e.path(), r, cut)) {
                    Some(n) => thumbs += n,
                    None => locked += 1,
                }
            }
        }
        parts.push(format!(
            "thumbnails {}{}",
            format_size(thumbs),
            if locked > 0 {
                format!(" ({locked} in use, skipped)")
            } else {
                String::new()
            }
        ));
        freed += thumbs;

        let verb = if dry { "Would free" } else { "Freed" };
        let msg = format!("{verb} {} ({}).", format_size(freed), parts.join(", "));
        let r = if notes.is_empty() {
            StepResult::ok(msg)
        } else {
            StepResult::warn(format!("{msg} Note: {}.", notes.join("; ")))
        };
        if dry || freed == 0 {
            r
        } else {
            r.with_freed(freed)
                .with_change(format!("Cleanup freed {}", format_size(freed)))
        }
    }
}
