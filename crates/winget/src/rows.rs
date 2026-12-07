//! Typed rows of the winget tables AppHub reads.

use crate::table::first_table;
use crate::text::clean_lines;

/// Known sources.
pub const SOURCES: [&str; 2] = ["winget", "msstore"];

/// Shape of a winget package id (`Publisher.Name`, letters required, no empty parts) or a Store id (12 characters).
pub fn looks_like_id(s: &str) -> bool {
    let store = s.len() == 12 && s.chars().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase());
    let parts: Vec<&str> = s.split('.').collect();
    let winget = parts.len() >= 2
        && parts.iter().all(|p| !p.is_empty())
        && s.chars().any(|c| c.is_ascii_alphabetic())
        && !s.contains(char::is_whitespace);
    store || winget
}

/// Safe to pass to `--id`: ASCII letters, digits and `_ . + -` only (a cut-off id ends in `…` and is refused).
pub fn is_safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'))
}

/// Safe to pass to `--version`.
pub fn is_safe_version(s: &str) -> bool {
    !s.is_empty()
        && s != "Unknown"
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeRow {
    pub name: String,
    pub id: String,
    pub version: String,
    pub available: String,
    pub source: String,
}

impl UpgradeRow {
    /// The id can be passed to winget (not cut off, no odd characters).
    pub fn usable(&self) -> bool {
        is_safe_id(&self.id) && SOURCES.contains(&self.source.as_str())
    }
}

/// Result of `winget upgrade` (listing).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpgradeList {
    pub rows: Vec<UpgradeRow>,
    /// "N package(s) have pins that prevent upgrade".
    pub pinned: usize,
    /// winget's last line, kept for the UI when there are no rows (an error must not read as "up to date").
    pub last_line: String,
}

/// Parses `winget upgrade` output: rows of the FIRST table only (the second table needs explicit targeting).
pub fn parse_upgrade(text: &str) -> UpgradeList {
    let lines = clean_lines(text);
    let mut out = UpgradeList {
        last_line: lines.last().map(|l| l.trim().to_string()).unwrap_or_default(),
        ..Default::default()
    };
    for l in &lines {
        if let Some(n) = l.split_whitespace().next().and_then(|w| w.parse::<usize>().ok())
            && l.contains("have pins that prevent upgrade")
        {
            out.pinned = n;
        }
    }
    let by_columns = first_table(&lines, &["Name", "Id", "Version", "Available", "Source"], 5);
    let rows: Vec<UpgradeRow> = match by_columns {
        Some(cells) => cells
            .into_iter()
            .map(|c| UpgradeRow {
                name: c[0].clone(),
                id: c[1].clone(),
                version: c[2].clone(),
                available: c[3].clone(),
                source: c[4].clone(),
            })
            .filter(|r| SOURCES.contains(&r.source.as_str()) && !r.id.is_empty())
            .collect(),
        None => token_rows(&lines),
    };
    out.rows = rows;
    out
}

/// Fallback for outputs whose header we cannot read (localized Windows): rows anchored on the Source column, the id
/// shaped like an id, an optional `<`/`>` before the version (port of the old script's regex).
fn token_rows(lines: &[String]) -> Vec<UpgradeRow> {
    let mut rows = Vec::new();
    let mut in_table = false;
    for l in lines {
        if l.trim().len() >= 5 && l.trim().chars().all(|c| c == '-') {
            if in_table {
                break;
            }
            in_table = true;
            continue;
        }
        if !in_table {
            continue;
        }
        // Tokens with their byte offsets.
        let mut toks: Vec<(usize, &str)> = Vec::new();
        let mut start = None;
        for (i, c) in l.char_indices() {
            match (c.is_whitespace(), start) {
                (false, None) => start = Some(i),
                (true, Some(s)) => {
                    toks.push((s, &l[s..i]));
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(s) = start {
            toks.push((s, &l[s..]));
        }
        let n = toks.len();
        if n < 5 || !SOURCES.contains(&toks[n - 1].1) {
            continue;
        }
        let available = toks[n - 2].1;
        let (version, id_at) = if n >= 6 && matches!(toks[n - 4].1, ">" | "<") {
            (format!("{} {}", toks[n - 4].1, toks[n - 3].1), n - 5)
        } else {
            (toks[n - 3].1.to_string(), n - 4)
        };
        let (id_off, id) = toks[id_at];
        if !looks_like_id(id.trim_end_matches('\u{2026}')) || id_at == 0 {
            continue;
        }
        rows.push(UpgradeRow {
            name: l[..id_off].trim().to_string(),
            id: id.to_string(),
            version,
            available: available.to_string(),
            source: toks[n - 1].1.to_string(),
        });
    }
    rows
}

/// One installed app from `winget list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRow {
    pub name: String,
    /// winget id, or `ARP\...` / `MSIX\...` for apps winget only sees locally (may contain spaces).
    pub id: String,
    pub version: String,
    pub available: String,
    /// Empty when no winget source matches the app.
    pub source: String,
}

impl ListRow {
    /// winget can act on it (a source and a safe id).
    pub fn managed(&self) -> bool {
        SOURCES.contains(&self.source.as_str()) && is_safe_id(&self.id)
    }
}

/// Parses `winget list` (Available and Source columns optional, cells often empty).
pub fn parse_list(text: &str) -> Vec<ListRow> {
    let lines = clean_lines(text);
    let Some(cells) = first_table(&lines, &["Name", "Id", "Version", "Available", "Source"], 3) else {
        return Vec::new();
    };
    cells
        .into_iter()
        .filter(|c| !c[1].is_empty())
        .map(|c| ListRow {
            name: c[0].clone(),
            id: c[1].clone(),
            version: c[2].clone(),
            available: c[3].clone(),
            source: c[4].clone(),
        })
        .collect()
}

/// Pin kinds (`winget pin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinType {
    /// Skipped by `upgrade --all`, still upgradable explicitly.
    Pinning,
    /// No upgrade until the pin is removed.
    Blocking,
    /// Upgrades only within a version range (`24.*`).
    Gating,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinRow {
    pub name: String,
    pub id: String,
    /// Installed version; empty when the pinned package is not installed.
    pub version: String,
    pub source: String,
    pub pin_type: PinType,
    pub pinned_version: String,
}

/// Parses `winget pin list`.
pub fn parse_pins(text: &str) -> Vec<PinRow> {
    let lines = clean_lines(text);
    let Some(cells) = first_table(
        &lines,
        &["Name", "Id", "Version", "Source", "Pin type", "Pinned version"],
        5,
    ) else {
        return Vec::new();
    };
    cells
        .into_iter()
        .filter_map(|c| {
            let pin_type = match c[4].as_str() {
                "Pinning" => PinType::Pinning,
                "Blocking" => PinType::Blocking,
                "Gating" => PinType::Gating,
                _ => return None,
            };
            Some(PinRow {
                name: c[0].clone(),
                id: c[1].clone(),
                version: c[2].clone(),
                source: c[3].clone(),
                pin_type,
                pinned_version: c[5].clone(),
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRow {
    pub name: String,
    pub id: String,
    pub version: String,
    pub matched: String,
    pub source: String,
}

/// Parses `winget search` (the Match column is optional; it is absent for exact-name searches).
pub fn parse_search(text: &str) -> Vec<SearchRow> {
    let lines = clean_lines(text);
    let Some(cells) = first_table(&lines, &["Name", "Id", "Version", "Match", "Source"], 3) else {
        return Vec::new();
    };
    cells
        .into_iter()
        .filter(|c| !c[1].is_empty())
        .map(|c| SearchRow {
            name: c[0].clone(),
            id: c[1].clone(),
            version: c[2].clone(),
            matched: c[3].clone(),
            source: c[4].clone(),
        })
        .collect()
}

/// Parses `winget show --versions`: the version list, newest first as winget prints it.
pub fn parse_versions(text: &str) -> Vec<String> {
    let lines = clean_lines(text);
    let Some(d) = lines
        .iter()
        .position(|l| l.trim().len() >= 3 && l.trim().chars().all(|c| c == '-'))
    else {
        return Vec::new();
    };
    lines[d + 1..]
        .iter()
        .map(|l| l.trim().to_string())
        .take_while(|l| !l.is_empty())
        .filter(|v| is_safe_version(v))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const UPGRADE: &str = include_str!("../tests/fixtures/upgrade_synthetic.txt");
    const UPGRADE_NONE: &str = include_str!("../tests/fixtures/upgrade_none_pinned.txt");
    const PINS: &str = include_str!("../tests/fixtures/pin_list.txt");
    const SEARCH: &str = include_str!("../tests/fixtures/search_7zip.txt");
    const VERSIONS: &str = include_str!("../tests/fixtures/show_versions_jq.txt");
    const MISSING: &str = include_str!("../tests/fixtures/upgrade_missing_id.txt");
    const BADSOURCE: &str = include_str!("../tests/fixtures/search_badsource.txt");

    #[test]
    fn upgrade_rows_from_first_table_only() {
        let u = parse_upgrade(UPGRADE);
        let ids: Vec<&str> = u.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "Git.Git",
                "Thai.Game",
                "Microsoft.VCRedist.2015+.x64",
                "9N0DX20HK701",
                "Vendor.SomeApp",
                "Vendor.VeryLongIdThatGetsC\u{2026}"
            ]
        );
        assert!(!ids.contains(&"Vendor.Pinned"), "second table must be ignored");
        let thai = &u.rows[1];
        assert_eq!(thai.name, "เกมส์ทดสอบ");
        assert_eq!((thai.version.as_str(), thai.available.as_str()), ("1.0", "1.1"));
        let vc = &u.rows[2];
        assert_eq!(vc.version, "> 14.38.33130");
        assert_eq!(vc.available, "14.44.35211.0");
        assert_eq!(u.rows[3].source, "msstore");
        assert_eq!(u.rows[4].version, "Unknown");
        assert!(u.rows[0].usable());
        assert!(!u.rows[5].usable(), "cut-off id must not be passed to winget");
    }

    #[test]
    fn token_fallback_matches_column_parse() {
        let lines = clean_lines(UPGRADE);
        let t = token_rows(&lines);
        assert_eq!(t.len(), 6);
        assert_eq!(t[1].name, "เกมส์ทดสอบ");
        assert_eq!(t[2].version, "> 14.38.33130");
        assert_eq!(t[2].id, "Microsoft.VCRedist.2015+.x64");
    }

    #[test]
    fn no_updates_with_pins_note() {
        let u = parse_upgrade(UPGRADE_NONE);
        assert!(u.rows.is_empty());
        assert_eq!(u.pinned, 1);
        let m = parse_upgrade(MISSING);
        assert!(m.rows.is_empty());
        assert_eq!(m.last_line, "No installed package found matching input criteria.");
    }

    #[test]
    fn pins_real_capture() {
        let p = parse_pins(PINS);
        assert_eq!(p.len(), 10);
        let node = p.iter().find(|r| r.id == "OpenJS.NodeJS.LTS").unwrap();
        assert_eq!((node.pin_type, node.pinned_version.as_str()), (PinType::Gating, "24.*"));
        let hub = p.iter().find(|r| r.id == "Unity.UnityHub").unwrap();
        assert_eq!(hub.version, "> 4.0.2.65535");
        let u2022 = p.iter().find(|r| r.id == "Unity.Unity.2022").unwrap();
        assert_eq!(u2022.version, "", "not installed: empty version cell");
        assert_eq!(u2022.pin_type, PinType::Blocking);
        assert_eq!(
            p.iter().find(|r| r.id == "Unity.Unity.2020").unwrap().name,
            "Unity 6000.3.27f2"
        );
    }

    #[test]
    fn search_real_capture() {
        let s = parse_search(SEARCH);
        assert_eq!(s.len(), 12);
        assert_eq!(
            s[0],
            SearchRow {
                name: "7-Zip".into(),
                id: "7zip.7zip".into(),
                version: "26.06".into(),
                matched: "Moniker: 7zip".into(),
                source: "winget".into()
            }
        );
        let zr = s.iter().find(|r| r.id == "7zip.7zr").unwrap();
        assert_eq!(zr.matched, "");
        assert_eq!(
            s.iter().find(|r| r.id == "mcmilk.7zip-zstd").unwrap().version,
            "26.02-v1.5.7-R2"
        );
        assert!(parse_search(BADSOURCE).is_empty());
    }

    #[test]
    fn installed_list_real_layout() {
        let l = parse_list(include_str!("../tests/fixtures/list_mixed.txt"));
        assert_eq!(l.len(), 6);
        assert_eq!(l[0].id, "7zip.7zip");
        assert!(l[0].managed());
        let arp = l.iter().find(|r| r.name == "Example Tool With Spaces").unwrap();
        assert_eq!(arp.id, r"ARP\Machine\X64\Example Tool Install Manager");
        assert_eq!(arp.source, "");
        assert!(
            !arp.managed(),
            "local-only apps are uninstalled from Settings, not by id"
        );
        let git = l.iter().find(|r| r.id == "Git.Git").unwrap();
        assert_eq!((git.version.as_str(), git.available.as_str()), ("2.56.0", "2.56.1"));
        let msix = l.iter().find(|r| r.name == "AV1 Video Extension").unwrap();
        assert!(msix.id.starts_with(r"MSIX\"));
    }

    #[test]
    fn versions_real_capture() {
        assert_eq!(
            parse_versions(VERSIONS),
            vec!["1.8.2", "1.8.1", "1.8.0", "1.7.1", "1.7", "1.6"]
        );
        assert!(parse_versions("No package found matching input criteria.").is_empty());
    }

    #[test]
    fn id_shapes() {
        for ok in ["Git.Git", "Microsoft.VCRedist.2015+.x64", "9N0DX20HK701", "7zip.7zip"] {
            assert!(looks_like_id(ok), "{ok}");
        }
        for bad in ["26.06", "1.2.3", "Git", "a..b", "Some App"] {
            assert!(!looks_like_id(bad), "{bad}");
        }
        assert!(is_safe_id("Microsoft.VCRedist.2015+.x64"));
        assert!(!is_safe_id("Vendor.Cut\u{2026}"));
        assert!(!is_safe_id("a\"b"));
        assert!(!is_safe_id(""));
        assert!(is_safe_version("26.02-v1.5.7-R2"));
        assert!(!is_safe_version("Unknown"));
        assert!(!is_safe_version("> 1.0"));
    }
}
