//! Command line → mode. Strict: anything not exactly matching a known form is refused. The admin task passes
//! `$(Arg0)` raw into `--admin $(Arg0)` (ADR 0007, 0011), so a caller could try to smuggle extra arguments: the single
//! argument after `--admin` is an action token checked by `action::Request::parse`.

use crate::action::Request;
use std::path::PathBuf;

/// How this process was asked to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Normal window. `measure` = footprint gate output file.
    User {
        measure: Option<PathBuf>,
    },
    /// One admin action, elevated, no window (ADR 0011).
    AdminAction(Request),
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
    BadAction(&'static str, String),
    BadArguments(Vec<String>),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Debug formatting escapes control characters, so a hostile argument cannot forge log lines.
        match self {
            Refused::BadAction(why, a) => write!(f, "refused admin action ({why}) {a:?}"),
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
        ["--admin", token] => Request::parse(token)
            .map(Mode::AdminAction)
            .map_err(|why| Refused::BadAction(why, clip(token))),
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
    use crate::action::Action;

    fn p(a: &[&str]) -> Result<Mode, Refused> {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn admin_action_parses() {
        assert_eq!(
            p(&["--admin", "run-due.n0000000000000007"]),
            Ok(Mode::AdminAction(Request {
                action: Action::RunDue,
                id: 7
            }))
        );
    }

    #[test]
    fn old_page_ids_and_odd_tokens_are_refused() {
        for bad in [
            "",
            "maintenance",
            "updates",
            "apps",
            "startup",
            "update",
            "Maintenance",
            "run-due",
            "../maintenance",
            "updates;apps",
            "อัปเดต",
        ] {
            assert!(
                matches!(p(&["--admin", bad]), Err(Refused::BadAction(..))),
                "{bad:?} accepted"
            );
        }
    }

    #[test]
    fn smuggled_arguments_are_refused() {
        // `$(Arg0)` = "run-due.n… --install" arrives as two arguments.
        assert!(matches!(
            p(&["--admin", "run-due.n0000000000000001", "--install"]),
            Err(Refused::BadArguments(_))
        ));
        assert!(matches!(p(&["--admin"]), Err(Refused::BadArguments(_))));
        assert!(matches!(
            p(&["--install", "--admin", "run-due.n0000000000000001"]),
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
        assert!(p(&["--admin", &long]).unwrap_err().to_string().len() < 140);
    }
}
