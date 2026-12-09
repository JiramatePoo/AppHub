//! Material Symbols Rounded icons (Apache-2.0, `crates/ui/assets/README.md`), embedded as two small private fonts and
//! drawn with `DrawTextW`. Add an icon: `tools/icons/icons.txt` + `tools/icons/subset.py`, then a variant here.

use std::sync::OnceLock;
use windows_sys::Win32::Graphics::Gdi::AddFontMemResourceEx;

/// Code points in the Material Symbols private use area (from the font's `.codepoints` file).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum Icon {
    Home = 0xE9B2,
    Terminal = 0xEB8E,
    Build = 0xF8CD,
    SystemUpdate = 0xF2CD,
    Apps = 0xE5C3,
    RocketLaunch = 0xEB9B,
    HardDrive = 0xF80E,
    Settings = 0xE8B8,
    Info = 0xE88E,
    CheckCircle = 0xF0BE,
    Warning = 0xF083,
    Error = 0xF8B6,
    Schedule = 0xEFD6,
    PlayArrow = 0xE037,
    Remove = 0xE15B,
    Refresh = 0xE5D5,
    Check = 0xE668,
    Close = 0xE5CD,
    Delete = 0xE92E,
    FolderOpen = 0xE2C8,
    Search = 0xEF7A,
    Download = 0xF090,
    MoreVert = 0xE5D4,
    OpenInNew = 0xE89E,
    Add = 0xE145,
    Update = 0xE923,
    MonitorHeart = 0xEAA2,
}

impl Icon {
    pub(crate) fn text(self) -> String {
        char::from_u32(self as u32).map(String::from).unwrap_or_default()
    }
}

const OUTLINED: &[u8] = include_bytes!("../assets/AppHubSymbols.ttf");
const FILLED: &[u8] = include_bytes!("../assets/AppHubSymbolsFill.ttf");

/// GDI family name of an icon font.
pub(crate) fn family(filled: bool) -> &'static str {
    if filled {
        "AppHub Symbols Fill"
    } else {
        "AppHub Symbols"
    }
}

/// Loads both fonts once per process (private to it; freed at exit). False when Windows refused them: icons are then
/// skipped and labels still show.
pub(crate) fn load() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| {
        [OUTLINED, FILLED].iter().all(|data| {
            let mut count = 0u32;
            // SAFETY: the font bytes are 'static; GDI copies them. The handle is kept for the process lifetime. The
            // count is written by the call (windows-sys declares the pointer const).
            let pc = (&mut count as *mut u32).cast_const();
            let h = unsafe { AddFontMemResourceEx(data.as_ptr().cast(), data.len() as u32, std::ptr::null(), pc) };
            !h.is_null() && count == 1
        })
    })
}
