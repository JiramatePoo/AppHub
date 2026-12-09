//! The elevated CPU temperature helper (ADR 0013): `AppHub.exe --admin sensors.n<id>`, started through the no-prompt
//! admin task by the Performance page every 20 s while the page is shown. The first instance becomes the sampler: it
//! loads PawnIO's signed AMD module once and writes `run\sensors` every second; later instances only renew its lease
//! (admin event) and exit. The sampler stops 45 s after the last renewal, or at once when App Hub updates itself.
//!
//! It reads nothing user-writable and takes no arguments: fixed SMN addresses from `sample::ccd_registers`, the CPU
//! identity from CPUID, the processor name from HKLM.

use crate::sample::{self, Sensors};
use apphub_core::{layout, log};
use apphub_win::instance::{self, AdminEvent, Claim};
use apphub_win::pawnio::{OpenError, PawnIo, PciLock};
use apphub_win::{cpu, files};
use std::time::{Duration, Instant};

/// PawnIO.Modules 0.2.12 (github.com/namazso/PawnIO.Modules, LGPL-2.1-or-later, `assets/LICENSE-PawnIO-Modules.txt`),
/// signed by its author; the driver refuses a changed blob. SHA-256 pinned in the tests.
const AMD_MODULE: &[u8] = include_bytes!("../assets/AMDFamily17.bin");
const TCTL: u32 = 0x5_9800;
const LEASE: Duration = Duration::from_secs(45);
/// Consecutive samples without the PCI lock (another tool busy) before the page is told.
const BUSY_LIMIT: u32 = 5;

/// True when this CPU is one the AMD module reads (Zen: family 0x17 to 0x1A).
pub fn supported(c: &cpu::CpuId) -> bool {
    c.amd && (0x17..=0x1A).contains(&c.family)
}

fn write(s: &Sensors) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WARNED: AtomicBool = AtomicBool::new(false);
    if let Err(e) = files::write_atomic(&layout::sensors_file(), s.render().as_bytes())
        && !WARNED.swap(true, Ordering::Relaxed)
    {
        log::warn(&format!("sensors: couldn't write the reading ({e})"));
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Runs the helper side of `Action::Sensors`. Returns the process exit code.
pub fn run() -> i32 {
    let renew = match AdminEvent::open("SensorsRenew") {
        Ok(e) => e,
        Err(e) => {
            log::warn(&format!("sensors: couldn't open the renew event ({e})"));
            return 0;
        }
    };
    let _guard = match instance::claim_admin("Sensors") {
        Ok(Claim::First(g)) => g,
        Ok(Claim::AlreadyRunning) => {
            renew.set();
            return 0;
        }
        Err(e) => {
            log::warn(&format!("sensors: couldn't check for a running sampler ({e})"));
            return 0;
        }
    };
    let id = cpu::id();
    if !supported(&id) {
        write(&Sensors::Unsupported);
        return 0;
    }
    let io = match PawnIo::open() {
        Ok(io) => io,
        Err(OpenError::Missing) => {
            write(&Sensors::Missing);
            return 0;
        }
        Err(OpenError::Denied) => {
            write(&Sensors::Blocked);
            return 0;
        }
        Err(OpenError::Other(e)) => {
            log::warn(&format!("sensors: PawnIO didn't open (Windows error {e})"));
            write(&Sensors::Blocked);
            return 0;
        }
    };
    if let Err(e) = io.load(AMD_MODULE) {
        log::warn(&format!("sensors: PawnIO refused the AMD module ({e})"));
        write(&Sensors::Failed(format!("the PawnIO driver refused its module ({e})")));
        return 0;
    }
    let lock = match PciLock::open() {
        Ok(l) => l,
        Err(e) => {
            log::warn(&format!("sensors: couldn't open the shared PCI lock ({e})"));
            write(&Sensors::Failed("another program holds the hardware lock".into()));
            return 0;
        }
    };
    let name = apphub_win::reg::get_string(
        apphub_win::reg::Root::LocalMachine,
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .unwrap_or_default();
    let offset = sample::tctl_offset(&name);
    let ccd_regs = sample::ccd_registers(id.family, id.model);
    log::info(&format!(
        "sensors: sampler started (family 0x{:x} model 0x{:x})",
        id.family, id.model
    ));
    let read = |addr: u32| -> Option<u32> {
        io.execute("ioctl_read_smn", &[addr as u64], 1)
            .ok()
            .and_then(|v| v.first().map(|&x| x as u32))
    };
    let mut deadline = Instant::now() + LEASE;
    let mut busy = 0;
    let mut failures = 0;
    loop {
        if Instant::now() >= deadline || instance::admin_running("SelfUpdate") {
            break;
        }
        let reading = match lock.lock(10) {
            Some(_g) => {
                busy = 0;
                read(TCTL).map(|raw| {
                    let ccds = ccd_regs
                        .map(|(base, n)| {
                            (0..n)
                                .filter_map(|i| read(base + i * 4).and_then(sample::decode_ccd))
                                .collect()
                        })
                        .unwrap_or_default();
                    Sensors::Reading {
                        time: now_ms(),
                        tctl: sample::decode_tctl(raw) - offset,
                        ccds,
                    }
                })
            }
            None => {
                busy += 1;
                None
            }
        };
        match reading {
            Some(r) => {
                failures = 0;
                write(&r);
            }
            None if busy >= BUSY_LIMIT => write(&Sensors::Failed("another program is using the hardware lock".into())),
            None if busy == 0 => {
                failures += 1;
                if failures >= BUSY_LIMIT {
                    write(&Sensors::Failed("the PawnIO driver didn't answer".into()));
                    break;
                }
            }
            None => {}
        }
        // The wait doubles as the 1 s pace; a renewal extends the lease.
        if renew.wait(1000) {
            deadline = Instant::now() + LEASE;
        }
    }
    log::info("sensors: sampler stopped");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_module_is_the_pinned_release_file() {
        let h = apphub_win::hash::sha256(AMD_MODULE).unwrap();
        let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "dae74615761b78bdf064dfb3e136252ddcc6fc727d88f14738d0e5800d427a91");
    }

    #[test]
    fn supported_processors() {
        let c = |amd, family| cpu::CpuId {
            amd,
            intel: !amd,
            family,
            model: 0,
        };
        assert!(supported(&c(true, 0x1A)));
        assert!(supported(&c(true, 0x17)));
        assert!(!supported(&c(true, 0x15)));
        assert!(!supported(&c(true, 0x1B)));
        assert!(!supported(&c(false, 6)));
    }

    #[test]
    fn not_elevated_does_nothing() {
        // Tests run unelevated: the admin namespace can't be opened, so the helper returns at once without writing.
        if !apphub_win::token::is_elevated() {
            assert_eq!(run(), 0);
        }
    }
}
