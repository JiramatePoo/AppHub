//! Icons of installed apps from the Uninstall registry ("Apps & features" entries): `DisplayIcon` by entry, found by
//! winget's `ARP\<scope>\<arch>\<key>` id, else by display name (winget prints the ARP display name, cut with "…" when
//! the column is too narrow). Read in the user window only; the values are icon locations for `Node::Entry`.

use apphub_win::reg::{self, Root};

/// One Uninstall entry: key name, display name, icon location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArpIcon {
    pub key: String,
    pub name: String,
    pub icon: String,
}

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";

/// Every Uninstall entry with a display name and an icon (HKLM 64-bit, HKLM 32-bit, HKCU). A few ms for a few
/// hundred entries.
pub fn read() -> Vec<ArpIcon> {
    let mut out = Vec::new();
    for (root, base) in [
        (Root::LocalMachine, UNINSTALL),
        (Root::LocalMachine, UNINSTALL_32),
        (Root::CurrentUser, UNINSTALL),
    ] {
        for key in reg::enum_keys(root, base) {
            let path = format!(r"{base}\{key}");
            let (Some(name), Some(icon)) = (
                reg::get_string(root, &path, "DisplayName"),
                reg::get_string(root, &path, "DisplayIcon"),
            ) else {
                continue;
            };
            if !name.trim().is_empty() && !icon.trim().is_empty() {
                out.push(ArpIcon { key, name, icon });
            }
        }
    }
    out
}

/// Icon location for a winget row (`id`, `name`), if an Uninstall entry matches.
pub fn find<'a>(list: &'a [ArpIcon], id: &str, name: &str) -> Option<&'a str> {
    // `ARP\Machine\X64\{key}` / `ARP\User\X64\key`: the key itself.
    if let Some(rest) = id.strip_prefix(r"ARP\") {
        let key = rest.splitn(3, '\\').nth(2).unwrap_or("");
        if let Some(a) = list.iter().find(|a| !key.is_empty() && a.key.eq_ignore_ascii_case(key)) {
            return Some(&a.icon);
        }
    }
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    if let Some(a) = list.iter().find(|a| a.name.trim().eq_ignore_ascii_case(name)) {
        return Some(&a.icon);
    }
    // Cut-off name ("Microsoft Visual C++ 2015-2022 Redistrib…"): a unique entry starting with the visible part.
    let head = name.strip_suffix('…')?.trim_end();
    if head.chars().count() < 6 {
        return None;
    }
    let lower = head.to_lowercase();
    let mut hits = list.iter().filter(|a| a.name.to_lowercase().starts_with(&lower));
    let first = hits.next()?;
    hits.all(|a| a.icon == first.icon).then_some(first.icon.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(key: &str, name: &str, icon: &str) -> ArpIcon {
        ArpIcon {
            key: key.into(),
            name: name.into(),
            icon: icon.into(),
        }
    }

    #[test]
    fn matches_by_key_name_and_cut_name() {
        let l = vec![
            e("{AAA}", "7-Zip 24.08 (x64)", r"C:\7z\7zFM.exe"),
            e("Firefox", "Mozilla Firefox (x64 en-US)", r"C:\ff\firefox.exe,0"),
            e(
                "{B1}",
                "Microsoft Visual C++ 2015-2022 Redistributable (x64)",
                r"C:\vc\x64.exe,0",
            ),
            e(
                "{B2}",
                "Microsoft Visual C++ 2015-2022 Redistributable (x86)",
                r"C:\vc\x86.exe,0",
            ),
        ];
        assert_eq!(find(&l, r"ARP\Machine\X64\{AAA}", "whatever"), Some(r"C:\7z\7zFM.exe"));
        assert_eq!(
            find(&l, "Mozilla.Firefox", "mozilla firefox (x64 en-US)"),
            Some(r"C:\ff\firefox.exe,0")
        );
        assert_eq!(find(&l, "x", "Mozilla Firef…"), Some(r"C:\ff\firefox.exe,0"));
        // Ambiguous cut name: two different icons.
        assert_eq!(find(&l, "x", "Microsoft Visual C++ 2015-2022…"), None);
        // Too short to trust.
        assert_eq!(find(&l, "x", "Moz…"), None);
        assert_eq!(find(&l, "x", "Unknown App"), None);
        assert_eq!(find(&l, r"ARP\Machine\X64", ""), None);
        assert_eq!(find(&[], "a", "b"), None);
    }

    #[test]
    fn reads_this_pc_without_failing() {
        // Shape only: every entry has a name and an icon (the list itself depends on the machine).
        assert!(read().iter().all(|a| !a.name.is_empty() && !a.icon.is_empty()));
    }
}
