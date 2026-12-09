//! Admin action tokens (ADR 0011). The user window asks for one admin action by starting the no-prompt task
//! "AppHub Admin" with one argument; the task runs `AppHub.exe --admin $(Arg0)`, pasting it raw. So the token must survive
//! raw pasting (no spaces, quotes or shell characters) and is parsed by a strict allow-list:
//!
//! - segments of `[a-z0-9-]+` joined by `.`, at most 512 characters;
//! - the last segment is the request id: `n` + 16 lowercase hex digits;
//! - strings travel as even-length lowercase hex of strict UTF-8 and are checked again after decoding;
//! - arguments are identifiers only; the elevated side re-derives everything from fresh system data.
//!
//! Verbs are only ever added, never changed: after a self-update an old user window may talk to a new helper.

/// Where a machine-wide startup entry lives (per-user entries are changed by the user window itself).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupSource {
    /// HKLM Run.
    RunMachine,
    /// HKLM WOW6432Node Run.
    RunMachine32,
    /// All-users Startup folder.
    FolderCommon,
    /// Logon task.
    Task,
}

impl StartupSource {
    const ALL: [(StartupSource, &'static str); 4] = [
        (StartupSource::RunMachine, "rm"),
        (StartupSource::RunMachine32, "r32"),
        (StartupSource::FolderCommon, "fc"),
        (StartupSource::Task, "t"),
    ];

    pub fn code(self) -> &'static str {
        Self::ALL.iter().find(|(s, _)| *s == self).map_or("", |(_, c)| c)
    }

    fn parse(code: &str) -> Option<StartupSource> {
        Self::ALL.iter().find(|(_, c)| *c == code).map(|(s, _)| *s)
    }
}

/// One admin action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Maintenance: run due steps / all steps / a dry run.
    RunDue,
    RunAll,
    Dry,
    /// Maintenance: the sign-in run (due steps; waits up to 3 minutes for the network).
    RunAuto,
    /// Stop the maintenance run in progress.
    Stop,
    /// Turn the sign-in auto-run task on or off.
    Auto(bool),
    /// Maintenance setting: step or value id, absolute value (checked against the allowed choices).
    Set {
        id: String,
        value: u32,
    },
    /// Maintenance settings back to defaults.
    Defaults,
    /// Exclude / include a winget package id from the maintenance app updates.
    Exclude(String),
    Include(String),
    /// Hide / unhide a Windows Update by its update id (GUID, lower case).
    Hide(String),
    Unhide(String),
    /// Exclude drivers from Windows Update; feature-version hold.
    Drivers(bool),
    Hold(bool),
    /// Turn a machine-wide startup entry on/off. `key` = first 16 bytes of SHA-256 of the entry name, as 32 hex.
    Startup {
        source: StartupSource,
        key: String,
        on: bool,
    },
    /// Install App Hub release `tag` (the helper checks GitHub itself).
    SelfUpdate(String),
    /// Start or renew the CPU temperature sampler (ADR 0013): it writes `run\sensors` once a second for 45 s after the
    /// last request. No arguments.
    Sensors,
}

/// An action plus the request id the user window waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub action: Action,
    pub id: u64,
}

pub const MAX_TOKEN: usize = 512;

fn hex_encode(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

/// Even-length lowercase hex of strict UTF-8.
fn hex_decode(h: &str) -> Option<String> {
    if h.is_empty()
        || !h.len().is_multiple_of(2)
        || !h.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

fn on_off(s: &str) -> Option<bool> {
    match s {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn on_off_text(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

/// winget package id: letters, digits, `. _ + -`, 1..=128 characters.
pub fn valid_package_id(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'+' | b'-'))
}

/// Windows Update id: lowercase hex and `-`, 1..=64 characters.
pub fn valid_update_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c) || c == b'-')
}

/// Setting id: lowercase letters, digits, `_ -`, 1..=40 characters.
fn valid_setting_id(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

/// Release tag: letters, digits, `. -`, 2..=40 characters, starting with `v`.
fn valid_tag(s: &str) -> bool {
    (2..=40).contains(&s.len())
        && s.starts_with('v')
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
}

fn valid_key(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl Request {
    /// The task argument for this request.
    pub fn to_token(&self) -> String {
        let body = match &self.action {
            Action::RunDue => "run-due".to_string(),
            Action::RunAll => "run-all".to_string(),
            Action::Dry => "dry".to_string(),
            Action::RunAuto => "run-auto".to_string(),
            Action::Stop => "stop".to_string(),
            Action::Auto(on) => format!("auto.{}", on_off_text(*on)),
            Action::Set { id, value } => format!("set.{}.{value}", hex_encode(id)),
            Action::Defaults => "defaults".to_string(),
            Action::Exclude(id) => format!("exclude.{}", hex_encode(id)),
            Action::Include(id) => format!("include.{}", hex_encode(id)),
            Action::Hide(id) => format!("hide.{id}"),
            Action::Unhide(id) => format!("unhide.{id}"),
            Action::Drivers(on) => format!("drivers.{}", on_off_text(*on)),
            Action::Hold(on) => format!("hold.{}", on_off_text(*on)),
            Action::Startup { source, key, on } => {
                format!("startup.{}.{key}.{}", source.code(), on_off_text(*on))
            }
            Action::SelfUpdate(tag) => format!("selfupdate.{}", hex_encode(tag)),
            Action::Sensors => "sensors".to_string(),
        };
        format!("{body}.n{:016x}", self.id)
    }

    /// Strict parse of a task argument. `Err` carries a short reason (never the token itself).
    pub fn parse(token: &str) -> Result<Request, &'static str> {
        if token.is_empty() || token.len() > MAX_TOKEN {
            return Err("length");
        }
        let segs: Vec<&str> = token.split('.').collect();
        if segs.iter().any(|s| {
            s.is_empty()
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        }) {
            return Err("characters");
        }
        let (last, body) = segs.split_last().ok_or("empty")?;
        let id = last
            .strip_prefix('n')
            .filter(|h| h.len() == 16 && h.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
            .and_then(|h| u64::from_str_radix(h, 16).ok())
            .ok_or("request id")?;
        let action = match body {
            ["run-due"] => Action::RunDue,
            ["run-all"] => Action::RunAll,
            ["dry"] => Action::Dry,
            ["run-auto"] => Action::RunAuto,
            ["stop"] => Action::Stop,
            ["defaults"] => Action::Defaults,
            ["auto", v] => Action::Auto(on_off(v).ok_or("on/off")?),
            ["drivers", v] => Action::Drivers(on_off(v).ok_or("on/off")?),
            ["hold", v] => Action::Hold(on_off(v).ok_or("on/off")?),
            ["set", id, value] => {
                let id = hex_decode(id).filter(|s| valid_setting_id(s)).ok_or("setting id")?;
                if value.len() > 6 || !value.bytes().all(|c| c.is_ascii_digit()) {
                    return Err("value");
                }
                Action::Set {
                    id,
                    value: value.parse().map_err(|_| "value")?,
                }
            }
            ["exclude", h] => Action::Exclude(hex_decode(h).filter(|s| valid_package_id(s)).ok_or("package id")?),
            ["include", h] => Action::Include(hex_decode(h).filter(|s| valid_package_id(s)).ok_or("package id")?),
            ["hide", id] if valid_update_id(id) => Action::Hide(id.to_string()),
            ["unhide", id] if valid_update_id(id) => Action::Unhide(id.to_string()),
            ["startup", src, key, v] => Action::Startup {
                source: StartupSource::parse(src).ok_or("startup source")?,
                key: Some(key.to_string()).filter(|k| valid_key(k)).ok_or("startup key")?,
                on: on_off(v).ok_or("on/off")?,
            },
            ["sensors"] => Action::Sensors,
            ["selfupdate", h] => Action::SelfUpdate(hex_decode(h).filter(|s| valid_tag(s)).ok_or("tag")?),
            _ => return Err("unknown action"),
        };
        Ok(Request { action, id })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Action> {
        vec![
            Action::RunDue,
            Action::RunAll,
            Action::Dry,
            Action::RunAuto,
            Action::Stop,
            Action::Auto(true),
            Action::Auto(false),
            Action::Set {
                id: "windows_update".into(),
                value: 7,
            },
            Action::Defaults,
            Action::Exclude("Microsoft.VisualStudioCode".into()),
            Action::Include("Git.Git".into()),
            Action::Hide("1a2b3c4d-0000-4000-8000-00000000abcd".into()),
            Action::Unhide("1a2b3c4d-0000-4000-8000-00000000abcd".into()),
            Action::Drivers(true),
            Action::Hold(false),
            Action::Startup {
                source: StartupSource::Task,
                key: "0123456789abcdef0123456789abcdef".into(),
                on: false,
            },
            Action::SelfUpdate("v1.2.3-test".into()),
            Action::Sensors,
        ]
    }

    #[test]
    fn every_action_round_trips() {
        for (i, a) in all().into_iter().enumerate() {
            let r = Request {
                action: a,
                id: 0xfedc_ba98_7654_3210 ^ i as u64,
            };
            let t = r.to_token();
            assert!(t.len() <= MAX_TOKEN, "{t}");
            assert_eq!(Request::parse(&t), Ok(r), "{t}");
        }
    }

    #[test]
    fn longest_package_id_fits() {
        let r = Request {
            action: Action::Exclude("a".repeat(128)),
            id: 1,
        };
        assert_eq!(Request::parse(&r.to_token()), Ok(r));
        let too_long = format!("exclude.{}.n0000000000000001", "61".repeat(129));
        assert!(Request::parse(&too_long).is_err());
    }

    #[test]
    fn length_limit() {
        let id = ".n0000000000000001";
        let ok = format!("{}{id}", "a".repeat(MAX_TOKEN - id.len()));
        assert_eq!(ok.len(), MAX_TOKEN);
        assert_eq!(Request::parse(&ok), Err("unknown action"));
        let long = format!("{}{id}", "a".repeat(MAX_TOKEN + 1 - id.len()));
        assert_eq!(Request::parse(&long), Err("length"));
    }

    #[test]
    fn odd_characters_are_refused() {
        for bad in [
            "RUN-DUE.n0000000000000001",
            "run due.n0000000000000001",
            "run_due.n0000000000000001",
            "run-due/x.n0000000000000001",
            "run-due\\x.n0000000000000001",
            "run-due\".n0000000000000001",
            "run-due%.n0000000000000001",
            "run-due --install.n0000000000000001",
            "อัปเดต.n0000000000000001",
            "run-due\r\n.n0000000000000001",
            "run-due..n0000000000000001",
            ".run-due.n0000000000000001",
            "run-due.n0000000000000001.",
            "",
        ] {
            assert!(Request::parse(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn request_id_must_be_last_and_exact() {
        for bad in [
            "run-due",
            "run-due.n000000000000001",
            "run-due.n00000000000000001",
            "run-due.N0000000000000001",
            "run-due.n000000000000000g",
            "n0000000000000001.run-due",
            "run-due.x0000000000000001",
        ] {
            assert!(Request::parse(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn unknown_verbs_old_pages_and_bad_args() {
        for bad in [
            "maintenance.n0000000000000001",
            "updates.n0000000000000001",
            "apps.n0000000000000001",
            "install.n0000000000000001",
            "auto.yes.n0000000000000001",
            "auto.n0000000000000001",
            "set.zz.5.n0000000000000001",
            "set.616.5.n0000000000000001",
            "set.41.5.n0000000000000001",
            "set.61.-5.n0000000000000001",
            "set.61.9999999.n0000000000000001",
            "exclude.4.n0000000000000001",
            "exclude.4A.n0000000000000001",
            "exclude.ff.n0000000000000001",
            "exclude.2f.n0000000000000001",
            "hide.1a2b-g.n0000000000000001",
            "startup.ru.0123456789abcdef0123456789abcdef.on.n0000000000000001",
            "startup.t.0123.on.n0000000000000001",
            "startup.t.0123456789abcdef0123456789abcdef.maybe.n0000000000000001",
            "selfupdate.312e30.n0000000000000001",
            "run-due.extra.n0000000000000001",
            "sensors.on.n0000000000000001",
            "sensors.n0000000000000001.x",
        ] {
            assert!(Request::parse(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn decoded_strings_are_checked_again() {
        // Hex of "a b" (space) and of invalid UTF-8.
        assert!(Request::parse("exclude.612062.n0000000000000001").is_err());
        assert!(Request::parse("exclude.c3.n0000000000000001").is_err());
        assert!(valid_package_id("Git.Git") && !valid_package_id("a/b") && !valid_package_id(""));
        assert!(valid_update_id("abc-123") && !valid_update_id("ABC") && !valid_update_id("x"));
    }
}
