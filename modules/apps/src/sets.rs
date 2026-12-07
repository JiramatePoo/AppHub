//! App sets: the winget export JSON (so `winget import -i <file>` works without AppHub) plus a top-level `AppHub` key
//! for what winget's format cannot hold (pins). Files are user-chosen and may be edited by hand: everything is
//! validated; problems are listed, never fatal.

use apphub_core::json::{self, Json};
use apphub_winget::rows::{SOURCES, is_safe_id, is_safe_version};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetPackage {
    pub id: String,
    pub source: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetPin {
    pub id: String,
    pub source: String,
    /// `Pinning`, `Blocking` or `Gating`.
    pub kind: String,
    pub range: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppSet {
    pub packages: Vec<SetPackage>,
    pub pins: Vec<SetPin>,
    pub problems: Vec<String>,
}

/// Reads a set file's text.
pub fn parse_set(text: &str) -> Result<AppSet, String> {
    let doc = json::parse(text).map_err(|e| format!("Not a valid app set file: {e}"))?;
    let mut set = AppSet::default();
    let sources = doc.get("Sources").ok_or("Not a winget export file (no \"Sources\")")?;
    for src in sources.arr() {
        let name = src
            .get("SourceDetails")
            .and_then(|d| d.get("Name"))
            .and_then(Json::str)
            .unwrap_or("");
        if !SOURCES.contains(&name) {
            set.problems
                .push(format!("Source {name:?} isn't supported (only winget and msstore)"));
            continue;
        }
        for p in src.get("Packages").map(Json::arr).unwrap_or(&[]) {
            let id = p.get("PackageIdentifier").and_then(Json::str).unwrap_or("").to_string();
            if !is_safe_id(&id) {
                set.problems.push(format!(
                    "Skipped an unusable package ID {:?}",
                    id.chars().take(64).collect::<String>()
                ));
                continue;
            }
            let version = p.get("Version").and_then(Json::str).map(str::to_string);
            if let Some(v) = &version
                && !is_safe_version(v)
            {
                set.problems.push(format!(
                    "{id}: unusable version {v:?}, so the latest version will be installed"
                ));
            }
            let version = version.filter(|v| is_safe_version(v));
            if !set
                .packages
                .iter()
                .any(|x| x.id.eq_ignore_ascii_case(&id) && x.source == name)
            {
                set.packages.push(SetPackage {
                    id,
                    source: name.to_string(),
                    version,
                });
            }
        }
    }
    if let Some(ah) = doc.get("AppHub") {
        for p in ah.get("Pins").map(Json::arr).unwrap_or(&[]) {
            let id = p.get("Id").and_then(Json::str).unwrap_or("").to_string();
            let source = p.get("Source").and_then(Json::str).unwrap_or("winget").to_string();
            let kind = p.get("Type").and_then(Json::str).unwrap_or("").to_string();
            let range = p.get("Range").and_then(Json::str).map(str::to_string);
            let ok_kind = matches!(kind.as_str(), "Pinning" | "Blocking")
                || (kind == "Gating" && range.as_deref().is_some_and(apphub_winget::args::is_safe_range));
            if !is_safe_id(&id) || !SOURCES.contains(&source.as_str()) || !ok_kind {
                set.problems.push(format!(
                    "Skipped an unusable pin for {:?}",
                    id.chars().take(64).collect::<String>()
                ));
                continue;
            }
            set.pins.push(SetPin {
                id,
                source,
                kind,
                range,
            });
        }
    }
    Ok(set)
}

/// Adds the `AppHub` key (pins) to a winget export document and renders the set file.
pub fn add_extras(export_text: &str, pins: &[SetPin]) -> Result<String, String> {
    let mut doc = json::parse(export_text).map_err(|e| format!("winget export output unreadable: {e}"))?;
    let pins_json: Vec<Json> = pins
        .iter()
        .map(|p| {
            let mut o = vec![
                ("Id".to_string(), Json::Str(p.id.clone())),
                ("Source".to_string(), Json::Str(p.source.clone())),
                ("Type".to_string(), Json::Str(p.kind.clone())),
            ];
            if let Some(r) = &p.range {
                o.push(("Range".to_string(), Json::Str(r.clone())));
            }
            Json::Obj(o)
        })
        .collect();
    let extra = Json::Obj(vec![
        ("FormatVersion".into(), Json::Num(1.0)),
        ("Pins".into(), Json::Arr(pins_json)),
    ]);
    match &mut doc {
        Json::Obj(m) => {
            m.retain(|(k, _)| k != "AppHub");
            m.push(("AppHub".into(), extra));
        }
        _ => return Err("winget export output is not an object".into()),
    }
    Ok(json::render(&doc))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SET: &str = r#"{
  "$schema": "https://aka.ms/winget-packages.schema.2.0.json",
  "Sources": [
    { "Packages": [ {"PackageIdentifier": "jqlang.jq", "Version": "1.8.1"}, {"PackageIdentifier": "sharkdp.fd"},
                    {"PackageIdentifier": "bad id"}, {"PackageIdentifier": "jqlang.jq"} ],
      "SourceDetails": {"Name": "winget"} },
    { "Packages": [ {"PackageIdentifier": "9N0DX20HK701"} ], "SourceDetails": {"Name": "msstore"} },
    { "Packages": [ {"PackageIdentifier": "x.y"} ], "SourceDetails": {"Name": "evil"} }
  ],
  "AppHub": { "FormatVersion": 1, "Pins": [
    {"Id": "jqlang.jq", "Source": "winget", "Type": "Blocking"},
    {"Id": "OpenJS.NodeJS.LTS", "Source": "winget", "Type": "Gating", "Range": "24.*"},
    {"Id": "x.y", "Type": "Gating"}
  ] }
}"#;

    #[test]
    fn reads_packages_pins_and_problems() {
        let s = parse_set(SET).unwrap();
        let ids: Vec<&str> = s.packages.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["jqlang.jq", "sharkdp.fd", "9N0DX20HK701"],
            "deduplicated, bad id and source dropped"
        );
        assert_eq!(s.packages[0].version.as_deref(), Some("1.8.1"));
        assert_eq!(s.pins.len(), 2);
        assert_eq!(s.problems.len(), 3, "{:?}", s.problems);
    }

    #[test]
    fn fixture_used_by_ci_parses() {
        let s = parse_set(include_str!("../tests/fixtures/set_jq.json")).unwrap();
        assert_eq!(s.packages.len(), 1);
        assert_eq!(s.pins[0].kind, "Blocking");
        assert!(s.problems.is_empty());
    }

    #[test]
    fn not_a_set() {
        assert!(parse_set("{}").is_err());
        assert!(parse_set("garbage").is_err());
    }

    #[test]
    fn extras_round_trip() {
        let out = add_extras(
            SET,
            &[SetPin {
                id: "Valve.Steam".into(),
                source: "winget".into(),
                kind: "Pinning".into(),
                range: None,
            }],
        )
        .unwrap();
        let s = parse_set(&out).unwrap();
        assert_eq!(
            s.pins,
            vec![SetPin {
                id: "Valve.Steam".into(),
                source: "winget".into(),
                kind: "Pinning".into(),
                range: None
            }]
        );
    }
}
