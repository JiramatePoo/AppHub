//! Microsoft Defender: signature update, then a quick scan, through MpCmdRun from the newest platform folder
//! (admin-only `ProgramData\Microsoft\Windows Defender\Platform\<version>`, fallback Program Files). Skipped when
//! Defender is off or replaced. New threats are read from WMI (MpCmdRun only returns 0 or 2).

use crate::util::{hex, unix_to_cim};
use apphub_engine::{Lock, Needs, Skip, Step, StepCtx, StepResult};
use apphub_win::{child, paths, tasks::Com, wmi::Wmi};
use std::path::PathBuf;
use std::time::Duration;

pub struct Defender;

fn mpcmdrun() -> Option<PathBuf> {
    let platform = paths::program_data().ok()?.join(r"Microsoft\Windows Defender\Platform");
    let mut versions: Vec<(String, PathBuf)> = std::fs::read_dir(&platform)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| {
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        e.path().join("MpCmdRun.exe"),
                    )
                })
                .filter(|(_, p)| p.is_file())
                .collect()
        })
        .unwrap_or_default();
    versions.sort_by(|a, b| {
        let n = |s: &str| {
            s.split(['.', '-'])
                .map(|p| p.parse::<u64>().unwrap_or(0))
                .collect::<Vec<_>>()
        };
        n(&b.0).cmp(&n(&a.0))
    });
    versions.into_iter().map(|(_, p)| p).next().or_else(|| {
        let p = paths::program_files().ok()?.join(r"Windows Defender\MpCmdRun.exe");
        p.is_file().then_some(p)
    })
}

impl Step for Defender {
    fn id(&self) -> &'static str {
        "defender"
    }
    fn title(&self) -> String {
        "Microsoft Defender update and quick scan".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: true,
        }
    }
    fn locks(&self) -> &[Lock] {
        &[Lock::Defender]
    }
    fn after(&self) -> &[&'static str] {
        // Windows Update also delivers Defender signatures: scan with the newest ones.
        &["windows_update"]
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let _com = Com::init_mta();
        let status = Wmi::connect(r"root\Microsoft\Windows\Defender")
            .and_then(|w| w.query("SELECT AMRunningMode, AntivirusEnabled FROM MSFT_MpComputerStatus"));
        match status.as_ref().ok().and_then(|v| v.first()) {
            None => return StepResult::skipped(Skip::NotApplicable("Microsoft Defender isn't running.".into())),
            Some(s) => {
                let mode = s.text("AMRunningMode").unwrap_or_default();
                if mode != "Normal" || s.flag("AntivirusEnabled") == Some(false) {
                    return StepResult::skipped(Skip::NotApplicable(format!(
                        "Microsoft Defender isn't the active antivirus (mode: {mode})."
                    )));
                }
            }
        }
        let Some(exe) = mpcmdrun() else {
            return StepResult::skipped(Skip::NotApplicable(
                "Microsoft Defender's command-line tool (MpCmdRun.exe) wasn't found.".into(),
            ));
        };
        if ctx.dry_run() {
            return StepResult::ok("Would update security intelligence and run a quick scan.");
        }
        let start = apphub_core::time::now_unix();
        ctx.progress(None, "Updating security intelligence…");
        let sig = child::run(
            &exe,
            &["-SignatureUpdate"],
            Duration::from_secs(20 * 60),
            true,
            &|| ctx.cancelled(),
            &mut |_| {},
        );
        let sig_note = match &sig {
            Ok(e) if e.code == Some(0) => String::new(),
            Ok(e) => format!(
                " Security intelligence update: {} ({}).",
                e.last_line,
                hex(e.code.unwrap_or(u32::MAX))
            ),
            Err(e) => format!(" Security intelligence update: {e}."),
        };
        if ctx.cancelled() {
            return StepResult::cancelled();
        }
        ctx.progress(None, "Running a quick scan…");
        let scan = child::run(
            &exe,
            &["-Scan", "-ScanType", "1", "-ReturnHR"],
            Duration::from_secs(2 * 60 * 60),
            true,
            &|| ctx.cancelled(),
            &mut |_| {},
        );
        if ctx.cancelled() {
            return StepResult::cancelled();
        }
        let threats = Wmi::connect(r"root\Microsoft\Windows\Defender")
            .and_then(|w| {
                w.query(&format!(
                    "SELECT ThreatID FROM MSFT_MpThreatDetection WHERE InitialDetectionTime >= '{}'",
                    unix_to_cim(start - 60)
                ))
            })
            .map(|v| v.len())
            .unwrap_or(0);
        if threats > 0 {
            return StepResult::warn(format!(
                "{} found. Open Windows Security > Protection history.{sig_note}",
                apphub_core::names::count(threats as u64, "threat")
            ))
            .with_change(format!(
                "Microsoft Defender found {}",
                apphub_core::names::count(threats as u64, "threat")
            ));
        }
        match scan {
            Ok(e) if e.code == Some(0) => {
                let r = StepResult::ok(format!("No threats found.{sig_note}"));
                if sig_note.is_empty() {
                    r
                } else {
                    StepResult {
                        status: apphub_engine::Status::Warn,
                        ..r
                    }
                }
            }
            Ok(e) => StepResult::warn(format!(
                "Quick scan ended with {}.{sig_note}",
                hex(e.code.unwrap_or(u32::MAX))
            )),
            Err(e) => StepResult::failed(format!("Couldn't start the scan ({e}).")),
        }
    }
}
