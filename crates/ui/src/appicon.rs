//! Small app icons for list rows (`Node::Entry`), by icon location: `C:\path\app.exe`, `"C:\path\app.exe",3`,
//! `C:\x.ico` (the Uninstall registry's `DisplayIcon` format). Loaded on one worker thread, cached for the process;
//! the window is repainted when an icon arrives. Rows show a letter plate meanwhile and when there is no icon.
//!
//! Network paths (`\\server\...`) are never opened: reading them could hand the user's credentials to that server.

use crate::image::TileImage;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Pixel side of a cached icon (sharp for a 32 dp icon up to 150 % scaling; ~9 KB each).
pub const ICON_PX: i32 = 48;
/// Most icons kept (memory bound: ~4.5 MB).
const MAX: usize = 500;

enum Slot {
    Loading,
    Done(Option<Arc<TileImage>>),
}

struct Cache {
    items: Vec<(String, Slot)>,
    queue: VecDeque<(String, isize)>,
    worker: bool,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    items: Vec::new(),
    queue: VecDeque::new(),
    worker: false,
});

/// Splits a `DisplayIcon`-style location into (file, index). Quotes are removed; `,N` (also negative = resource id)
/// is the index. Returns `None` for empty or network locations.
pub(crate) fn parse_location(loc: &str) -> Option<(String, i32)> {
    let loc = loc.trim();
    let (file, index) = match loc.rsplit_once(',') {
        Some((f, i)) if i.trim().parse::<i32>().is_ok() => (f.trim(), i.trim().parse().unwrap_or(0)),
        _ => (loc, 0),
    };
    let file = file.trim_matches('"').trim();
    if file.is_empty() || file.starts_with("\\\\") || file.starts_with("//") {
        return None;
    }
    Some((file.to_string(), index))
}

/// The icon for `loc` if loaded; otherwise starts loading it (repainting `hwnd` when done) and returns `None`.
pub(crate) fn get(loc: &str, hwnd: isize) -> Option<Arc<TileImage>> {
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, slot)) = c.items.iter().find(|(k, _)| k == loc) {
        return match slot {
            Slot::Done(img) => img.clone(),
            Slot::Loading => None,
        };
    }
    if c.items.len() >= MAX {
        // Oldest first out (pages show at most a few hundred rows).
        c.items.remove(0);
    }
    c.items.push((loc.to_string(), Slot::Loading));
    c.queue.push_back((loc.to_string(), hwnd));
    if !c.worker {
        c.worker = true;
        std::thread::spawn(work);
    }
    None
}

/// Loads queued icons. Repaints at most every 100 ms and once when the queue is empty (one repaint per icon made a
/// long list repaint hundreds of times: seen 2026-12-07, a minute of CPU).
fn work() {
    let mut last = std::time::Instant::now();
    let mut dirty: Option<isize> = None;
    loop {
        let next = {
            let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            match c.queue.pop_front() {
                Some(n) => n,
                None => {
                    c.worker = false;
                    drop(c);
                    if let Some(h) = dirty {
                        crate::window::repaint(h);
                    }
                    return;
                }
            }
        };
        let (loc, hwnd) = next;
        let img = parse_location(&loc)
            .and_then(|(file, index)| crate::image::small_icon(&file, index, ICON_PX))
            .map(Arc::new);
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, slot)) = c.items.iter_mut().find(|(k, _)| *k == loc) {
            *slot = Slot::Done(img);
        }
        drop(c);
        dirty = Some(hwnd);
        if last.elapsed() >= std::time::Duration::from_millis(100) {
            crate::window::repaint(hwnd);
            last = std::time::Instant::now();
            dirty = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_location;

    #[test]
    fn locations() {
        assert_eq!(parse_location(r"C:\a\b.exe"), Some((r"C:\a\b.exe".into(), 0)));
        assert_eq!(parse_location(r#""C:\a b\c.exe",3"#), Some((r"C:\a b\c.exe".into(), 3)));
        assert_eq!(parse_location(r"C:\a\b.dll,-101"), Some((r"C:\a\b.dll".into(), -101)));
        assert_eq!(parse_location(r#""C:\a,b\c.exe""#), Some((r"C:\a,b\c.exe".into(), 0)));
        assert_eq!(parse_location(r"C:\ไทย\แอป.ico"), Some((r"C:\ไทย\แอป.ico".into(), 0)));
        assert_eq!(parse_location(r"\\server\share\x.exe"), None);
        assert_eq!(parse_location(r#""\\server\x.exe",0"#), None);
        assert_eq!(parse_location("  "), None);
    }
}
