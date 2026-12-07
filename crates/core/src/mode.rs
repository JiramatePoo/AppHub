//! Command line → mode. Strict: anything not exactly matching a known form is refused (ADR 0007: the admin task passes
//! `$(Arg0)` raw into `--admin $(Arg0)`, so a caller could try to smuggle extra arguments or odd page ids).

use std::path::PathBuf;

/// Admin pages the "AppHub Admin" task may open. Fixed list; ids are exact lowercase ASCII.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Maintenance,
    Updates,
    Apps,
    Startup,
    /// AppHub's own update (ADR 0008).
    Update,
}

impl Page {
    pub const ALL: [Page; 5] = [
        Page::Maintenance,
        Page::Updates,
        Page::Apps,
        Page::Startup,
        Page::Update,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Page::Maintenance => "maintenance",
            Page::Updates => "updates",
            Page::Apps => "apps",
            Page::Startup => "startup",
            Page::Update => "update",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Maintenance => "Maintenance",
            Page::Updates => "Updates",
            Page::Apps => "Apps",
            Page::Startup => "Startup apps",
            Page::Update => "App Hub update",
        }
    }

    /// Exact match against the allow-list.
    pub fn parse(id: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.id() == id)
    }
}

/// How this process was asked to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Normal window. `measure` = footprint gate output file.
    User {
        measure: Option<PathBuf>,
    },
    Admin(Page),
    Auto,
    Install,
    Uninstall,
    /// Start check after a self-update (elevated, run by the old version): re-registers tasks and the uninstall entry.
    PostUpdate,
    /// Debug builds only: runs the admin test sequence (needs a UAC-elevated start; never in release builds).
    SelfTest,
}

/// Why the command line was refused (logged; never echoed into an elevated action).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    UnknownPage(String),
    BadArguments(Vec<String>),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Debug formatting escapes control characters, so a hostile argument cannot forge log lines.
        match self {
            Refused::UnknownPage(p) => write!(f, "unknown admin page id {p:?}"),
            Refused::BadArguments(a) => write!(f, "unsupported arguments {a:?}"),
        }
    }
}

/// Parses the arguments after the exe name.
pub fn parse(args: &[String]) -> Result<Mode, Refused> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        [] => Ok(Mode::User { measure: None }),
        ["--measure", file] if !file.is_empty() => Ok(Mode::User {
            measure: Some(PathBuf::from(file)),
        }),
        ["--admin", id] => Page::parse(id)
            .map(Mode::Admin)
            .ok_or_else(|| Refused::UnknownPage(clip(id))),
        ["--auto"] => Ok(Mode::Auto),
        ["--install"] => Ok(Mode::Install),
        ["--uninstall"] => Ok(Mode::Uninstall),
        ["--post-update"] => Ok(Mode::PostUpdate),
        ["--selftest"] if cfg!(debug_assertions) => Ok(Mode::SelfTest),
        _ => Err(Refused::BadArguments(args.iter().take(8).map(|s| clip(s)).collect())),
    }
}

/// Keeps log lines short whatever a caller passes.
fn clip(s: &str) -> String {
    s.chars().take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Result<Mode, Refused> {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn every_page_id_round_trips() {
        for page in Page::ALL {
            assert_eq!(p(&["--admin", page.id()]), Ok(Mode::Admin(page)));
        }
    }

    #[test]
    fn unknown_or_odd_page_ids_are_refused() {
        for bad in [
            "",
            "Maintenance",
            "maintenance ",
            " maintenance",
            "maint",
            "../maintenance",
            "updates;apps",
            "อัปเดต",
        ] {
            assert!(
                matches!(p(&["--admin", bad]), Err(Refused::UnknownPage(_))),
                "{bad:?} accepted"
            );
        }
    }

    #[test]
    fn smuggled_arguments_are_refused() {
        // `$(Arg0)` = "maintenance --install" arrives as two arguments.
        assert!(matches!(
            p(&["--admin", "maintenance", "--install"]),
            Err(Refused::BadArguments(_))
        ));
        assert!(matches!(p(&["--admin"]), Err(Refused::BadArguments(_))));
        assert!(matches!(
            p(&["--install", "--admin", "apps"]),
            Err(Refused::BadArguments(_))
        ));
        assert!(matches!(p(&["--INSTALL"]), Err(Refused::BadArguments(_))));
        assert!(matches!(p(&["--measure", ""]), Err(Refused::BadArguments(_))));
    }

    #[test]
    fn plain_modes() {
        assert_eq!(p(&[]), Ok(Mode::User { measure: None }));
        assert_eq!(p(&["--auto"]), Ok(Mode::Auto));
        assert_eq!(p(&["--install"]), Ok(Mode::Install));
        assert_eq!(p(&["--uninstall"]), Ok(Mode::Uninstall));
        assert_eq!(
            p(&["--measure", "m.csv"]),
            Ok(Mode::User {
                measure: Some("m.csv".into())
            })
        );
    }

    #[test]
    fn refusal_text_escapes_control_characters_and_is_short() {
        let r = p(&["--admin", "x\r\nFAKE LOG LINE"]).unwrap_err().to_string();
        assert!(!r.contains('\n') && !r.contains('\r'));
        let long = "a".repeat(500);
        assert!(p(&["--admin", &long]).unwrap_err().to_string().len() < 120);
    }
}
