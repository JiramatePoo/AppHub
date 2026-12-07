//! The top-level window: layout of [`Node`]s, painting, mouse, keyboard focus, DPI changes.

use crate::gfx::{GdiPlus, Graphics};
use crate::theme::Theme;
use std::path::PathBuf;
use std::ptr::null_mut;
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

/// One element of a page, laid out top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Title(String),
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
    Gap(i32),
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
    /// Raw window handle (for owner windows of dialogs).
    pub fn hwnd(&self) -> isize {
        self.hwnd as isize
    }
}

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
    /// A second instance forwarded a string (admin page id). Validate it again: the sender is only checked for
    /// elevation, not trusted with arbitrary input.
    fn forwarded(&mut self, _data: &str, _ctx: &mut Ctx) {}
}

/// How the window first appears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    Normal,
    /// Minimized without taking focus (auto-run).
    MinimizedNoActivate,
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
}

struct Item {
    hit: Hit,
    rect: RECT,
    enabled: bool,
}

struct State {
    app: Box<dyn App>,
    opts: RunOptions,
    dpi: u32,
    fonts: Fonts,
    items: Vec<Item>,
    focus: Option<Hit>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    scroll: i32,
    content_height: i32,
    tracking: bool,
    first_paint_ms: f64,
}

struct Fonts {
    title: HFONT,
    body: HFONT,
    nav: HFONT,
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
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: fonts created in new.
        unsafe {
            DeleteObject(self.title);
            DeleteObject(self.body);
            DeleteObject(self.nav);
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
    let _gdiplus = GdiPlus::start();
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
            focus: None,
            hover: None,
            pressed: None,
            scroll: 0,
            content_height: 0,
            tracking: false,
            first_paint_ms: -1.0,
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
        let dpi = GetDpiForWindow(hwnd);
        if let Some(s) = state_of(hwnd) {
            s.dpi = dpi;
            s.fonts = Fonts::new(dpi);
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
            },
        );
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        msg.wParam as i32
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
                draw_text(
                    hdc,
                    s.fonts.title,
                    Theme::TITLE,
                    &t,
                    RECT {
                        left: x,
                        top: y,
                        right: x + width,
                        bottom: y + th,
                    },
                    DT_WORDBREAK,
                );
                y += th + s.sc(12);
            }
            Node::Text(_) | Node::Muted(_) => {
                let (t, color) = match node {
                    Node::Muted(t) => (t, Theme::MUTED),
                    Node::Text(t) => (t, Theme::TEXT),
                    _ => unreachable!(),
                };
                let th = text_height(hdc, s.fonts.body, &t, width);
                draw_text(
                    hdc,
                    s.fonts.body,
                    color,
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
            Node::Gap(px) => y += s.sc(px),
        }
    }
    s.content_height = y - start_y + s.sc(22);
    drop(g);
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
            s.app.select(i, &mut ctx);
        }
        Hit::Button(id) => s.app.action(id, &mut ctx),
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

/// WM_MOUSELEAVE (not exported by the windows-sys modules enabled here).
const MOUSE_LEAVE: u32 = 0x02A3;

fn filetime_u64(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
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
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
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
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
                s.pressed = hit_at(s, x, y);
                if s.pressed.is_some() {
                    s.focus = s.pressed;
                    SetCapture(hwnd);
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_LBUTTONUP => {
                let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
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
            WM_MOUSEWHEEL => {
                let delta = ((wp >> 16) & 0xFFFF) as i16 as i32;
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                let max = (s.content_height - rc.bottom).max(0);
                s.scroll = (s.scroll - delta * s.sc(48) / 120).clamp(0, max);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_KEYDOWN => {
                let key = wp as u16;
                let shift = GetKeyState(VK_SHIFT as i32) < 0;
                let list = focusables(s);
                let pos = s.focus.and_then(|f| list.iter().position(|&x| x == f));
                match key {
                    k if k == VK_TAB => {
                        if !list.is_empty() {
                            let n = list.len();
                            let next = match (pos, shift) {
                                (None, false) => 0,
                                (None, true) => n - 1,
                                (Some(p), false) => (p + 1) % n,
                                (Some(p), true) => (p + n - 1) % n,
                            };
                            s.focus = Some(list[next]);
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                        }
                    }
                    k if k == VK_RETURN || k == VK_SPACE => {
                        if let Some(f) = s.focus {
                            activate(hwnd, s, f);
                        }
                    }
                    k if k == VK_UP || k == VK_DOWN => {
                        let n = s.app.nav().len();
                        if n > 0 && matches!(s.focus, Some(Hit::Nav(_)) | None) {
                            let cur = s.app.selected();
                            let next = if k == VK_DOWN {
                                (cur + 1).min(n - 1)
                            } else {
                                cur.saturating_sub(1)
                            };
                            if next != cur {
                                s.focus = Some(Hit::Nav(next));
                                activate(hwnd, s, Hit::Nav(next));
                            }
                        }
                    }
                    k if k == VK_ESCAPE => {
                        DestroyWindow(hwnd);
                    }
                    _ => return DefWindowProcW(hwnd, msg, wp, lp),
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
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
