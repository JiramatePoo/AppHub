//! The top-level window: layout of [`Node`]s, painting, mouse, keyboard focus, context menus, DPI changes, wake-ups
//! from worker threads.

use crate::gfx::{GdiPlus, Graphics};
use crate::image::{self, TileImage};
use crate::theme::Theme;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::Arc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Banner color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    Info,
    Ok,
    Warn,
    Error,
}

/// One tile of a [`Node::Tiles`] grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    /// Comes back in [`App::action`] (click/Enter) and [`App::context_menu`] (right-click/menu key).
    pub id: u32,
    pub label: String,
    /// Shown on a plain plate while `image` is `None` (or when no image exists).
    pub letter: String,
    pub image: Option<Arc<TileImage>>,
}

/// One element of a page, laid out top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Title(String),
    /// Small section header; `dim` = greyed (e.g. a project root that is missing).
    Header {
        text: String,
        dim: bool,
    },
    Text(String),
    Muted(String),
    Banner(BannerKind, String),
    /// Clickable button; `id` comes back in [`App::action`].
    Button {
        id: u32,
        label: String,
        primary: bool,
        enabled: bool,
    },
    /// Grid of tiles (phone-style), keyboard: arrows, Home/End, Enter, menu key.
    Tiles(Vec<Tile>),
    /// Single-line text input (a Win32 EDIT inside, dark colors). Text changes go to [`App::text_changed`]; Enter
    /// calls [`App::action`] with `id`. `initial` is used only when the box is first created.
    TextBox {
        id: u32,
        initial: String,
        width: i32,
    },
    /// A list row: wrapped text on the left, small buttons on the right (ids come back in [`App::action`]).
    Item {
        text: String,
        muted: bool,
        buttons: Vec<(u32, String, bool)>,
    },
    /// One maintenance step row: state mark, title, detail text, progress bar while running.
    StepRow {
        title: String,
        state: RowState,
        detail: String,
        /// `Some(pct)` shows a filled bar; `None` while running shows an "in progress" bar.
        pct: Option<u8>,
    },
    Gap(i32),
}

/// State of a [`Node::StepRow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Waiting,
    Running,
    Ok,
    Warn,
    Failed,
    Skipped,
}

/// Window commands available to app callbacks.
#[derive(Debug)]
pub struct Ctx {
    hwnd: HWND,
    close: bool,
}

impl Ctx {
    /// Closes the window after the callback returns.
    pub fn close(&mut self) {
        self.close = true;
    }
    /// Flashes the taskbar button once (no focus stealing).
    pub fn flash(&self) {
        let fi = FLASHWINFO {
            cbSize: size_of::<FLASHWINFO>() as u32,
            hwnd: self.hwnd,
            dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount: 1,
            dwTimeout: 0,
        };
        // SAFETY: valid window handle.
        unsafe { FlashWindowEx(&fi) };
    }
    /// Modal Yes/No question with a warning icon; true for Yes.
    pub fn confirm(&self, title: &str, text: &str) -> bool {
        let t: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        let m: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        // SAFETY: owner is this window; strings NUL-terminated.
        unsafe {
            MessageBoxW(
                self.hwnd,
                m.as_ptr(),
                t.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            ) == IDYES
        }
    }
    /// Raw window handle (owner for dialogs).
    pub fn hwnd(&self) -> isize {
        self.hwnd as isize
    }
}

/// Lets a worker thread ask the UI thread to call [`App::wake`]. Cheap to clone, `Send`.
#[derive(Debug, Clone, Copy)]
pub struct Waker(isize);

impl Waker {
    /// Posts a wake-up; harmless after the window is gone.
    pub fn wake(&self) {
        // SAFETY: PostMessageW validates the handle; a stale handle simply fails.
        unsafe { PostMessageW(self.0 as HWND, WM_WAKE, 0, 0) };
    }
}

const WM_WAKE: u32 = WM_APP + 1;

/// What a window shows and how it reacts. Pages are rebuilt after every callback.
pub trait App {
    fn title(&self) -> String;
    /// Left navigation entries (empty = no navigation column).
    fn nav(&self) -> Vec<String> {
        Vec::new()
    }
    fn selected(&self) -> usize {
        0
    }
    fn select(&mut self, _index: usize, _ctx: &mut Ctx) {}
    fn content(&self) -> Vec<Node>;
    fn action(&mut self, id: u32, ctx: &mut Ctx);
    /// Context menu entries `(command id, label)` for a tile; the chosen id comes back in [`App::action`].
    fn context_menu(&self, _tile: u32) -> Vec<(u32, String)> {
        Vec::new()
    }
    /// Called once after the window exists; keep the waker for worker threads.
    fn started(&mut self, _waker: Waker) {}
    /// A worker called [`Waker::wake`]: collect its results.
    fn wake(&mut self, _ctx: &mut Ctx) {}
    /// A second instance forwarded a string (admin page id). Validate it again: the sender is only checked for
    /// elevation, not trusted with arbitrary input.
    fn forwarded(&mut self, _data: &str, _ctx: &mut Ctx) {}
    /// The text of a [`Node::TextBox`] changed.
    fn text_changed(&mut self, _id: u32, _text: &str) {}
    /// Asked before the window closes (close button, Alt+F4, Esc); false keeps it open (e.g. a run in progress).
    fn can_close(&mut self, _ctx: &mut Ctx) -> bool {
        true
    }
}

/// How the window first appears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    Normal,
    /// Minimized without taking focus.
    MinimizedNoActivate,
    /// Shown at its normal size without taking focus (auto-run: visible at sign-in, typing elsewhere is not stolen).
    NormalNoActivate,
}

/// Window options.
#[derive(Debug, Clone)]
pub struct RunOptions {
    /// Window class name; other instances find the window by it.
    pub class: &'static str,
    /// Size in 96-DPI pixels.
    pub size: (i32, i32),
    pub show: Show,
    /// When set: write `first_paint_ms,private_bytes,working_set_bytes` to this file 2.5 s after the first paint, then
    /// close (footprint gate, docs/PLAN.md C9).
    pub measure: Option<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Nav(usize),
    Button(u32),
    Tile(u32),
}

struct Item {
    hit: Hit,
    rect: RECT,
    enabled: bool,
}

/// Laid-out tile grid, for arrow-key moves.
struct Grid {
    ids: Vec<u32>,
    cols: usize,
}

struct State {
    app: Box<dyn App>,
    opts: RunOptions,
    dpi: u32,
    fonts: Fonts,
    items: Vec<Item>,
    grids: Vec<Grid>,
    focus: Option<Hit>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    scroll: i32,
    content_height: i32,
    view_height: i32,
    tracking: bool,
    first_paint_ms: f64,
    menu_labels: Vec<String>,
    menu_brush: HBRUSH,
    edit_brush: HBRUSH,
    /// Text boxes by node id: (child window, seen in the current paint).
    edits: Vec<(u32, HWND, bool)>,
    hwnd: HWND,
}

struct Fonts {
    title: HFONT,
    body: HFONT,
    nav: HFONT,
    small: HFONT,
    header: HFONT,
    letter: HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Self {
        let mk = |h: i32, weight: i32| {
            let face: Vec<u16> = "Segoe UI".encode_utf16().chain(Some(0)).collect();
            // SAFETY: face name NUL-terminated; font deleted in Drop.
            unsafe {
                CreateFontW(
                    -(h * dpi as i32 / 96),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    face.as_ptr(),
                )
            }
        };
        Fonts {
            title: mk(22, 600),
            body: mk(14, 400),
            nav: mk(14, 500),
            small: mk(12, 400),
            header: mk(12, 600),
            letter: mk(27, 600),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: fonts created in new.
        unsafe {
            for f in [self.title, self.body, self.nav, self.small, self.header, self.letter] {
                DeleteObject(f);
            }
        }
    }
}

impl State {
    fn sc(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }
}

/// Creates the window and runs the message loop until it closes. Returns the loop's exit code.
pub fn run(app: Box<dyn App>, opts: RunOptions) -> i32 {
    // Never shut GDI+ down: icon workers may still be inside a GDI+ call when the window closes; process exit cleans up.
    std::mem::forget(GdiPlus::start());
    let class: Vec<u16> = opts.class.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = app.title().encode_utf16().chain(Some(0)).collect();
    // SAFETY: standard window creation; State is boxed and owned by the window (freed in WM_NCDESTROY).
    unsafe {
        let hinst = GetModuleHandleW(null_mut());
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = size_of::<WNDCLASSEXW>() as u32;
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = hinst;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hIcon = LoadIconW(hinst, 1 as _);
        wc.lpszClassName = class.as_ptr();
        RegisterClassExW(&wc);

        let state = Box::new(State {
            app,
            opts: opts.clone(),
            dpi: 96,
            fonts: Fonts::new(96),
            items: Vec::new(),
            grids: Vec::new(),
            focus: None,
            hover: None,
            pressed: None,
            scroll: 0,
            content_height: 0,
            view_height: 0,
            tracking: false,
            first_paint_ms: -1.0,
            menu_labels: Vec::new(),
            menu_brush: CreateSolidBrush(Theme::MENU_BG),
            edit_brush: CreateSolidBrush(Theme::EDIT_BG),
            edits: Vec::new(),
            hwnd: null_mut(),
        });
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            opts.size.0,
            opts.size.1,
            null_mut(),
            null_mut(),
            hinst,
            Box::into_raw(state) as *const _,
        );
        if hwnd.is_null() {
            return 1;
        }
        let dpi = test_dpi().unwrap_or_else(|| GetDpiForWindow(hwnd));
        if let Some(s) = state_of(hwnd) {
            s.dpi = dpi;
            s.fonts = Fonts::new(dpi);
            s.hwnd = hwnd;
            s.app.started(Waker(hwnd as isize));
        }
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            opts.size.0 * dpi as i32 / 96,
            opts.size.1 * dpi as i32 / 96,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let dark: i32 = 1;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            4,
        );
        ShowWindow(
            hwnd,
            match opts.show {
                Show::Normal => SW_SHOWNORMAL,
                Show::MinimizedNoActivate => SW_SHOWMINNOACTIVE,
                Show::NormalNoActivate => SW_SHOWNOACTIVATE,
            },
        );
        if opts.show == Show::Normal {
            // A launcher started minimized (shortcut "Run: Minimized") passes that state to the first window: show it
            // normally and in front anyway (old picker behaviour).
            SetForegroundWindow(hwnd);
        }
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        msg.wParam as i32
    }
}

/// Debug builds only: `APPHUB_TEST_DPI=144` lays the window out as at 150 % for screenshot checks without changing the
/// system scaling. Release builds ignore it.
fn test_dpi() -> Option<u32> {
    if cfg!(debug_assertions) {
        std::env::var("APPHUB_TEST_DPI")
            .ok()?
            .parse()
            .ok()
            .filter(|d| (96..=384).contains(d))
    } else {
        None
    }
}

fn state_of<'a>(hwnd: HWND) -> Option<&'a mut State> {
    // SAFETY: GWLP_USERDATA holds the Box<State> pointer set in WM_NCCREATE (or 0).
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        p.as_mut()
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Measures wrapped text height for a width.
fn text_height(hdc: HDC, font: HFONT, text: &str, width: i32) -> i32 {
    // Empty text: DrawTextW would get an empty Vec's dangling pointer and read it (crash seen 2026-12-07).
    if text.is_empty() {
        return 0;
    }
    let mut t = wide(text);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: width.max(1),
        bottom: 0,
    };
    // SAFETY: DC valid; DT_CALCRECT only measures.
    unsafe {
        SelectObject(hdc, font);
        DrawTextW(
            hdc,
            t.as_mut_ptr(),
            t.len() as i32,
            &mut r,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
    }
    r.bottom - r.top
}

fn text_width(hdc: HDC, font: HFONT, text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let mut t = wide(text);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 10_000,
        bottom: 0,
    };
    // SAFETY: as above.
    unsafe {
        SelectObject(hdc, font);
        DrawTextW(
            hdc,
            t.as_mut_ptr(),
            t.len() as i32,
            &mut r,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    r.right - r.left
}

fn draw_text(hdc: HDC, font: HFONT, color: u32, text: &str, mut r: RECT, flags: u32) {
    if text.is_empty() {
        return;
    }
    let mut t = wide(text);
    // SAFETY: DC valid; text buffer mutable as DrawTextW may require.
    unsafe {
        SelectObject(hdc, font);
        SetTextColor(hdc, color);
        DrawTextW(hdc, t.as_mut_ptr(), t.len() as i32, &mut r, flags | DT_NOPREFIX);
    }
}

fn tuple(r: &RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right, r.bottom)
}

/// Lays out and paints everything into `hdc` (a memory DC of the client size). Rebuilds the hit-test items.
fn paint_into(s: &mut State, hdc: HDC, w: i32, h: i32) {
    // SAFETY: GDI calls on a valid memory DC.
    unsafe {
        let bg = CreateSolidBrush(Theme::BG);
        FillRect(
            hdc,
            &RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
            bg,
        );
        DeleteObject(bg);
        SetBkMode(hdc, TRANSPARENT as i32);
    }
    let g = Graphics::from_hdc(hdc);
    s.items.clear();
    s.edits.iter_mut().for_each(|e| e.2 = false);
    s.grids.clear();
    s.view_height = h;

    // Navigation column.
    let nav = s.app.nav();
    let nav_w = if nav.is_empty() { 0 } else { s.sc(200) };
    if nav_w > 0 {
        // SAFETY: as above.
        unsafe {
            let b = CreateSolidBrush(Theme::NAV_BG);
            FillRect(
                hdc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: nav_w,
                    bottom: h,
                },
                b,
            );
            DeleteObject(b);
        }
        let sel = s.app.selected();
        let (pad, ih) = (s.sc(8), s.sc(36));
        for (i, label) in nav.iter().enumerate() {
            let top = s.sc(12) + i as i32 * (ih + s.sc(2));
            let r = RECT {
                left: pad,
                top,
                right: nav_w - pad,
                bottom: top + ih,
            };
            let hit = Hit::Nav(i);
            if i == sel {
                g.fill_round(tuple(&r), s.sc(6), Theme::NAV_SEL_ARGB);
            } else if s.hover == Some(hit) {
                g.fill_round(tuple(&r), s.sc(6), Theme::BUTTON_ARGB);
            }
            if i == sel {
                let bar = RECT {
                    left: pad,
                    top: top + s.sc(9),
                    right: pad + s.sc(3),
                    bottom: top + ih - s.sc(9),
                };
                g.fill_round(tuple(&bar), s.sc(2), Theme::FOCUS_ARGB);
            }
            let tr = RECT {
                left: r.left + s.sc(14),
                top: r.top,
                right: r.right - s.sc(6),
                bottom: r.bottom,
            };
            let color = if i == sel { Theme::TITLE } else { Theme::TEXT };
            draw_text(
                hdc,
                s.fonts.nav,
                color,
                label,
                tr,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            );
            if s.focus == Some(hit) {
                g.stroke_round(tuple(&r), s.sc(6), Theme::FOCUS_ARGB, s.sc(2) as f32);
            }
            s.items.push(Item {
                hit,
                rect: r,
                enabled: true,
            });
        }
    }

    // Content column.
    let x = nav_w + s.sc(28);
    let right = w - s.sc(28);
    let width = (right - x).max(s.sc(80));
    let mut y = s.sc(22) - s.scroll;
    let start_y = y;
    for node in s.app.content() {
        match node {
            Node::Title(t) => {
                let th = text_height(hdc, s.fonts.title, &t, width);
                let r = RECT {
                    left: x,
                    top: y,
                    right: x + width,
                    bottom: y + th,
                };
                draw_text(hdc, s.fonts.title, Theme::TITLE, &t, r, DT_WORDBREAK);
                y += th + s.sc(12);
            }
            Node::Header { text, dim } => {
                y += s.sc(4);
                let th = text_height(hdc, s.fonts.header, &text, width);
                let color = if dim { Theme::DISABLED_TEXT } else { Theme::MUTED };
                draw_text(
                    hdc,
                    s.fonts.header,
                    color,
                    &text,
                    RECT {
                        left: x,
                        top: y,
                        right: x + width,
                        bottom: y + th,
                    },
                    DT_WORDBREAK,
                );
                y += th + s.sc(6);
            }
            Node::Text(t) => {
                let th = text_height(hdc, s.fonts.body, &t, width);
                draw_text(
                    hdc,
                    s.fonts.body,
                    Theme::TEXT,
                    &t,
                    RECT {
                        left: x,
                        top: y,
                        right: x + width,
                        bottom: y + th,
                    },
                    DT_WORDBREAK,
                );
                y += th + s.sc(8);
            }
            Node::Muted(t) => {
                let th = text_height(hdc, s.fonts.body, &t, width);
                draw_text(
                    hdc,
                    s.fonts.body,
                    Theme::MUTED,
                    &t,
                    RECT {
                        left: x,
                        top: y,
                        right: x + width,
                        bottom: y + th,
                    },
                    DT_WORDBREAK,
                );
                y += th + s.sc(8);
            }
            Node::Banner(kind, t) => {
                let pad = s.sc(12);
                let th = text_height(hdc, s.fonts.body, &t, width - pad * 2);
                let r = RECT {
                    left: x,
                    top: y,
                    right: x + width,
                    bottom: y + th + pad * 2,
                };
                let argb = match kind {
                    BannerKind::Info => Theme::INFO_ARGB,
                    BannerKind::Ok => Theme::OK_ARGB,
                    BannerKind::Warn => Theme::WARN_ARGB,
                    BannerKind::Error => Theme::ERROR_ARGB,
                };
                g.fill_round(tuple(&r), s.sc(6), argb);
                let tr = RECT {
                    left: x + pad,
                    top: y + pad,
                    right: x + width - pad,
                    bottom: y + pad + th,
                };
                draw_text(hdc, s.fonts.body, Theme::TEXT, &t, tr, DT_WORDBREAK);
                y = r.bottom + s.sc(12);
            }
            Node::Button {
                id,
                label,
                primary,
                enabled,
            } => {
                let bw = text_width(hdc, s.fonts.body, &label) + s.sc(36);
                let r = RECT {
                    left: x,
                    top: y,
                    right: x + bw.min(width),
                    bottom: y + s.sc(34),
                };
                let hit = Hit::Button(id);
                let hot = enabled && (s.hover == Some(hit) || s.pressed == Some(hit));
                let argb = match (primary, hot) {
                    (true, false) => Theme::PRIMARY_ARGB,
                    (true, true) => Theme::PRIMARY_HOVER_ARGB,
                    (false, false) => Theme::BUTTON_ARGB,
                    (false, true) => Theme::BUTTON_HOVER_ARGB,
                };
                g.fill_round(tuple(&r), s.sc(6), argb);
                let color = if enabled { Theme::TITLE } else { Theme::DISABLED_TEXT };
                draw_text(
                    hdc,
                    s.fonts.body,
                    color,
                    &label,
                    r,
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS,
                );
                if s.focus == Some(hit) {
                    let f = RECT {
                        left: r.left - s.sc(3),
                        top: r.top - s.sc(3),
                        right: r.right + s.sc(3),
                        bottom: r.bottom + s.sc(3),
                    };
                    g.stroke_round(tuple(&f), s.sc(8), Theme::FOCUS_ARGB, s.sc(2) as f32);
                }
                s.items.push(Item { hit, rect: r, enabled });
                y = r.bottom + s.sc(12);
            }
            Node::Tiles(tiles) => {
                y = paint_tiles(s, hdc, &g, &tiles, x, y, width);
            }
            Node::Item { text, muted, buttons } => {
                // Buttons right-aligned, measured first; the text wraps in what is left.
                let (bh, pad, gap) = (s.sc(26), s.sc(12), s.sc(6));
                let widths: Vec<i32> = buttons
                    .iter()
                    .map(|(_, l, _)| text_width(hdc, s.fonts.small, l) + pad * 2)
                    .collect();
                let total: i32 = widths.iter().sum::<i32>() + gap * widths.len().saturating_sub(1) as i32;
                let tw = (width - total - s.sc(12)).max(s.sc(120));
                let text_h = text_height(hdc, s.fonts.body, &text, tw);
                let th = text_h.max(bh);
                let color = if muted { Theme::MUTED } else { Theme::TEXT };
                let tr = RECT {
                    left: x,
                    top: y + (th - text_h) / 2,
                    right: x + tw,
                    bottom: y + th,
                };
                draw_text(hdc, s.fonts.body, color, &text, tr, DT_WORDBREAK);
                let mut bx = x + width - total;
                for ((id, label, enabled), bw) in buttons.into_iter().zip(widths) {
                    let r = RECT {
                        left: bx,
                        top: y + (th - bh) / 2,
                        right: bx + bw,
                        bottom: y + (th - bh) / 2 + bh,
                    };
                    let hit = Hit::Button(id);
                    let hot = enabled && (s.hover == Some(hit) || s.pressed == Some(hit));
                    let fill = if hot {
                        Theme::BUTTON_HOVER_ARGB
                    } else {
                        Theme::BUTTON_ARGB
                    };
                    g.fill_round(tuple(&r), s.sc(5), fill);
                    let c = if enabled { Theme::TITLE } else { Theme::DISABLED_TEXT };
                    draw_text(hdc, s.fonts.small, c, &label, r, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                    if s.focus == Some(hit) {
                        g.stroke_round(tuple(&r), s.sc(5), Theme::FOCUS_ARGB, s.sc(2) as f32);
                    }
                    s.items.push(Item { hit, rect: r, enabled });
                    bx += bw + gap;
                }
                y += th + s.sc(6);
            }
            Node::StepRow {
                title,
                state,
                detail,
                pct,
            } => {
                let (mark, color) = match state {
                    RowState::Waiting => ("\u{25CB}", Theme::MUTED),
                    RowState::Running => ("\u{25B6}", Theme::RUN),
                    RowState::Ok => ("\u{2714}", Theme::OK),
                    RowState::Warn => ("!", Theme::WARN),
                    RowState::Failed => ("\u{2716}", Theme::ERR),
                    RowState::Skipped => ("\u{2013}", Theme::MUTED),
                };
                let mark_w = s.sc(22);
                let title_w = s.sc(230).min(width / 3);
                let dx = x + mark_w + title_w + s.sc(10);
                let dw = (x + width - dx).max(s.sc(60));
                let th = text_height(hdc, s.fonts.body, &detail, dw).max(text_height(hdc, s.fonts.body, "Ag", dw));
                draw_text(
                    hdc,
                    s.fonts.nav,
                    color,
                    mark,
                    RECT {
                        left: x,
                        top: y,
                        right: x + mark_w,
                        bottom: y + th,
                    },
                    DT_SINGLELINE,
                );
                draw_text(
                    hdc,
                    s.fonts.nav,
                    Theme::TEXT,
                    &title,
                    RECT {
                        left: x + mark_w,
                        top: y,
                        right: x + mark_w + title_w,
                        bottom: y + th,
                    },
                    DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                let dcolor = if state == RowState::Waiting || state == RowState::Skipped {
                    Theme::MUTED
                } else {
                    Theme::TEXT
                };
                draw_text(
                    hdc,
                    s.fonts.body,
                    dcolor,
                    &detail,
                    RECT {
                        left: dx,
                        top: y,
                        right: dx + dw,
                        bottom: y + th,
                    },
                    DT_WORDBREAK,
                );
                y += th + s.sc(4);
                if state == RowState::Running {
                    let bar = (x + mark_w, y, x + mark_w + title_w, y + s.sc(4));
                    g.fill_round(bar, s.sc(2), Theme::BAR_BG_ARGB);
                    let fill = match pct {
                        Some(p) => (title_w * p.min(100) as i32 / 100).max(s.sc(4)),
                        None => title_w / 3,
                    };
                    g.fill_round((bar.0, bar.1, bar.0 + fill, bar.3), s.sc(2), Theme::FOCUS_ARGB);
                    y += s.sc(8);
                }
                y += s.sc(8);
            }
            Node::TextBox { id, initial, width: bw } => {
                let h = s.sc(30);
                let w2 = s.sc(bw).min(width);
                g.fill_round((x, y, x + w2, y + h), s.sc(5), Theme::EDIT_BG_ARGB);
                let (ex, ey, ew, eh) = (x + s.sc(8), y + s.sc(6), w2 - s.sc(16), h - s.sc(10));
                let edit = match s.edits.iter_mut().find(|e| e.0 == id) {
                    Some(e) => {
                        e.2 = true;
                        e.1
                    }
                    None => {
                        let e = create_edit(s.hwnd, id, &initial);
                        s.edits.push((id, e, true));
                        e
                    }
                };
                // SAFETY: child window owned by this window.
                unsafe {
                    SendMessageW(edit, WM_SETFONT, s.fonts.body as usize, 0);
                    SetWindowPos(
                        edit,
                        null_mut(),
                        ex,
                        ey,
                        ew,
                        eh,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                y += h + s.sc(10);
            }
            Node::Gap(px) => y += s.sc(px),
        }
    }
    // Text boxes not on this page are hidden (they keep their text for when the page comes back).
    for e in &s.edits {
        if !e.2 {
            // SAFETY: child window owned by this window.
            unsafe { ShowWindow(e.1, SW_HIDE) };
        }
    }
    s.content_height = y - start_y + s.sc(22) + s.scroll.min(0);
    if s.content_height > h {
        // Thin scroll indicator (dark; a system scrollbar would ignore the dark theme).
        let track = h - 2 * s.sc(8);
        let thumb = (track * h / s.content_height.max(1)).max(s.sc(24));
        let max = (s.content_height - h).max(1);
        let ty = s.sc(8) + (track - thumb) * s.scroll / max;
        let r = RECT {
            left: w - s.sc(7),
            top: ty,
            right: w - s.sc(3),
            bottom: ty + thumb,
        };
        g.fill_round(tuple(&r), s.sc(2), Theme::SCROLL_ARGB);
    }
    drop(g);
}

/// Paints a tile grid starting at `y`; returns the y below it.
fn paint_tiles(s: &mut State, hdc: HDC, g: &Graphics, tiles: &[Tile], x: i32, y: i32, width: i32) -> i32 {
    let (tw, th, gap, icon, icon_top) = (s.sc(100), s.sc(112), s.sc(6), s.sc(60), s.sc(10));
    let cols = (((width + gap) / (tw + gap)).max(1)) as usize;
    let mut bottom = y;
    for (i, t) in tiles.iter().enumerate() {
        let (c, r) = ((i % cols) as i32, (i / cols) as i32);
        let rect = RECT {
            left: x + c * (tw + gap),
            top: y + r * (th + gap),
            right: x + c * (tw + gap) + tw,
            bottom: y + r * (th + gap) + th,
        };
        bottom = rect.bottom;
        let hit = Hit::Tile(t.id);
        let fill = if s.focus == Some(hit) {
            Some(Theme::TILE_SEL_ARGB)
        } else if s.hover == Some(hit) || s.pressed == Some(hit) {
            Some(Theme::TILE_HOVER_ARGB)
        } else {
            None
        };
        if let Some(f) = fill {
            g.fill_round(tuple(&rect), s.sc(10), f);
        }
        let ix = rect.left + (tw - icon) / 2;
        let iy = rect.top + icon_top;
        match &t.image {
            Some(img) => image::draw(g.raw(), img, ix, iy, icon),
            None => {
                g.fill_round(
                    (ix, iy, ix + icon, iy + icon),
                    (icon as f32 * 0.23) as i32,
                    Theme::PLATE_ARGB,
                );
                draw_text(
                    hdc,
                    s.fonts.letter,
                    Theme::TEXT,
                    &t.letter,
                    RECT {
                        left: ix,
                        top: iy,
                        right: ix + icon,
                        bottom: iy + icon,
                    },
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                );
            }
        }
        // Two lines at most, ending in an ellipsis (DT_EDITCONTROL hides a partial third line).
        let lt = iy + icon + s.sc(6);
        let lr = RECT {
            left: rect.left + s.sc(4),
            top: lt,
            right: rect.right - s.sc(4),
            bottom: rect.bottom - s.sc(2),
        };
        draw_text(
            hdc,
            s.fonts.small,
            Theme::TEXT,
            &t.label,
            lr,
            DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS,
        );
        s.items.push(Item {
            hit,
            rect,
            enabled: true,
        });
    }
    s.grids.push(Grid {
        ids: tiles.iter().map(|t| t.id).collect(),
        cols,
    });
    bottom + s.sc(14)
}

fn hit_at(s: &State, x: i32, y: i32) -> Option<Hit> {
    s.items
        .iter()
        .find(|i| i.enabled && x >= i.rect.left && x < i.rect.right && y >= i.rect.top && y < i.rect.bottom)
        .map(|i| i.hit)
}

fn focusables(s: &State) -> Vec<Hit> {
    s.items.iter().filter(|i| i.enabled).map(|i| i.hit).collect()
}

fn activate(hwnd: HWND, s: &mut State, hit: Hit) {
    let mut ctx = Ctx { hwnd, close: false };
    match hit {
        Hit::Nav(i) => {
            s.scroll = 0;
            s.focus = Some(Hit::Nav(i));
            s.app.select(i, &mut ctx);
        }
        Hit::Button(id) | Hit::Tile(id) => s.app.action(id, &mut ctx),
    }
    after_callback(hwnd, s, ctx);
}

fn after_callback(hwnd: HWND, s: &mut State, ctx: Ctx) {
    let title: Vec<u16> = s.app.title().encode_utf16().chain(Some(0)).collect();
    // SAFETY: valid window.
    unsafe {
        SetWindowTextW(hwnd, title.as_ptr());
        if ctx.close {
            DestroyWindow(hwnd);
        } else {
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
    }
}

/// Next tile index for an arrow key in a grid of `n` tiles with `cols` columns (old picker rules: first key selects
/// tile 1; Down from a full row onto a shorter last row lands on its last tile).
pub(crate) fn grid_move(cur: Option<usize>, key: u16, n: usize, cols: usize) -> Option<usize> {
    if n == 0 {
        return None;
    }
    let rows = n.div_ceil(cols);
    let Some(c) = cur else {
        return Some(if key == VK_END { n - 1 } else { 0 });
    };
    Some(match key {
        k if k == VK_LEFT => c.saturating_sub(1),
        k if k == VK_RIGHT => (c + 1).min(n - 1),
        k if k == VK_UP => {
            if c >= cols {
                c - cols
            } else {
                c
            }
        }
        k if k == VK_DOWN => {
            if c + cols < n {
                c + cols
            } else if c / cols < rows - 1 {
                n - 1
            } else {
                c
            }
        }
        k if k == VK_HOME => 0,
        k if k == VK_END => n - 1,
        _ => c,
    })
}

/// Scrolls so the focused item is fully visible.
fn reveal(hwnd: HWND, s: &mut State, hit: Hit) {
    if let Some(it) = s.items.iter().find(|i| i.hit == hit) {
        let margin = s.sc(12);
        let (top, bottom) = (it.rect.top, it.rect.bottom);
        if top < margin {
            s.scroll = (s.scroll - (margin - top)).max(0);
        } else if bottom > s.view_height - margin {
            s.scroll += bottom - (s.view_height - margin);
        }
    }
    // SAFETY: valid window.
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
}

fn show_menu(hwnd: HWND, s: &mut State, tile: u32, at: Option<POINT>) {
    let entries = s.app.context_menu(tile);
    if entries.is_empty() {
        return;
    }
    s.menu_labels = entries.iter().map(|(_, l)| l.clone()).collect();
    // SAFETY: menu created, shown modally and destroyed here; owner-draw data is the label index.
    let cmd = unsafe {
        let menu = CreatePopupMenu();
        let mi = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND,
            dwStyle: 0,
            cyMax: 0,
            hbrBack: s.menu_brush,
            dwContextHelpID: 0,
            dwMenuData: 0,
        };
        SetMenuInfo(menu, &mi);
        for (i, (id, _)) in entries.iter().enumerate() {
            AppendMenuW(menu, MF_OWNERDRAW, *id as usize, i as *const u16);
        }
        let pt = match at {
            Some(p) => p,
            None => {
                let r = s
                    .items
                    .iter()
                    .find(|i| i.hit == Hit::Tile(tile))
                    .map(|i| i.rect)
                    .unwrap_or(RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    });
                let mut p = POINT {
                    x: r.left + s.sc(20),
                    y: r.bottom - s.sc(10),
                };
                ClientToScreen(hwnd, &mut p);
                p
            }
        };
        let cmd = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            hwnd,
            null_mut(),
        );
        DestroyMenu(menu);
        cmd
    };
    if cmd > 0 {
        let mut ctx = Ctx { hwnd, close: false };
        s.app.action(cmd as u32, &mut ctx);
        after_callback(hwnd, s, ctx);
    }
}

/// Notification code AppHub's edit subclass sends with WM_COMMAND when Enter is pressed.
const EDIT_ENTER: u32 = 0x7F01;
const EN_CHANGE: u32 = 0x0300;

/// Creates a child EDIT control and subclasses it so Enter reaches the app (an EDIT swallows it otherwise).
fn create_edit(parent: HWND, id: u32, initial: &str) -> HWND {
    let class: Vec<u16> = "EDIT".encode_utf16().chain(Some(0)).collect();
    let text: Vec<u16> = initial.encode_utf16().chain(Some(0)).collect();
    // SAFETY: standard child creation; the original window procedure is kept in GWLP_USERDATA for the subclass.
    unsafe {
        let e = CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            10,
            10,
            parent,
            id as usize as HMENU,
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        let old = SetWindowLongPtrW(e, GWLP_WNDPROC, edit_proc as *const () as isize);
        SetWindowLongPtrW(e, GWLP_USERDATA, old);
        e
    }
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: GWLP_USERDATA holds the original EDIT window procedure set in create_edit.
    unsafe {
        let old: WNDPROC = std::mem::transmute::<isize, WNDPROC>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        if msg == WM_KEYDOWN && wp as u16 == VK_RETURN {
            let id = GetDlgCtrlID(hwnd) as usize;
            SendMessageW(
                GetParent(hwnd),
                WM_COMMAND,
                (EDIT_ENTER as usize) << 16 | id,
                hwnd as isize,
            );
            return 0;
        }
        if msg == WM_CHAR && (wp == 13 || wp == 10) {
            return 0; // no beep on Enter
        }
        CallWindowProcW(old, hwnd, msg, wp, lp)
    }
}

fn edit_text(e: HWND) -> String {
    // SAFETY: buffer sized from the control's own length.
    unsafe {
        let n = GetWindowTextLengthW(e);
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(e, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

/// WM_MOUSELEAVE (not exported by the windows-sys modules enabled here).
const MOUSE_LEAVE: u32 = 0x02A3;

fn filetime_u64(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

fn lparam_point(lp: LPARAM) -> (i32, i32) {
    ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: called by the system with valid arguments; State pointer managed as documented in `run`.
    unsafe {
        if msg == WM_NCCREATE {
            let cs = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        if msg == WM_NCDESTROY {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
            if !p.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DeleteObject((*p).menu_brush);
                DeleteObject((*p).edit_brush);
                drop(Box::from_raw(p));
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let Some(s) = state_of(hwnd) else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let (w, h) = (rc.right.max(1), rc.bottom.max(1));
                let mdc = CreateCompatibleDC(hdc);
                let bmp = CreateCompatibleBitmap(hdc, w, h);
                let old = SelectObject(mdc, bmp);
                paint_into(s, mdc, w, h);
                BitBlt(hdc, 0, 0, w, h, mdc, 0, 0, SRCCOPY);
                SelectObject(mdc, old);
                DeleteObject(bmp);
                DeleteDC(mdc);
                EndPaint(hwnd, &ps);
                if s.first_paint_ms < 0.0 {
                    let z = FILETIME {
                        dwLowDateTime: 0,
                        dwHighDateTime: 0,
                    };
                    let (mut c, mut e, mut k, mut u, mut now) = (z, z, z, z, z);
                    GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
                    GetSystemTimePreciseAsFileTime(&mut now);
                    s.first_paint_ms = (filetime_u64(now).saturating_sub(filetime_u64(c))) as f64 / 10_000.0;
                    if s.opts.measure.is_some() {
                        SetTimer(hwnd, 1, 2500, None);
                    }
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_TIMER if wp == 1 => {
                KillTimer(hwnd, 1);
                let mut pmc: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
                pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
                GetProcessMemoryInfo(
                    GetCurrentProcess(),
                    (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
                    pmc.cb,
                );
                if let Some(path) = &s.opts.measure {
                    let fp = s.first_paint_ms;
                    let _ = std::fs::write(path, format!("{fp:.1},{},{}\n", pmc.PrivateUsage, pmc.WorkingSetSize));
                }
                DestroyWindow(hwnd);
                0
            }
            WM_WAKE => {
                let mut ctx = Ctx { hwnd, close: false };
                s.app.wake(&mut ctx);
                after_callback(hwnd, s, ctx);
                0
            }
            WM_DPICHANGED => {
                s.dpi = (wp & 0xFFFF) as u32;
                s.fonts = Fonts::new(s.dpi);
                let r = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lp as *mut MINMAXINFO);
                mmi.ptMinTrackSize = POINT {
                    x: s.sc(520),
                    y: s.sc(360),
                };
                0
            }
            WM_MOUSEMOVE => {
                if !s.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tme);
                    s.tracking = true;
                }
                let (x, y) = lparam_point(lp);
                let h = hit_at(s, x, y);
                if h != s.hover {
                    s.hover = h;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                SetCursor(LoadCursorW(null_mut(), if h.is_some() { IDC_HAND } else { IDC_ARROW }));
                0
            }
            MOUSE_LEAVE => {
                s.tracking = false;
                if s.hover.take().is_some() {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = lparam_point(lp);
                s.pressed = hit_at(s, x, y);
                if s.pressed.is_some() {
                    s.focus = s.pressed;
                    SetCapture(hwnd);
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_LBUTTONUP => {
                let (x, y) = lparam_point(lp);
                let pressed = s.pressed.take();
                ReleaseCapture();
                if let Some(p) = pressed
                    && hit_at(s, x, y) == Some(p)
                {
                    activate(hwnd, s, p);
                } else {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_RBUTTONUP => {
                let (x, y) = lparam_point(lp);
                if let Some(Hit::Tile(id)) = hit_at(s, x, y) {
                    s.focus = Some(Hit::Tile(id));
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                    let mut p = POINT { x, y };
                    ClientToScreen(hwnd, &mut p);
                    show_menu(hwnd, s, id, Some(p));
                }
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp >> 16) & 0xFFFF) as i16 as i32;
                let max = (s.content_height - s.view_height).max(0);
                s.scroll = (s.scroll - delta * s.sc(59) / 120).clamp(0, max);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KEYDOWN => {
                let key = wp as u16;
                let shift = GetKeyState(VK_SHIFT as i32) < 0;
                let arrows = [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END];
                let in_grid = |s: &State, f: Option<Hit>| -> Option<(usize, usize)> {
                    let Some(Hit::Tile(id)) = f else { return None };
                    s.grids
                        .iter()
                        .enumerate()
                        .find_map(|(gi, g)| g.ids.iter().position(|&x| x == id).map(|p| (gi, p)))
                };
                match key {
                    k if k == VK_TAB => {
                        let list = focusables(s);
                        if !list.is_empty() {
                            let pos = s.focus.and_then(|f| list.iter().position(|&x| x == f));
                            let n = list.len();
                            let next = match (pos, shift) {
                                (None, false) => 0,
                                (None, true) => n - 1,
                                (Some(p), false) => (p + 1) % n,
                                (Some(p), true) => (p + n - 1) % n,
                            };
                            s.focus = Some(list[next]);
                            reveal(hwnd, s, list[next]);
                        }
                    }
                    k if k == VK_RETURN || k == VK_SPACE => {
                        if let Some(f) = s.focus {
                            activate(hwnd, s, f);
                        }
                    }
                    k if k == VK_APPS || (k == VK_F10 && shift) => {
                        if let Some(Hit::Tile(id)) = s.focus {
                            show_menu(hwnd, s, id, None);
                        }
                    }
                    k if arrows.contains(&k) => {
                        if let Some((gi, pos)) = in_grid(s, s.focus) {
                            let g = &s.grids[gi];
                            if let Some(n) = grid_move(Some(pos), k, g.ids.len(), g.cols) {
                                let hit = Hit::Tile(g.ids[n]);
                                s.focus = Some(hit);
                                reveal(hwnd, s, hit);
                            }
                        } else if !matches!(s.focus, Some(Hit::Nav(_)))
                            && !s.grids.is_empty()
                            && !s.grids[0].ids.is_empty()
                        {
                            // Nothing selected yet: the first key selects the first tile (End: the last).
                            let g = &s.grids[0];
                            let n = grid_move(None, k, g.ids.len(), g.cols).unwrap_or(0);
                            let hit = Hit::Tile(g.ids[n]);
                            s.focus = Some(hit);
                            reveal(hwnd, s, hit);
                        } else if k == VK_UP || k == VK_DOWN {
                            let n = s.app.nav().len();
                            if n > 0 {
                                let cur = s.app.selected();
                                let next = if k == VK_DOWN {
                                    (cur + 1).min(n - 1)
                                } else {
                                    cur.saturating_sub(1)
                                };
                                if next != cur {
                                    activate(hwnd, s, Hit::Nav(next));
                                }
                            }
                        }
                    }
                    k if k == VK_ESCAPE => {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                    _ => return DefWindowProcW(hwnd, msg, wp, lp),
                }
                0
            }
            WM_MEASUREITEM => {
                let mis = &mut *(lp as *mut MEASUREITEMSTRUCT);
                if mis.CtlType == ODT_MENU {
                    let label = s.menu_labels.get(mis.itemData).cloned().unwrap_or_default();
                    let dc = GetDC(hwnd);
                    mis.itemWidth = (text_width(dc, s.fonts.body, &label) + s.sc(40)) as u32;
                    ReleaseDC(hwnd, dc);
                    mis.itemHeight = s.sc(32) as u32;
                    return 1;
                }
                0
            }
            WM_DRAWITEM => {
                let dis = &*(lp as *const DRAWITEMSTRUCT);
                if dis.CtlType == ODT_MENU {
                    let selected = dis.itemState & ODS_SELECTED != 0;
                    let b = CreateSolidBrush(if selected { Theme::MENU_HOT } else { Theme::MENU_BG });
                    FillRect(dis.hDC, &dis.rcItem, b);
                    DeleteObject(b);
                    SetBkMode(dis.hDC, TRANSPARENT as i32);
                    let label = s.menu_labels.get(dis.itemData).cloned().unwrap_or_default();
                    let mut r = dis.rcItem;
                    r.left += s.sc(14);
                    draw_text(
                        dis.hDC,
                        s.fonts.body,
                        Theme::TEXT,
                        &label,
                        r,
                        DT_SINGLELINE | DT_VCENTER,
                    );
                    return 1;
                }
                0
            }
            WM_COPYDATA => {
                let cds = &*(lp as *const COPYDATASTRUCT);
                if cds.dwData == crate::COPYDATA_PAGE && !cds.lpData.is_null() && cds.cbData <= 256 {
                    let units = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                    let text = String::from_utf16_lossy(units);
                    let mut ctx = Ctx { hwnd, close: false };
                    s.app.forwarded(&text, &mut ctx);
                    after_callback(hwnd, s, ctx);
                    if IsIconic(hwnd) != 0 {
                        ShowWindow(hwnd, SW_RESTORE);
                    }
                    SetForegroundWindow(hwnd);
                    return 1;
                }
                0
            }
            WM_CLOSE => {
                let mut ctx = Ctx { hwnd, close: false };
                if s.app.can_close(&mut ctx) {
                    DestroyWindow(hwnd);
                } else {
                    after_callback(hwnd, s, ctx);
                }
                0
            }
            WM_COMMAND => {
                let code = ((wp >> 16) & 0xFFFF) as u32;
                let id = (wp & 0xFFFF) as u32;
                if code == EN_CHANGE && s.edits.iter().any(|e| e.0 == id) {
                    let text = edit_text(lp as HWND);
                    s.app.text_changed(id, &text);
                    return 0;
                }
                if code == EDIT_ENTER {
                    let mut ctx = Ctx { hwnd, close: false };
                    s.app.action(id, &mut ctx);
                    after_callback(hwnd, s, ctx);
                    return 0;
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_CTLCOLOREDIT => {
                let dc = wp as HDC;
                SetTextColor(dc, Theme::TEXT);
                SetBkColor(dc, Theme::EDIT_BG);
                s.edit_brush as LRESULT
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_key_selects_first_tile() {
        assert_eq!(grid_move(None, VK_RIGHT, 5, 4), Some(0));
        assert_eq!(grid_move(None, VK_DOWN, 5, 4), Some(0));
        assert_eq!(grid_move(None, VK_END, 5, 4), Some(4));
        assert_eq!(grid_move(None, VK_RIGHT, 0, 4), None);
    }

    #[test]
    fn arrows_stay_inside() {
        assert_eq!(grid_move(Some(0), VK_LEFT, 5, 4), Some(0));
        assert_eq!(grid_move(Some(4), VK_RIGHT, 5, 4), Some(4));
        assert_eq!(grid_move(Some(1), VK_UP, 5, 4), Some(1));
        assert_eq!(grid_move(Some(5), VK_UP, 13, 4), Some(1));
    }

    #[test]
    fn down_onto_shorter_last_row_lands_on_last_tile() {
        // 4 columns, 6 tiles: row 0 = 0..3, row 1 = 4..5. Down from 3 goes to 5.
        assert_eq!(grid_move(Some(3), VK_DOWN, 6, 4), Some(5));
        assert_eq!(grid_move(Some(1), VK_DOWN, 6, 4), Some(5));
        assert_eq!(grid_move(Some(5), VK_DOWN, 6, 4), Some(5));
        assert_eq!(grid_move(Some(0), VK_DOWN, 6, 4), Some(4));
    }

    #[test]
    fn single_tile_and_single_column() {
        assert_eq!(grid_move(Some(0), VK_DOWN, 1, 4), Some(0));
        assert_eq!(grid_move(Some(0), VK_DOWN, 3, 1), Some(1));
        assert_eq!(grid_move(Some(2), VK_UP, 3, 1), Some(1));
    }
}
