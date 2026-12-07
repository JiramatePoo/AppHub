//! Short display names for apps: installer names often end in a version, an architecture or a language
//! ("Microsoft Windows Desktop Runtime - 8.0.11 (x64)", "7-Zip 24.08 (x64)", "Mozilla Firefox (x64 en-US)").
//! Rows show the short name as their title and keep the full name in the detail line.

/// `name` without trailing versions, architecture/language tags in brackets and leftover separators. Never empty:
/// a name that would vanish entirely is returned trimmed as it was.
pub fn short_app_name(name: &str) -> String {
    let full = name.trim();
    let mut s = full;
    loop {
        let before = s;
        s = s.trim_end_matches([' ', '-', '–', ',', ':', '_']).trim_end();
        if let Some(rest) = strip_bracket_tag(s) {
            s = rest;
        }
        if let Some(rest) = strip_version(s) {
            s = rest;
        }
        if s == before {
            break;
        }
    }
    if s.is_empty() { full.to_string() } else { s.to_string() }
}

/// Removes a trailing `(…)`/`[…]` group when every word in it is an architecture, bitness, language, a version or a
/// known installer note.
fn strip_bracket_tag(s: &str) -> Option<&str> {
    let close = s.chars().last()?;
    let open = match close {
        ')' => '(',
        ']' => '[',
        _ => return None,
    };
    let start = s.rfind(open)?;
    let inner = &s[start + 1..s.len() - 1];
    let words: Vec<&str> = inner.split([' ', ',', '/']).filter(|w| !w.is_empty()).collect();
    if words.is_empty() || !words.iter().all(|w| is_tag_word(w)) {
        return None;
    }
    Some(s[..start].trim_end())
}

fn is_tag_word(w: &str) -> bool {
    let l = w.to_ascii_lowercase();
    const WORDS: &[&str] = &[
        "x64",
        "x86",
        "x86_64",
        "amd64",
        "arm64",
        "arm",
        "64-bit",
        "32-bit",
        "64bit",
        "32bit",
        "64",
        "32",
        "bit",
        "user",
        "machine",
        "remove",
        "only",
        "per-user",
        "per-machine",
        "installer",
        "setup",
        "msi",
        "exe",
    ];
    WORDS.contains(&l.as_str()) || is_version(w) || is_language(w)
}

/// `en-US`, `th-TH`, `zh-Hans`, `de`: language tags as installers print them.
fn is_language(w: &str) -> bool {
    let mut parts = w.split('-');
    let lang = parts.next().unwrap_or("");
    let region = parts.next();
    parts.next().is_none()
        && (2..=3).contains(&lang.len())
        && lang.chars().all(|c| c.is_ascii_lowercase())
        && region.is_some_and(|r| (2..=4).contains(&r.len()) && r.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// `1.2`, `v24.08`, `8.0.11`, `2.45.1.windows.1`, `1.2.3-beta`: digits with at least one dot.
fn is_version(w: &str) -> bool {
    let w = w.strip_prefix(['v', 'V']).unwrap_or(w);
    let core = w.split(['-', '+']).next().unwrap_or("");
    core.contains('.')
        && core.starts_with(|c: char| c.is_ascii_digit())
        && core
            .split('.')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()))
        && core
            .split('.')
            .filter(|p| p.chars().all(|c| c.is_ascii_digit()))
            .count()
            >= 2
}

/// Removes a trailing version word.
fn strip_version(s: &str) -> Option<&str> {
    let (rest, last) = s.rsplit_once(' ')?;
    is_version(last).then(|| rest.trim_end())
}

/// "1 change", "3 changes" (UI text never uses "(s)"; nouns here take a plain -s plural).
pub fn count(n: u64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// Indexes `0..keys.len()` in key order (stable; `reverse` = descending). Every sorted list goes through this one
/// non-generic function: a `sort_by_cached_key` per list and key type cost ~5 KB of exe each (2026-12-07).
/// Compound keys are joined strings, e.g. `format!("{status}\u{1}{name}")`.
pub fn order_by(keys: &[String], reverse: bool) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..keys.len()).collect();
    // Descending compares the other way round (stable): equal keys keep their order, as in ascending.
    if reverse {
        idx.sort_by(|&a, &b| keys[b].cmp(&keys[a]));
    } else {
        idx.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::short_app_name as s;

    #[test]
    fn ordering() {
        let k: Vec<String> = ["b", "a", "c", "a"].iter().map(|s| s.to_string()).collect();
        assert_eq!(super::order_by(&k, false), vec![1, 3, 0, 2]);
        // Equal keys ("a" at 1 and 3) keep their order both ways.
        assert_eq!(super::order_by(&k, true), vec![2, 0, 1, 3]);
        assert!(super::order_by(&[], false).is_empty());
    }

    #[test]
    fn counts() {
        assert_eq!(super::count(1, "change"), "1 change");
        assert_eq!(super::count(0, "change"), "0 changes");
        assert_eq!(super::count(12, "Windows update"), "12 Windows updates");
    }

    #[test]
    fn drops_versions_and_tags() {
        assert_eq!(
            s("Microsoft Windows Desktop Runtime - 8.0.11 (x64)"),
            "Microsoft Windows Desktop Runtime"
        );
        assert_eq!(s("7-Zip 24.08 (x64)"), "7-Zip");
        assert_eq!(s("Mozilla Firefox (x64 en-US)"), "Mozilla Firefox");
        assert_eq!(
            s("Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.40.33810"),
            "Microsoft Visual C++ 2015-2022 Redistributable"
        );
        assert_eq!(s("Git version 2.45.1.windows.1"), "Git version");
        assert_eq!(s("Python 3.12.4 (64-bit)"), "Python");
        assert_eq!(s("Node.js"), "Node.js");
        assert_eq!(s("Notepad++ (64-bit x64)"), "Notepad++");
        assert_eq!(s("VLC media player"), "VLC media player");
        assert_eq!(s("Steam [remove only]"), "Steam");
    }

    #[test]
    fn keeps_meaningful_parts() {
        // Years, editions and words in brackets that are not tags stay.
        assert_eq!(s("Microsoft Office 2021"), "Microsoft Office 2021");
        assert_eq!(s("Visual Studio Build Tools 2022"), "Visual Studio Build Tools 2022");
        assert_eq!(s("Windows SDK (Desktop Apps)"), "Windows SDK (Desktop Apps)");
        assert_eq!(s("Unity 6000.0.23f1"), "Unity");
        assert_eq!(s("โปรแกรม ไทย 1.0.2"), "โปรแกรม ไทย");
        assert_eq!(s("Google Chrome…"), "Google Chrome…");
    }

    #[test]
    fn never_empty() {
        assert_eq!(s("1.2.3"), "1.2.3");
        assert_eq!(s("(x64)"), "(x64)");
        assert_eq!(s(""), "");
        assert_eq!(s("   "), "");
    }
}
