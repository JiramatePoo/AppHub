//! Shared helpers and settings for the steps.

/// Maintenance settings (admin-stored in HKLM from Step 7; these are the old script's defaults, D6 = 10 %).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub target_volume: u8,
    pub min_free_percent: u8,
    pub max_drive_temp_c: u8,
    pub max_wear_percent: u8,
    pub crash_first_days: u32,
    /// winget ids never updated by the run (Updates module, admin-stored).
    pub excluded_apps: Vec<String>,
    /// Cleanup deletes Temp files older than this many days.
    pub temp_age_days: u32,
    /// Restore points kept after the restore point step; older ones are deleted (0 = no limit; owner 2026-12-08: 15).
    pub max_restore_points: u32,
    /// Per-step interval in hours (0 = off); steps not listed run every 8 hours (owner's default, 2026-12-08).
    pub schedule: Vec<(String, u32)>,
}

impl Config {
    /// Interval of a step in hours; 0 = turned off.
    pub fn interval(&self, id: &str) -> u32 {
        self.schedule
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, d)| *d)
            .unwrap_or(apphub_engine::due::DEFAULT_INTERVAL_HOURS)
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            target_volume: 10,
            min_free_percent: 10,
            max_drive_temp_c: 70,
            max_wear_percent: 80,
            crash_first_days: 7,
            excluded_apps: Vec::new(),
            temp_age_days: 1,
            max_restore_points: 15,
            schedule: Vec::new(),
        }
    }
}

/// `1.2 GB`, `350 MB`, `12 KB` (same rules as the old script).
pub fn format_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", b / (1024.0 * 1024.0 * 1024.0))
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.0} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB", b / 1024.0)
    }
}

/// `0x8024402C` style.
pub fn hex(code: u32) -> String {
    format!("0x{code:08X}")
}

/// Parses a WMI CIM_DATETIME (`20261207093000.000000+420`, offset in minutes) to Unix seconds.
pub fn cim_to_unix(s: &str) -> Option<i64> {
    if s.len() < 14 {
        return None;
    }
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(4, 6)?, n(6, 8)?, n(8, 10)?, n(10, 12)?, n(12, 14)?);
    let offset_min = s.get(21..).and_then(|o| o.parse::<i64>().ok()).unwrap_or(0);
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se - offset_min * 60)
}

/// Parses .NET round-trip ("o") text like `2026-12-07T10:00:00.1234567+07:00` (or `Z`) to Unix seconds.
pub fn roundtrip_to_unix(s: &str) -> Option<i64> {
    let s = s.trim();
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let tail = &s[19..];
    let tz = tail.find(['+', '-', 'Z']).map(|i| &tail[i..]).unwrap_or("Z");
    let offset = if tz == "Z" {
        0
    } else {
        let sign = if tz.starts_with('-') { -1 } else { 1 };
        let hh: i64 = tz.get(1..3)?.parse().ok()?;
        let mm: i64 = tz.get(4..6)?.parse().ok()?;
        sign * (hh * 3600 + mm * 60)
    };
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se - offset)
}

/// CIM_DATETIME in UTC for WQL comparisons.
pub fn unix_to_cim(t: i64) -> String {
    let iso = apphub_core::time::iso_utc(t); // YYYY-MM-DDTHH:MM:SSZ
    format!(
        "{}{}{}{}{}{}.000000+000",
        &iso[0..4],
        &iso[5..7],
        &iso[8..10],
        &iso[11..13],
        &iso[14..16],
        &iso[17..19]
    )
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(format_size(0), "0 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5 MB");
        assert_eq!(format_size(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
    }

    #[test]
    fn time_formats() {
        // 2026-12-07T00:00:00Z = 1796601600
        assert_eq!(cim_to_unix("20261207000000.000000+000"), Some(1_796_601_600));
        assert_eq!(
            cim_to_unix("20261207070000.000000+420"),
            Some(1_796_601_600),
            "UTC+7 offset in minutes"
        );
        assert_eq!(
            roundtrip_to_unix("2026-12-07T07:00:00.1234567+07:00"),
            Some(1_796_601_600)
        );
        assert_eq!(roundtrip_to_unix("2026-12-07T00:00:00Z"), Some(1_796_601_600));
        assert_eq!(roundtrip_to_unix("garbage"), None);
        assert_eq!(unix_to_cim(1_796_601_600), "20261207000000.000000+000");
    }
}
