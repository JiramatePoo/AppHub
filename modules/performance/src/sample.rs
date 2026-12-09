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
    // Exactly luid_0x<8 hex>_0x<8 hex>, then "_".
    let b = luid.as_bytes();
    let hex = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_hexdigit);
    if !(hex(7..15) && &luid[15..18] == "_0x" && hex(18..26) && rest.as_bytes().get(26) == Some(&b'_')) {
        return None;
    }
    let after = rest.get(27..)?;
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
        if text.lines().count() > 32 {
            return None;
        }
        for line in text.lines() {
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
                (Some("tctl"), Some(v)) => tctl = Some(v.parse::<f32>().ok().filter(|t| plausible_cpu(*t))?),
                (Some("ccd"), Some(v)) => ccds.push(v.parse::<f32>().ok().filter(|t| plausible_cpu(*t))?),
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
    // Switch units on the rounded value, so "1000 KB/s" or "1000.0 MB/s" never shows.
    let kb = b / 1024.0;
    if kb.round() < 1000.0 {
        return format!("{:.0} KB/s", kb);
    }
    let mb = kb / 1024.0;
    if (mb * 10.0).round() / 10.0 < 1000.0 {
        return format!("{mb:.1} MB/s");
    }
    format!("{:.1} GB/s", mb / 1024.0)
}

/// "52 °C".
pub fn celsius(t: f32) -> String {
    // round() takes .5 away from zero (format's {:.0} rounds it to even: 52.5 -> 52); + 0.0 turns -0 into 0.
    format!("{:.0} °C", t.round() + 0.0)
}

/// A CPU temperature worth showing (registers that read garbage give −49 °C or hundreds).
pub fn plausible_cpu(t: f32) -> bool {
    (-20.0..=150.0).contains(&t)
}

/// Percent for a bar, 0..=100.
pub fn pct(v: f64) -> u8 {
    if v.is_finite() {
        v.round().clamp(0.0, 100.0) as u8
    } else {
        0
    }
}

/// One memory slot from SMBIOS type 17 ("Memory Device", DMTF DSP0134).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySlot {
    /// A module is installed (also when its size is unknown).
    pub present: bool,
    /// Installed size in MB (0 = unknown, or less than 1 MB).
    pub size_mb: u64,
    /// SMBIOS memory type (0x1A DDR4, 0x22 DDR5, ...).
    pub kind: u8,
    /// Rated speed in MT/s (0 = unknown).
    pub speed: u32,
    /// Speed the BIOS set, in MT/s (0 = unknown).
    pub configured: u32,
    pub manufacturer: String,
    pub part: String,
}

/// Memory slots of an SMBIOS table (the bytes after `RawSMBIOSData`'s header). Bounds-checked: a truncated or odd
/// table gives fewer slots, never a panic. Offsets (DSP0134 type 17): Size 0x0C (0x7FFF: Extended Size 0x1C, MB;
/// bit 15: KB), Memory Type 0x12, Speed 0x15 (0xFFFF: Extended Speed 0x54), Manufacturer 0x17, Part Number 0x1A,
/// Configured Memory Speed 0x20 (0xFFFF: 0x58).
pub fn memory_slots(t: &[u8]) -> Vec<MemorySlot> {
    let u16_at = |b: &[u8], i: usize| b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]]));
    let u32_at = |b: &[u8], i: usize| b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let mut out = Vec::new();
    let mut p = 0usize;
    // At most 65536 structures: big servers fit, a corrupt table can't loop for long.
    for _ in 0..65536 {
        let (Some(&kind), Some(&len)) = (t.get(p), t.get(p + 1)) else {
            break;
        };
        let len = len as usize;
        if len < 4 || p + len > t.len() {
            break;
        }
        let rec = &t[p..p + len];
        // The string set follows the formatted part and ends with two NULs.
        let mut q = p + len;
        let mut strings: Vec<String> = Vec::new();
        if t.get(q) == Some(&0) {
            q += 2;
        } else {
            while let Some(&c) = t.get(q) {
                if c == 0 {
                    q += 1;
                    break;
                }
                let end = t[q..].iter().position(|&x| x == 0).map_or(t.len(), |e| q + e);
                strings.push(String::from_utf8_lossy(&t[q..end]).trim().to_string());
                q = end + 1;
            }
        }
        let s = |i: usize| -> String {
            rec.get(i)
                .and_then(|&k| (k as usize).checked_sub(1))
                .and_then(|k| strings.get(k).cloned())
                .unwrap_or_default()
        };
        if kind == 17 && len >= 0x15 {
            let size = u16_at(rec, 0x0C).unwrap_or(0);
            // 0 = no module; 0xFFFF = installed, size unknown (DSP0134).
            let present = size != 0;
            let size_mb = match size {
                0 | 0xFFFF => 0,
                0x7FFF => u32_at(rec, 0x1C).unwrap_or(0) as u64 & 0x7FFF_FFFF,
                s if s & 0x8000 != 0 => (s & 0x7FFF) as u64 / 1024,
                s => s as u64,
            };
            let speed_at = |base: usize, ext: usize| match u16_at(rec, base) {
                Some(0xFFFF) => u32_at(rec, ext).unwrap_or(0),
                Some(v) => v as u32,
                None => 0,
            };
            out.push(MemorySlot {
                present,
                size_mb,
                kind: rec.get(0x12).copied().unwrap_or(0),
                speed: speed_at(0x15, 0x54),
                configured: speed_at(0x20, 0x58),
                manufacturer: s(0x17),
                part: s(0x1A),
            });
        }
        if kind == 127 {
            break;
        }
        p = q;
    }
    out
}

/// A real text field: not empty, not a placeholder, not a bare JEDEC hex code some firmware writes.
fn meaningful(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    !(l.is_empty()
        || [
            "unknown",
            "undefined",
            "not specified",
            "none",
            "n/a",
            "to be filled by o.e.m.",
        ]
        .contains(&l.as_str())
        || jedec_hex(&l)
        || l.chars().all(|c| c == '0'))
}

/// A bare JEDEC manufacturer code some firmware writes instead of a name ("04CD", "80CE000080CE", "0x80CE").
fn jedec_hex(l: &str) -> bool {
    let h = l.strip_prefix("0x").unwrap_or(l);
    !h.is_empty() && h.len() <= 16 && h.chars().all(|c| c.is_ascii_hexdigit())
}

/// Brand of a JEDEC JEP-106 code written as hex (first byte pair, either byte order), for the common memory makers.
pub fn brand_from_jedec(s: &str) -> Option<&'static str> {
    let l = s.trim().to_ascii_uppercase();
    let h = l.strip_prefix("0X").unwrap_or(&l);
    if !jedec_hex(&h.to_ascii_lowercase()) || h.len() < 4 {
        return None;
    }
    const CODES: [(&str, &str, &str); 6] = [
        ("80CE", "CE80", "Samsung"),
        ("80AD", "AD80", "SK hynix"),
        ("802C", "2C80", "Micron"),
        ("859B", "9B85", "Crucial"),
        ("04CD", "CD04", "G.Skill"),
        ("0198", "9801", "Kingston"),
    ];
    let head = &h[..4];
    CODES
        .iter()
        .find(|(a, b, _)| head == *a || head == *b)
        .map(|(_, _, n)| *n)
}

/// Brand from a part-number prefix, for firmware that reports the manufacturer as "Unknown".
pub fn brand_from_part(part: &str) -> Option<&'static str> {
    const PREFIXES: [(&str, &str); 20] = [
        ("F3-", "G.Skill"),
        ("F4-", "G.Skill"),
        ("F5-", "G.Skill"),
        ("CM", "Corsair"),
        ("KF", "Kingston"),
        ("KHX", "Kingston"),
        ("KVR", "Kingston"),
        ("KCP", "Kingston"),
        ("ACR", "Kingston"),
        ("HX", "Kingston"),
        ("CT", "Crucial"),
        ("BL", "Crucial"),
        ("M3", "Samsung"),
        ("M4", "Samsung"),
        ("HM", "SK hynix"),
        ("MT", "Micron"),
        ("AX4", "ADATA"),
        ("AX5", "ADATA"),
        ("AD4", "ADATA"),
        ("AD5", "ADATA"),
    ];
    let p = part.trim().to_ascii_uppercase();
    PREFIXES.iter().find(|(x, _)| p.starts_with(x)).map(|(_, b)| *b)
}

/// The Memory row's title and its extra detail ("6000 MT/s") from the slots.
pub fn memory_summary(slots: &[MemorySlot]) -> (String, String) {
    let used: Vec<&MemorySlot> = slots.iter().filter(|s| s.present).collect();
    if used.is_empty() {
        return ("Memory".into(), String::new());
    }
    let first = used[0];
    let same_part = meaningful(&first.part) && used.iter().all(|s| s.part == first.part);
    let title = if same_part {
        let brand = if meaningful(&first.manufacturer) {
            Some(first.manufacturer.as_str())
        } else {
            brand_from_jedec(&first.manufacturer).or_else(|| brand_from_part(&first.part))
        };
        match brand {
            Some(b) if !first.part.to_ascii_lowercase().starts_with(&b.to_ascii_lowercase()) => {
                format!("{b} {}", first.part)
            }
            _ => first.part.clone(),
        }
    } else {
        "Memory".into()
    };
    // Only the running speed (owner 2026-12-09: no memory type, no slot count); the slowest module sets it.
    let speed = used
        .iter()
        .map(|s| if s.configured > 0 { s.configured } else { s.speed })
        .filter(|&v| v > 0)
        .min();
    (title, speed.map(|v| format!("{v} MT/s")).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One SMBIOS type 17 record (length 0x5C, SMBIOS 3.3+) with its strings.
    fn type17(size: u16, kind: u8, speed: u16, conf: u16, mfr: &str, part: &str) -> Vec<u8> {
        let mut r = vec![0u8; 0x5C];
        r[0] = 17;
        r[1] = 0x5C;
        // 32 GB and more don't fit the 16-bit field: 0x7FFF + Extended Size (MB), as real firmware writes it.
        if size >= 0x7FFF {
            r[0x0C..0x0E].copy_from_slice(&0x7FFFu16.to_le_bytes());
            r[0x1C..0x20].copy_from_slice(&(size as u32).to_le_bytes());
        } else {
            r[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
        }
        r[0x10] = 1; // locator
        r[0x12] = kind;
        r[0x15..0x17].copy_from_slice(&speed.to_le_bytes());
        r[0x17] = 2;
        r[0x1A] = 3;
        r[0x20..0x22].copy_from_slice(&conf.to_le_bytes());
        for s in ["DIMMA2", mfr, part] {
            r.extend_from_slice(s.as_bytes());
            r.push(0);
        }
        r.push(0);
        r
    }

    fn end() -> Vec<u8> {
        vec![127, 4, 0, 0, 0, 0]
    }

    #[test]
    fn memory_slots_of_the_dev_pc() {
        // As read on the dev PC (MSI MS-7E49, SMBIOS 3.8): two G.Skill DDR5 sticks, two empty slots, brand "Unknown".
        let mut t = Vec::new();
        t.extend(type17(0, 0x02, 0, 0, "Unknown", "Unknown"));
        t.extend(type17(32768, 0x22, 6000, 6000, "Unknown", "F5-6000J3238G32G"));
        t.extend(type17(0, 0x02, 0, 0, "Unknown", "Unknown"));
        t.extend(type17(32768, 0x22, 6000, 6000, "Unknown", "F5-6000J3238G32G"));
        t.extend(end());
        let s = memory_slots(&t);
        assert_eq!(s.len(), 4);
        assert_eq!(s[1].size_mb, 32768);
        assert_eq!(s[1].configured, 6000);
        assert_eq!(
            memory_summary(&s),
            ("G.Skill F5-6000J3238G32G".to_string(), "6000 MT/s".to_string())
        );
    }

    #[test]
    fn memory_summary_edge_cases() {
        let slot = |part: &str, mfr: &str, conf: u32| MemorySlot {
            present: true,
            size_mb: 16384,
            kind: 0x1A,
            speed: 3200,
            configured: conf,
            manufacturer: mfr.into(),
            part: part.into(),
        };
        // Mixed kit: generic title, slowest speed.
        let (t, d) = memory_summary(&[slot("CMK16GX4M2B3200C16", "", 3200), slot("F4-3600C16-8GVKC", "", 2933)]);
        assert_eq!((t.as_str(), d.as_str()), ("Memory", "2933 MT/s"));
        // Real manufacturer string wins; brand not repeated when the part starts with it.
        assert_eq!(
            memory_summary(&[slot("M378A2K43EB1", "Samsung", 0)]).0,
            "Samsung M378A2K43EB1"
        );
        assert_eq!(memory_summary(&[slot("Kingston X", "Kingston", 0)]).0, "Kingston X");
        // Unknown hex JEDEC code as manufacturer, unknown prefix: part only. Rated speed when no configured speed.
        let (t, d) = memory_summary(&[slot("XYZ123", "7F7F", 0)]);
        assert_eq!((t.as_str(), d.as_str()), ("XYZ123", "3200 MT/s"));
        // Soldered memory without a part number.
        assert_eq!(memory_summary(&[slot("", "", 0)]).0, "Memory");
        assert_eq!(memory_summary(&[]), ("Memory".to_string(), String::new()));
    }

    #[test]
    fn memory_slots_never_panic_on_bad_tables() {
        assert!(memory_slots(&[]).is_empty());
        assert!(memory_slots(&[17]).is_empty());
        assert!(memory_slots(&[17, 2, 0, 0]).is_empty(), "length below 4");
        assert!(memory_slots(&[17, 200, 0, 0, 0]).is_empty(), "length past the end");
        let mut cut = type17(8192, 0x22, 4800, 4800, "x", "y");
        cut.truncate(0x5C + 3); // strings cut off
        let s = memory_slots(&cut);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].size_mb, 8192);
        // Short SMBIOS 2.x record: no configured speed field.
        let mut old = vec![0u8; 0x15];
        old[0] = 17;
        old[1] = 0x15;
        old[0x0C..0x0E].copy_from_slice(&4096u16.to_le_bytes());
        old.extend([0, 0]);
        assert_eq!(memory_slots(&old)[0].configured, 0);
        // Extended size and speed.
        let mut big = type17(0xFFFF, 0x22, 0xFFFF, 0, "Unknown", "Unknown");
        big[0x1C..0x20].copy_from_slice(&65536u32.to_le_bytes());
        big[0x54..0x58].copy_from_slice(&70000u32.to_le_bytes());
        let s = memory_slots(&big);
        assert_eq!((s[0].size_mb, s[0].speed), (65536, 70000));
        assert!(brand_from_part("f5-6000").is_some());
        assert_eq!(brand_from_part("ZZZ"), None);
    }

    #[test]
    fn review_2026_12_09_edge_cases() {
        // JEDEC hex as manufacturer: never shown raw; mapped when known.
        let slot = |mfr: &str, part: &str| MemorySlot {
            present: true,
            size_mb: 16384,
            kind: 0x22,
            speed: 4800,
            configured: 4800,
            manufacturer: mfr.into(),
            part: part.into(),
        };
        assert_eq!(
            memory_summary(&[slot("80CE000080CE", "M425R2GA3BB0")]).0,
            "Samsung M425R2GA3BB0"
        );
        assert_eq!(
            memory_summary(&[slot("0x80AD", "HMCG78AGBSA095N")]).0,
            "SK hynix HMCG78AGBSA095N"
        );
        assert_eq!(memory_summary(&[slot("ABCD1234", "XYZ")]).0, "XYZ");
        // Prefixes: ADATA only with its DDR4/DDR5 forms; Kingston's other lines.
        assert_eq!(brand_from_part("AXG97692236/1"), None);
        assert_eq!(brand_from_part("AX5U6000C3016G"), Some("ADATA"));
        assert_eq!(brand_from_part("KCP432NS8/16"), Some("Kingston"));
        // Unknown size (0xFFFF) is still an installed module.
        let mut t = type17(0, 0x22, 5600, 5600, "Unknown", "P1");
        t[0x0C..0x0E].copy_from_slice(&0xFFFFu16.to_le_bytes());
        let s = memory_slots(&t);
        assert!(s[0].present);
        assert_eq!(memory_summary(&s), ("P1".to_string(), "5600 MT/s".to_string()));
        // Sensors file: implausible or garbled values and long files are refused.
        assert_eq!(Sensors::parse("time\t5\ntctl\t1e9\n"), None);
        assert_eq!(Sensors::parse("time\t5\ntctl\t-49\n"), None);
        assert_eq!(Sensors::parse("time\t5\ntctl\t50\nccd\tx\n"), None);
        let long = format!("time\t5\ntctl\t50\n{}", "ccd\t40\n".repeat(31));
        assert_eq!(Sensors::parse(&long), None);
        // Units switch on the rounded value; rounding away from zero; no "-0".
        assert_eq!(speed(999.6 * 1024.0), "1.0 MB/s");
        assert_eq!(speed(999.97 * 1024.0 * 1024.0), "1.0 GB/s");
        assert_eq!(celsius(52.5), "53 °C");
        assert_eq!(celsius(-0.4), "0 °C");
        // GPU instance names: the luid must have its exact shape.
        let bad = [(
            "pid_1_luid_0x00000000_0x0000FC05Xphys_0_eng_0_engtype_3D".to_string(),
            50.0,
        )];
        assert!(gpu_utilization(&bad).is_empty());
        let short = [("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D_xxxxxxxx".to_string(), 50.0)];
        assert!(gpu_utilization(&short).is_empty());
    }

    #[test]
    fn this_pc_table_parses() {
        // Real firmware table: every slot found has a sane size; no panic.
        if let Some(t) = apphub_win::system::smbios() {
            for s in memory_slots(&t) {
                assert!(s.size_mb <= 4 * 1024 * 1024, "{s:?}");
            }
        }
    }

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
