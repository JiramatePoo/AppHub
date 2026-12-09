//! The top-level window: state, message handling, mouse, keyboard focus, context menus, DPI changes, wake-ups from
//! worker threads, theme changes and the animation clock. Painting lives in `paint.rs`.

use crate::fonts::Fonts;
use crate::gfx::GdiPlus;
use crate::icons::{self, Icon};
use crate::image::TileImage;
use crate::motion::Anim;
use crate::system::{self, Look};
use crate::theme::Theme;
use crate::tokens;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::Arc;
use std::time::Instant;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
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
    /// Clickable button; `id` comes back in [`App::action`]. `primary` = filled, otherwise tonal. Buttons that follow
    /// each other share a row.
    Button {
        id: u32,
        label: String,
        primary: bool,
        enabled: bool,
        icon: Option<Icon>,
    },
    /// Grid of tiles (phone-style), keyboard: arrows, Home/End, Enter, menu key.
    Tiles(Vec<Tile>),
    /// Single-line text input (a Win32 EDIT inside). Text changes go to [`App::text_changed`]; Enter calls
    /// [`App::action`] with `id`. `initial` is used only when the box is first created.
    TextBox {
        id: u32,
        initial: String,
        width: i32,
        /// Button right after the box on the same row: (id, label, enabled), e.g. Search.
        button: Option<(u32, String, bool)>,
    },
    /// A list row: wrapped text on the left, small buttons on the right (ids come back in [`App::action`]). Rows that
    /// follow each other form one rounded group.
    Item {
        text: String,
        muted: bool,
        buttons: Vec<(u32, String, bool)>,
    },
    /// List row for an app or program: icon (or a letter plate), one-line title, one-line muted detail (both cut with
    /// an ellipsis), buttons on the right. `icon` is an icon location (`C:\x.exe`, `"C:\x.exe",2`, `C:\x.ico`),
    /// loaded in the background. Groups with `Item` rows.
    Entry {
        title: String,
        detail: String,
        icon: Option<String>,
        muted: bool,
        buttons: Vec<(u32, String, bool)>,
    },
    /// One maintenance step row: state icon, title, detail text, progress bar while running.
    StepRow {
        title: String,
        state: RowState,
        detail: String,
        /// `Some(pct)` shows a filled bar; `None` while running shows an "in progress" bar.
        pct: Option<u8>,
    },
    /// A measurement row (Performance page): title and value on one line, a detail line under them, a flat bar for
    /// `pct` (set at once, no glide, no wave: it changes every second). Groups with other `Meter` rows.
    Meter {
        title: String,
        /// Right-aligned on the title line ("23%").
        value: String,
        detail: String,
        pct: Option<u8>,
    },
    /// "Sort by: Name ▾" button, right-aligned above a list. A click opens a menu of `options` (`(id, label)`, the
    /// current one checked); the chosen id comes back in [`App::action`]. `id` is the button's own id (never sent).
    Sort {
        id: u32,
        options: Vec<(u32, String)>,
        selected: u32,
        /// Buttons on the same row, left of the sort button: (id, label, enabled), e.g. Refresh.
        buttons: Vec<(u32, String, bool)>,
    },
    /// Connected button group (one choice of several): `(id, label)`; the chosen id comes back in [`App::action`].
    Segmented {
        items: Vec<(u32, String)>,
        selected: u32,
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
/// Re-read the Windows look (posted once per burst of setting messages).
const WM_LOOK: u32 = WM_APP + 2;
const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;
const WM_THEMECHANGED: u32 = 0x031A;
const TIMER_MEASURE: usize = 1;
/// One frame of animation, posted by the vsync clock (`vsync.rs`) once per display refresh while something moves.
const WM_FRAME: u32 = WM_APP + 3;

/// What a window shows and how it reacts. Pages are rebuilt after every callback.
pub trait App {
    fn title(&self) -> String;
    /// Left navigation entries (empty = no navigation rail).
    fn nav(&self) -> Vec<String> {
        Vec::new()
    }
    /// Icon of navigation entry `index` (outlined; filled when selected).
    fn nav_icon(&self, _index: usize) -> Option<Icon> {
        None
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
    /// The text of a [`Node::TextBox`] changed.
    fn text_changed(&mut self, _id: u32, _text: &str) {}
    /// Asked before the window closes (close button, Alt+F4, Esc); false keeps it open (e.g. a run in progress).
    fn can_close(&mut self, _ctx: &mut Ctx) -> bool {
        true
    }
    /// The window was minimized (`false`) or shown again (`true`): pause work that only feeds what is on screen.
    fn visible(&mut self, _visible: bool, _ctx: &mut Ctx) {}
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
pub(crate) enum Hit {
    Nav(usize),
    Button(u32),
    Tile(u32),
}

/// Font and geometry last given to a text box: (font, x, y, w, h, shown).
pub(crate) type EditGeo = (isize, i32, i32, i32, i32, bool);

/// A sort button drawn in the last paint: (button id, options as (id, label), selected id).
pub(crate) type SortMenu = (u32, Vec<(u32, String)>, u32);

/// What an animated value belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Key {
    Hover(Hit),
    Press(Hit),
    /// Navigation indicator position (in items).
    Nav,
    Scrollbar,
    /// Rendered scroll position (px), springing toward `State::scroll`.
    Scroll,
    /// Edge bounce offset (px) after scrolling past the top or bottom.
    Overscroll,
    /// New page fade-in (0..1).
    Page,
    /// Ripple growth (0..1) on the pressed item.
    Ripple(Hit),
    /// Selected look (0..1) of a connected button.
    Select(Hit),
    /// Shown percentage of a progress bar (keyed by its position).
    Progress(u32),
    /// Focus look (0..1) of a text box.
    Focus(u32),
}

pub(crate) struct Item {
    pub hit: Hit,
    pub rect: RECT,
    pub enabled: bool,
}

/// Laid-out tile grid, for arrow-key moves.
pub(crate) struct Grid {
    pub ids: Vec<u32>,
    pub cols: usize,
}

/// Back buffer kept between frames (recreated only when the window grows).
struct Buffer {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}

pub(crate) struct State {
    pub app: Box<dyn App>,
    opts: RunOptions,
    pub dpi: u32,
    pub fonts: Fonts,
    pub look: Look,
    pub theme: Theme,
    pub icons: bool,
    /// Page content, rebuilt only after app callbacks (frames reuse it).
    pub nodes: Vec<Node>,
    pub nav: Vec<String>,
    pub dirty: bool,
    pub items: Vec<Item>,
    pub grids: Vec<Grid>,
    pub focus: Option<Hit>,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    /// Keyboard cues: focus rings show only after keyboard use (or always in high contrast).
    pub cues: bool,
    /// Scroll target (px); the drawn position springs toward it (`Key::Scroll`).
    pub scroll: i32,
    /// Where the last press started (ripple origin).
    pub ripple_at: (i32, i32),
    /// Scrollbar track as drawn: (left, top, right, bottom, thumb height), for dragging.
    pub scrollbar: Option<(i32, i32, i32, i32, i32)>,
    /// Dragging the scrollbar: (mouse y at the start, scroll at the start).
    drag: Option<(i32, i32)>,
    pub content_height: i32,
    pub view_height: i32,
    /// Visible band of the content pane (top, bottom): rows outside it are laid out, not painted.
    pub clip: (i32, i32),
    /// Left and right edge of the content pane (hit testing outside it is off).
    pub pane_x: (i32, i32),
    /// Last font and geometry given to each text box (hwnd, (font, x, y, w, h, shown)): set again only on change.
    pub edit_geo: Vec<(isize, EditGeo)>,
    tracking: bool,
    first_paint_ms: f64,
    pub anim: Anim<Key>,
    /// Navigation entry the indicator was last drawn at.
    pub nav_shown: usize,
    /// Set by paint while something needs frames without a spring (wavy progress).
    pub wants_frames: bool,
    /// Page the content was last laid out for: a page switch made by the app itself (not a nav click) also starts
    /// at the top.
    page_seen: usize,
    /// Minimized (the app was told through `App::visible`).
    minimized: bool,
    frames: Option<crate::vsync::FrameClock>,
    /// Last target of each value animated by `follow` (cleared on page change).
    pub shown: Vec<(Key, f32)>,
    last_tick: Instant,
    pub clock: Instant,
    /// Scrollbar fades out after this moment.
    pub scroll_hide_at: Option<Instant>,
    /// Elastic edge: how far the wheel has pulled past the top (< 0) or bottom (> 0), in pixels, and when it lets go.
    pull: f32,
    pull_release_at: Option<Instant>,
    /// Edge offset while the pull is held: the rest value of `Key::Overscroll` (a finished spring is dropped, and
    /// falling back to 0 made a held edge snap back and forth).
    pub overscroll_rest: f32,
    /// Wheel units not yet scrolled (precision touchpads send small steps; integer math lost them).
    wheel_rem: i32,
    menu_labels: Vec<String>,
    /// Command shown with a check mark in the open menu (sort menus).
    menu_checked: Option<u32>,
    /// Sort buttons drawn in the last paint: (button id, options, selected).
    pub sort_menus: Vec<SortMenu>,
    pub menu_brush: HBRUSH,
    pub edit_brush: HBRUSH,
    /// Text boxes by node id: (child window, seen in the current paint).
    pub edits: Vec<(u32, HWND, bool)>,
    pub hwnd: HWND,
    buffer: Option<Buffer>,
}

impl State {
    pub fn sc(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }

    /// Animates `key` toward `target` (instant when Windows animations are off) and makes sure frames run.
    pub fn animate(&mut self, key: Key, from: f32, target: f32, spec: tokens::SpringSpec) {
        let instant = self.theme.reduce_motion;
        self.anim.to(key, from, target, spec, instant);
        if !instant {
            self.ensure_frames();
        }
    }

    /// Value of `key` springing toward `target`; a new target starts from wherever it is now. The first sight of a key
    /// shows its target at once (nothing animates in on page open).
    pub fn follow(&mut self, key: Key, target: f32, spec: tokens::SpringSpec) -> f32 {
        match self.shown.iter().position(|(k, _)| *k == key) {
            Some(i) => {
                let last = self.shown[i].1;
                if last != target {
                    self.shown[i].1 = target;
                    let from = self.anim.value(key, last);
                    self.animate(key, from, target, spec);
                }
            }
            None => self.shown.push((key, target)),
        }
        self.anim.value(key, target)
    }

    pub(crate) fn dragging_scrollbar(&self) -> bool {
        self.drag.is_some()
    }

    pub fn ensure_frames(&mut self) {
        // A clock whose thread ended (posting failed) never posts again: replace it, or animations freeze.
        if self.frames.as_ref().is_some_and(|c| !c.alive()) {
            self.frames = None;
        }
        if self.frames.is_none() && !self.hwnd.is_null() {
            // Frames at the display's refresh rate until nothing moves (then the clock is dropped).
            self.frames = Some(crate::vsync::FrameClock::start(self.hwnd, WM_FRAME));
            self.last_tick = Instant::now();
        }
    }

    fn stop_frames(&mut self) {
        self.frames = None;
    }

    fn rebuild_brushes(&mut self) {
        // SAFETY: brushes owned by this state; old ones deleted before replacing.
        unsafe {
            if !self.menu_brush.is_null() {
                DeleteObject(self.menu_brush);
            }
            if !self.edit_brush.is_null() {
                DeleteObject(self.edit_brush);
            }
            self.menu_brush = CreateSolidBrush(crate::color::colorref(self.theme.s.surface_container));
            self.edit_brush = CreateSolidBrush(crate::color::colorref(self.theme.s.surface));
        }
    }

    /// Caption color: the window background behind the content pane.
    pub fn backdrop(&self) -> crate::color::Argb {
        if self.nav.is_empty() {
            self.theme.s.surface
        } else {
            self.theme.s.surface_container
        }
    }

    fn apply_look(&mut self, look: Look) {
        self.look = look;
        self.theme = Theme::new(&look);
        self.rebuild_brushes();
        let mut caption = self.theme.s;
        caption.surface = self.backdrop();
        system::apply_caption(self.hwnd, &caption, self.theme.hc);
        if self.theme.reduce_motion {
            self.anim.finish_all();
        }
    }
}

/// Creates the window and runs the message loop until it closes. Returns the loop's exit code.
pub fn run(app: Box<dyn App>, opts: RunOptions) -> i32 {
    // Never shut GDI+ down: icon workers may still be inside a GDI+ call when the window closes; process exit cleans up.
    std::mem::forget(GdiPlus::start());
    let icons = icons::load();
    let class: Vec<u16> = opts.class.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = app.title().encode_utf16().chain(Some(0)).collect();
    let look = Look::read();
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
        // Title bar / Alt+Tab small icon from its own 16/24 px entries (scaling the 32 px one blurs it).
        wc.hIconSm = LoadImageW(
            hinst,
            1 as _,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        ) as _;
        wc.lpszClassName = class.as_ptr();
        RegisterClassExW(&wc);

        let nav = app.nav();
        let now = Instant::now();
        let page_seen = app.selected();
        let state = Box::new(State {
            page_seen,
            minimized: false,
            app,
            opts: opts.clone(),
            dpi: 96,
            fonts: Fonts::new(96),
            look,
            theme: Theme::new(&look),
            icons,
            nodes: Vec::new(),
            nav,
            dirty: true,
            items: Vec::new(),
            grids: Vec::new(),
            focus: None,
            hover: None,
            pressed: None,
            cues: false,
            scroll: 0,
            ripple_at: (0, 0),
            scrollbar: None,
            clip: (0, i32::MAX),
            pane_x: (0, i32::MAX),
            edit_geo: Vec::new(),
            drag: None,
            content_height: 0,
            view_height: 0,
            tracking: false,
            first_paint_ms: -1.0,
            anim: Anim::default(),
            nav_shown: 0,
            wants_frames: false,
            frames: None,
            shown: Vec::new(),
            last_tick: now,
            clock: now,
            scroll_hide_at: None,
            pull: 0.0,
            pull_release_at: None,
            overscroll_rest: 0.0,
            wheel_rem: 0,
            menu_labels: Vec::new(),
            menu_checked: None,
            sort_menus: Vec::new(),
            menu_brush: null_mut(),
            edit_brush: null_mut(),
            edits: Vec::new(),
            hwnd: null_mut(),
            buffer: None,
        });
        // Created hidden on the work area of the monitor under the mouse (where the user just clicked the shortcut), so
        // GetDpiForWindow already reports that monitor's DPI; centered there before the first show.
        let work = work_area_under_cursor();
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            work.left,
            work.top,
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
            crate::paint::clear_measures();
            s.hwnd = hwnd;
            s.nav_shown = s.app.selected();
            // Caption colors before the window shows (no flash in the wrong colors).
            s.apply_look(look);
            s.app.started(Waker(hwnd as isize));
        }
        let (x, y, w, h) = centered(work, opts.size.0 * dpi as i32 / 96, opts.size.1 * dpi as i32 / 96);
        SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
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

/// Work area (screen minus taskbar) of the monitor under the mouse pointer; the primary one if that fails.
fn work_area_under_cursor() -> RECT {
    let mut pt = POINT { x: 0, y: 0 };
    // SAFETY: plain queries with out-structures sized as required.
    unsafe {
        GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            return mi.rcWork;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    }
}

/// Window rectangle (x, y, w, h) of size `w` x `h` centered in `work`, never larger than it.
pub(crate) fn centered(work: RECT, w: i32, h: i32) -> (i32, i32, i32, i32) {
    let (ww, wh) = ((work.right - work.left).max(1), (work.bottom - work.top).max(1));
    let (w, h) = (w.clamp(1, ww), h.clamp(1, wh));
    (work.left + (ww - w) / 2, work.top + (wh - h) / 2, w, h)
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

pub(crate) fn hit_at(s: &State, x: i32, y: i32) -> Option<Hit> {
    // Content is clickable only where it is drawn: inside the pane (rows cut by its edge, buttons pushed past it).
    let in_pane = y >= s.clip.0 && y < s.clip.1 && x >= s.pane_x.0 && x < s.pane_x.1;
    s.items
        .iter()
        .filter(|i| matches!(i.hit, Hit::Nav(_)) || in_pane)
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
            s.anim.cancel(Key::Scroll);
            drop_pull(s);
            s.focus = Some(Hit::Nav(i));
            s.app.select(i, &mut ctx);
        }
        Hit::Button(id) => {
            if let Some((_, options, selected)) = s.sort_menus.iter().find(|m| m.0 == id).cloned() {
                // Open under the button, aligned to its left edge.
                let r = s.items.iter().find(|i| i.hit == hit).map(|i| i.rect);
                if let Some(r) = r {
                    let mut p = POINT {
                        x: r.left,
                        y: r.bottom + s.sc(4),
                    };
                    // SAFETY: valid window; converts in place.
                    unsafe { ClientToScreen(hwnd, &mut p) };
                    popup(hwnd, s, options, p, Some(selected));
                }
                return;
            }
            s.app.action(id, &mut ctx)
        }
        Hit::Tile(id) => s.app.action(id, &mut ctx),
    }
    after_callback(hwnd, s, ctx);
}

fn after_callback(hwnd: HWND, s: &mut State, ctx: Ctx) {
    s.dirty = true;
    let page = s.app.selected();
    if page != s.page_seen {
        s.page_seen = page;
        s.scroll = 0;
        s.anim.cancel(Key::Scroll);
        drop_pull(s);
    }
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

/// Shows the scrollbar for a moment (fades in, fades out 1 s after the last scroll).
fn show_scrollbar(s: &mut State) {
    let rest = if s.scroll_hide_at.is_some() { 1.0 } else { 0.0 };
    let v = s.anim.value(Key::Scrollbar, rest);
    s.animate(Key::Scrollbar, v, 1.0, tokens::EFFECTS_FAST);
    s.scroll_hide_at = Some(Instant::now() + std::time::Duration::from_millis(1000));
    s.ensure_frames();
}

/// The scroll position as drawn (springing toward the target).
/// Repaints a window from any thread (an icon arrived). A closed window is ignored.
pub(crate) fn repaint(hwnd: isize) {
    // SAFETY: InvalidateRect validates the handle and may be called from any thread.
    unsafe { InvalidateRect(hwnd as HWND, std::ptr::null(), 0) };
}

pub(crate) fn drawn_scroll(s: &State) -> i32 {
    s.anim.value(Key::Scroll, s.scroll as f32).round() as i32
}

/// Rubber-band offset for a pull of `x` px with limit `d` (UIScrollView's curve, c = 0.55): grows ever slower and
/// never passes `d`.
pub(crate) fn rubber_band(x: f32, d: f32) -> f32 {
    if d <= 0.0 || !x.is_finite() {
        return 0.0;
    }
    let a = x.abs();
    (1.0 - 1.0 / (a * 0.55 / d + 1.0)) * d * x.signum()
}

/// Scrolls to `target` (px), smoothly unless `instant`. Past the top or bottom the content stretches elastically:
/// each wheel step adds to a pull the content follows with growing resistance (no jumps), and it springs back once
/// the wheel stops (`on_frame`).
fn scroll_to(s: &mut State, target: i32, instant: bool) {
    let max = (s.content_height - s.view_height).max(0);
    let clamped = target.clamp(0, max);
    let excess = target - clamped;
    let from = s.anim.value(Key::Scroll, s.scroll as f32);
    if clamped != s.scroll {
        s.scroll = clamped;
        if instant {
            s.anim.cancel(Key::Scroll);
        } else {
            s.animate(Key::Scroll, from, clamped as f32, tokens::SCROLL);
        }
        show_scrollbar(s);
    }
    if excess != 0 && !instant && !s.theme.reduce_motion && max > 0 {
        let lim = s.sc(tokens::OVERSCROLL_MAX) as f32;
        // A pull the other way first lets go of the old one.
        if s.pull != 0.0 && s.pull.signum() != (excess as f32).signum() {
            s.pull = 0.0;
        }
        s.pull = (s.pull + excess as f32).clamp(-lim * 20.0, lim * 20.0);
        let cur = s.anim.value(Key::Overscroll, s.overscroll_rest);
        s.overscroll_rest = rubber_band(s.pull, lim);
        s.animate(Key::Overscroll, cur, s.overscroll_rest, tokens::SCROLL);
        s.pull_release_at = Some(Instant::now() + std::time::Duration::from_millis(120));
    } else if s.pull != 0.0 && excess == 0 && !instant {
        // Scrolled back into the content: let go at once.
        release_pull(s);
    }
}

/// Lets the elastic edge spring back.
fn release_pull(s: &mut State) {
    s.pull = 0.0;
    s.pull_release_at = None;
    let cur = s.anim.value(Key::Overscroll, s.overscroll_rest);
    s.overscroll_rest = 0.0;
    if cur != 0.0 {
        s.animate(Key::Overscroll, cur, 0.0, tokens::OVERSCROLL);
    }
}

/// Lets go of the elastic edge at once (minimized, page or DPI change).
fn drop_pull(s: &mut State) {
    s.pull = 0.0;
    s.pull_release_at = None;
    s.overscroll_rest = 0.0;
    s.anim.cancel(Key::Overscroll);
}

/// Keeps the scroll target inside the content after it shrank or the view grew (reload, resize, tab switch):
/// otherwise the top of the page stayed cut off with blank space below.
pub(crate) fn clamp_scroll(s: &mut State) {
    let max = (s.content_height - s.view_height).max(0);
    if s.scroll > max {
        let from = s.anim.value(Key::Scroll, s.scroll as f32);
        s.scroll = max;
        if s.theme.reduce_motion {
            s.anim.cancel(Key::Scroll);
        } else {
            s.animate(Key::Scroll, from, max as f32, tokens::SCROLL);
        }
    }
}

/// Scrolls so the focused item is fully visible.
fn reveal(hwnd: HWND, s: &mut State, hit: Hit) {
    if let Some(it) = s.items.iter().find(|i| i.hit == hit) {
        let margin = s.sc(12);
        let (top, bottom) = (it.rect.top, it.rect.bottom);
        let base = drawn_scroll(s);
        if top < margin && !matches!(hit, Hit::Nav(_)) {
            scroll_to(s, base - (margin - top), false);
        } else if bottom > s.view_height - margin && !matches!(hit, Hit::Nav(_)) {
            scroll_to(s, base + bottom - (s.view_height - margin), false);
        }
    }
    // SAFETY: valid window.
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
}

/// Lines Windows scrolls per wheel notch (Settings > Mouse); "one screen at a time" = a page.
fn wheel_lines() -> Option<u32> {
    let mut n = 3u32;
    // SAFETY: out-parameter sized as the API requires.
    let ok = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&mut n as *mut u32).cast(), 0) } != 0;
    match (ok, n) {
        (false, _) => Some(3),
        (true, u32::MAX) => None,
        (true, n) => Some(n.min(100)),
    }
}

/// The mouse is over the scrollbar's grab area.
fn on_scrollbar(s: &State, x: i32, y: i32) -> bool {
    s.scrollbar
        .is_some_and(|(l, t, r, b, _)| x >= l - s.sc(8) && x < r + s.sc(4) && y >= t && y < b)
}

fn set_hover(s: &mut State, h: Option<Hit>) {
    if h == s.hover {
        return;
    }
    if let Some(old) = s.hover {
        s.animate(Key::Hover(old), 1.0, 0.0, tokens::EFFECTS_DEFAULT);
    }
    if let Some(new) = h {
        s.animate(Key::Hover(new), 0.0, 1.0, tokens::EFFECTS_FAST);
    }
    s.hover = h;
}

fn show_menu(hwnd: HWND, s: &mut State, tile: u32, at: Option<POINT>) {
    let entries = s.app.context_menu(tile);
    if entries.is_empty() {
        return;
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
            // SAFETY: valid window; converts in place.
            unsafe { ClientToScreen(hwnd, &mut p) };
            p
        }
    };
    popup(hwnd, s, entries, pt, None);
}

/// Owner-drawn popup menu at screen point `pt`; the chosen id goes to [`App::action`]. `checked` gets a check mark.
fn popup(hwnd: HWND, s: &mut State, entries: Vec<(u32, String)>, pt: POINT, checked: Option<u32>) {
    if entries.is_empty() {
        return;
    }
    s.menu_labels = entries.iter().map(|(_, l)| l.clone()).collect();
    s.menu_checked = checked;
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
        // Popup menus are not rounded by default (Microsoft: "Apply rounded corners", Example 4): catch the menu window
        // ("#32768") as it is created on this thread and ask DWM for the small radius before it shows. Windows 10
        // ignores the attribute (square, as before).
        let hook = SetWindowsHookExW(
            WH_CBT,
            Some(round_menu_hook),
            null_mut(),
            windows_sys::Win32::System::Threading::GetCurrentThreadId(),
        );
        let cmd = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            hwnd,
            null_mut(),
        );
        if !hook.is_null() {
            UnhookWindowsHookEx(hook);
        }
        DestroyMenu(menu);
        cmd
    };
    s.menu_checked = None;
    if cmd > 0 {
        let mut ctx = Ctx { hwnd, close: false };
        s.app.action(cmd as u32, &mut ctx);
        after_callback(hwnd, s, ctx);
    }
}

/// Asks DWM for the small corner radius (`DWMWA_WINDOW_CORNER_PREFERENCE` = `DWMWCP_ROUNDSMALL`); ignored on Windows 10.
fn round_small(h: HWND) {
    let pref: i32 = 3; // DWMWCP_ROUNDSMALL
    // SAFETY: DWM validates the handle; the value is a 4-byte enum as documented.
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(h, 33, (&pref as *const i32).cast(), 4);
    }
}

/// CBT hook active only while a context menu is open: rounds the menu window when it is created.
unsafe extern "system" fn round_menu_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: called by the system on this thread; for HCBT_CREATEWND `wp` is the new window. Class name buffer sized.
    unsafe {
        if code == HCBT_CREATEWND as i32 {
            let h = wp as HWND;
            let mut name = [0u16; 16];
            let n = GetClassNameW(h, name.as_mut_ptr(), name.len() as i32);
            if n > 0 && String::from_utf16_lossy(&name[..n as usize]) == "#32768" {
                round_small(h);
            }
        }
        CallNextHookEx(null_mut(), code, wp, lp)
    }
}

/// Notification code AppHub's edit subclass sends with WM_COMMAND when Enter is pressed.
const EDIT_ENTER: u32 = 0x7F01;
const EN_SETFOCUS: u32 = 0x0100;
const EN_KILLFOCUS: u32 = 0x0200;
const EN_CHANGE: u32 = 0x0300;

/// Creates a child EDIT control and subclasses it so Enter reaches the app (an EDIT swallows it otherwise).
pub(crate) fn create_edit(parent: HWND, id: u32, initial: &str) -> HWND {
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
        if msg == WM_CHAR && (wp == 13 || wp == 10 || wp == 9 || wp == 27) {
            return 0; // no beep on Enter, Tab or Esc
        }
        if msg == WM_KEYDOWN && matches!(wp as u16, VK_TAB | VK_ESCAPE | VK_PRIOR | VK_NEXT) {
            // Keyboard focus moves back to the window, which handles the key (focus order, close, scrolling).
            let parent = GetParent(hwnd);
            SetFocus(parent);
            PostMessageW(parent, WM_KEYDOWN, wp, lp);
            return 0;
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

/// Paints through the kept back buffer.
fn on_paint(hwnd: HWND, s: &mut State) {
    // SAFETY: standard WM_PAINT handling; the buffer is owned by the state and freed in WM_NCDESTROY.
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (w, h) = (rc.right.max(1), rc.bottom.max(1));
        let fits = s.buffer.as_ref().is_some_and(|b| b.w >= w && b.h >= h);
        if !fits {
            free_buffer(s);
            let dc = CreateCompatibleDC(hdc);
            // Grow with headroom so dragging the window bigger does not reallocate on every step.
            let (bw, bh) = (w + s.sc(64), h + s.sc(64));
            let bmp = CreateCompatibleBitmap(hdc, bw, bh);
            let old = SelectObject(dc, bmp);
            s.buffer = Some(Buffer {
                dc,
                bmp,
                old,
                w: bw,
                h: bh,
            });
        }
        if let Some(dc) = s.buffer.as_ref().map(|b| b.dc) {
            let t0 = Instant::now();
            crate::paint::paint(s, dc, w, h);
            BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
            frame_stats(t0);
        }
        EndPaint(hwnd, &ps);
        if s.wants_frames {
            s.ensure_frames();
        }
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
                SetTimer(hwnd, TIMER_MEASURE, 2500, None);
            }
        }
    }
}

/// Debug builds only: `APPHUB_FRAME_STATS=<file>` appends each paint's duration in microseconds.
fn frame_stats(t0: Instant) {
    if cfg!(debug_assertions)
        && let Ok(path) = std::env::var("APPHUB_FRAME_STATS")
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path)
    {
        let _ = std::io::Write::write_all(&mut f, format!("{}\n", t0.elapsed().as_micros()).as_bytes());
    }
}

fn free_buffer(s: &mut State) {
    if let Some(b) = s.buffer.take() {
        // SAFETY: objects created in on_paint and owned by the buffer.
        unsafe {
            SelectObject(b.dc, b.old);
            DeleteObject(b.bmp);
            DeleteDC(b.dc);
        }
    }
}

/// One animation frame: advance springs, fade the scrollbar, stop the clock when nothing moves.
fn on_frame(hwnd: HWND, s: &mut State) {
    let now = Instant::now();
    let dt = now.duration_since(s.last_tick).as_secs_f32();
    s.last_tick = now;
    let moving = s.anim.step(dt);
    if s.pull_release_at.is_some_and(|at| now >= at) {
        release_pull(s);
    }
    if let Some(at) = s.scroll_hide_at
        && now >= at
    {
        s.scroll_hide_at = None;
        let v = s.anim.value(Key::Scrollbar, 1.0);
        s.animate(Key::Scrollbar, v, 0.0, tokens::EFFECTS_DEFAULT);
    }
    // SAFETY: valid window.
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
    if !moving && !s.anim.active() && !s.wants_frames && s.scroll_hide_at.is_none() && s.pull_release_at.is_none() {
        s.stop_frames();
    }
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
                free_buffer(&mut *p);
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
                on_paint(hwnd, s);
                0
            }
            WM_ERASEBKGND => 1,
            WM_FRAME => {
                if let Some(c) = &s.frames {
                    c.frame_taken();
                }
                on_frame(hwnd, s);
                // Paint now, not when the queue is empty: the frame belongs to this refresh.
                UpdateWindow(hwnd);
                0
            }
            WM_TIMER if wp == TIMER_MEASURE => {
                KillTimer(hwnd, TIMER_MEASURE);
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
            WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
                PostMessageW(hwnd, WM_LOOK, 0, 0);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_ACTIVATE => {
                // Settings broadcasts may not reach an elevated window: re-read the look when it is activated.
                if wp & 0xFFFF != 0 {
                    PostMessageW(hwnd, WM_LOOK, 0, 0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_LOOK => {
                // Several setting messages arrive in a burst: drop the duplicates still queued.
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, hwnd, WM_LOOK, WM_LOOK, PM_REMOVE) != 0 {}
                let look = Look::read();
                if look != s.look {
                    s.apply_look(look);
                    RedrawWindow(
                        hwnd,
                        std::ptr::null(),
                        null_mut(),
                        RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME,
                    );
                }
                0
            }
            WM_SIZE => {
                if wp == SIZE_MINIMIZED as usize {
                    s.anim.finish_all();
                    s.scroll_hide_at = None;
                    drop_pull(s);
                    s.stop_frames();
                    if !s.minimized {
                        s.minimized = true;
                        let mut ctx = Ctx { hwnd, close: false };
                        s.app.visible(false, &mut ctx);
                    }
                } else if s.minimized && (wp == SIZE_RESTORED as usize || wp == SIZE_MAXIMIZED as usize) {
                    s.minimized = false;
                    let mut ctx = Ctx { hwnd, close: false };
                    s.app.visible(true, &mut ctx);
                    after_callback(hwnd, s, ctx);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_DPICHANGED => {
                let old = s.dpi.max(1);
                s.dpi = (wp & 0xFFFF) as u32;
                s.fonts = Fonts::new(s.dpi);
                crate::paint::clear_measures();
                // Scroll springs hold pixels of the old DPI: jump to the target, scaled to the new DPI (the same place
                // in the page; clamped after the next layout).
                s.anim.cancel(Key::Scroll);
                drop_pull(s);
                s.scroll = (s.scroll as i64 * s.dpi as i64 / old as i64) as i32;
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
                if let (Some((y0, s0)), Some((_, t, _, b, thumb))) = (s.drag, s.scrollbar) {
                    // Dragging the thumb: the page follows the mouse directly.
                    let max = (s.content_height - s.view_height).max(0);
                    let track = (b - t - thumb).max(1);
                    scroll_to(s, s0 + (y - y0) * max / track, true);
                    show_scrollbar(s);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                    return 0;
                }
                if on_scrollbar(s, x, y) {
                    show_scrollbar(s);
                }
                let h = hit_at(s, x, y);
                if h != s.hover {
                    set_hover(s, h);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                SetCursor(LoadCursorW(null_mut(), if h.is_some() { IDC_HAND } else { IDC_ARROW }));
                0
            }
            MOUSE_LEAVE => {
                s.tracking = false;
                if s.hover.is_some() {
                    set_hover(s, None);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = lparam_point(lp);
                s.cues = false;
                // A click outside the text box takes keyboard focus back (keys kept going to the edit otherwise).
                SetFocus(hwnd);
                if on_scrollbar(s, x, y) {
                    s.drag = Some((y, drawn_scroll(s)));
                    SetCapture(hwnd);
                    return 0;
                }
                s.pressed = hit_at(s, x, y);
                if let Some(p) = s.pressed {
                    s.focus = Some(p);
                    s.animate(Key::Press(p), 0.0, 1.0, tokens::SPATIAL_FAST);
                    // Ripple from the press point (instant fill when animations are off).
                    s.ripple_at = (x, y);
                    if s.theme.reduce_motion {
                        s.anim.cancel(Key::Ripple(p));
                    } else {
                        s.anim.kick(Key::Ripple(p), 0.0, 1.0, tokens::RIPPLE);
                        s.ensure_frames();
                    }
                    SetCapture(hwnd);
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_LBUTTONUP => {
                let (x, y) = lparam_point(lp);
                if s.drag.take().is_some() {
                    ReleaseCapture();
                    return 0;
                }
                let pressed = s.pressed.take();
                ReleaseCapture();
                if let Some(p) = pressed {
                    let v = s.anim.value(Key::Press(p), 1.0);
                    s.animate(Key::Press(p), v, 0.0, tokens::SPATIAL_DEFAULT);
                }
                if let Some(p) = pressed
                    && hit_at(s, x, y) == Some(p)
                {
                    activate(hwnd, s, p);
                } else {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_CAPTURECHANGED if lp as HWND != hwnd => {
                // Capture taken away (UAC, Ctrl+Alt+Del, another window): no button-up will come.
                s.drag = None;
                if let Some(p) = s.pressed.take() {
                    let v = s.anim.value(Key::Press(p), 1.0);
                    s.animate(Key::Press(p), v, 0.0, tokens::SPATIAL_DEFAULT);
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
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
                // 120 per notch from a mouse wheel; precision touchpads send smaller steps (and their own inertia).
                let delta = ((wp >> 16) & 0xFFFF) as i16 as i32;
                if (delta < 0) != (s.wheel_rem < 0) {
                    s.wheel_rem = 0;
                }
                let units = match wheel_lines() {
                    Some(lines) => delta * lines as i32 * s.sc(20),
                    None => delta * (s.view_height * 9 / 10),
                } + s.wheel_rem;
                let px = units / 120;
                s.wheel_rem = units % 120;
                scroll_to(s, s.scroll - px, false);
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
                if key == VK_TAB || arrows.contains(&key) {
                    s.cues = true;
                }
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
                    // Held keys auto-repeat: act once (bit 30 = the key was already down).
                    k if (k == VK_RETURN || k == VK_SPACE) && lp & (1 << 30) != 0 => {}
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
                        } else if (k == VK_HOME || k == VK_END) && in_grid(s, s.focus).is_none() {
                            let end = (s.content_height - s.view_height).max(0);
                            scroll_to(s, if k == VK_END { end } else { 0 }, false);
                        } else if k == VK_UP || k == VK_DOWN {
                            let n = s.nav.len();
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
                    k if k == VK_PRIOR || k == VK_NEXT => {
                        let page = s.view_height * 9 / 10;
                        let base = s.scroll;
                        scroll_to(s, if k == VK_NEXT { base + page } else { base - page }, false);
                    }
                    k if k == VK_ESCAPE => {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                    _ => return DefWindowProcW(hwnd, msg, wp, lp),
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            // A menu is open (`lp` = its window): round it here too, for a menu window Windows reused from before the
            // creation hook was installed. Idempotent.
            WM_ENTERIDLE if wp == MSGF_MENU as usize && lp != 0 => {
                round_small(lp as HWND);
                0
            }
            WM_MEASUREITEM => {
                let mis = &mut *(lp as *mut MEASUREITEMSTRUCT);
                if mis.CtlType == ODT_MENU {
                    let label = s.menu_labels.get(mis.itemData).cloned().unwrap_or_default();
                    let dc = GetDC(hwnd);
                    let font = s.fonts.get(tokens::Type::LabelLarge);
                    let check = if s.menu_checked.is_some() { s.sc(28) } else { 0 };
                    mis.itemWidth = (crate::paint::text_width(dc, font, &label) + s.sc(40) + check) as u32;
                    ReleaseDC(hwnd, dc);
                    mis.itemHeight = s.sc(tokens::MENU_ITEM_H) as u32;
                    return 1;
                }
                0
            }
            WM_DRAWITEM => {
                let dis = &*(lp as *const DRAWITEMSTRUCT);
                if dis.CtlType == ODT_MENU {
                    let selected = dis.itemState & ODS_SELECTED != 0;
                    let t = &s.theme;
                    let bg = if selected {
                        t.layer(t.s.surface_container, t.s.on_surface, tokens::HOVER * 1.5)
                    } else {
                        t.s.surface_container
                    };
                    let b = CreateSolidBrush(crate::color::colorref(bg));
                    FillRect(dis.hDC, &dis.rcItem, b);
                    DeleteObject(b);
                    SetBkMode(dis.hDC, TRANSPARENT as i32);
                    let label = s.menu_labels.get(dis.itemData).cloned().unwrap_or_default();
                    let mut r = dis.rcItem;
                    r.left += s.sc(16);
                    if let Some(c) = s.menu_checked {
                        if dis.itemID == c && s.icons {
                            let ir = RECT {
                                left: r.left,
                                top: r.top,
                                right: r.left + s.sc(20),
                                bottom: r.bottom,
                            };
                            crate::paint::draw_text(
                                dis.hDC,
                                s.fonts.icon20.0,
                                s.theme.s.primary,
                                &crate::icons::Icon::Check.text(),
                                ir,
                                DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                            );
                        } else if dis.itemID == c {
                            crate::paint::draw_text(
                                dis.hDC,
                                s.fonts.get(tokens::Type::LabelLarge),
                                s.theme.s.primary,
                                "\u{2713}",
                                r,
                                DT_SINGLELINE | DT_VCENTER,
                            );
                        }
                        r.left += s.sc(28);
                    }
                    crate::paint::draw_text(
                        dis.hDC,
                        s.fonts.get(tokens::Type::LabelLarge),
                        s.theme.s.on_surface,
                        &label,
                        r,
                        DT_SINGLELINE | DT_VCENTER,
                    );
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
                    s.dirty = true;
                    // Repaint now: buttons that depend on the text (Search) must enable as you type, not at the
                    // next unrelated repaint.
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                    return 0;
                }
                if (code == EN_SETFOCUS || code == EN_KILLFOCUS) && s.edits.iter().any(|e| e.0 == id) {
                    // The field outline follows the caret.
                    InvalidateRect(hwnd, std::ptr::null(), 0);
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
                SetTextColor(dc, crate::color::colorref(s.theme.s.on_surface));
                SetBkColor(dc, crate::color::colorref(s.theme.s.surface));
                s.edit_brush as LRESULT
            }
            WM_DESTROY => {
                s.stop_frames();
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
    fn rubber_band_resists_and_is_bounded() {
        let d = 48.0;
        assert_eq!(rubber_band(0.0, d), 0.0);
        let (a, b, c) = (rubber_band(40.0, d), rubber_band(80.0, d), rubber_band(4000.0, d));
        assert!(a > 0.0 && b > a && c > b && c < d, "{a} {b} {c}");
        // Each extra step moves it less (resistance).
        assert!(b - a < a);
        assert_eq!(rubber_band(-40.0, d), -a);
        assert_eq!(rubber_band(f32::NAN, d), 0.0);
        assert_eq!(rubber_band(10.0, 0.0), 0.0);
    }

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
    fn centering_clamps_to_the_work_area() {
        let r = |l, t, rr, b| RECT {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        };
        assert_eq!(centered(r(0, 0, 1920, 1040), 920, 600), (500, 220, 920, 600));
        // Second monitor on the left with negative coordinates.
        assert_eq!(centered(r(-1280, 0, 0, 1000), 920, 600), (-1100, 200, 920, 600));
        // Taskbar on the left: work area starts at x = 48.
        assert_eq!(centered(r(48, 0, 1968, 1080), 920, 600), (548, 240, 920, 600));
        // Larger than the screen: clamped, top-left of the work area.
        assert_eq!(centered(r(0, 0, 800, 500), 1380, 900), (0, 0, 800, 500));
        // Empty work area never divides by zero or gives a zero-size window.
        assert_eq!(centered(r(10, 10, 10, 10), 920, 600), (10, 10, 1, 1));
    }

    #[test]
    fn single_tile_and_single_column() {
        assert_eq!(grid_move(Some(0), VK_DOWN, 1, 4), Some(0));
        assert_eq!(grid_move(Some(0), VK_DOWN, 3, 1), Some(1));
        assert_eq!(grid_move(Some(2), VK_UP, 3, 1), Some(1));
    }
}
