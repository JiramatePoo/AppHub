//! Unity project icons: project detection (folder itself or one level down), the app icon GUID from
//! `ProjectSettings.asset` (`m_BuildTargetIcons`), the texture found by scanning `.meta` files (cached), and the newest
//! Unity Editor's exe as the fallback icon.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn settings_asset(dir: &Path) -> PathBuf {
    dir.join("ProjectSettings").join("ProjectSettings.asset")
}

/// The Unity project in `dir`: `dir` itself or its first subfolder (sorted) that is one.
pub fn find_project(dir: &Path) -> Option<PathBuf> {
    if settings_asset(dir).is_file() {
        return Some(dir.to_path_buf());
    }
    let mut subs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subs.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    subs.into_iter().find(|p| settings_asset(p).is_file())
}

/// GUID of the default app icon: first `guid: <32 hex>` between `m_BuildTargetIcons:` and `m_BuildTargetBatching:`.
pub fn icon_guid(project_settings_text: &str) -> Option<String> {
    let start = project_settings_text.find("m_BuildTargetIcons:")?;
    let rest = &project_settings_text[start..];
    let end = rest.find("m_BuildTargetBatching:").unwrap_or(rest.len());
    let section = &rest[..end];
    let mut from = 0;
    while let Some(i) = section[from..].find("guid: ") {
        let at = from + i + 6;
        let cand = section.get(at..at + 32)?;
        if cand.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) {
            return Some(cand.to_string());
        }
        from = at;
    }
    None
}

/// Reads the project's icon GUID.
pub fn project_icon_guid(project: &Path) -> Option<String> {
    let text = std::fs::read(settings_asset(project)).ok()?;
    icon_guid(&String::from_utf8_lossy(&text))
}

/// Texture file types Unity imports (the app icon is always a Texture2D asset).
const TEXTURE_EXT: [&str; 13] = [
    "png", "jpg", "jpeg", "bmp", "gif", "tga", "psd", "tif", "tiff", "exr", "hdr", "iff", "pict",
];

/// True for `<name>.<texture ext>.meta`.
fn is_texture_meta(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let Some(stem) = lower.strip_suffix(".meta") else {
        return false;
    };
    stem.rsplit_once('.').is_some_and(|(_, ext)| TEXTURE_EXT.contains(&ext))
}

/// Finds the texture whose `.meta` declares `guid`, under `Assets` (no junction/symlink following, so link loops
/// cannot hang the scan). Only texture `.meta` files are opened (about 1 in 5 on a large project: opening each file
/// costs an antivirus scan on a cold run), and only their first 1 KB (the guid sits on line 2).
pub fn find_asset_by_guid(project: &Path, guid: &str) -> Option<PathBuf> {
    use std::io::Read;
    let needle = format!("guid: {guid}");
    let mut stack = vec![project.join("Assets")];
    let mut buf = [0u8; 1024];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.filter_map(|e| e.ok()) {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() && is_texture_meta(&e.file_name().to_string_lossy()) {
                let Ok(mut f) = std::fs::File::open(&p) else { continue };
                let n = f.read(&mut buf).unwrap_or(0);
                if String::from_utf8_lossy(&buf[..n]).contains(&needle) {
                    let s = p.to_string_lossy();
                    return Some(PathBuf::from(&s[..s.len() - 5]));
                }
            }
        }
    }
    None
}

/// Icon cache: project -> (guid, file). Stored as TSV (paths cannot contain tabs or newlines on Windows).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IconCache {
    map: HashMap<String, (String, PathBuf)>,
    pub dirty: bool,
}

impl IconCache {
    pub fn parse(text: &str) -> Self {
        let mut map = HashMap::new();
        for line in text.lines() {
            let mut parts = line.split('\t');
            if let (Some(p), Some(g), Some(f), None) = (parts.next(), parts.next(), parts.next(), parts.next())
                && g.len() == 32
            {
                map.insert(p.to_lowercase(), (g.to_string(), PathBuf::from(f)));
            }
        }
        Self { map, dirty: false }
    }

    pub fn render(&self) -> String {
        let mut keys: Vec<&String> = self.map.keys().collect();
        keys.sort();
        keys.iter()
            .map(|k| format!("{}\t{}\t{}\n", k, self.map[*k].0, self.map[*k].1.display()))
            .collect()
    }

    /// Cached file for `project` while the GUID is unchanged and the file still exists.
    pub fn get(&self, project: &Path, guid: &str) -> Option<PathBuf> {
        let (g, f) = self.map.get(&project.to_string_lossy().to_lowercase())?;
        (g == guid && f.is_file()).then(|| f.clone())
    }

    pub fn put(&mut self, project: &Path, guid: &str, file: &Path) {
        self.map.insert(
            project.to_string_lossy().to_lowercase(),
            (guid.to_string(), file.to_path_buf()),
        );
        self.dirty = true;
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    /// Best effort (the cache is only a speed-up); atomic replace.
    pub fn save(&self, path: &Path) {
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, self.render()).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

/// Compares version-like names with numbers compared numerically (`2022.3.62f1` > `2022.3.9f1`).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    x.next();
                }
                let mut nb = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(d);
                    y.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                match ta.len().cmp(&tb.len()).then(ta.cmp(tb)) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(c), Some(d)) => {
                match c.to_ascii_lowercase().cmp(&d.to_ascii_lowercase()) {
                    Ordering::Equal => {}
                    o => return o,
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Newest Unity Editor installed through Unity Hub (`<Program Files>\Unity\Hub\Editor\<version>\Editor\Unity.exe`).
pub fn newest_editor(program_files: &Path) -> Option<PathBuf> {
    let base = program_files.join("Unity").join("Hub").join("Editor");
    let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(base)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                e.path().join("Editor").join("Unity.exe"),
            )
        })
        .filter(|(_, p)| p.is_file())
        .collect();
    v.sort_by(|a, b| natural_cmp(&b.0, &a.0));
    v.into_iter().next().map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "PlayerSettings:\n  m_BuildTargetIcons:\n  - m_BuildTarget:\n    m_Icons:\n    - serializedVersion: 2\n      m_Icon: {fileID: 2800000, guid: 0123456789abcdef0123456789abcdef, type: 3}\n  m_BuildTargetPlatformIcons:\n  - m_BuildTarget: Android\n      m_Icon: {fileID: 2800000, guid: ffffffffffffffffffffffffffffffff, type: 3}\n  m_BuildTargetBatching: []\n";

    #[test]
    fn guid_from_default_icon_section() {
        assert_eq!(icon_guid(SAMPLE).as_deref(), Some("0123456789abcdef0123456789abcdef"));
    }

    #[test]
    fn no_icon_set_or_no_section() {
        assert_eq!(
            icon_guid("PlayerSettings:\n  m_BuildTargetIcons: []\n  m_BuildTargetBatching: []\n"),
            None
        );
        assert_eq!(icon_guid("PlayerSettings:\n"), None);
        // GUID outside the section (after m_BuildTargetBatching) is ignored.
        assert_eq!(
            icon_guid("m_BuildTargetIcons: []\nm_BuildTargetBatching: []\nguid: 0123456789abcdef0123456789abcdef"),
            None
        );
    }

    #[test]
    fn cache_round_trip_and_validation() {
        let dir = std::env::temp_dir().join(format!("apphub-unity-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("icon.png");
        std::fs::write(&file, b"x").unwrap();
        let mut c = IconCache::default();
        c.put(
            Path::new(r"C:\Works\Game\Project"),
            "0123456789abcdef0123456789abcdef",
            &file,
        );
        let back = IconCache::parse(&c.render());
        assert_eq!(
            back.get(Path::new(r"c:\works\game\project"), "0123456789abcdef0123456789abcdef"),
            Some(file.clone())
        );
        assert_eq!(
            back.get(Path::new(r"C:\Works\Game\Project"), "ffffffffffffffffffffffffffffffff"),
            None
        );
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            back.get(Path::new(r"C:\Works\Game\Project"), "0123456789abcdef0123456789abcdef"),
            None
        );
        assert_eq!(IconCache::parse("garbage\nmore\tgarbage\n").map.len(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn finds_asset_by_meta_guid_and_project_one_level_down() {
        let root = std::env::temp_dir().join(format!("apphub-unity-proj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let proj = root.join("repo");
        std::fs::create_dir_all(proj.join("ProjectSettings")).unwrap();
        std::fs::create_dir_all(proj.join("Assets").join("Art")).unwrap();
        std::fs::write(proj.join("ProjectSettings").join("ProjectSettings.asset"), SAMPLE).unwrap();
        std::fs::write(proj.join("Assets").join("Art").join("icon.png"), b"x").unwrap();
        std::fs::write(
            proj.join("Assets").join("Art").join("icon.png.meta"),
            "fileFormatVersion: 2\nguid: 0123456789abcdef0123456789abcdef\n",
        )
        .unwrap();
        assert_eq!(find_project(&root), Some(proj.clone()));
        let g = project_icon_guid(&proj).unwrap();
        assert_eq!(
            find_asset_by_guid(&proj, &g),
            Some(proj.join("Assets").join("Art").join("icon.png"))
        );
        assert_eq!(find_asset_by_guid(&proj, "ffffffffffffffffffffffffffffffff"), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn only_texture_metas_are_opened() {
        assert!(is_texture_meta("Icon_Revise1024.png.meta"));
        assert!(is_texture_meta("ICON.PSD.META"));
        assert!(is_texture_meta("a.b.tga.meta"));
        assert!(!is_texture_meta("Script.cs.meta"));
        assert!(!is_texture_meta("Folder.meta"));
        assert!(!is_texture_meta("icon.png"));
    }

    #[test]
    fn natural_version_order() {
        assert_eq!(natural_cmp("2022.3.62f1", "2022.3.9f1"), Ordering::Greater);
        assert_eq!(natural_cmp("6000.0.58f2", "2023.2.20f1"), Ordering::Greater);
        assert_eq!(natural_cmp("6000.0.58f2", "6000.0.58f2"), Ordering::Equal);
        assert_eq!(natural_cmp("6000.1.0a1", "6000.0.58f2"), Ordering::Greater);
    }
}
