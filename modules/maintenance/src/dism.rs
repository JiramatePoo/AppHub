//! Component store cleanup (weekly): `dism.exe /Online /Cleanup-Image /StartComponentCleanup /English`, progress from
//! its redrawn percentage lines, 2-hour wait, never killed (interrupting servicing is worse; it keeps running on its
//! own). 0x800F0806 = waits for a restart (pending updates).

use crate::util::hex;
use apphub_engine::{Lock, Needs, Step, StepCtx, StepResult};
use apphub_win::{child, paths};
use std::time::Duration;

pub struct Dism;

/// Percentage in a DISM progress line (`[====  45.6%   ]`).
pub fn percent(line: &str) -> Option<f32> {
    let i = line.find('%')?;
    let start = line[..i]
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map(|p| p + 1)
        .unwrap_or(0);
    line[start..i].parse().ok()
}

impl Step for Dism {
    fn id(&self) -> &'static str {
        "dism_cleanup"
    }
    fn title(&self) -> String {
        "Windows Update cleanup (DISM)".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: false,
        }
    }
    fn locks(&self) -> &[Lock] {
        &[Lock::CbsServicing]
    }
    fn after(&self) -> &[&'static str] {
        &["windows_update"]
    }
    fn killable(&self) -> bool {
        false
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        if ctx.dry_run() {
            return StepResult::ok("Would run Windows Update cleanup (DISM).");
        }
        let dism = paths::system_dir().join("dism.exe");
        ctx.progress(Some(0), "Windows Update cleanup (DISM). This can take 5 to 15 minutes…");
        let args = ["/Online", "/Cleanup-Image", "/StartComponentCleanup", "/English"];
        let mut on_line = |l: &str| {
            if let Some(p) = percent(l) {
                ctx.progress(Some(p as u8), format!("Windows Update cleanup (DISM) {}%", p as u8));
            }
        };
        match child::run(
            &dism,
            &args,
            Duration::from_secs(2 * 60 * 60),
            false,
            &|| false,
            &mut on_line,
        ) {
            Ok(e) if e.code.is_none() => StepResult::warn("Still running after 2 hours (left running)."),
            Ok(e) => match e.code.unwrap_or(1) {
                0 | 3010 => StepResult::ok("Component store cleaned.").with_change("Windows Update cleanup (DISM)"),
                0x800F_0806 => StepResult::ok("Restart required first (updates are pending)."),
                c => StepResult::warn(format!("{} ({})", e.last_line, hex(c))),
            },
            Err(e) => StepResult::failed(format!("Couldn't start DISM ({e}).")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::percent;

    #[test]
    fn progress_lines() {
        assert_eq!(
            percent("[==========                 18.7%                          ]"),
            Some(18.7)
        );
        assert_eq!(
            percent("[==========================100.0%==========================]"),
            Some(100.0)
        );
        assert_eq!(percent("The operation completed successfully."), None);
    }
}
