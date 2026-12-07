//! Disk space finder (docs/PLAN.md C5.6). Scans a folder on a worker thread: never follows junctions or symlinks
//! (no loops, no double counting), counts cloud placeholders by their size ON DISK (never opening them, so nothing is
//! downloaded), counts unreadable folders instead of failing. The result is a tree; the page shows one folder's
//! children, biggest first, and lets you drill down. Unity's rebuildable folders (Library, Temp, Logs, obj) can be
//! moved to the Recycle Bin, never while the project is open.
#![forbid(unsafe_code)]

use apphub_core::log;
use apphub_ui::{BannerKind, Ctx, Node, Waker};
use apphub_win::{dialog, files, process};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x40000;
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

/// One folder of the scan tree.
#[derive(Debug, Clone, Default)]
pub struct Dir {
    pub path: PathBuf,
    pub size: u64,
    pub files: u64,
    pub children: Vec<usize>,
    pub parent: Option<usize>,
    pub unreadable: u64,
}

/// A finished scan: `dirs[0]` is the root.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    pub dirs: Vec<Dir>,
    pub when: i64,
}

/// File size as it counts on disk: placeholders and offline files by their real on-disk size.
fn file_size(path: &Path, attrs: u32, logical: u64) -> u64 {
    if attrs & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0 {
        files::on_disk_size(path).unwrap_or(0)
    } else {
        logical
    }
}

/// Scans `root`. `progress` gets the number of files seen; `cancel` stops early (partial result).
pub fn scan(root: &Path, cancel: &AtomicBool, progress: &AtomicU64) -> Scan {
    let mut dirs = vec![Dir {
        path: root.to_path_buf(),
        ..Default::default()
    }];
    let mut stack = vec![0usize];
    while let Some(i) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let path = dirs[i].path.clone();
        let Ok(rd) = std::fs::read_dir(&path) else {
            dirs[i].unreadable += 1;
            continue;
        };
        for e in rd.filter_map(|e| e.ok()) {
            // DirEntry metadata comes from the directory listing itself (no extra file opens).
            let Ok(md) = e.metadata() else { continue };
            let attrs = md.file_attributes();
            if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                continue; // junctions, symlinks, mount points: not followed, not counted
            }
            if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                let child = dirs.len();
                dirs.push(Dir {
                    path: e.path(),
                    parent: Some(i),
                    ..Default::default()
                });
                dirs[i].children.push(child);
                stack.push(child);
            } else {
                dirs[i].size += file_size(&e.path(), attrs, md.len());
                dirs[i].files += 1;
                progress.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    // Sizes up the tree (children always have a higher index than their parent).
    for i in (1..dirs.len()).rev() {
        let (s, f, u) = (dirs[i].size, dirs[i].files, dirs[i].unreadable);
        if let Some(p) = dirs[i].parent {
            dirs[p].size += s;
            dirs[p].files += f;
            dirs[p].unreadable += u;
        }
    }
    Scan {
        dirs,
        when: apphub_core::time::now_unix(),
    }
}

/// Unity rebuildable folder: `Library`, `Temp`, `Logs` or `obj` directly inside a Unity project.
pub fn unity_rebuildable(dir: &Path) -> Option<&'static str> {
    let name = dir.file_name()?.to_string_lossy().to_lowercase();
    let project = dir.parent()?;
    if !project.join("ProjectSettings").join("ProjectSettings.asset").is_file() {
        return None;
    }
    Some(match name.as_str() {
        "library" => "Unity rebuilds it, but reimports every asset (this can take a while on big projects)",
        "temp" | "logs" | "obj" => "Unity recreates it",
        _ => return None,
    })
}

/// Unity has the project open (its lock file exists).
pub fn unity_project_open(project: &Path) -> bool {
    project.join("Temp").join("UnityLockfile").exists()
}

/// Other well-known caches: shown with a note, cleared only by the user.
pub fn known_cache(dir: &Path) -> Option<&'static str> {
    let p = dir.to_string_lossy().to_lowercase();
    if p.ends_with(r"\npm-cache") || p.ends_with(r"appdata\local\npm-cache") {
        Some("npm cache")
    } else if p.ends_with(r"\.nuget\packages") {
        Some("NuGet package cache")
    } else if p.ends_with(r"appdata\local\pip\cache") {
        Some("pip cache")
    } else if p.ends_with(r"appdata\local\crashdumps") {
        Some("crash dumps")
    } else {
        None
    }
}

fn human(b: u64) -> String {
    let f = b as f64;
    if f >= 1024f64.powi(3) {
        format!("{:.1} GB", f / 1024f64.powi(3))
    } else if f >= 1024f64.powi(2) {
        format!("{:.0} MB", f / 1024f64.powi(2))
    } else {
        format!("{:.0} KB", f / 1024.0)
    }
}

const PICK: u32 = 10;
const SCAN_C: u32 = 11;
const CANCEL: u32 = 12;
const UP: u32 = 13;
const OPEN: u32 = 14;
const RESCAN: u32 = 15;
const INTO: u32 = 1000;
const RECYCLE: u32 = 3000;
const RANGE: u32 = 2000;
const SORT_KIDS: u32 = 9100;
const D_SIZE: u32 = 9101;
const D_NAME: u32 = 9102;
type SortOpts = &'static [(u32, &'static str, &'static str)];
const SORT_LISTS: [(&str, SortOpts); 1] = [(
    "disk",
    &[
        (D_SIZE, "size", "Size (large to small)"),
        (D_NAME, "name", "Name (A to Z)"),
    ],
)];

pub struct DiskPage {
    scan: Option<Scan>,
    current: usize,
    running: Option<(Arc<AtomicBool>, Arc<AtomicU64>, PathBuf)>,
    rx: Option<Receiver<Scan>>,
    waker: Option<Waker>,
    message: Option<(BannerKind, String)>,
    sort: u32,
}

impl DiskPage {
    pub fn new() -> Self {
        Self {
            scan: None,
            current: 0,
            running: None,
            rx: None,
            waker: None,
            message: None,
            sort: D_SIZE,
        }
    }

    /// Saved sort keys: (list, option).
    pub fn sort_keys(&self) -> Vec<(&'static str, &'static str)> {
        let (list, opts) = SORT_LISTS[0];
        vec![(list, opts.iter().find(|o| o.0 == self.sort).map_or(opts[0].1, |o| o.1))]
    }

    pub fn set_sort_key(&mut self, list: &str, key: &str) {
        let (l, opts) = SORT_LISTS[0];
        if list == l
            && let Some(o) = opts.iter().find(|o| o.1 == key)
        {
            self.sort = o.0;
        }
    }

    fn sort_node(&self, _list: &str, button: u32) -> Node {
        let (_, opts) = SORT_LISTS[0];
        Node::Sort {
            id: button,
            options: opts.iter().map(|o| (o.0, o.2.to_string())).collect(),
            selected: self.sort,
        }
    }

    pub fn set_waker(&mut self, w: Waker) {
        self.waker = Some(w);
    }

    fn start(&mut self, root: PathBuf) {
        let Some(w) = self.waker else { return };
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU64::new(0));
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.running = Some((cancel.clone(), progress.clone(), root.clone()));
        self.message = None;
        std::thread::spawn(move || {
            // Progress: wake the window twice a second while scanning.
            let done = Arc::new(AtomicBool::new(false));
            let d2 = done.clone();
            std::thread::spawn(move || {
                while !d2.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    w.wake();
                }
            });
            let s = scan(&root, &cancel, &progress);
            done.store(true, Ordering::Relaxed);
            let _ = tx.send(s);
            w.wake();
        });
    }

    pub fn wake(&mut self) {
        if let Some(rx) = &self.rx
            && let Ok(s) = rx.try_recv()
        {
            log::info(&format!(
                "disk space: scanned {} ({} folders)",
                s.dirs[0].path.display(),
                s.dirs.len()
            ));
            self.scan = Some(s);
            self.current = 0;
            self.running = None;
        }
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        if let Some((_, p, root)) = &self.running {
            v.push(Node::Item {
                text: format!("Scanning {}: {} files…", root.display(), p.load(Ordering::Relaxed)),
                muted: false,
                buttons: vec![(CANCEL, "Cancel".into(), true)],
            });
            return v;
        }
        v.push(Node::Item {
            text: String::new(),
            muted: true,
            buttons: vec![
                (SCAN_C, "Scan drive C:".into(), true),
                (PICK, "Scan a folder…".into(), true),
            ],
        });
        let Some(s) = &self.scan else { return v };
        let d = &s.dirs[self.current];
        let unread = if d.unreadable > 0 {
            format!(" · {} not readable", apphub_core::names::count(d.unreadable, "folder"))
        } else {
            String::new()
        };
        v.push(Node::Header {
            text: format!("{} · {} · {} files{unread}", d.path.display(), human(d.size), d.files),
            dim: false,
        });
        let mut nav = vec![
            (OPEN, "Open in File Explorer".into(), true),
            (RESCAN, "Scan again".into(), true),
        ];
        if d.parent.is_some() {
            nav.insert(0, (UP, "Up".into(), true));
        }
        v.push(Node::Item {
            text: format!("Scanned {}", apphub_core::time::iso_utc(s.when)),
            muted: true,
            buttons: nav,
        });
        let mut kids = d.children.clone();
        kids.sort_by_key(|&k| std::cmp::Reverse(s.dirs[k].size));
        // The 60 biggest folders, then in the chosen order.
        kids.truncate(60);
        if self.sort == D_NAME {
            let keys: Vec<String> = kids
                .iter()
                .map(|&k| {
                    s.dirs[k]
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_lowercase())
                        .unwrap_or_default()
                })
                .collect();
            kids = apphub_core::names::order_by(&keys, false)
                .into_iter()
                .map(|o| kids[o])
                .collect();
        }
        if !kids.is_empty() {
            v.push(self.sort_node("disk", SORT_KIDS));
        }
        for k in kids {
            let c = &s.dirs[k];
            let name = c
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let pct = (c.size * 100).checked_div(d.size).unwrap_or(0);
            let mut text = format!("{} · {} ({pct}%)", name, human(c.size));
            let mut buttons = vec![(INTO + k as u32, "Open".into(), !c.children.is_empty())];
            if let Some(why) = unity_rebuildable(&c.path) {
                text.push_str(&format!("\n   Can be cleared: {why}."));
                buttons.push((RECYCLE + k as u32, "Move to Recycle Bin".into(), true));
            } else if let Some(what) = known_cache(&c.path) {
                text.push_str(&format!(
                    "\n   {what} (rebuilt when needed. Clear it with its own tool)."
                ));
            }
            v.push(Node::Item {
                text,
                muted: false,
                buttons,
            });
        }
        v
    }

    pub fn action(&mut self, id: u32, ctx: &mut Ctx) -> bool {
        if matches!(id, D_SIZE | D_NAME) {
            self.sort = id;
            return true;
        }
        let idx = |base: u32| (id >= base && id < base + RANGE).then(|| (id - base) as usize);
        match id {
            SCAN_C => self.start(PathBuf::from(r"C:\")),
            PICK => {
                if let Some(p) = dialog::pick_folder(ctx.hwnd(), "Scan a folder") {
                    self.start(p);
                }
            }
            CANCEL => {
                if let Some((c, _, _)) = &self.running {
                    c.store(true, Ordering::Relaxed);
                }
            }
            UP => {
                if let Some(p) = self.scan.as_ref().and_then(|s| s.dirs[self.current].parent) {
                    self.current = p;
                }
            }
            OPEN => {
                if let Some(s) = &self.scan {
                    let _ = process::shell_open(&s.dirs[self.current].path.to_string_lossy(), "", None);
                }
            }
            RESCAN => {
                if let Some(s) = &self.scan {
                    let p = s.dirs[0].path.clone();
                    self.start(p);
                }
            }
            _ => {
                if let Some(k) = idx(INTO) {
                    if self.scan.as_ref().is_some_and(|s| k < s.dirs.len()) {
                        self.current = k;
                    }
                } else if let Some(k) = idx(RECYCLE) {
                    let Some(path) = self.scan.as_ref().and_then(|s| s.dirs.get(k)).map(|d| d.path.clone()) else {
                        return true;
                    };
                    let project = path.parent().map(Path::to_path_buf).unwrap_or_default();
                    if unity_project_open(&project) {
                        self.message = Some((
                            BannerKind::Warn,
                            format!("{} is open in Unity. Close Unity, then try again.", project.display()),
                        ));
                    } else if ctx.confirm(
                        "Move to Recycle Bin?",
                        &format!(
                            "Move {} to the Recycle Bin?\n\nUnity rebuilds it the next time the project opens.",
                            path.display()
                        ),
                    ) {
                        self.message = Some(match files::recycle(&path) {
                            Ok(()) => {
                                log::info(&format!("disk space: moved {} to the Recycle Bin", path.display()));
                                (
                                    BannerKind::Ok,
                                    format!(
                                        "Moved {} to the Recycle Bin. Scan again to update the sizes.",
                                        path.display()
                                    ),
                                )
                            }
                            Err(e) => (BannerKind::Error, format!("Couldn't move {}: {e}", path.display())),
                        });
                    }
                } else {
                    return false;
                }
            }
        }
        true
    }
}

impl Default for DiskPage {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("apphub-disk-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sizes_roll_up_and_junctions_are_skipped() {
        let r = tmp("scan");
        std::fs::create_dir_all(r.join("a").join("b")).unwrap();
        std::fs::write(r.join("a").join("b").join("f"), vec![0u8; 3000]).unwrap();
        std::fs::write(r.join("top"), vec![0u8; 1000]).unwrap();
        let out = tmp("scan-target");
        std::fs::write(out.join("big"), vec![0u8; 50_000]).unwrap();
        let s = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(r.join("link"))
            .arg(&out)
            .output()
            .unwrap();
        assert!(s.status.success());
        let sc = scan(&r, &AtomicBool::new(false), &AtomicU64::new(0));
        assert_eq!(sc.dirs[0].size, 4000, "the junction target is not counted");
        assert_eq!(sc.dirs[0].files, 2);
        let a = sc.dirs.iter().find(|d| d.path.ends_with("a")).unwrap();
        assert_eq!(a.size, 3000);
        let _ = std::fs::remove_dir_all(r);
        let _ = std::fs::remove_dir_all(out);
    }

    #[test]
    fn cancel_stops_early() {
        let r = tmp("cancel");
        std::fs::write(r.join("f"), b"x").unwrap();
        let sc = scan(&r, &AtomicBool::new(true), &AtomicU64::new(0));
        assert_eq!(sc.dirs[0].files, 0);
        let _ = std::fs::remove_dir_all(r);
    }

    #[test]
    fn unity_folders_and_lock() {
        let p = tmp("unity");
        std::fs::create_dir_all(p.join("ProjectSettings")).unwrap();
        std::fs::write(p.join("ProjectSettings").join("ProjectSettings.asset"), b"x").unwrap();
        assert!(unity_rebuildable(&p.join("Library")).is_some());
        assert!(unity_rebuildable(&p.join("Assets")).is_none());
        assert!(
            unity_rebuildable(&std::env::temp_dir().join("Library")).is_none(),
            "not a Unity project"
        );
        assert!(!unity_project_open(&p));
        std::fs::create_dir_all(p.join("Temp")).unwrap();
        std::fs::write(p.join("Temp").join("UnityLockfile"), b"").unwrap();
        assert!(unity_project_open(&p));
        let _ = std::fs::remove_dir_all(p);
    }
}
