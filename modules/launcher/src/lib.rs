//! Claude Code launcher (docs/PLAN.md C5.1): one tile per project folder under the configured roots plus "General"
//! (the Desktop), Unity app icons, opens Claude Code in Windows Terminal. Parity with the old `claude-pick.ps1`.
#![forbid(unsafe_code)]

pub mod items;
pub mod letter;
pub mod unity;
pub mod wt;

use apphub_core::log;
use apphub_ui::{BannerKind, Node, Tile, TileImage, Waker};
use items::{Group, Item};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

/// Tile ids start here; context commands use the ranges below. The app routes ids in these ranges to the launcher.
pub const TILE_BASE: u32 = 10_000;
const CONTINUE_BASE: u32 = 20_000;
const FOLDER_BASE: u32 = 30_000;
pub const ID_END: u32 = 40_000;

/// What the window should do after an action.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Claude Code started: close the window (old picker behaviour).
    Launched,
    Stay,
}

pub struct Launcher {
    groups: Vec<Group>,
    flat: Vec<Item>,
    images: HashMap<usize, Arc<TileImage>>,
    rx: Option<Receiver<(usize, TileImage)>>,
    message: Option<(BannerKind, String)>,
    claude: PathBuf,
}

/// `%USERPROFILE%\.local\bin\claude.exe`, or `claude.exe` (shell search) when it is not there.
fn claude_path() -> PathBuf {
    let p = apphub_win::paths::user_profile().map(|p| p.join(".local").join("bin").join("claude.exe"));
    match p {
        Ok(p) if p.is_file() => p,
        _ => PathBuf::from("claude.exe"),
    }
}

fn cache_path() -> Option<PathBuf> {
    apphub_core::layout::user_dir().map(|d| d.join("icon-cache.tsv"))
}

impl Launcher {
    pub fn new(roots: &[PathBuf]) -> Self {
        let general = apphub_win::paths::user_desktop()
            .or_else(|_| apphub_win::paths::user_profile())
            .unwrap_or_else(|_| PathBuf::from(r"C:\"));
        let groups = items::scan(roots, &general);
        let flat = groups.iter().flat_map(|g| g.items.iter().cloned()).collect();
        Self {
            groups,
            flat,
            images: HashMap::new(),
            rx: None,
            message: None,
            claude: claude_path(),
        }
    }

    /// Starts loading icons on a worker thread; tiles show letters until their icon arrives.
    pub fn start_icons(&mut self, waker: Waker) {
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let jobs: Vec<(usize, Item)> = self.flat.iter().cloned().enumerate().collect();
        let claude = self.claude.clone();
        std::thread::spawn(move || {
            let cache_file = cache_path();
            let mut cache = cache_file.as_deref().map(unity::IconCache::load).unwrap_or_default();
            let mut editor: Option<Option<TileImage>> = None;
            let started = std::time::Instant::now();
            let (total, mut loaded) = (jobs.len(), 0usize);
            for (i, item) in jobs {
                let t = std::time::Instant::now();
                let img = if item.general {
                    apphub_ui::image::tile_from_exe(&claude)
                } else {
                    icon_for(&item.path, &mut cache, &mut editor)
                };
                if img.is_none() && !item.general && unity::find_project(&item.path).is_some() {
                    log::warn(&format!("launcher: no icon for Unity project {}", item.name));
                }
                if t.elapsed().as_millis() > 1000 {
                    log::info(&format!(
                        "launcher: icon for {} took {} ms",
                        item.name,
                        t.elapsed().as_millis()
                    ));
                }
                if let Some(img) = img {
                    loaded += 1;
                    if tx.send((i, img)).is_err() {
                        return; // window closed
                    }
                    waker.wake();
                }
            }
            log::info(&format!(
                "launcher: {loaded}/{total} icons in {} ms",
                started.elapsed().as_millis()
            ));
            if cache.dirty
                && let Some(f) = cache_file
            {
                cache.save(&f);
            }
        });
    }

    /// Collects icons from the worker.
    pub fn wake(&mut self) {
        if let Some(rx) = &self.rx {
            for (i, img) in rx.try_iter() {
                self.images.insert(i, Arc::new(img));
            }
        }
    }

    pub fn nodes(&self) -> Vec<Node> {
        let mut v = Vec::new();
        if let Some((k, m)) = &self.message {
            v.push(Node::Banner(*k, m.clone()));
        }
        let roots = self.groups.iter().filter(|g| g.root.is_some()).count();
        // One grid (like the old picker) when there is a single root that exists; otherwise a header per root.
        let headers = roots > 1 || self.groups.iter().any(|g| !g.found);
        let mut index = 0usize;
        let mut grid: Vec<Tile> = Vec::new();
        for g in &self.groups {
            if headers && let Some(r) = &g.root {
                if !grid.is_empty() {
                    v.push(Node::Tiles(std::mem::take(&mut grid)));
                }
                let (text, dim) = if g.found {
                    (r.display().to_string(), false)
                } else {
                    (format!("{}: not found", r.display()), true)
                };
                v.push(Node::Header { text, dim });
            }
            for item in &g.items {
                grid.push(Tile {
                    id: TILE_BASE + index as u32,
                    label: item.name.clone(),
                    letter: if item.general {
                        "C".into()
                    } else {
                        letter::letter(&item.name)
                    },
                    image: self.images.get(&index).cloned(),
                });
                index += 1;
            }
        }
        if !grid.is_empty() {
            v.push(Node::Tiles(grid));
        }
        v.push(Node::Muted(
            "Click or Enter opens Claude Code in that folder. Right-click: continue the last session, open the folder."
                .into(),
        ));
        v
    }

    pub fn context_menu(&self, tile: u32) -> Vec<(u32, String)> {
        let i = tile.wrapping_sub(TILE_BASE);
        if (i as usize) < self.flat.len() {
            vec![
                (CONTINUE_BASE + i, "Continue last session".into()),
                (FOLDER_BASE + i, "Open folder".into()),
            ]
        } else {
            Vec::new()
        }
    }

    pub fn handles(id: u32) -> bool {
        (TILE_BASE..ID_END).contains(&id)
    }

    pub fn action(&mut self, id: u32) -> Outcome {
        let (base, cont, folder) = match id {
            i if (TILE_BASE..CONTINUE_BASE).contains(&i) => (TILE_BASE, false, false),
            i if (CONTINUE_BASE..FOLDER_BASE).contains(&i) => (CONTINUE_BASE, true, false),
            i if (FOLDER_BASE..ID_END).contains(&i) => (FOLDER_BASE, false, true),
            _ => return Outcome::Stay,
        };
        let Some(item) = self.flat.get((id - base) as usize).cloned() else {
            return Outcome::Stay;
        };
        // Re-check at click: the folder may be gone (deleted, dangling junction, OneDrive not mounted).
        if !item.path.is_dir() {
            self.message = Some((BannerKind::Warn, format!("Folder not found: {}", item.path.display())));
            return Outcome::Stay;
        }
        if folder {
            return match apphub_win::process::shell_open(&item.path.to_string_lossy(), "", None) {
                Ok(()) => Outcome::Stay,
                Err(e) => {
                    self.message = Some((BannerKind::Error, format!("Could not open the folder: {e}")));
                    Outcome::Stay
                }
            };
        }
        match launch(&item.path, &self.claude, cont) {
            Ok(how) => {
                log::info(&format!("launcher: opened {} ({how})", item.name));
                Outcome::Launched
            }
            Err(e) => {
                self.message = Some((BannerKind::Error, format!("Could not start Claude Code: {e}")));
                Outcome::Stay
            }
        }
    }
}

/// Opens Claude Code in `dir`: Windows Terminal first, then a plain console if wt is missing or its alias is off.
fn launch(dir: &Path, claude: &Path, cont: bool) -> Result<&'static str, String> {
    use apphub_win::process::shell_open;
    match shell_open("wt.exe", &wt::wt_args(dir, claude, cont), Some(dir)) {
        Ok(()) => Ok("Windows Terminal"),
        Err(e) => {
            log::warn(&format!("launcher: wt.exe failed ({e}); using a plain console"));
            shell_open(&claude.to_string_lossy(), wt::console_args(cont), Some(dir))
                .map(|_| "console")
                .map_err(|e| e.to_string())
        }
    }
}

/// Icon for a project folder: Unity app icon, else the newest Unity Editor icon, else none (letter tile).
fn icon_for(dir: &Path, cache: &mut unity::IconCache, editor: &mut Option<Option<TileImage>>) -> Option<TileImage> {
    let project = unity::find_project(dir)?;
    if let Some(guid) = unity::project_icon_guid(&project) {
        let file = cache.get(&project, &guid).or_else(|| {
            let f = unity::find_asset_by_guid(&project, &guid)?;
            cache.put(&project, &guid, &f);
            Some(f)
        });
        match &file {
            Some(f) => match apphub_ui::image::tile_from_file(f) {
                Some(img) => return Some(img),
                None => log::warn(&format!("launcher: cannot decode icon {}", f.display())),
            },
            None => log::info(&format!(
                "launcher: icon asset {guid} not found under {}",
                project.display()
            )),
        }
    }
    editor
        .get_or_insert_with(|| {
            let pf = apphub_win::paths::program_files().ok()?;
            unity::newest_editor(&pf).and_then(|e| apphub_ui::image::tile_from_exe(&e))
        })
        .clone()
}
