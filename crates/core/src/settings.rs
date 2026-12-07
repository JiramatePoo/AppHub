//! User settings, `%LOCALAPPDATA%\AppHub\settings.toml` (user-writable: read by user mode only, never by elevated code).
//!
//! A small TOML subset: `key = "string"`, `key = ["a", "b"]`, comments, blank lines. Basic strings support `\\`, `\"`,
//! `\t`, `\n`; literal strings use single quotes. Unknown keys are kept verbatim and written back (a settings file from
//! a newer AppHub keeps its extra keys, docs/PLAN.md C8).

use std::path::{Path, PathBuf};

/// Default project root (D3).
pub const DEFAULT_ROOT: &str = r"C:\Works";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub roots: Vec<PathBuf>,
    pub last_page: Option<String>,
    /// Sort choice per list: (`list`, `option`) from `sort_<list> = "<option>"` lines.
    pub sorts: Vec<(String, String)>,
    /// The file exists but could not be read (sharing violation, not UTF-8): never save over it (the user's folders
    /// would be lost).
    pub read_failed: bool,
    /// Unknown `key = value` lines, kept verbatim in order.
    pub extra: Vec<String>,
    /// Lines that could not be parsed (reported in Settings, dropped on save).
    pub problems: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            roots: vec![PathBuf::from(DEFAULT_ROOT)],
            last_page: None,
            sorts: Vec::new(),
            read_failed: false,
            extra: Vec::new(),
            problems: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Str(String),
    List(Vec<String>),
}

/// Parses one string literal at the start of `s`; returns the value and the rest.
fn parse_string(s: &str) -> Option<(String, &str)> {
    let mut chars = s.char_indices();
    match chars.next()? {
        (_, '\'') => {
            let end = s[1..].find('\'')? + 1;
            Some((s[1..end].to_string(), &s[end + 1..]))
        }
        (_, '"') => {
            let mut out = String::new();
            let mut escaped = false;
            for (i, c) in chars {
                if escaped {
                    out.push(match c {
                        '\\' => '\\',
                        '"' => '"',
                        't' => '\t',
                        'n' => '\n',
                        _ => return None,
                    });
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    return Some((out, &s[i + 1..]));
                } else {
                    out.push(c);
                }
            }
            None
        }
        _ => None,
    }
}

fn strip_comment(rest: &str) -> bool {
    let t = rest.trim();
    t.is_empty() || t.starts_with('#')
}

fn parse_value(s: &str) -> Option<Value> {
    let s = s.trim_start();
    if let Some(after) = s.strip_prefix('[') {
        let mut rest = after.trim_start();
        let mut list = Vec::new();
        loop {
            if let Some(r) = rest.strip_prefix(']') {
                return strip_comment(r).then_some(Value::List(list));
            }
            let (v, r) = parse_string(rest)?;
            list.push(v);
            rest = r.trim_start();
            if let Some(r) = rest.strip_prefix(',') {
                rest = r.trim_start();
            } else if !rest.starts_with(']') {
                return None;
            }
        }
    }
    let (v, r) = parse_string(s)?;
    strip_comment(r).then_some(Value::Str(v))
}

/// Parses settings text. Never fails: bad lines are listed in `problems`.
pub fn parse(text: &str) -> Settings {
    let mut st = Settings::default();
    let mut roots_seen = false;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim().trim_start_matches('\u{FEFF}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            st.problems.push(format!("line {}: not `key = value`", n + 1));
            continue;
        };
        let key = key.trim();
        match (key, parse_value(val)) {
            ("roots", Some(Value::List(l))) => {
                roots_seen = true;
                st.roots = l
                    .into_iter()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
                    .collect();
            }
            ("last_page", Some(Value::Str(s))) => st.last_page = Some(s),
            (k, Some(Value::Str(s)))
                if k.len() > 5
                    && k.starts_with("sort_")
                    && k[5..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
            {
                st.sorts.retain(|(l, _)| l != &k[5..]);
                st.sorts.push((k[5..].to_string(), s));
            }
            ("roots" | "last_page", _) => st.problems.push(format!("line {}: bad value for {key}", n + 1)),
            (_, Some(_)) => st.extra.push(line.to_string()),
            (_, None) => st
                .problems
                .push(format!("line {}: can't read the value of {key}", n + 1)),
        }
    }
    if !roots_seen {
        st.roots = vec![PathBuf::from(DEFAULT_ROOT)];
    }
    st
}

fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Serialises settings (known keys first, then unknown keys verbatim).
pub fn render(st: &Settings) -> String {
    let mut o = String::from("# App Hub user settings. Edited by App Hub; unknown keys are kept.\n");
    let roots: Vec<String> = st.roots.iter().map(|p| quote(&p.to_string_lossy())).collect();
    o.push_str(&format!("roots = [{}]\n", roots.join(", ")));
    if let Some(p) = &st.last_page {
        o.push_str(&format!("last_page = {}\n", quote(p)));
    }
    for (list, opt) in &st.sorts {
        // List names are fixed identifiers from App Hub's code (no quoting needed).
        if !list.is_empty() && list.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            o.push_str(&format!("sort_{list} = {}\n", quote(opt)));
        }
    }
    for e in &st.extra {
        o.push_str(e);
        o.push('\n');
    }
    o
}

impl Settings {
    /// Saved sort option of a list.
    pub fn sort(&self, list: &str) -> Option<&str> {
        self.sorts.iter().find(|(l, _)| l == list).map(|(_, o)| o.as_str())
    }

    /// Remembers a list's sort option; returns true when it changed.
    pub fn set_sort(&mut self, list: &str, option: &str) -> bool {
        if self.sort(list) == Some(option) {
            return false;
        }
        self.sorts.retain(|(l, _)| l != list);
        self.sorts.push((list.to_string(), option.to_string()));
        true
    }
}

/// Settings file path (`None` when the profile folder is unknown).
pub fn path() -> Option<PathBuf> {
    crate::layout::user_dir().map(|d| d.join("settings.toml"))
}

/// Loads settings; a missing file gives defaults, an unreadable one gives defaults plus a problem note.
pub fn load() -> Settings {
    let st = load_file();
    for pr in &st.problems {
        crate::log::warn(&format!("settings: {pr}"));
    }
    st
}

fn load_file() -> Settings {
    let Some(p) = path() else { return Settings::default() };
    match std::fs::read_to_string(&p) {
        Ok(t) => parse(&t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(e) => Settings {
            problems: vec![format!("can't read {}: {e}", p.display())],
            read_failed: true,
            ..Settings::default()
        },
    }
}

/// Saves atomically (temp file + rename) so a crash never leaves half a file.
pub fn save(st: &Settings) -> std::io::Result<()> {
    if st.read_failed {
        return Err(std::io::Error::other(
            "the settings file couldn't be read, so it isn't overwritten",
        ));
    }
    let p = path().ok_or_else(|| std::io::Error::other("no profile folder"))?;
    save_to(&p, st)
}

pub fn save_to(p: &Path, st: &Settings) -> std::io::Result<()> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("toml.tmp");
    std::fs::write(&tmp, render(st))?;
    std::fs::rename(&tmp, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_when_empty() {
        let s = parse("");
        assert_eq!(s.roots, vec![PathBuf::from(r"C:\Works")]);
        assert!(s.problems.is_empty());
    }

    #[test]
    fn round_trip_with_thai_quotes_and_backslashes() {
        let st = Settings {
            roots: vec![
                PathBuf::from(r"C:\Works"),
                PathBuf::from(r"D:\โปรเจกต์ ใหม่\a"),
                PathBuf::from(r#"E:\odd "name""#),
            ],
            last_page: Some("Claude Code".into()),
            sorts: vec![
                ("startup".into(), "status".into()),
                ("apps_installed".into(), "name_za".into()),
            ],
            read_failed: false,
            extra: vec!["future_key = \"x\"".into()],
            problems: vec![],
        };
        assert_eq!(parse(&render(&st)), st);
    }

    #[test]
    fn sort_choices() {
        let mut st = parse("sort_startup = \"status\"\nsort_ = \"x\"\nsort_disk = \"size\"\nsort_disk = \"name\"\n");
        assert_eq!(st.sort("startup"), Some("status"));
        // A later line for the same list wins; "sort_" alone is an unknown key, kept as is.
        assert_eq!(st.sort("disk"), Some("name"));
        assert_eq!(st.extra, vec!["sort_ = \"x\"".to_string()]);
        assert!(!st.set_sort("startup", "status"));
        assert!(st.set_sort("startup", "name"));
        assert_eq!(st.sort("startup"), Some("name"));
        assert_eq!(st.sort("apps_search"), None);
    }

    #[test]
    fn literal_strings_comments_and_bom() {
        let s = parse("\u{FEFF}# c\nroots = ['C:\\Works', \"D:\\\\x\"] # trailing\nlast_page = 'Home'\n");
        assert_eq!(s.roots, vec![PathBuf::from(r"C:\Works"), PathBuf::from(r"D:\x")]);
        assert_eq!(s.last_page.as_deref(), Some("Home"));
    }

    #[test]
    fn empty_roots_list_is_kept_empty() {
        assert!(parse("roots = []").roots.is_empty());
    }

    #[test]
    fn bad_lines_are_reported_not_fatal() {
        let s = parse("roots = [\"C:\\\\a\"\nnonsense\nlast_page = 3\nnew_thing = [\"ok\"]\n");
        assert_eq!(s.problems.len(), 3, "{:?}", s.problems);
        assert_eq!(s.extra, vec!["new_thing = [\"ok\"]".to_string()]);
        assert_eq!(s.roots, vec![PathBuf::from(r"C:\Works")]);
    }

    #[test]
    fn atomic_save_writes_file() {
        let dir = std::env::temp_dir().join(format!("apphub-settings-test-{}", std::process::id()));
        let p = dir.join("settings.toml");
        let st = Settings::default();
        save_to(&p, &st).unwrap();
        assert_eq!(parse(&std::fs::read_to_string(&p).unwrap()), st);
        assert!(!p.with_extension("toml.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
