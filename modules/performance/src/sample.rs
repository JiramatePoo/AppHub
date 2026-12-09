//! Pure parts of the Performance page: counter-instance parsing, GPU aggregation, AMD temperature register decoding,
//! the `run\sensors` file format and text formatting. No system calls (unit-tested).

/// Busiest-engine utilization per GPU, as Task Manager computes it (DirectX blog "GPUs in the Task Manager"): instances
/// of `\GPU Engine(*)\Utilization Percentage` are named `pid_<pid>_luid_0x<hi>_0x<lo>_phys_<n>_eng_<k>_engtype_<type>`;
/// sum over processes per (luid, phys, engine), then the maximum per luid, capped at 100.
pub fn gpu_utilization(instances: &[(String, f64)]) -> Vec<(String, f64)> {
    // (luid, "phys_n_eng_k") -> summed percent
    let mut engines: Vec<(String, String, f64)> = Vec::new();
    for (name, v) in instances {
        let Some((luid, engine)) = engine_key(name) else {
            continue;
        };
        if !v.is_finite() || *v < 0.0 {
            continue;
        }
        match engines.iter_mut().find(|(l, e, _)| *l == luid && *e == engine) {
            Some(x) => x.2 += v,
            None => engines.push((luid, engine, *v)),
        }
    }
    let mut out: Vec<(String, f64)> = Vec::new();
    for (luid, _, v) in engines {
        match out.iter_mut().find(|(l, _)| *l == luid) {
            Some(x) => x.1 = x.1.max(v),
            None => out.push((luid, v)),
        }
    }
    for x in &mut out {
        x.1 = x.1.clamp(0.0, 100.0);
    }
    out
}

/// `luid_0x.._0x..` and `phys_n_eng_k` of a GPU Engine instance name.
fn engine_key(name: &str) -> Option<(String, String)> {
    let l = name.find("luid_0x")?;
    let rest = &name[l..];
    // luid_0x00000000_0x0000fc05 = 26 characters
    let luid = rest.get(..26)?.to_ascii_lowercase();
    let after = rest.get(27..)?; // skip "_"
    let eng_at = after.find("_engtype_")?;
    let engine = after[..eng_at].to_string(); // "phys_0_eng_3"
    engine.starts_with("phys_").then_some((luid, engine))
}

/// Sum per luid of `\GPU Adapter Memory(*)\Dedicated Usage` (instances `luid_0x.._0x.._phys_n`).
pub fn gpu_memory(instances: &[(String, f64)]) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = Vec::new();
    for (name, v) in instances {
        let Some(l) = name.find("luid_0x") else { continue };
        let Some(luid) = name.get(l..l + 26).map(str::to_ascii_lowercase) else {
            continue;
        };
        let b = if v.is_finite() && *v > 0.0 { *v as u64 } else { 0 };
        match out.iter_mut().find(|(k, _)| *k == luid) {
            Some(x) => x.1 = x.1.saturating_add(b),
            None => out.push((luid, b)),
        }
    }
    out
}

/// PhysicalDisk instances ("0 C:", "1", "0 C: D:"; `_Total` skipped) -> (disk number, volume letters, value).
pub fn disk_instances(instances: &[(String, f64)]) -> Vec<(u32, String, f64)> {
    let mut out: Vec<(u32, String, f64)> = instances
        .iter()
        .filter_map(|(name, v)| {
            let mut parts = name.splitn(2, ' ');
            let n: u32 = parts.next()?.parse().ok()?;
            Some((n, parts.next().unwrap_or("").trim().to_string(), *v))
        })
        .collect();
    out.sort_by_key(|x| x.0);
    out
}

/// Value of disk `n` in a parsed instance list.
pub fn disk_value(list: &[(u32, String, f64)], n: u32) -> Option<f64> {
    list.iter().find(|x| x.0 == n).map(|x| x.2).filter(|v| v.is_finite())
}

/// Tctl from SMN 0x59800 (`THM_TCON_CUR_TMP`): bits 31:21 in 1/8 °C; 49 °C lower when the range-select bit (19) is
/// set or both TJ-select bits (17:16) are (Linux k10temp, LibreHardwareMonitor).
pub fn decode_tctl(raw: u32) -> f32 {
    let mut t = ((raw >> 21) & 0x7FF) as f32 * 0.125;
    if raw & 0x8_0000 != 0 || raw & 0x3_0000 == 0x3_0000 {
        t -= 49.0;
    }
    t
}

/// A CCD temperature register: valid when bit 11 is set; bits 10:0 in 1/8 °C, offset −49 °C (k10temp).
pub fn decode_ccd(raw: u32) -> Option<f32> {
    // 0xFFFFFFFF (PCI error response of a missing CCD) has the valid bit set too.
    if raw & 0x800 == 0 || raw == u32::MAX {
        return None;
    }
    let t = (raw & 0x7FF) as f32 * 0.125 - 49.0;
    // k10temp saw bogus values above 140 °C on mis-ranged models; keep only plausible ones.
    (-10.0..125.0).contains(&t).then_some(t)
}

/// CCD temperature registers of an AMD family/model: (SMN address of CCD 0, number of CCD slots), or None (no per-CCD
/// sensor known). Copied from Linux k10temp (`k10temp_probe`, master 2026-12-09): base `0x59800 + ccd_offset`, one
/// register per CCD 4 bytes apart; slots without a CCD read 0 (invalid) or 0xFFFFFFFF (rejected by `decode_ccd`).
pub fn ccd_registers(family: u32, model: u32) -> Option<(u32, u32)> {
    const BASE: u32 = 0x5_9800;
    let (offset, count) = match (family, model) {
        (0x17, 0x01 | 0x08 | 0x11 | 0x18) => (0x154, 4),
        (0x17, 0x31 | 0x47 | 0x60 | 0x68 | 0x71) => (0x154, 8),
        (0x17, 0xA0..=0xAF) => (0x300, 8),
        (0x19, 0x00..=0x01 | 0x08 | 0x21 | 0x50..=0x5F) => (0x154, 8),
        (0x19, 0x40..=0x4F) => (0x300, 8),
        (0x19, 0x60..=0x7F) => (0x308, 8),
        (0x19, 0x10..=0x1F | 0xA0..=0xAF) => (0x300, 12),
        (0x1A, 0x00..=0x1F) => (0x1F0, 16),
        (0x1A, 0x40..=0x4F) => (0x308, 8),
        _ => return None,
    };
    Some((BASE + offset, count))
}

/// Tctl-to-die offset (°C to subtract) of early Ryzen and Threadripper models (k10temp `tctl_offset_table`, as
/// LibreHardwareMonitor applies it by name). Zen 2 and later report the die temperature directly.
pub fn tctl_offset(cpu_name: &str) -> f32 {
    const TABLE: [(&str, f32); 6] = [
        ("1600X", 20.0),
        ("1700X", 20.0),
        ("1800X", 20.0),
        ("2700X", 10.0),
        ("Threadripper 19", 27.0),
        ("Threadripper 29", 27.0),
    ];
    TABLE
        .iter()
        .find(|(n, _)| cpu_name.contains(n))
        .map_or(0.0, |(_, o)| *o)
}

/// What the elevated sensors helper reports in `run\sensors`.
#[derive(Debug, Clone, PartialEq)]
pub enum Sensors {
    Reading {
        /// Unix milliseconds of the sample (the page ignores readings older than a few seconds).
        time: i64,
        tctl: f32,
        ccds: Vec<f32>,
    },
    /// PawnIO isn't installed.
    Missing,
    /// PawnIO is there but refused (blocked driver, Memory Integrity, anti-cheat).
    Blocked,
    /// Not an AMD processor the module supports.
    Unsupported,
    /// Another tool held the PCI lock for several samples, or reading failed.
    Failed(String),
}

impl Sensors {
    pub fn render(&self) -> String {
        match self {
            Sensors::Reading { time, tctl, ccds } => {
                let mut s = format!("time\t{time}\ntctl\t{tctl:.1}\n");
                for c in ccds {
                    s.push_str(&format!("ccd\t{c:.1}\n"));
                }
                s
            }
            Sensors::Missing => "state\tmissing\n".into(),
            Sensors::Blocked => "state\tblocked\n".into(),
            Sensors::Unsupported => "state\tunsupported\n".into(),
            Sensors::Failed(e) => format!("state\tfailed\t{}\n", e.replace(['\r', '\n', '\t'], " ")),
        }
    }

    /// Strict parse; None for anything unexpected (a partial or foreign file).
    pub fn parse(text: &str) -> Option<Sensors> {
        let mut time = None;
        let mut tctl = None;
        let mut ccds = Vec::new();
        for line in text.lines().take(32) {
            let mut f = line.split('\t');
            match (f.next(), f.next()) {
                (Some("state"), Some("missing")) => return Some(Sensors::Missing),
                (Some("state"), Some("blocked")) => return Some(Sensors::Blocked),
                (Some("state"), Some("unsupported")) => return Some(Sensors::Unsupported),
                (Some("state"), Some("failed")) => {
                    let why: String = f.next().unwrap_or("").chars().take(200).collect();
                    return Some(Sensors::Failed(why));
                }
                (Some("time"), Some(v)) => time = v.parse::<i64>().ok(),
                (Some("tctl"), Some(v)) => tctl = v.parse::<f32>().ok().filter(|t| t.is_finite()),
                (Some("ccd"), Some(v)) => ccds.extend(v.parse::<f32>().ok().filter(|t| t.is_finite())),
                _ => return None,
            }
        }
        Some(Sensors::Reading {
            time: time?,
            tctl: tctl?,
            ccds,
        })
    }
}

/// ACPI thermal zones (`\Thermal Zone Information(*)\High Precision Temperature`, tenths of kelvin) -> the hottest
/// zone in °C. Zones answering Intel reference firmware's fixed 3010 (27.85 °C, "no source") are ignored.
pub fn zone_temperature(instances: &[(String, f64)]) -> Option<f32> {
    instances
        .iter()
        .map(|(_, v)| *v)
        .filter(|v| v.is_finite() && *v > 2500.0 && (*v - 3010.0).abs() > 0.5)
        .map(|v| (v / 10.0 - 273.15) as f32)
        .filter(|c| (-10.0..125.0).contains(c))
        .reduce(f32::max)
}

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// "18.2 GB" (binary units, like Task Manager).
pub fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / GB)
}

/// "0 KB/s", "830 KB/s", "1.2 MB/s", "1.1 GB/s" (binary units, like Task Manager).
pub fn speed(bytes_per_sec: f64) -> String {
    let b = if bytes_per_sec.is_finite() {
        bytes_per_sec.max(0.0)
    } else {
        0.0
    };
    if b < 1024.0 * 1000.0 {
        format!("{:.0} KB/s", b / 1024.0)
    } else if b < GB * 0.98 {
        format!("{:.1} MB/s", b / 1024.0 / 1024.0)
    } else {
        format!("{:.1} GB/s", b / GB)
    }
}

/// "52 °C".
pub fn celsius(t: f32) -> String {
    format!("{t:.0} °C")
}

/// Percent for a bar, 0..=100.
pub fn pct(v: f64) -> u8 {
    if v.is_finite() {
        v.round().clamp(0.0, 100.0) as u8
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inst(v: &[(&str, f64)]) -> Vec<(String, f64)> {
        v.iter().map(|(n, x)| (n.to_string(), *x)).collect()
    }

    #[test]
    fn gpu_utilization_sums_processes_per_engine_then_takes_the_busiest_engine() {
        let i = inst(&[
            ("pid_1_luid_0x00000000_0x0000FC05_phys_0_eng_0_engtype_3D", 30.0),
            ("pid_2_luid_0x00000000_0x0000fc05_phys_0_eng_0_engtype_3D", 25.0),
            (
                "pid_2_luid_0x00000000_0x0000fc05_phys_0_eng_7_engtype_Video Codec",
                12.0,
            ),
            ("pid_3_luid_0x00000000_0x0001314a_phys_0_eng_0_engtype_3D", 2.0),
            ("pid_4_luid_0x00000000_0x0001314a_phys_0_eng_1_engtype_Copy", 90.0),
            ("pid_4_luid_0x00000000_0x0001314a_phys_0_eng_1_engtype_Copy", 30.0),
            ("garbage", 50.0),
            ("pid_5_luid_0x00000000_0x0000fc05_phys_0_eng_0_engtype_3D", f64::NAN),
        ]);
        let u = gpu_utilization(&i);
        assert_eq!(u.len(), 2);
        assert_eq!(u[0], ("luid_0x00000000_0x0000fc05".to_string(), 55.0));
        // 90 + 30 on one engine is capped at 100.
        assert_eq!(u[1], ("luid_0x00000000_0x0001314a".to_string(), 100.0));
        assert!(gpu_utilization(&[]).is_empty());
    }

    #[test]
    fn gpu_memory_sums_linked_adapters() {
        let i = inst(&[
            ("luid_0x00000000_0x0000fc05_phys_0", 4_436_467_712.0),
            ("luid_0x00000000_0x0000fc05_phys_1", 1.0),
            ("luid_0x00000000_0x00013117_phys_0", 0.0),
        ]);
        let m = gpu_memory(&i);
        assert_eq!(m[0], ("luid_0x00000000_0x0000fc05".to_string(), 4_436_467_713));
        assert_eq!(m[1].1, 0);
    }

    #[test]
    fn disk_instances_keep_numbers_and_letters() {
        let i = inst(&[("_Total", 1.0), ("1", 5.0), ("0 C: D:", 2.0), ("x y", 3.0)]);
        let d = disk_instances(&i);
        assert_eq!(d, vec![(0, "C: D:".into(), 2.0), (1, String::new(), 5.0)]);
        assert_eq!(disk_value(&d, 1), Some(5.0));
        assert_eq!(disk_value(&d, 7), None);
    }

    #[test]
    fn tctl_decoding() {
        // 52.0 °C: 52 / 0.125 = 416 in bits 31:21.
        assert_eq!(decode_tctl(416 << 21), 52.0);
        // Range-select bit: reading 101 °C -> 52 °C.
        assert_eq!(decode_tctl((808 << 21) | 0x8_0000), 52.0);
        // Both TJ-select bits.
        assert_eq!(decode_tctl((808 << 21) | 0x3_0000), 52.0);
        // One TJ bit alone does not shift.
        assert_eq!(decode_tctl((416 << 21) | 0x1_0000), 52.0);
    }

    #[test]
    fn ccd_decoding() {
        // 48 °C: (48 + 49) / 0.125 = 776, valid bit set.
        assert_eq!(decode_ccd(0x800 | 776), Some(48.0));
        assert_eq!(decode_ccd(776), None, "valid bit clear");
        assert_eq!(decode_ccd(0x800 | 0x7FF), None, "206 °C is not plausible");
        assert_eq!(decode_ccd(0x800), None, "-49 °C");
        assert_eq!(decode_ccd(u32::MAX), None, "PCI error response");
    }

    #[test]
    fn ccd_registers_by_model() {
        assert_eq!(ccd_registers(0x1A, 0x44), Some((0x5_9B08, 8))); // Ryzen 9000 (dev PC)
        assert_eq!(ccd_registers(0x19, 0x61), Some((0x5_9B08, 8))); // Ryzen 7000
        assert_eq!(ccd_registers(0x19, 0x21), Some((0x5_9954, 8))); // Ryzen 5000
        assert_eq!(ccd_registers(0x17, 0x71), Some((0x5_9954, 8))); // Ryzen 3000
        assert_eq!(ccd_registers(0x17, 0x08), Some((0x5_9954, 4))); // Ryzen 2000
        assert_eq!(ccd_registers(0x1A, 0x02), Some((0x5_99F0, 16))); // Turin
        assert_eq!(ccd_registers(0x19, 0x11), Some((0x5_9B00, 12))); // Genoa
        assert_eq!(ccd_registers(0x17, 0x20), None); // Dali APU: Tctl only
        assert_eq!(ccd_registers(6, 0x97), None);
    }

    #[test]
    fn tctl_offsets() {
        assert_eq!(tctl_offset("AMD Ryzen 7 1700X Eight-Core Processor"), 20.0);
        assert_eq!(tctl_offset("AMD Ryzen Threadripper 2990WX 32-Core Processor"), 27.0);
        assert_eq!(tctl_offset("AMD Ryzen 9 9950X 16-Core Processor"), 0.0);
    }

    #[test]
    fn sensors_file_round_trip_and_strictness() {
        let r = Sensors::Reading {
            time: 1_765_000_000_000,
            tctl: 52.25,
            ccds: vec![48.0, 50.5],
        };
        let back = Sensors::parse(&r.render()).unwrap();
        match back {
            Sensors::Reading { time, tctl, ccds } => {
                assert_eq!(time, 1_765_000_000_000);
                assert!((tctl - 52.2).abs() < 0.11);
                assert_eq!(ccds, vec![48.0, 50.5]);
            }
            o => panic!("{o:?}"),
        }
        for s in [Sensors::Missing, Sensors::Blocked, Sensors::Unsupported] {
            assert_eq!(Sensors::parse(&s.render()), Some(s));
        }
        assert_eq!(
            Sensors::parse(&Sensors::Failed("a\tb\nc".into()).render()),
            Some(Sensors::Failed("a b c".into()))
        );
        assert_eq!(Sensors::parse(""), None);
        assert_eq!(Sensors::parse("time\t5\n"), None, "no tctl");
        assert_eq!(Sensors::parse("tctl\t50\n"), None, "no time");
        assert_eq!(Sensors::parse("time\t5\ntctl\t50\nevil\tx\n"), None);
        assert_eq!(Sensors::parse("time\t5\ntctl\tNaN\n"), None);
    }

    #[test]
    fn zones_skip_the_placeholder() {
        assert_eq!(zone_temperature(&inst(&[("\\_TZ.TZ00", 3010.0)])), None);
        let t = zone_temperature(&inst(&[("a", 3010.0), ("b", 3231.5), ("c", 3131.5)])).unwrap();
        assert!((t - 50.0).abs() < 0.01, "{t}");
        assert_eq!(zone_temperature(&[]), None);
    }

    #[test]
    fn formatting() {
        assert_eq!(gb(19_541_524_480), "18.2 GB");
        assert_eq!(speed(0.0), "0 KB/s");
        assert_eq!(speed(850_000.0), "830 KB/s");
        assert_eq!(speed(1_258_291.2), "1.2 MB/s");
        assert_eq!(speed(2.5 * GB), "2.5 GB/s");
        assert_eq!(speed(f64::NAN), "0 KB/s");
        assert_eq!(celsius(51.6), "52 °C");
        assert_eq!(pct(101.4), 100);
        assert_eq!(pct(-3.0), 0);
        assert_eq!(pct(f64::INFINITY), 0);
    }
}
