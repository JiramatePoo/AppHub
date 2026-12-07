//! Tiles from the project roots: "General" first, then every visible subfolder of each root, sorted, deduplicated.

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// One launchable folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub path: PathBuf,
    pub general: bool,
}

/// Items of one root (`root = None` for the General group).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub root: Option<PathBuf>,
    pub found: bool,
    pub items: Vec<Item>,
}

/// Case-insensitive name order (ties broken by the exact name so the order is stable).
pub fn sort_items(items: &mut [Item]) {
    items.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
}

fn key(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

/// Lists the visible folders directly in `root`. Junctions count as folders (they show and are re-checked at click);
/// hidden folders stay out (old picker rule). `None` when the root cannot be read.
pub fn list_root(root: &Path) -> Option<Vec<Item>> {
    let rd = std::fs::read_dir(root).ok()?;
    let mut items: Vec<Item> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let attrs = e.metadata().ok()?.file_attributes();
            (attrs & FILE_ATTRIBUTE_DIRECTORY != 0 && attrs & FILE_ATTRIBUTE_HIDDEN == 0).then(|| Item {
                name: e.file_name().to_string_lossy().into_owned(),
                path: e.path(),
                general: false,
            })
        })
        .collect();
    sort_items(&mut items);
    Some(items)
}

/// Builds all groups. `general` is the General folder (the Desktop). Overlapping roots are deduplicated: a folder
/// already listed (same path, any case) is skipped; a root listed twice appears once.
pub fn scan(roots: &[PathBuf], general: &Path) -> Vec<Group> {
    let mut seen = std::collections::HashSet::new();
    let mut groups = vec![Group {
        root: None,
        found: true,
        items: vec![Item {
            name: "General".into(),
            path: general.to_path_buf(),
            general: true,
        }],
    }];
    let mut roots_seen = std::collections::HashSet::new();
    for root in roots {
        if !roots_seen.insert(key(root)) {
            continue;
        }
        match list_root(root) {
            Some(items) => {
                let items: Vec<Item> = items.into_iter().filter(|i| seen.insert(key(&i.path))).collect();
                groups.push(Group {
                    root: Some(root.clone()),
                    found: true,
                    items,
                });
            }
            None => groups.push(Group {
                root: Some(root.clone()),
                found: false,
                items: Vec::new(),
            }),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("apphub-items-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn lists_sorted_visible_folders_only() {
        let r = tmp("sorted");
        for n in ["beta", "Alpha", "ไทย โปรเจกต์", "Edge [x] a;b & c's", "😀 emoji"] {
            std::fs::create_dir(r.join(n)).unwrap();
        }
        std::fs::write(r.join("file.txt"), "x").unwrap();
        let hidden = r.join("hidden");
        std::fs::create_dir(&hidden).unwrap();
        std::process::Command::new("attrib")
            .arg("+h")
            .arg(&hidden)
            .status()
            .unwrap();
        let names: Vec<String> = list_root(&r).unwrap().into_iter().map(|i| i.name).collect();
        assert_eq!(names[0], "Alpha");
        assert_eq!(names[1], "beta");
        assert!(names.contains(&"ไทย โปรเจกต์".to_string()));
        assert!(names.contains(&"Edge [x] a;b & c's".to_string()));
        assert!(!names.contains(&"hidden".to_string()));
        assert!(!names.contains(&"file.txt".to_string()));
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn missing_root_and_overlaps() {
        let r = tmp("overlap");
        std::fs::create_dir(r.join("A")).unwrap();
        let missing = r.join("does-not-exist");
        let upper = PathBuf::from(r.to_string_lossy().to_uppercase());
        let g = scan(&[r.clone(), missing.clone(), upper], Path::new(r"C:\Users\x\Desktop"));
        assert_eq!(g.len(), 3, "general + root + missing (duplicate root dropped)");
        assert!(g[0].items[0].general);
        assert_eq!(g[1].items.len(), 1);
        assert!(!g[2].found);
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn empty_roots_give_general_only() {
        let g = scan(&[], Path::new(r"C:\d"));
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].items[0].name, "General");
    }
}
