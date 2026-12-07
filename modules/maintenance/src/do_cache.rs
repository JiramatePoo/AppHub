//! Delivery Optimization cache (weekly) through the documented `Delete-DeliveryOptimizationCache` cmdlet (no other
//! documented API exists, docs/PLAN.md C6). Skipped quietly while something downloads. Windows PowerShell is started by
//! full path from System32 with `-NoProfile`, in the elevated process's clean environment.

use apphub_engine::{Lock, Needs, Step, StepCtx, StepResult};
use apphub_win::{child, paths};
use std::time::Duration;

pub struct DoCache;

const SCRIPT: &str = "$a = @(Get-DeliveryOptimizationStatus -WarningAction SilentlyContinue -ErrorAction SilentlyContinue | \
Where-Object { \"$($_.Status)\" -match 'Download' }); if ($a.Count) { 'APPHUB:BUSY' } else { try { \
Delete-DeliveryOptimizationCache -Force -ErrorAction Stop; 'APPHUB:DONE' } catch { 'APPHUB:ERR ' + $_.Exception.Message } }";

const DRY: &str = "$a = @(Get-DeliveryOptimizationStatus -WarningAction SilentlyContinue -ErrorAction SilentlyContinue | \
Where-Object { \"$($_.Status)\" -match 'Download' }); if ($a.Count) { 'APPHUB:BUSY' } else { 'APPHUB:IDLE' }";

impl Step for DoCache {
    fn id(&self) -> &'static str {
        "do_cache"
    }
    fn title(&self) -> String {
        "Delivery Optimization cache".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: false,
        }
    }
    fn locks(&self) -> &[Lock] {
        &[Lock::DeliveryOptCache]
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let ps = paths::system_dir().join(r"WindowsPowerShell\v1.0\powershell.exe");
        let script = if ctx.dry_run() { DRY } else { SCRIPT };
        let args = [
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ];
        ctx.progress(None, "Clearing the Delivery Optimization cache…");
        let out = match child::run(
            &ps,
            &args,
            Duration::from_secs(10 * 60),
            true,
            &|| ctx.cancelled(),
            &mut |_| {},
        ) {
            Ok(o) => o,
            Err(e) => return StepResult::warn(format!("Couldn't run Windows PowerShell ({e}).")),
        };
        let marker = out
            .text
            .lines()
            .find(|l| l.starts_with("APPHUB:"))
            .unwrap_or("")
            .to_string();
        match marker.as_str() {
            "APPHUB:BUSY" => StepResult::ok("Skipped because a download is in progress."),
            "APPHUB:IDLE" => StepResult::ok("Would clear the Delivery Optimization cache."),
            "APPHUB:DONE" => StepResult::ok("Cache cleared.").with_change("Delivery Optimization cache cleared"),
            m if m.starts_with("APPHUB:ERR") => StepResult::warn(format!(
                "Delivery Optimization: {}",
                m.trim_start_matches("APPHUB:ERR ").trim()
            )),
            _ => StepResult::warn(format!("Delivery Optimization: no result ({}).", out.last_line)),
        }
    }
}
