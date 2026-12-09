//! Layout and painting of a page (Material 3 Expressive, `docs/claude/ui-design.md`): navigation rail, content pane,
//! components, state layers, focus rings, progress, scrollbar. Called with the window's back buffer.

use crate::color::{Argb, blend, colorref, with_alpha};
use crate::gfx::Graphics;
use crate::icons::Icon;
use crate::image;
use crate::tokens::{self as tk, Type};
use crate::window::{BannerKind, Grid, Hit, Item, Key, Node, RowState, State, Tile, create_edit};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::GdiPlus::{CombineModeReplace, GdipSetClipRectI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

thread_local! {
    /// Text measurements by (font, width or -1, text). Every frame lays out the whole page, and a long list measured
    /// ~1,600 strings per frame (13 ms, 2026-12-07). Cleared when fonts are rebuilt (`clear_measures`) and when full.
    static MEASURES: std::cell::RefCell<std::collections::HashMap<(isize, i32, String), i32>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Forgets cached text sizes (fonts were recreated: a font handle may be reused with other metrics).
pub(crate) fn clear_measures() {
    MEASURES.with(|m| m.borrow_mut().clear());
}

fn measured(font: HFONT, width: i32, text: &str, f: impl FnOnce() -> i32) -> i32 {
    let key = (font as isize, width, text.to_string());
    if let Some(v) = MEASURES.with(|m| m.borrow().get(&key).copied()) {
        return v;
    }
    let v = f();
    MEASURES.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 8192 {
            m.clear();
        }
        m.insert(key, v);
    });
    v
}

/// Wrapped text height for a width.
pub(crate) fn text_height(hdc: HDC, font: HFONT, text: &str, width: i32) -> i32 {
    // Empty text: DrawTextW would get an empty Vec's dangling pointer and read it (crash seen 2026-12-07).
    if text.is_empty() {
        return 0;
    }
    measured(font, width.max(1), text, || measure_height(hdc, font, text, width))
}

fn measure_height(hdc: HDC, font: HFONT, text: &str, width: i32) -> i32 {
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

pub(crate) fn text_width(hdc: HDC, font: HFONT, text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    measured(font, -1, text, || measure_width(hdc, font, text))
}

fn measure_width(hdc: HDC, font: HFONT, text: &str) -> i32 {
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

pub(crate) fn draw_text(hdc: HDC, font: HFONT, color: Argb, text: &str, mut r: RECT, flags: u32) {
    if text.is_empty() {
        return;
    }
    let mut t = wide(text);
    // SAFETY: DC valid; text buffer mutable as DrawTextW may require.
    unsafe {
        SelectObject(hdc, font);
        SetTextColor(hdc, colorref(color));
        DrawTextW(hdc, t.as_mut_ptr(), t.len() as i32, &mut r, flags | DT_NOPREFIX);
    }
}

fn tuple(r: &RECT) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right, r.bottom)
}

fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

/// Paint context for one frame.
struct P<'a> {
    hdc: HDC,
    g: &'a Graphics,
}

impl P<'_> {
    /// Draws an icon centered in `r` (skipped when the icon fonts did not load).
    fn icon(&self, s: &State, icon: Icon, filled: bool, size: i32, r: RECT, color: Argb) {
        if !s.icons {
            return;
        }
        let pair = if size >= 24 { s.fonts.icon24 } else { s.fonts.icon20 };
        let font = if filled { pair.1 } else { pair.0 };
        draw_text(
            self.hdc,
            font,
            color,
            &icon.text(),
            r,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
    }

    /// App icon of a list row, or a letter plate while it loads and when there is none.
    fn app_icon(&self, s: &State, icon: Option<&str>, title: &str, r: RECT, muted: bool) {
        let t = s.theme;
        let side = r.right - r.left;
        match icon.and_then(|loc| crate::appicon::get(loc, s.hwnd as isize)) {
            Some(img) => image::draw(self.g.raw(), &img, r.left, r.top, side),
            None => {
                self.g
                    .fill_round(tuple(&r), s.sc(tk::CORNER_S), t.s.secondary_container);
                let letter: String = title
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .map(|c| c.to_uppercase().collect())
                    .unwrap_or_default();
                let on = if muted {
                    t.s.on_surface_variant
                } else {
                    t.s.on_secondary_container
                };
                let f = s.fonts.get(Type::TitleMedium);
                draw_text(self.hdc, f, on, &letter, r, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
            }
        }
    }

    /// State layer: the content color over a shape at the summed state opacity (none in high contrast).
    fn layer(&self, s: &State, r: RECT, radius: i32, content: Argb, amount: f32) {
        if !s.theme.hc && amount > 0.001 {
            self.g.fill_round(tuple(&r), radius, with_alpha(content, amount));
        }
    }

    /// Press ripple: a circle growing from the press point, clipped to the shape, fading with the press state.
    fn ripple(&self, s: &State, hit: Hit, r: RECT, radius: i32, content: Argb) {
        let f = radius as f32;
        self.ripple_corners(s, hit, r, [f, f, f, f], content);
    }

    /// Ripple clipped to a shape with its own corner radii (segmented buttons).
    fn ripple_corners(&self, s: &State, hit: Hit, r: RECT, corners: [f32; 4], content: Argb) {
        if s.theme.hc {
            return;
        }
        let fade = s
            .anim
            .value(Key::Press(hit), if s.pressed == Some(hit) { 1.0 } else { 0.0 });
        // Fully grown once its spring ended, for as long as the press fades out.
        let grow = s.anim.value(Key::Ripple(hit), if fade > 0.001 { 1.0 } else { 0.0 });
        if grow <= 0.001 || fade <= 0.001 {
            return;
        }
        let (cx, cy) = (
            s.ripple_at.0.clamp(r.left, r.right) as f32,
            s.ripple_at.1.clamp(r.top, r.bottom) as f32,
        );
        // Reach the farthest corner from the press point.
        let dx = (cx - r.left as f32).max(r.right as f32 - cx);
        let dy = (cy - r.top as f32).max(r.bottom as f32 - cy);
        let far = (dx * dx + dy * dy).sqrt();
        let alpha = 0.14 * fade.clamp(0.0, 1.0);
        self.g.ripple(
            tuple(&r),
            corners,
            cx,
            cy,
            far * grow.clamp(0.0, 1.0),
            with_alpha(content, alpha),
        );
    }

    /// Keyboard focus ring (Material Web): 3 dp in secondary, 2 dp outside the shape.
    fn ring(&self, s: &State, r: RECT, radius: i32) {
        let (gap, w) = (s.sc(tk::FOCUS_GAP), s.sc(tk::FOCUS_RING).max(2));
        let o = gap + w;
        let f = rect(r.left - o, r.top - o, r.right + o, r.bottom + o);
        let c = if s.theme.hc {
            s.theme.s.on_surface
        } else {
            s.theme.s.secondary
        };
        self.g.stroke_round(tuple(&f), radius + o, c, w as f32);
    }
}

/// Summed state-layer opacity of an interactive element (hover and press fade with springs).
fn amount(s: &State, hit: Hit, enabled: bool) -> f32 {
    if !enabled {
        return 0.0;
    }
    let hover = s
        .anim
        .value(Key::Hover(hit), if s.hover == Some(hit) { 1.0 } else { 0.0 });
    let press = s
        .anim
        .value(Key::Press(hit), if s.pressed == Some(hit) { 1.0 } else { 0.0 });
    let focus = if s.cues && s.focus == Some(hit) { tk::FOCUS } else { 0.0 };
    (tk::HOVER * hover.clamp(0.0, 1.0) + tk::PRESS * press.clamp(0.0, 1.0) + focus).min(0.24)
}

fn press(s: &State, hit: Hit) -> f32 {
    s.anim
        .value(Key::Press(hit), if s.pressed == Some(hit) { 1.0 } else { 0.0 })
}

fn focused(s: &State, hit: Hit) -> bool {
    s.focus == Some(hit) && (s.cues || s.theme.hc)
}

/// Lays out and paints everything into `hdc` (the back buffer, at least `w` x `h`). Rebuilds the hit-test items.
pub(crate) fn paint(s: &mut State, hdc: HDC, w: i32, h: i32) {
    if s.dirty {
        s.nodes = s.app.content();
        s.nav = s.app.nav();
        s.dirty = false;
    }
    let sel = s.app.selected();
    if sel != s.nav_shown {
        let from = s.anim.value(Key::Nav, s.nav_shown as f32);
        s.animate(Key::Nav, from, sel as f32, tk::SPATIAL_DEFAULT);
        s.nav_shown = sel;
        s.shown.clear();
        // The new page fades in and slides up a little (Material fade-through, incoming half).
        if !s.theme.reduce_motion && !s.theme.hc {
            s.anim.kick(Key::Page, 0.0, 1.0, tk::EFFECTS_SLOW);
            s.ensure_frames();
        }
    }
    s.items.clear();
    s.grids.clear();
    s.sort_menus.clear();
    s.wants_frames = false;
    s.edits.iter_mut().for_each(|e| e.2 = false);
    // SAFETY: GDI calls on a valid memory DC.
    unsafe { SetBkMode(hdc, TRANSPARENT as i32) };

    // One GDI+ object per frame (creating one costs a millisecond on the first frames). Big straight-edged areas go
    // through GDI: an antialiased GDI+ fill of the whole window costs 1-5 ms.
    crate::gfx::fill_rect(hdc, (0, 0, w, h), s.backdrop());
    let g = Graphics::from_hdc(hdc);
    let p = P { hdc, g: &g };
    let rail_w = rail(s, &p, sel, w, h);

    // Content pane: rounded, on the surface color, inset from the window edge when there is a rail.
    let m = if rail_w > 0 { s.sc(8) } else { 0 };
    let pane = rect(rail_w, 0, (w - m).max(rail_w + 1), (h - m).max(1));
    if rail_w > 0 {
        g.fill_panel(hdc, tuple(&pane), s.sc(24), s.theme.s.surface, s.backdrop());
    }
    // Content is clipped to the pane: GDI text through the DC clip, GDI+ through its own clip. Deleting the GDI+
    // object at the end restores the DC state it saw at creation (no clip), which is what removes the DC clip.
    // SAFETY: valid DC and graphics object.
    unsafe {
        IntersectClipRect(hdc, pane.left, pane.top, pane.right, pane.bottom);
        GdipSetClipRectI(
            g.raw(),
            pane.left,
            pane.top,
            pane.right - pane.left,
            pane.bottom - pane.top,
            CombineModeReplace,
        );
    }
    s.view_height = pane.bottom - pane.top;
    s.clip = (pane.top, pane.bottom);
    s.pane_x = (pane.left, pane.right);
    let x = pane.left + s.sc(tk::PAGE_MARGIN);
    let width = ((pane.right - s.sc(tk::PAGE_MARGIN)) - x).clamp(s.sc(80), s.sc(1000));
    let page = s.anim.value(Key::Page, 1.0).clamp(0.0, 1.0);
    let slide = ((1.0 - page) * s.sc(tk::PAGE_SLIDE) as f32).round() as i32;
    let bounce = s.anim.value(Key::Overscroll, s.overscroll_rest).round() as i32;
    let start_y = pane.top + s.sc(tk::PAGE_TOP) - crate::window::drawn_scroll(s) - bounce + slide;
    let y_end = content(s, &p, x, start_y, width);
    s.content_height = y_end - start_y + s.sc(tk::PAGE_TOP) + s.sc(8);
    crate::window::clamp_scroll(s);
    if page < 0.999 {
        // Same rounded shape as the pane (a plain rectangle squared its corners during the fade).
        p.g.fill_round(tuple(&pane), s.sc(24), with_alpha(s.theme.s.surface, 1.0 - page));
    }

    // Text boxes not on this page are hidden (they keep their text for when the page comes back).
    for e in &s.edits {
        if !e.2 {
            // SAFETY: child window owned by this window.
            unsafe { ShowWindow(e.1, SW_HIDE) };
        }
    }
    scrollbar(s, &p, pane);
    drop(g);
    // SAFETY: valid DC (belt and braces: no clip survives into the next frame).
    unsafe { SelectClipRgn(hdc, null_mut()) };
    // Springs of things no longer on the page.
    let items: Vec<Hit> = s.items.iter().map(|i| i.hit).collect();
    s.anim.retain(|k| match k {
        Key::Hover(h) | Key::Press(h) | Key::Ripple(h) | Key::Select(h) => items.contains(h),
        Key::Progress(_) | Key::Focus(_) => true,
        Key::Nav | Key::Scrollbar | Key::Scroll | Key::Overscroll | Key::Page => true,
    });
}

/// Navigation rail; returns its width (0 without navigation).
fn rail(s: &mut State, p: &P, sel: usize, w: i32, h: i32) -> i32 {
    let n = s.nav.len();
    if n == 0 {
        return 0;
    }
    let expanded = w >= s.sc(tk::RAIL_EXPANDED_MIN) || !s.icons;
    let rail_w = s.sc(if expanded {
        tk::RAIL_EXPANDED_W
    } else {
        tk::RAIL_COLLAPSED_W
    });
    let top = s.sc(tk::RAIL_TOP);
    let gap = s.sc(tk::RAIL_ITEM_GAP);
    let avail = (h - top - s.sc(8)).max(1);
    let (lo, hi) = if expanded {
        (s.sc(32), s.sc(tk::RAIL_ITEM_H))
    } else {
        (s.sc(40), s.sc(tk::RAIL_COLLAPSED_ITEM_H))
    };
    let ih = (avail / n as i32 - gap).clamp(lo, hi);
    let pos = s.anim.value(Key::Nav, sel as f32);
    let t = s.theme;
    let label_font = s.fonts.get(if expanded { Type::LabelLarge } else { Type::LabelMedium });

    // Indicator (slides between entries on the default spatial spring).
    let iy = top + (pos * (ih + gap) as f32).round() as i32;
    let ind = if expanded {
        rect(s.sc(12), iy, rail_w - s.sc(12), iy + ih)
    } else {
        let iw = s.sc(tk::RAIL_INDICATOR_W);
        let ihh = s.sc(tk::RAIL_INDICATOR_H).min(ih);
        let l = (rail_w - iw) / 2;
        rect(l, iy + s.sc(4), l + iw, iy + s.sc(4) + ihh)
    };
    let ind_r = (ind.bottom - ind.top) / 2;
    p.g.fill_round(tuple(&ind), ind_r, t.s.secondary_container);
    if t.hc {
        p.g.stroke_round(tuple(&ind), ind_r, t.s.on_surface, 1.0);
    }

    for i in 0..n {
        let it = top + i as i32 * (ih + gap);
        let r = rect(s.sc(12), it, rail_w - s.sc(12), it + ih);
        let hit = Hit::Nav(i);
        let active = i == sel;
        let shape = if expanded {
            r
        } else {
            let iw = s.sc(tk::RAIL_INDICATOR_W);
            let l = (rail_w - iw) / 2;
            rect(
                l,
                it + s.sc(4),
                l + iw,
                it + s.sc(4) + s.sc(tk::RAIL_INDICATOR_H).min(ih),
            )
        };
        let sr = (shape.bottom - shape.top) / 2;
        let content = if active {
            t.s.on_secondary_container
        } else {
            t.s.on_surface_variant
        };
        p.layer(s, shape, sr, content, amount(s, hit, true));
        p.ripple(s, hit, shape, sr, content);
        let icon = s.app.nav_icon(i);
        let label = s.nav.get(i).cloned().unwrap_or_default();
        if expanded {
            let mut lx = r.left + s.sc(16);
            if let Some(ic) = icon.filter(|_| s.icons) {
                let ir = rect(lx, r.top, lx + s.sc(tk::ICON), r.bottom);
                p.icon(s, ic, active, 24, ir, content);
                lx += s.sc(tk::ICON) + s.sc(12);
            }
            let lr = rect(lx, r.top, r.right - s.sc(12), r.bottom);
            draw_text(
                p.hdc,
                label_font,
                content,
                &label,
                lr,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            );
        } else {
            if let Some(ic) = icon {
                p.icon(s, ic, active, 24, shape, content);
            }
            if ih >= s.sc(56) {
                let lr = rect(s.sc(4), shape.bottom + s.sc(2), rail_w - s.sc(4), it + ih);
                let lc = if active { t.s.on_surface } else { t.s.on_surface_variant };
                draw_text(
                    p.hdc,
                    label_font,
                    lc,
                    &label,
                    lr,
                    DT_SINGLELINE | DT_CENTER | DT_END_ELLIPSIS,
                );
            }
        }
        if focused(s, hit) {
            p.ring(s, shape, sr);
        }
        s.items.push(Item {
            hit,
            rect: r,
            enabled: true,
        });
    }
    rail_w
}

/// Row kind for grouping consecutive list rows into one rounded group.
fn group_kind(n: Option<&Node>) -> u8 {
    match n {
        Some(Node::Item { text, .. }) if !text.is_empty() => 1,
        Some(Node::Entry { .. }) => 1,
        Some(Node::StepRow { .. }) => 2,
        Some(Node::Meter { .. }) => 3,
        _ => 0,
    }
}

/// Lays out and paints the page nodes from `y`; returns the y below the last one.
fn content(s: &mut State, p: &P, x: i32, mut y: i32, width: i32) -> i32 {
    let nodes = std::mem::take(&mut s.nodes);
    let t = s.theme;
    let text_w = width.min(s.sc(tk::TEXT_MAX));
    // Buttons that follow each other share a row: (next x, row top).
    let mut row: Option<(i32, i32)> = None;
    let bh = s.sc(tk::BUTTON_H);
    for (i, node) in nodes.iter().enumerate() {
        if !matches!(node, Node::Button { .. })
            && let Some((_, ry)) = row.take()
        {
            y = ry + bh + s.sc(16);
        }
        let k = group_kind(Some(node));
        let prev_same = k != 0 && i > 0 && group_kind(nodes.get(i - 1)) == k;
        let next_same = k != 0 && group_kind(nodes.get(i + 1)) == k;
        match node {
            Node::Title(text) => {
                let f = s.fonts.get(Type::Headline);
                let th = text_height(p.hdc, f, text, width);
                draw_text(
                    p.hdc,
                    f,
                    t.s.on_surface,
                    text,
                    rect(x, y, x + width, y + th),
                    DT_WORDBREAK,
                );
                y += th + s.sc(16);
            }
            Node::Header { text, dim } => {
                if i > 0 {
                    y += s.sc(8);
                }
                let f = s.fonts.get(Type::TitleSmall);
                let th = text_height(p.hdc, f, text, width);
                let c = if *dim { t.disabled(t.s.surface) } else { t.s.primary };
                draw_text(p.hdc, f, c, text, rect(x, y, x + width, y + th), DT_WORDBREAK);
                y += th + s.sc(8);
            }
            Node::Text(text) | Node::Muted(text) => {
                let f = s.fonts.get(Type::BodyMedium);
                let th = text_height(p.hdc, f, text, text_w);
                let c = if matches!(node, Node::Text(_)) {
                    t.s.on_surface
                } else {
                    t.s.on_surface_variant
                };
                draw_text(p.hdc, f, c, text, rect(x, y, x + text_w, y + th), DT_WORDBREAK);
                y += th + s.sc(10);
            }
            Node::Banner(kind, text) => y = banner(s, p, *kind, text, x, y, width),
            Node::Button {
                id,
                label,
                primary,
                enabled,
                icon,
            } => {
                let f = s.fonts.get(Type::LabelLarge);
                let icon_w = if icon.is_some() && s.icons {
                    s.sc(tk::BUTTON_ICON + 8)
                } else {
                    0
                };
                let pad = s.sc(tk::BUTTON_PAD);
                let lpad = if icon_w > 0 { s.sc(16) } else { pad };
                let bw = (text_width(p.hdc, f, label) + icon_w + lpad + pad).min(width);
                let (bx, by) = match row {
                    Some((cx, ry)) if cx + bw <= x + width => (cx, ry),
                    Some((_, ry)) => (x, ry + bh + s.sc(8)),
                    None => (x, y),
                };
                let r = rect(bx, by, bx + bw, by + bh);
                let (container, on) = if *primary {
                    (t.s.primary, t.s.on_primary)
                } else {
                    (t.s.secondary_container, t.s.on_secondary_container)
                };
                let hit = Hit::Button(*id);
                button(s, p, r, hit, *enabled, container, on);
                let on = if *enabled { on } else { t.disabled(t.s.surface) };
                let mut lx = r.left + lpad;
                if let Some(ic) = icon.filter(|_| s.icons) {
                    p.icon(
                        s,
                        ic,
                        false,
                        20,
                        rect(lx, r.top, lx + s.sc(tk::BUTTON_ICON), r.bottom),
                        on,
                    );
                    lx += icon_w;
                }
                draw_text(
                    p.hdc,
                    f,
                    on,
                    label,
                    rect(lx, r.top, r.right - pad + s.sc(4), r.bottom),
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                s.items.push(Item {
                    hit,
                    rect: r,
                    enabled: *enabled,
                });
                row = Some((r.right + s.sc(8), by));
            }
            Node::Tiles(tiles) => y = paint_tiles(s, p, tiles, x, y, width),
            Node::Item { text, muted, buttons } => {
                y = list_item(
                    s,
                    p,
                    (text, *muted, buttons),
                    None,
                    (x, y, width),
                    (prev_same, next_same),
                );
            }
            Node::Entry {
                title,
                detail,
                icon,
                muted,
                buttons,
            } => {
                y = list_item(
                    s,
                    p,
                    (detail, *muted, buttons),
                    Some((title, icon.as_deref())),
                    (x, y, width),
                    (prev_same, next_same),
                );
            }
            Node::StepRow {
                title,
                state,
                detail,
                pct,
            } => {
                y = step_row(
                    s,
                    p,
                    (title, *state, detail, *pct),
                    (x, y, width),
                    (prev_same, next_same),
                );
            }
            Node::Meter {
                title,
                value,
                detail,
                pct,
            } => {
                y = meter(
                    s,
                    p,
                    (title, value, detail, *pct),
                    (x, y, width),
                    (prev_same, next_same),
                );
            }
            Node::TextBox {
                id,
                initial,
                width: bw,
                button,
            } => y = text_box(s, p, (*id, initial, *bw, button.as_ref()), x, y, width),
            Node::Segmented { items, selected } => y = segmented(s, p, items, *selected, x, y, width),
            Node::Sort {
                id,
                options,
                selected,
                buttons,
            } => y = sort_button(s, p, (*id, options, *selected, buttons), x, y, width),
            Node::Gap(px) => y += s.sc(*px),
        }
    }
    if let Some((_, ry)) = row {
        y = ry + bh + s.sc(16);
    }
    s.nodes = nodes;
    y
}

/// Container, state layer, pressed-corner morph and focus ring of a pill button.
fn button(s: &State, p: &P, r: RECT, hit: Hit, enabled: bool, container: Argb, on: Argb) {
    let t = s.theme;
    let h = r.bottom - r.top;
    // Pressed: corners morph from the full pill toward the small corner on a spatial spring (slight overshoot).
    let k = press(s, hit).clamp(0.0, 1.2);
    let full = h / 2;
    let radius = (full as f32 + (s.sc(tk::CORNER_S) - full) as f32 * k).round().max(2.0) as i32;
    let fill = if enabled {
        container
    } else {
        t.disabled_container(t.s.surface)
    };
    p.g.fill_round(tuple(&r), radius, fill);
    if t.hc {
        p.g.stroke_round(tuple(&r), radius, if enabled { on } else { t.disabled(fill) }, 1.0);
    }
    p.layer(s, r, radius, on, amount(s, hit, enabled));
    if enabled {
        p.ripple(s, hit, r, radius, on);
    }
    if focused(s, hit) && enabled {
        p.ring(s, r, radius);
    }
}

fn banner(s: &mut State, p: &P, kind: BannerKind, text: &str, x: i32, y: i32, width: i32) -> i32 {
    let t = s.theme;
    let (container, on, icon) = match kind {
        BannerKind::Info => (t.s.secondary_container, t.s.on_secondary_container, Icon::Info),
        BannerKind::Ok => (t.s.ok_container, t.s.on_ok_container, Icon::CheckCircle),
        BannerKind::Warn => (t.s.warn_container, t.s.on_warn_container, Icon::Warning),
        BannerKind::Error => (t.s.error_container, t.s.on_error_container, Icon::Error),
    };
    let pad = s.sc(tk::BANNER_PAD);
    let icon_w = if s.icons { s.sc(tk::ICON) + s.sc(12) } else { 0 };
    let f = s.fonts.get(Type::BodyMedium);
    let tw = width - 2 * pad - icon_w;
    let text_h = text_height(p.hdc, f, text, tw);
    let line = s.sc(tk::ICON);
    let ch = text_h.max(line);
    let r = rect(x, y, x + width, y + ch + 2 * pad);
    p.g.fill_round(tuple(&r), s.sc(tk::CORNER_L), container);
    if t.hc {
        p.g.stroke_round(tuple(&r), s.sc(tk::CORNER_L), on, 1.0);
    }
    if icon_w > 0 {
        let ir = rect(x + pad, y + pad, x + pad + s.sc(tk::ICON), y + pad + line);
        p.icon(s, icon, true, 24, ir, on);
    }
    let ty = y + pad + (ch - text_h) / 2;
    let tx = x + pad + icon_w;
    draw_text(p.hdc, f, on, text, rect(tx, ty, tx + tw, ty + text_h), DT_WORDBREAK);
    r.bottom + s.sc(12)
}

/// Corners of a row in a group: outer corners large, inner corners small.
fn row_corners(s: &State, prev_same: bool, next_same: bool) -> [f32; 4] {
    let (o, i) = (s.sc(tk::ROW_OUTER) as f32, s.sc(tk::ROW_INNER) as f32);
    let top = if prev_same { i } else { o };
    let bottom = if next_same { i } else { o };
    [top, top, bottom, bottom]
}

fn row_bottom(s: &State, bottom: i32, next_same: bool) -> i32 {
    bottom + if next_same { s.sc(tk::ROW_GAP) } else { s.sc(12) }
}

fn list_item(
    s: &mut State,
    p: &P,
    (text, muted, buttons): (&str, bool, &[(u32, String, bool)]),
    lead: Option<(&str, Option<&str>)>,
    (x, y, width): (i32, i32, i32),
    (prev_same, next_same): (bool, bool),
) -> i32 {
    let t = s.theme;
    let lead_w = if lead.is_some() { s.sc(tk::ENTRY_ICON + 16) } else { 0 };
    let f = s.fonts.get(Type::BodyMedium);
    let bf = s.fonts.get(Type::LabelLarge);
    let (bh, bpad, gap) = (s.sc(tk::SMALL_BUTTON_H), s.sc(tk::SMALL_BUTTON_PAD), s.sc(8));
    let widths: Vec<i32> = buttons
        .iter()
        .map(|(_, l, _)| text_width(p.hdc, bf, l) + bpad * 2)
        .collect();
    let total: i32 = widths.iter().sum::<i32>() + gap * widths.len().saturating_sub(1) as i32;
    let px = s.sc(tk::ROW_PAD_X);
    // Buttons that would take more than half the row (narrow window, long labels) go on a line of their own inside the
    // row, so they never cover the icon and text or spill past the row.
    let avail = width - 2 * px - lead_w;
    let stacked = total > 0 && (lead.is_some() || !text.is_empty()) && total > avail / 2;
    let tw = if stacked {
        avail.max(s.sc(120))
    } else {
        (avail - total - if total > 0 { s.sc(12) } else { 0 }).max(s.sc(120))
    };
    let tf = s.fonts.get(Type::LabelLarge);
    // Entry: title line + one detail line, both cut with an ellipsis (long app names and command lines).
    let line = text_height(p.hdc, f, "Ag", tw);
    let title_h = if lead.is_some() {
        text_height(p.hdc, tf, "Ag", tw)
    } else {
        0
    };
    let text_h = match lead {
        Some(_) => title_h + if text.is_empty() { 0 } else { line },
        None => text_height(p.hdc, f, text, tw),
    };
    // A row without text is just its buttons, right-aligned, without a card.
    let bare = text.is_empty() && lead.is_none();
    let pad_y = s.sc(tk::ROW_PAD_Y);
    let rh = if bare {
        bh
    } else if stacked {
        text_h + 2 * pad_y + s.sc(8) + bh
    } else {
        (text_h + 2 * pad_y).max(bh + 2 * s.sc(8)).max(s.sc(48))
    };
    let r = rect(x, y, x + width, y + rh);
    // Button row: centred beside the text, or at the bottom when stacked; right-aligned, never left of the row.
    let by = if stacked {
        y + rh - pad_y - bh
    } else {
        y + (rh - bh) / 2
    };
    let bx0 = (x + width - px - total).max(x + px);
    // Off screen: layout and hit rectangles only (long lists paint just the rows in view, and load only their icons).
    if r.bottom <= s.clip.0 || r.top >= s.clip.1 {
        let mut bx = bx0;
        for ((id, _, enabled), bw) in buttons.iter().zip(widths) {
            s.items.push(Item {
                hit: Hit::Button(*id),
                rect: rect(bx, by, bx + bw, by + bh),
                enabled: *enabled,
            });
            bx += bw + gap;
        }
        return row_bottom(s, r.bottom, next_same);
    }
    if !bare {
        p.g.fill_corners(tuple(&r), row_corners(s, prev_same, next_same), t.s.surface_container);
        if t.hc {
            p.g.stroke_round(tuple(&r), s.sc(tk::ROW_INNER), t.s.outline_variant, 1.0);
        }
    }
    let c = if muted { t.s.on_surface_variant } else { t.s.on_surface };
    let ty = if stacked { y + pad_y } else { y + (rh - text_h) / 2 };
    let tx = x + px + lead_w;
    match lead {
        Some((title, icon)) => {
            let side = s.sc(tk::ENTRY_ICON);
            let iy = ty + (text_h - side) / 2;
            let ir = rect(x + px, iy, x + px + side, iy + side);
            p.app_icon(s, icon, title, ir, muted);
            let one = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
            draw_text(p.hdc, tf, c, title, rect(tx, ty, tx + tw, ty + title_h), one);
            let dy = ty + title_h;
            draw_text(
                p.hdc,
                f,
                t.s.on_surface_variant,
                text,
                rect(tx, dy, tx + tw, dy + line),
                one,
            );
        }
        None => draw_text(p.hdc, f, c, text, rect(tx, ty, tx + tw, ty + text_h), DT_WORDBREAK),
    }
    let mut bx = bx0;
    for ((id, label, enabled), bw) in buttons.iter().zip(widths) {
        let br = rect(bx, by, bx + bw, by + bh);
        let hit = Hit::Button(*id);
        button(
            s,
            p,
            br,
            hit,
            *enabled,
            t.s.secondary_container,
            t.s.on_secondary_container,
        );
        let on = if *enabled {
            t.s.on_secondary_container
        } else {
            t.disabled(t.s.surface_container)
        };
        draw_text(p.hdc, bf, on, label, br, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        s.items.push(Item {
            hit,
            rect: br,
            enabled: *enabled,
        });
        bx += bw + gap;
    }
    row_bottom(s, r.bottom, next_same)
}

fn step_row(
    s: &mut State,
    p: &P,
    (title, state, detail, pct): (&str, RowState, &str, Option<u8>),
    (x, y, width): (i32, i32, i32),
    (prev_same, next_same): (bool, bool),
) -> i32 {
    let t = s.theme;
    let (icon, filled, ic, mark) = match state {
        RowState::Waiting => (Icon::Schedule, false, t.s.on_surface_variant, "\u{25CB}"),
        RowState::Running => (Icon::PlayArrow, true, t.s.primary, "\u{25B6}"),
        RowState::Ok => (Icon::CheckCircle, true, t.s.ok, "\u{2714}"),
        RowState::Warn => (Icon::Warning, true, t.s.warn, "!"),
        RowState::Failed => (Icon::Error, true, t.s.error, "\u{2716}"),
        RowState::Skipped => (Icon::Remove, false, t.s.on_surface_variant, "\u{2013}"),
    };
    let (px, py) = (s.sc(tk::ROW_PAD_X), s.sc(12));
    let isz = s.sc(tk::BUTTON_ICON);
    let title_w = s.sc(220).min(width / 3);
    let tf = s.fonts.get(Type::LabelLarge);
    let df = s.fonts.get(Type::BodyMedium);
    let tx = x + px + isz + s.sc(12);
    let dx = tx + title_w + s.sc(12);
    let dw = (x + width - px - dx).max(s.sc(60));
    let line = text_height(p.hdc, df, "Ag", dw);
    let th = text_height(p.hdc, df, detail, dw).max(line);
    let running = state == RowState::Running;
    let bar_h = s.sc(tk::PROGRESS_H) + 2 * s.sc(3);
    let rh = (2 * py + th + if running { s.sc(8) + bar_h } else { 0 }).max(s.sc(48));
    let r = rect(x, y, x + width, y + rh);
    if r.bottom <= s.clip.0 || r.top >= s.clip.1 {
        return row_bottom(s, r.bottom, next_same);
    }
    p.g.fill_corners(tuple(&r), row_corners(s, prev_same, next_same), t.s.surface_container);
    if t.hc {
        p.g.stroke_round(tuple(&r), s.sc(tk::ROW_INNER), t.s.outline_variant, 1.0);
    }
    let top = y + py;
    let ir = rect(
        x + px,
        top + (line - isz) / 2,
        x + px + isz,
        top + (line - isz) / 2 + isz,
    );
    if s.icons {
        p.icon(s, icon, filled, 20, ir, ic);
    } else {
        draw_text(p.hdc, tf, ic, mark, ir, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
    }
    draw_text(
        p.hdc,
        tf,
        t.s.on_surface,
        title,
        rect(tx, top, tx + title_w, top + line),
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
    );
    let dc = if matches!(state, RowState::Waiting | RowState::Skipped) {
        t.s.on_surface_variant
    } else {
        t.s.on_surface
    };
    draw_text(p.hdc, df, dc, detail, rect(dx, top, dx + dw, top + th), DT_WORDBREAK);
    if running {
        let cy = top + th + s.sc(8) + bar_h / 2;
        progress(s, p, (tx, x + width - px, cy), pct, title, false);
    }
    row_bottom(s, r.bottom, next_same)
}

/// A measurement row: title + value, detail, flat bar (`Node::Meter`).
fn meter(
    s: &mut State,
    p: &P,
    (title, value, detail, pct): (&str, &str, &str, Option<u8>),
    (x, y, width): (i32, i32, i32),
    (prev_same, next_same): (bool, bool),
) -> i32 {
    let t = s.theme;
    let (px, py) = (s.sc(tk::ROW_PAD_X), s.sc(12));
    let tf = s.fonts.get(Type::LabelLarge);
    let df = s.fonts.get(Type::BodyMedium);
    let inner = (width - 2 * px).max(s.sc(60));
    let line = text_height(p.hdc, tf, "Ag", inner);
    // The value never takes more than half the row (it ends with "…" then), so it can't run into the title.
    let vw = if value.is_empty() {
        0
    } else {
        text_width(p.hdc, tf, value).min(inner / 2)
    };
    let dh = if detail.is_empty() {
        0
    } else {
        text_height(p.hdc, df, detail, inner)
    };
    let bar_h = s.sc(tk::PROGRESS_H) + 2 * s.sc(3);
    let has_bar = pct.is_some();
    let rh = 2 * py + line + if dh > 0 { s.sc(2) + dh } else { 0 } + if has_bar { s.sc(8) + bar_h } else { 0 };
    let r = rect(x, y, x + width, y + rh);
    if r.bottom <= s.clip.0 || r.top >= s.clip.1 {
        return row_bottom(s, r.bottom, next_same);
    }
    p.g.fill_corners(tuple(&r), row_corners(s, prev_same, next_same), t.s.surface_container);
    if t.hc {
        p.g.stroke_round(tuple(&r), s.sc(tk::ROW_INNER), t.s.outline_variant, 1.0);
    }
    let (tx, top) = (x + px, y + py);
    let right = x + width - px;
    let one = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
    let title_r = (right - vw - if vw > 0 { s.sc(12) } else { 0 }).max(tx + s.sc(40));
    draw_text(
        p.hdc,
        tf,
        t.s.on_surface,
        title,
        rect(tx, top, title_r, top + line),
        one,
    );
    if vw > 0 {
        draw_text(
            p.hdc,
            tf,
            t.s.on_surface,
            value,
            rect(right - vw, top, right, top + line),
            DT_SINGLELINE | DT_VCENTER | DT_RIGHT | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
    let mut cy = top + line;
    if dh > 0 {
        cy += s.sc(2);
        draw_text(
            p.hdc,
            df,
            t.s.on_surface_variant,
            detail,
            rect(tx, cy, right, cy + dh),
            DT_WORDBREAK | DT_NOPREFIX,
        );
        cy += dh;
    }
    if has_bar {
        progress(s, p, (tx, right, cy + s.sc(8) + bar_h / 2), pct, title, true);
    }
    row_bottom(s, r.bottom, next_same)
}

/// M3 Expressive linear progress: wavy active part, gap, flat track, stop dot. `None` = indeterminate. `flat`: a
/// meter (no wave, no glide: no animation frames at all).
fn progress(s: &mut State, p: &P, (x0, x1, cy): (i32, i32, i32), pct: Option<u8>, name: &str, flat: bool) {
    let t = s.theme;
    let still = t.reduce_motion || flat;
    if !still {
        s.wants_frames = true;
    }
    let stroke = s.sc(tk::PROGRESS_H).max(2) as f32;
    let gap = s.sc(tk::PROGRESS_GAP) as f32 + stroke;
    let (x0f, x1f, cyf) = (x0 as f32, x1 as f32, cy as f32);
    let len = (x1f - x0f).max(1.0);
    let time = s.clock.elapsed().as_secs_f32();
    let track = |a: f32, b: f32| {
        if b - a > 1.0 {
            p.g.polyline(&[(a, cyf), (b, cyf)], t.s.secondary_container, stroke);
        }
    };
    let amp = if still {
        0.0
    } else {
        tk::WAVE_AMPLITUDE * s.dpi as f32 / 96.0
    };
    let lambda = tk::WAVE_LENGTH * s.dpi as f32 / 96.0;
    let wave = |a: f32, b: f32| {
        if b - a < 1.0 {
            return;
        }
        let step = 2.0f32;
        let mut pts = Vec::with_capacity(((b - a) / step) as usize + 2);
        let mut xx = a;
        while xx < b {
            let ph = (xx - x0f) / lambda * std::f32::consts::TAU - time * std::f32::consts::TAU;
            pts.push((xx, cyf + amp * crate::math::sin_cos(ph as f64).0 as f32));
            xx += step;
        }
        let ph = (b - x0f) / lambda * std::f32::consts::TAU - time * std::f32::consts::TAU;
        pts.push((b, cyf + amp * crate::math::sin_cos(ph as f64).0 as f32));
        p.g.polyline(&pts, t.s.primary, stroke);
    };
    match pct {
        Some(v) => {
            // The fill glides to each new value (Compose ProgressAnimationSpec: spring 1.0 / 50).
            // Keyed by the step (its title), not by position: scrolling must not restart the glide.
            let key = Key::Progress(
                name.bytes()
                    .fold(2_166_136_261u32, |h, b| (h ^ b as u32).wrapping_mul(16_777_619)),
            );
            // Meters update every second: a glide each time kept frames running at the display's refresh rate
            // (~25 % of a core on the dev PC, 2026-12-09), so they jump to the value like Task Manager's.
            let shown = if flat {
                v.min(100) as f32
            } else {
                s.follow(key, v.min(100) as f32, tk::PROGRESS_FILL).clamp(0.0, 100.0)
            };
            let end = x0f + len * shown / 100.0;
            wave(x0f, end.max(x0f + 1.0));
            track(end + gap, x1f);
            // Stop indicator at the end of the track.
            let d = stroke;
            p.g.fill_round(
                (
                    (x1f - d) as i32,
                    (cyf - d / 2.0) as i32,
                    x1f as i32,
                    (cyf + d / 2.0) as i32,
                ),
                (d / 2.0) as i32,
                t.s.primary,
            );
        }
        None => {
            let seg = len * 0.4;
            let (a, b) = if still {
                (x0f, x0f + len / 3.0)
            } else {
                let k = (time / 1.6).fract();
                let start = x0f - seg + (len + seg) * k;
                (start.max(x0f), (start + seg).min(x1f))
            };
            track(x0f, a - gap);
            wave(a, b);
            track(b + gap, x1f);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn text_box(
    s: &mut State,
    p: &P,
    (id, initial, bw, btn): (u32, &str, i32, Option<&(u32, String, bool)>),
    x: i32,
    y: i32,
    width: i32,
) -> i32 {
    let t = s.theme;
    let h = s.sc(tk::BUTTON_H);
    let f = s.fonts.get(Type::LabelLarge);
    let pad = s.sc(tk::BUTTON_PAD);
    // Room for the button on the same row (8 dp gap).
    let btn_w = btn.map_or(0, |(_, l, _)| text_width(p.hdc, f, l) + 2 * pad);
    let w2 = s
        .sc(bw)
        .min(width - if btn_w > 0 { btn_w + s.sc(8) } else { 0 })
        .max(s.sc(80));
    let edit = match s.edits.iter_mut().find(|e| e.0 == id) {
        Some(e) => {
            e.2 = true;
            e.1
        }
        None => {
            let e = create_edit(s.hwnd, id, initial);
            s.edits.push((id, e, true));
            e
        }
    };
    // SAFETY: plain query.
    let has_focus = unsafe { GetFocus() } == edit;
    let r = rect(x, y, x + w2, y + h);
    let radius = s.sc(tk::CORNER_XS);
    p.g.fill_round(tuple(&r), radius, t.s.surface);
    // Focus fades the outline to primary and thickens it (Compose text field indicator animation).
    let k = s
        .follow(Key::Focus(id), if has_focus { 1.0 } else { 0.0 }, tk::EFFECTS_FAST)
        .clamp(0.0, 1.0);
    let oc = blend(t.s.outline, t.s.primary, k);
    let ow = s.sc(1).max(1) as f32 + (s.sc(2).max(2) - s.sc(1).max(1)) as f32 * k;
    p.g.stroke_round(tuple(&r), radius, oc, ow);
    let f = s.fonts.get(Type::BodyLarge);
    let eh = text_height(p.hdc, f, "Ag", w2);
    let (ex, ey, ew) = (x + s.sc(12), y + (h - eh) / 2, w2 - s.sc(24));
    // Inside the visible pane only: the edit is a real child window, not clipped by the pane.
    let inside = ey >= s.clip.0 && ey + eh <= s.clip.1;
    let geo = (f as isize, ex, ey, ew, eh, inside);
    let changed = match s.edit_geo.iter_mut().find(|g| g.0 == edit as isize) {
        Some(g) if g.1 == geo => false,
        Some(g) => {
            g.1 = geo;
            true
        }
        None => {
            s.edit_geo.push((edit as isize, geo));
            true
        }
    };
    // SAFETY: child window owned by this window.
    if changed {
        unsafe {
            if inside {
                SendMessageW(edit, WM_SETFONT, f as usize, 0);
                SetWindowPos(
                    edit,
                    null_mut(),
                    ex,
                    ey,
                    ew,
                    eh,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            } else {
                ShowWindow(edit, SW_HIDE);
            }
        }
    }
    if let Some((bid, label, enabled)) = btn {
        let bx = x + w2 + s.sc(8);
        let r = rect(bx, y, bx + btn_w, y + h);
        let hit = Hit::Button(*bid);
        button(s, p, r, hit, *enabled, t.s.primary, t.s.on_primary);
        let on = if *enabled {
            t.s.on_primary
        } else {
            t.disabled(t.s.surface)
        };
        draw_text(p.hdc, f, on, label, r, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        s.items.push(Item {
            hit,
            rect: r,
            enabled: *enabled,
        });
    }
    y + h + s.sc(12)
}

fn segmented(s: &mut State, p: &P, items: &[(u32, String)], selected: u32, x: i32, y: i32, width: i32) -> i32 {
    let t = s.theme;
    let f = s.fonts.get(Type::LabelLarge);
    let (h, pad, gap) = (s.sc(tk::SEGMENT_H), s.sc(16), s.sc(tk::SEGMENT_GAP));
    let check = if s.icons { s.sc(18 + 8) } else { 0 };
    let n = items.len();
    // Selection (0..1, overshoots on the spatial spring): inner corners morph to the full pill, colors cross-fade, the
    // check mark slides in (Compose ToggleButton + ButtonGroupDefaults.connected*ButtonShapes).
    let sel: Vec<f32> = items
        .iter()
        .map(|(id, _)| {
            let target = if *id == selected { 1.0 } else { 0.0 };
            s.follow(Key::Select(Hit::Button(*id)), target, tk::SPATIAL_FAST)
        })
        .collect();
    let mut widths: Vec<i32> = items
        .iter()
        .zip(&sel)
        .map(|((_, label), k)| {
            text_width(p.hdc, f, label) + 2 * pad + (check as f32 * k.clamp(0.0, 1.0)).round() as i32
        })
        .collect();
    // The pressed button widens by 15 % and its neighbours give the room (ButtonGroupDefaults.ExpandedRatio).
    if let Some(i) = items.iter().position(|(id, _)| press(s, Hit::Button(*id)) > 0.001) {
        let grow = (widths[i] as f32 * 0.15 * press(s, Hit::Button(items[i].0)).clamp(0.0, 1.2)).round() as i32;
        let (l, r) = (i > 0, i + 1 < n);
        let parts = l as i32 + r as i32;
        if parts > 0 && grow > 0 {
            widths[i] += grow;
            if l {
                widths[i - 1] -= grow / parts;
            }
            if r {
                widths[i + 1] -= grow - grow / parts * (parts - 1);
            }
        }
    }
    let mut bx = x;
    for (i, (id, label)) in items.iter().enumerate() {
        let on_sel = *id == selected;
        let k = sel[i];
        let kc = k.clamp(0.0, 1.0);
        let bw = widths[i].min(x + width - bx).max(s.sc(40));
        let r = rect(bx, y, bx + bw, y + h);
        let hit = Hit::Button(*id);
        let full = (h / 2) as f32;
        let inner = s.sc(tk::CORNER_S) as f32 - press(s, hit).clamp(0.0, 1.2) * s.sc(4) as f32;
        let inner = (inner + (full - inner) * k).clamp(0.0, full);
        let l = if i == 0 { full } else { inner };
        let rr = if i + 1 == n { full } else { inner };
        let corners = [l, rr, rr, l];
        let container = blend(t.s.surface_container_highest, t.s.secondary_container, kc);
        let on = blend(t.s.on_surface_variant, t.s.on_secondary_container, kc);
        p.g.fill_corners(tuple(&r), corners, container);
        if t.hc {
            p.g.stroke_round(tuple(&r), s.sc(tk::CORNER_S), on, if on_sel { 2.0 } else { 1.0 });
        }
        let a = amount(s, hit, true);
        if !t.hc && a > 0.001 {
            p.g.fill_corners(tuple(&r), corners, with_alpha(on, a));
        }
        p.ripple_corners(s, hit, r, corners, on);
        // Check + label centred as one group. No ellipsis: while a neighbour is pressed this button is briefly narrower,
        // and "Insta…" flashing in and out looked like a glitch; the label just clips at the edges instead.
        let label_w = text_width(p.hdc, f, label);
        let shown = if check > 0 {
            (check as f32 * kc).round() as i32
        } else {
            0
        };
        let lx = r.left + (bw - label_w - shown) / 2 + shown;
        if shown > 0 && kc > 0.01 {
            // Full-size glyph fading in from the container color (a cut glyph flickered), sliding out from under the
            // label: at `lx - check` it stood left of a deselected button, outside its shape (v1.1.3).
            let cx = (lx - shown).max(r.left);
            p.icon(
                s,
                Icon::Check,
                false,
                20,
                rect(cx, r.top, cx + s.sc(18), r.bottom),
                blend(container, on, kc * kc),
            );
        }
        draw_text(
            p.hdc,
            f,
            on,
            label,
            rect(lx.max(r.left), r.top, (lx + label_w + s.sc(2)).min(r.right), r.bottom),
            DT_SINGLELINE | DT_VCENTER,
        );
        if focused(s, hit) {
            p.ring(s, r, s.sc(tk::CORNER_S));
        }
        s.items.push(Item {
            hit,
            rect: r,
            enabled: true,
        });
        bx = r.right + gap;
    }
    y + h + s.sc(16)
}

/// A button in a row: (id, label, enabled).
type RowButton = (u32, String, bool);

/// "Sort by: <choice> ▾", a small tonal button right-aligned above a list; its menu opens from `window::activate`.
fn sort_button(
    s: &mut State,
    p: &P,
    (id, options, selected, extra): (u32, &[(u32, String)], u32, &[RowButton]),
    x: i32,
    y: i32,
    width: i32,
) -> i32 {
    let t = s.theme;
    let f = s.fonts.get(Type::LabelLarge);
    let Some(chosen) = options.iter().find(|o| o.0 == selected).or(options.first()) else {
        return y;
    };
    let (selected, current) = (chosen.0, chosen.1.as_str());
    let label = format!("Sort by: {current}  \u{25BE}");
    let (h, pad) = (s.sc(tk::SMALL_BUTTON_H), s.sc(tk::SMALL_BUTTON_PAD));
    let w = (text_width(p.hdc, f, &label) + 2 * pad).min(width);
    let r = rect(x + width - w, y, x + width, y + h);
    let hit = Hit::Button(id);
    if r.bottom > s.clip.0 && r.top < s.clip.1 {
        button(s, p, r, hit, true, t.s.secondary_container, t.s.on_secondary_container);
        draw_text(
            p.hdc,
            f,
            t.s.on_secondary_container,
            &label,
            r,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
    }
    s.items.push(Item {
        hit,
        rect: r,
        enabled: true,
    });
    s.sort_menus.push((id, options.to_vec(), selected));
    // Extra buttons to its left, right to left (gap 8 dp).
    let mut right = r.left - s.sc(8);
    for (bid, blabel, enabled) in extra.iter().rev() {
        let bw = text_width(p.hdc, f, blabel) + 2 * pad;
        let br = rect(right - bw, y, right, y + h);
        let bhit = Hit::Button(*bid);
        if br.bottom > s.clip.0 && br.top < s.clip.1 {
            button(
                s,
                p,
                br,
                bhit,
                *enabled,
                t.s.secondary_container,
                t.s.on_secondary_container,
            );
            let on = if *enabled {
                t.s.on_secondary_container
            } else {
                t.disabled(t.s.surface)
            };
            draw_text(p.hdc, f, on, blabel, br, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        }
        s.items.push(Item {
            hit: bhit,
            rect: br,
            enabled: *enabled,
        });
        right = br.left - s.sc(8);
    }
    y + h + s.sc(8)
}

/// Paints a tile grid starting at `y`; returns the y below it.
fn paint_tiles(s: &mut State, p: &P, tiles: &[Tile], x: i32, y: i32, width: i32) -> i32 {
    let t = s.theme;
    let (tw, th, gap, icon) = (
        s.sc(tk::TILE_W),
        s.sc(tk::TILE_H),
        s.sc(tk::TILE_GAP),
        s.sc(tk::TILE_ICON),
    );
    let cols = (((width + gap) / (tw + gap)).max(1)) as usize;
    let mut bottom = y;
    let radius = s.sc(tk::CORNER_L);
    for (i, tile) in tiles.iter().enumerate() {
        let (c, r) = ((i % cols) as i32, (i / cols) as i32);
        let rc = rect(
            x + c * (tw + gap),
            y + r * (th + gap),
            x + c * (tw + gap) + tw,
            y + r * (th + gap) + th,
        );
        bottom = rc.bottom;
        let hit = Hit::Tile(tile.id);
        let hover = s
            .anim
            .value(Key::Hover(hit), if s.hover == Some(hit) { 1.0 } else { 0.0 });
        p.layer(s, rc, radius, t.s.on_surface, amount(s, hit, true));
        p.ripple(s, hit, rc, radius, t.s.on_surface);
        if focused(s, hit) {
            p.ring(s, rc, radius);
        }
        // Icon lifts a little on hover (spring).
        let lift = (hover.clamp(0.0, 1.2) * s.sc(3) as f32).round() as i32;
        let ix = rc.left + (tw - icon) / 2;
        let iy = rc.top + s.sc(10) - lift;
        let plate_r = (icon as f32 * tk::ICON_CORNER_FRAC) as i32;
        let plate = (ix, iy, ix + icon, iy + icon);
        match &tile.image {
            Some(img) => {
                if img.plate {
                    p.g.fill_round(plate, plate_r, t.s.surface_container_highest);
                }
                image::draw(p.g.raw(), img, ix, iy, icon);
            }
            None => {
                p.g.fill_round(plate, plate_r, t.s.surface_container_highest);
                draw_text(
                    p.hdc,
                    s.fonts.letter,
                    t.s.on_surface,
                    &tile.letter,
                    rect(ix, iy, ix + icon, iy + icon),
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                );
            }
        }
        // Two lines at most, ending in an ellipsis (DT_EDITCONTROL hides a partial third line).
        let lt = rc.top + s.sc(10) + icon + s.sc(6);
        let lr = rect(rc.left + s.sc(4), lt, rc.right - s.sc(4), rc.bottom - s.sc(2));
        draw_text(
            p.hdc,
            s.fonts.get(Type::BodySmall),
            t.s.on_surface,
            &tile.label,
            lr,
            DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS,
        );
        s.items.push(Item {
            hit,
            rect: rc,
            enabled: true,
        });
    }
    s.grids.push(Grid {
        ids: tiles.iter().map(|t| t.id).collect(),
        cols,
    });
    bottom + s.sc(16)
}

/// Thin scrollbar at the pane's right edge; fades in while scrolling.
fn scrollbar(s: &mut State, p: &P, pane: RECT) {
    let h = pane.bottom - pane.top;
    if s.content_height <= h {
        s.scrollbar = None;
        return;
    }
    let a = if s.theme.hc {
        1.0
    } else {
        // At rest the thumb is shown until its hide time (a finished fade-in must not fall back to hidden: it
        // blinked on every wheel notch, v1.1.5).
        let rest = if s.scroll_hide_at.is_some() { 1.0 } else { 0.0 };
        s.anim.value(Key::Scrollbar, rest).clamp(0.0, 1.0)
    };
    let m = s.sc(8);
    let track = h - 2 * m;
    let thumb = (track * h / s.content_height.max(1)).max(s.sc(32));
    let max = (s.content_height - h).max(1);
    let ty = pane.top + m + (track - thumb) * crate::window::drawn_scroll(s).clamp(0, max) / max;
    let w = s.sc(tk::SCROLL_W);
    // Grab area for dragging (also while the thumb is faded out: hovering there shows it).
    s.scrollbar = Some((
        pane.right - m / 2 - w,
        pane.top + m,
        pane.right - m / 2,
        pane.top + m + track,
        thumb,
    ));
    if a < 0.01 {
        return;
    }
    // Wider while the thumb is dragged.
    let w = if s.dragging_scrollbar() { w + s.sc(2) } else { w };
    let r = rect(pane.right - m / 2 - w, ty, pane.right - m / 2, ty + thumb);
    p.g.fill_round(tuple(&r), w / 2, with_alpha(s.theme.s.on_surface_variant, 0.7 * a));
}
