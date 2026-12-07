//! GDI+ helpers: startup guard, rounded shapes (one radius per corner), round-capped lines.

use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::HDC;
use windows_sys::Win32::Graphics::GdiPlus::*;

/// GDI+ lifetime guard.
pub(crate) struct GdiPlus(usize);

impl GdiPlus {
    pub(crate) fn start() -> Self {
        let mut token = 0usize;
        // SAFETY: input zeroed with version 1, as documented; shut down in Drop.
        unsafe {
            let mut input: GdiplusStartupInput = std::mem::zeroed();
            input.GdiplusVersion = 1;
            GdiplusStartup(&mut token, &input, null_mut());
        }
        GdiPlus(token)
    }
}

impl Drop for GdiPlus {
    fn drop(&mut self) {
        // SAFETY: token from GdiplusStartup.
        unsafe { GdiplusShutdown(self.0) };
    }
}

/// GDI+ graphics over a DC, antialiased, deleted on drop.
pub(crate) struct Graphics(*mut GpGraphics);

impl Graphics {
    pub(crate) fn from_hdc(hdc: HDC) -> Self {
        let mut g: *mut GpGraphics = null_mut();
        // SAFETY: valid memory DC owned by the caller for the lifetime of this value.
        unsafe {
            GdipCreateFromHDC(hdc, &mut g);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            // Pixel centres at .5: integer rectangles get crisp straight edges (no half-pixel blur at 100-175 %).
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
        }
        Graphics(g)
    }

    /// Raw GDI+ graphics pointer for crate-internal drawing helpers.
    pub(crate) fn raw(&self) -> *mut GpGraphics {
        self.0
    }

    /// Rounded rectangle path; radii per corner (top-left, top-right, bottom-right, bottom-left), each clamped to fit.
    fn path(x: f32, y: f32, w: f32, h: f32, r: [f32; 4]) -> *mut GpPath {
        let mut path: *mut GpPath = null_mut();
        let lim = (w.min(h) / 2.0).max(0.0);
        let d = |v: f32| (v.clamp(0.0, lim) * 2.0).max(0.01);
        // SAFETY: path created here and returned to the caller, who deletes it.
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut path);
            let (tl, tr, br, bl) = (d(r[0]), d(r[1]), d(r[2]), d(r[3]));
            GdipAddPathArc(path, x, y, tl, tl, 180.0, 90.0);
            GdipAddPathArc(path, x + w - tr, y, tr, tr, 270.0, 90.0);
            GdipAddPathArc(path, x + w - br, y + h - br, br, br, 0.0, 90.0);
            GdipAddPathArc(path, x, y + h - bl, bl, bl, 90.0, 90.0);
            GdipClosePathFigure(path);
        }
        path
    }

    fn rect_path(r: (i32, i32, i32, i32), radii: [f32; 4]) -> *mut GpPath {
        Self::path(r.0 as f32, r.1 as f32, (r.2 - r.0) as f32, (r.3 - r.1) as f32, radii)
    }

    /// Fills a rounded rectangle with an ARGB color.
    pub(crate) fn fill_round(&self, r: (i32, i32, i32, i32), radius: i32, argb: u32) {
        let f = radius as f32;
        self.fill_corners(r, [f, f, f, f], argb);
    }

    /// Fills a rectangle with one radius per corner (top-left, top-right, bottom-right, bottom-left).
    pub(crate) fn fill_corners(&self, r: (i32, i32, i32, i32), radii: [f32; 4], argb: u32) {
        if r.2 <= r.0 || r.3 <= r.1 {
            return;
        }
        let p = Self::rect_path(r, radii);
        // SAFETY: brush and path created and deleted here.
        unsafe {
            let mut brush: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(argb, &mut brush);
            GdipFillPath(self.0, brush as *mut GpBrush, p);
            GdipDeleteBrush(brush as *mut GpBrush);
            GdipDeletePath(p);
        }
    }

    /// Outlines a rounded rectangle (focus ring, outlined buttons and fields). The pen is centred on the edge.
    pub(crate) fn stroke_round(&self, r: (i32, i32, i32, i32), radius: i32, argb: u32, width: f32) {
        if r.2 <= r.0 || r.3 <= r.1 {
            return;
        }
        let f = radius as f32;
        let p = Self::path(
            r.0 as f32 + width / 2.0,
            r.1 as f32 + width / 2.0,
            (r.2 - r.0) as f32 - width,
            (r.3 - r.1) as f32 - width,
            [f, f, f, f].map(|v| (v - width / 2.0).max(0.0)),
        );
        // SAFETY: pen and path created and deleted here.
        unsafe {
            let mut pen: *mut GpPen = null_mut();
            GdipCreatePen1(argb, width, UnitPixel, &mut pen);
            GdipDrawPath(self.0, pen, p);
            GdipDeletePen(pen);
            GdipDeletePath(p);
        }
    }

    /// Large rounded panel, fast: GDI fills the rectangle (GDI+ antialiased fills of big areas cost milliseconds per
    /// frame), then each corner is masked with `under` and redrawn as an antialiased quarter circle.
    pub(crate) fn fill_panel(&self, hdc: HDC, r: (i32, i32, i32, i32), radius: i32, argb: u32, under: u32) {
        let rad = radius.min((r.2 - r.0) / 2).min((r.3 - r.1) / 2).max(0);
        fill_rect(hdc, r, argb);
        if rad == 0 {
            return;
        }
        let d = (rad * 2) as f32;
        let corners = [
            ((r.0, r.1), (r.0, r.1), 180.0),
            ((r.2 - rad, r.1), (r.2 - 2 * rad, r.1), 270.0),
            ((r.2 - rad, r.3 - rad), (r.2 - 2 * rad, r.3 - 2 * rad), 0.0),
            ((r.0, r.3 - rad), (r.0, r.3 - 2 * rad), 90.0),
        ];
        // SAFETY: brush created and deleted here.
        unsafe {
            let mut brush: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(argb, &mut brush);
            for (sq, pie, start) in corners {
                fill_rect(hdc, (sq.0, sq.1, sq.0 + rad, sq.1 + rad), under);
                GdipFillPie(
                    self.0,
                    brush as *mut GpBrush,
                    pie.0 as f32,
                    pie.1 as f32,
                    d,
                    d,
                    start,
                    90.0,
                );
            }
            GdipDeleteBrush(brush as *mut GpBrush);
        }
    }

    /// Circle of radius `rad` at (cx, cy), clipped to a rounded rectangle (press ripple).
    pub(crate) fn ripple(&self, clip: (i32, i32, i32, i32), radius: i32, cx: f32, cy: f32, rad: f32, argb: u32) {
        if clip.2 <= clip.0 || clip.3 <= clip.1 || rad.is_nan() || rad <= 0.0 {
            return;
        }
        let f = radius as f32;
        let p = Self::rect_path(clip, [f, f, f, f]);
        // SAFETY: path and brush created and deleted here; the graphics state is restored before returning.
        unsafe {
            let mut state = 0u32;
            GdipSaveGraphics(self.0, &mut state);
            GdipSetClipPath(self.0, p, CombineModeIntersect);
            let mut brush: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(argb, &mut brush);
            GdipFillEllipse(self.0, brush as *mut GpBrush, cx - rad, cy - rad, rad * 2.0, rad * 2.0);
            GdipDeleteBrush(brush as *mut GpBrush);
            GdipRestoreGraphics(self.0, state);
            GdipDeletePath(p);
        }
    }

    /// Fills a rectangle with a translucent color (page fade-in overlay), no antialiasing needed.
    pub(crate) fn fill_rect_alpha(&self, r: (i32, i32, i32, i32), argb: u32) {
        if r.2 <= r.0 || r.3 <= r.1 {
            return;
        }
        // SAFETY: brush created and deleted here.
        unsafe {
            let mut brush: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(argb, &mut brush);
            GdipFillRectangleI(self.0, brush as *mut GpBrush, r.0, r.1, r.2 - r.0, r.3 - r.1);
            GdipDeleteBrush(brush as *mut GpBrush);
        }
    }

    /// Round-capped polyline (wavy progress indicator).
    pub(crate) fn polyline(&self, pts: &[(f32, f32)], argb: u32, width: f32) {
        if pts.len() < 2 {
            return;
        }
        let v: Vec<PointF> = pts.iter().map(|&(x, y)| PointF { X: x, Y: y }).collect();
        // SAFETY: pen created and deleted here; the point buffer outlives the call.
        unsafe {
            let mut pen: *mut GpPen = null_mut();
            GdipCreatePen1(argb, width, UnitPixel, &mut pen);
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            GdipSetPenLineJoin(pen, LineJoinRound);
            GdipDrawLines(self.0, pen, v.as_ptr(), v.len() as i32);
            GdipDeletePen(pen);
        }
    }
}

/// Plain GDI rectangle fill (fast, no antialiasing needed for straight edges).
pub(crate) fn fill_rect(hdc: HDC, r: (i32, i32, i32, i32), argb: u32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect};
    let rc = RECT {
        left: r.0,
        top: r.1,
        right: r.2,
        bottom: r.3,
    };
    // SAFETY: valid DC; brush created and deleted here.
    unsafe {
        let b = CreateSolidBrush(crate::color::colorref(argb));
        FillRect(hdc, &rc, b);
        DeleteObject(b);
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        // SAFETY: created in from_hdc.
        unsafe { GdipDeleteGraphics(self.0) };
    }
}
