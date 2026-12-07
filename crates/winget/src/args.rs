//! Command lines for winget. Every id and version is validated before it is passed (a cut-off or odd id never
//! reaches winget); arguments go through `std::process::Command`, which quotes them, never through a shell.

use crate::rows::{SOURCES, UpgradeRow, is_safe_id, is_safe_version};

/// Why an argument list was not built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    UnsafeId(String),
    UnknownSource(String),
    BadQuery,
}

const QUIET: [&str; 2] = ["--accept-source-agreements", "--disable-interactivity"];

fn v(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

fn check(id: &str, source: &str) -> Result<(), ArgError> {
    if !is_safe_id(id) {
        return Err(ArgError::UnsafeId(id.chars().take(64).collect()));
    }
    if !SOURCES.contains(&source) {
        return Err(ArgError::UnknownSource(source.chars().take(32).collect()));
    }
    Ok(())
}

/// `winget upgrade` listing (pinned packages excluded, as winget does by default).
pub fn upgrade_list() -> Vec<String> {
    let mut a = v(&["upgrade"]);
    a.extend(v(&QUIET));
    a
}

/// Upgrade one listed row: exact id, its source, and the exact version shown for winget rows, so a gating pin
/// (`24.*`) can never jump a major. Store rows and "Unknown" versions get no `--version`.
pub fn upgrade_one(row: &UpgradeRow) -> Result<Vec<String>, ArgError> {
    check(&row.id, &row.source)?;
    let mut a = v(&["upgrade", "--id", &row.id, "--exact", "--source", &row.source]);
    if row.source == "winget" && is_safe_version(&row.available) {
        a.extend(v(&["--version", &row.available]));
    }
    a.extend(v(&["--silent", "--accept-package-agreements"]));
    a.extend(v(&QUIET));
    Ok(a)
}

/// Install by exact id and source, optionally a version and a scope (`user`/`machine`).
pub fn install(id: &str, source: &str, version: Option<&str>, scope: Option<&str>) -> Result<Vec<String>, ArgError> {
    check(id, source)?;
    let mut a = v(&["install", "--id", id, "--exact", "--source", source]);
    if let Some(ver) = version {
        if !is_safe_version(ver) {
            return Err(ArgError::UnsafeId(ver.chars().take(64).collect()));
        }
        a.extend(v(&["--version", ver]));
    }
    if let Some(s) = scope.filter(|s| matches!(*s, "user" | "machine")) {
        a.extend(v(&["--scope", s]));
    }
    a.extend(v(&["--silent", "--accept-package-agreements"]));
    a.extend(v(&QUIET));
    Ok(a)
}

/// Uninstall by exact id. Never `--force`.
pub fn uninstall(id: &str, source: &str) -> Result<Vec<String>, ArgError> {
    check(id, source)?;
    let mut a = v(&["uninstall", "--id", id, "--exact", "--source", source, "--silent"]);
    a.extend(v(&QUIET));
    Ok(a)
}

pub fn pin_list() -> Vec<String> {
    v(&["pin", "list", "--disable-interactivity"])
}

/// `winget upgrade --include-pinned` listing (shows what pins hold back).
pub fn upgrade_list_including_pinned() -> Vec<String> {
    let mut a = v(&["upgrade", "--include-pinned"]);
    a.extend(v(&QUIET));
    a
}

/// What a new pin does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinKind {
    /// Skipped by `upgrade --all`, still upgradable explicitly.
    Pinning,
    /// No upgrade until removed.
    Blocking,
    /// Only within a version range such as `24.*`.
    Gating(String),
}

/// A version range for a gating pin: safe characters, `*` allowed only as the whole last part.
pub fn is_safe_range(r: &str) -> bool {
    let parts: Vec<&str> = r.split('.').collect();
    !r.is_empty()
        && r.len() <= 64
        && parts.iter().enumerate().all(|(i, p)| {
            !p.is_empty()
                && (*p == "*" && i == parts.len() - 1
                    || p.chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')))
        })
}

/// `winget pin add` for an exact id and source.
pub fn pin_add(id: &str, source: &str, kind: &PinKind) -> Result<Vec<String>, ArgError> {
    check(id, source)?;
    let mut a = v(&["pin", "add", "--id", id, "--exact", "--source", source]);
    match kind {
        PinKind::Pinning => {}
        PinKind::Blocking => a.push("--blocking".into()),
        PinKind::Gating(r) => {
            if !is_safe_range(r) {
                return Err(ArgError::UnsafeId(r.chars().take(64).collect()));
            }
            a.extend(v(&["--version", r]));
        }
    }
    a.push("--force".into()); // replace an existing pin of the same package (pin add refuses otherwise)
    a.extend(v(&QUIET));
    Ok(a)
}

/// `winget pin remove` for an exact id and source.
pub fn pin_remove(id: &str, source: &str) -> Result<Vec<String>, ArgError> {
    check(id, source)?;
    let mut a = v(&["pin", "remove", "--id", id, "--exact", "--source", source]);
    a.extend(v(&QUIET));
    Ok(a)
}

/// `winget search <query>`: the query is user text; it is passed as one argument (no shell), limited to printable
/// characters and 100 characters.
pub fn search(query: &str) -> Result<Vec<String>, ArgError> {
    let q = query.trim();
    if q.is_empty() || q.chars().count() > 100 || q.chars().any(char::is_control) || q.starts_with('-') {
        return Err(ArgError::BadQuery);
    }
    let mut a = v(&["search", q]);
    a.extend(v(&QUIET));
    Ok(a)
}

/// Available versions of a package (`winget show --versions`).
pub fn show_versions(id: &str, source: &str) -> Result<Vec<String>, ArgError> {
    check(id, source)?;
    let mut a = v(&["show", "--id", id, "--exact", "--source", source, "--versions"]);
    a.extend(v(&QUIET));
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, src: &str, avail: &str) -> UpgradeRow {
        UpgradeRow {
            name: "n".into(),
            id: id.into(),
            version: "1".into(),
            available: avail.into(),
            source: src.into(),
        }
    }

    #[test]
    fn upgrade_pins_exact_version_for_winget_rows() {
        let a = upgrade_one(&row("OpenJS.NodeJS.LTS", "winget", "24.22.4")).unwrap();
        assert!(a.windows(2).any(|w| w == ["--version", "24.22.4"]));
        assert!(a.contains(&"--exact".to_string()));
        let store = upgrade_one(&row("9N0DX20HK701", "msstore", "1.26")).unwrap();
        assert!(!store.contains(&"--version".to_string()));
        let unknown = upgrade_one(&row("Vendor.App", "winget", "Unknown")).unwrap();
        assert!(!unknown.contains(&"--version".to_string()));
    }

    #[test]
    fn unsafe_values_are_refused() {
        assert!(matches!(
            upgrade_one(&row("Vendor.Cut\u{2026}", "winget", "1")),
            Err(ArgError::UnsafeId(_))
        ));
        assert!(matches!(
            upgrade_one(&row("Vendor.App", "evilsource", "1")),
            Err(ArgError::UnknownSource(_))
        ));
        assert!(matches!(
            install("a\" --force \"b", "winget", None, None),
            Err(ArgError::UnsafeId(_))
        ));
        assert!(matches!(
            install("Vendor.App", "winget", Some("1.0 --force"), None),
            Err(ArgError::UnsafeId(_))
        ));
        assert!(
            !uninstall("Vendor.App", "winget")
                .unwrap()
                .contains(&"--force".to_string())
        );
    }

    #[test]
    fn search_queries() {
        assert_eq!(search(" 7zip ").unwrap()[1], "7zip");
        assert_eq!(search("โปรแกรม ไทย").unwrap()[1], "โปรแกรม ไทย");
        assert_eq!(search(""), Err(ArgError::BadQuery));
        assert_eq!(
            search("--source x"),
            Err(ArgError::BadQuery),
            "a query must not become an option"
        );
        assert_eq!(search("a\nb"), Err(ArgError::BadQuery));
        assert_eq!(search(&"x".repeat(101)), Err(ArgError::BadQuery));
    }

    #[test]
    fn pins() {
        let b = pin_add("Unity.Unity.6000", "winget", &PinKind::Blocking).unwrap();
        assert!(b.contains(&"--blocking".to_string()));
        let g = pin_add("OpenJS.NodeJS.LTS", "winget", &PinKind::Gating("24.*".into())).unwrap();
        assert!(g.windows(2).any(|w| w == ["--version", "24.*"]));
        assert!(pin_add("OpenJS.NodeJS.LTS", "winget", &PinKind::Gating("*.1".into())).is_err());
        assert!(pin_add("OpenJS.NodeJS.LTS", "winget", &PinKind::Gating("24.* ; x".into())).is_err());
        assert!(is_safe_range("1.2.*"));
        assert!(is_safe_range("6000.3.27f2"));
        assert!(!is_safe_range(""));
        assert!(
            pin_remove("Valve.Steam", "winget")
                .unwrap()
                .contains(&"remove".to_string())
        );
        assert!(pin_remove("Bad Id", "winget").is_err());
    }

    #[test]
    fn scope_filter() {
        let a = install("Vendor.App", "winget", Some("1.2"), Some("machine")).unwrap();
        assert!(a.windows(2).any(|w| w == ["--scope", "machine"]));
        let b = install("Vendor.App", "winget", None, Some("everywhere")).unwrap();
        assert!(!b.contains(&"--scope".to_string()));
    }
}
