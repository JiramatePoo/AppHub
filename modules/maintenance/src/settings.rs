//! Maintenance settings in HKLM (admin-write only): per-step interval (`SOFTWARE\AppHub\Schedule\<id>`, days, 0 = off)
//! and the numbers below (`SOFTWARE\AppHub\<value>`). Read by everyone; changed only by the elevated admin helper
//! (ADR 0011) through `apply` / `reset`, which check ids and values against these fixed lists.

use crate::{Config, all_steps};
use apphub_core::layout::TASK_AUTO;
use apphub_core::log;
use apphub_win::reg::{self, Root};
use apphub_win::tasks;

pub(crate) const SCHEDULE_KEY: &str = r"SOFTWARE\AppHub\Schedule";
const SETTINGS_KEY: &str = r"SOFTWARE\AppHub";
/// Interval choices in days (0 = off).
pub const INTERVALS: [u32; 7] = [0, 1, 2, 3, 7, 14, 30];

/// A number setting: action id (lower case, used in admin tokens), registry value, label, unit, choices.
pub struct NumberSetting {
    pub id: &'static str,
    value: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub choices: &'static [u32],
}

pub const NUMBERS: [NumberSetting; 5] = [
    NumberSetting {
        id: "target_volume",
        value: "TargetVolume",
        label: "Volume after each run",
        unit: "%",
        choices: &[0, 5, 10, 15, 20, 25, 30, 40, 50, 60, 70, 80, 90, 100],
    },
    NumberSetting {
        id: "temp_age_days",
        value: "TempAgeDays",
        label: "Delete temporary files older than",
        unit: " days",
        choices: &[1, 2, 3, 7, 14, 30],
    },
    NumberSetting {
        id: "min_free_percent",
        value: "MinFreePercent",
        label: "Warn when a drive has less free space than",
        unit: "%",
        choices: &[5, 10, 15, 20, 25, 30],
    },
    NumberSetting {
        id: "max_drive_temp_c",
        value: "MaxDriveTempC",
        label: "Warn when a drive is hotter than",
        unit: " °C",
        choices: &[50, 55, 60, 65, 70, 75, 80],
    },
    NumberSetting {
        id: "max_wear_percent",
        value: "MaxWearPercent",
        label: "Warn when SSD wear reaches",
        unit: "%",
        choices: &[50, 60, 70, 80, 90],
    },
];

impl NumberSetting {
    /// Value with its unit ("7 days", "1 day", "10%").
    pub fn show(&self, v: u32) -> String {
        match self.unit {
            " days" if v == 1 => "1 day".into(),
            u => format!("{v}{u}"),
        }
    }
}

pub fn number_get(c: &Config, i: usize) -> u32 {
    match i {
        0 => c.target_volume as u32,
        1 => c.temp_age_days,
        2 => c.min_free_percent as u32,
        3 => c.max_drive_temp_c as u32,
        _ => c.max_wear_percent as u32,
    }
}

pub(crate) fn number_set(c: &mut Config, i: usize, v: u32) {
    match i {
        0 => c.target_volume = v.min(100) as u8,
        1 => c.temp_age_days = v.clamp(1, 365),
        2 => c.min_free_percent = v.clamp(1, 90) as u8,
        3 => c.max_drive_temp_c = v.clamp(30, 100) as u8,
        _ => c.max_wear_percent = v.clamp(10, 100) as u8,
    }
}

/// Next value in `choices` below/above `cur` (a hand-written value between choices moves to the neighbour).
pub fn step_choice(choices: &[u32], cur: u32, up: bool) -> u32 {
    if up {
        choices.iter().copied().find(|c| *c > cur).unwrap_or(cur)
    } else {
        choices.iter().rev().copied().find(|c| *c < cur).unwrap_or(cur)
    }
}

pub fn interval_text(days: u32) -> String {
    match days {
        0 => "off".into(),
        1 => "daily".into(),
        7 => "weekly".into(),
        d => format!("every {d} days"),
    }
}

/// Maintenance settings from HKLM; defaults where unset, out-of-range values clamped.
pub fn load_config() -> Config {
    let mut c = Config::default();
    for (i, n) in NUMBERS.iter().enumerate() {
        if let Some(v) = reg::get_dword(Root::LocalMachine, SETTINGS_KEY, n.value) {
            number_set(&mut c, i, v);
        }
    }
    if let Some(list) = reg::get_multi(Root::LocalMachine, SETTINGS_KEY, "ExcludedApps") {
        c.excluded_apps = list;
    }
    for s in all_steps(&Config::default()) {
        if let Some(d) = reg::get_dword(Root::LocalMachine, SCHEDULE_KEY, s.id()) {
            c.schedule.push((s.id().to_string(), d.min(365)));
        }
    }
    c
}

/// Elevated: sets setting `id` (a step id or a number id) to `value`, which must be one of its fixed choices.
pub fn apply(id: &str, value: u32) -> Result<String, String> {
    if let Some(s) = all_steps(&Config::default()).into_iter().find(|s| s.id() == id) {
        if !INTERVALS.contains(&value) {
            return Err(format!("{value} is not an allowed interval"));
        }
        reg::set_dword(Root::LocalMachine, SCHEDULE_KEY, s.id(), value).map_err(|e| e.to_string())?;
        log::info(&format!("maintenance: setting {} = {}", s.id(), interval_text(value)));
        return Ok(format!("{}: {}", s.title(), interval_text(value)));
    }
    if let Some(n) = NUMBERS.iter().find(|n| n.id == id) {
        if !n.choices.contains(&value) {
            return Err(format!("{value} is not an allowed value"));
        }
        reg::set_dword(Root::LocalMachine, SETTINGS_KEY, n.value, value).map_err(|e| e.to_string())?;
        log::info(&format!("maintenance: setting {} = {value}", n.value));
        return Ok(format!("{}: {}", n.label, n.show(value)));
    }
    Err("unknown setting".into())
}

/// Elevated: every step back to daily, numbers to defaults.
pub fn reset() -> Result<String, String> {
    for s in all_steps(&Config::default()) {
        let _ = reg::delete_value(Root::LocalMachine, SCHEDULE_KEY, s.id());
    }
    for n in &NUMBERS {
        let _ = reg::delete_value(Root::LocalMachine, SETTINGS_KEY, n.value);
    }
    let c = load_config();
    let d = Config::default();
    if c.schedule.is_empty() && (0..NUMBERS.len()).all(|j| number_get(&c, j) == number_get(&d, j)) {
        log::info("maintenance: settings reset to defaults");
        Ok("Settings reset to defaults".into())
    } else {
        Err("Some settings couldn't be reset".into())
    }
}

/// Elevated: turns the sign-in auto-run task on or off.
pub fn set_auto(on: bool) -> Result<String, String> {
    tasks::on_mta(|| tasks::set_enabled(TASK_AUTO, on)).map_err(|e| e.to_string())?;
    let w = if on { "on" } else { "off" };
    log::info(&format!("maintenance: auto-run turned {w}"));
    Ok(format!("Auto-run turned {w}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_step_and_stop_at_the_ends() {
        assert_eq!(step_choice(&INTERVALS, 1, false), 0);
        assert_eq!(step_choice(&INTERVALS, 0, false), 0);
        assert_eq!(step_choice(&INTERVALS, 3, true), 7);
        assert_eq!(step_choice(&INTERVALS, 30, true), 30);
        assert_eq!(
            step_choice(&INTERVALS, 5, true),
            7,
            "hand-written value moves to a neighbour"
        );
        assert_eq!(step_choice(&INTERVALS, 5, false), 3);
    }

    #[test]
    fn defaults_are_daily_and_volume_10() {
        let c = Config::default();
        assert_eq!(c.target_volume, 10);
        for s in all_steps(&c) {
            assert_eq!(c.interval(s.id()), 1, "{}", s.id());
        }
        assert_eq!(interval_text(0), "off");
        assert_eq!(interval_text(7), "weekly");
    }

    #[test]
    fn number_settings_clamp_and_round_trip() {
        let mut c = Config::default();
        for (j, n) in NUMBERS.iter().enumerate() {
            let v = n.choices[0];
            number_set(&mut c, j, v);
            assert_eq!(number_get(&c, j), v, "{}", n.value);
        }
        number_set(&mut c, 0, 500);
        assert_eq!(c.target_volume, 100);
        number_set(&mut c, 1, 0);
        assert_eq!(c.temp_age_days, 1);
    }

    #[test]
    fn setting_ids_fit_admin_tokens() {
        // Admin tokens accept lower-case letters, digits, `_` and `-` only (apphub_core::action).
        let ok = |s: &str| {
            s.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        };
        for s in all_steps(&Config::default()) {
            assert!(ok(s.id()), "{}", s.id());
        }
        for n in &NUMBERS {
            assert!(ok(n.id), "{}", n.id);
        }
    }

    #[test]
    fn unknown_ids_and_values_are_refused_before_any_write() {
        assert!(apply("not_a_setting", 1).is_err());
        assert!(apply("dism_cleanup", 5).is_err(), "5 days is not a choice");
        assert!(apply("target_volume", 33).is_err());
    }
}
