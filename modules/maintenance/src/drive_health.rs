//! Drive health: physical disk health status, temperature, wear, uncorrected read errors (WMI Storage namespace;
//! reliability counters need admin rights), and free space of fixed drives.

use crate::util::{Config, format_size};
use apphub_engine::{Needs, Step, StepCtx, StepResult};
use apphub_win::{system, tasks::Com, wmi::Wmi};

pub struct DriveHealth {
    pub cfg: Config,
}

fn health_word(code: i64) -> &'static str {
    match code {
        0 => "Healthy",
        1 => "Warning",
        2 => "Unhealthy",
        _ => "Unknown",
    }
}

impl Step for DriveHealth {
    fn id(&self) -> &'static str {
        "drive_health"
    }
    fn title(&self) -> String {
        "Drive health".into()
    }
    fn needs(&self) -> Needs {
        Needs {
            admin: true,
            network: false,
        }
    }
    fn run(&self, ctx: &StepCtx) -> StepResult {
        let _com = Com::init_mta();
        let (mut issues, mut info) = (Vec::new(), Vec::new());
        match Wmi::connect(r"root\Microsoft\Windows\Storage") {
            Ok(w) => {
                // Counters are reached through each disk's association (a plain query of the counter class returns
                // nothing, seen in the first real run 2026-12-07); this is what Get-StorageReliabilityCounter does.
                for d in w.query("SELECT * FROM MSFT_PhysicalDisk").unwrap_or_default() {
                    if ctx.cancelled() {
                        return StepResult::cancelled();
                    }
                    let name = d.text("FriendlyName").unwrap_or_else(|| "Disk".into());
                    let health = health_word(d.num("HealthStatus").unwrap_or(5));
                    if health != "Healthy" {
                        issues.push(format!("{name} health is {health}"));
                    }
                    let counters = d
                        .text("__PATH")
                        .and_then(|p| {
                            w.query(&format!(
                                "ASSOCIATORS OF {{{p}}} WHERE ResultClass = MSFT_StorageReliabilityCounter"
                            ))
                            .ok()
                        })
                        .unwrap_or_default();
                    if counters.is_empty() {
                        apphub_core::log::info(&format!("drive_health: no reliability counters for {name}"));
                    }
                    let rc = counters.first();
                    let temp = rc.and_then(|c| c.num("Temperature")).filter(|t| *t > 0);
                    let wear = rc.and_then(|c| c.num("Wear"));
                    if let Some(t) = temp
                        && t >= self.cfg.max_drive_temp_c as i64
                    {
                        issues.push(format!("{name} is {t} °C"));
                    }
                    if let Some(wr) = wear
                        && wr >= self.cfg.max_wear_percent as i64
                    {
                        issues.push(format!("{name} wear {wr}%"));
                    }
                    if let Some(e) = rc.and_then(|c| c.num("ReadErrorsUncorrected")).filter(|e| *e > 0) {
                        issues.push(format!("{name} has {e} uncorrected read errors"));
                    }
                    info.push(format!(
                        "{name} {health}, {}, wear {}",
                        temp.map(|t| format!("{t} C")).unwrap_or("n/a".into()),
                        wear.map(|w| format!("{w}%")).unwrap_or("n/a".into())
                    ));
                }
            }
            Err(e) => issues.push(format!("couldn't read drive health ({e})")),
        }
        for d in system::fixed_drives() {
            let pct = (d.free as f64 / d.total as f64 * 100.0) as u8;
            info.push(format!("{}: {} free ({pct}%)", d.letter, format_size(d.free)));
            if pct < self.cfg.min_free_percent {
                issues.push(format!("{}: only {pct}% free", d.letter));
            }
        }
        if issues.is_empty() {
            StepResult::ok(info.join("; "))
        } else {
            StepResult::warn(format!("{}. ({})", issues.join("; "), info.join("; ")))
        }
    }
}
