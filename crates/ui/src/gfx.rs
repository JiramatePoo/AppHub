//! GDI+ helpers: startup guard and rounded rectangles.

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
        }
        Graphics(g)
    }

    /// Raw GDI+ graphics pointer for crate-internal drawing helpers.
    pub(crate) fn raw(&self) -> *mut GpGraphics {
        self.0
    }

    fn path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
        let mut path: *mut GpPath = null_mut();
        let d = (r * 2.0).min(w).min(h).max(1.0);
        // SAFETY: path created here and returned to the caller, who deletes it.
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut path);
            GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
            GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
            GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(path);
        }
        path
    }

    /// Fills a rounded rectangle with an ARGB color.
    pub(crate) fn fill_round(&self, r: (i32, i32, i32, i32), radius: i32, argb: u32) {
        let p = Self::path(
            r.0 as f32,
            r.1 as f32,
            (r.2 - r.0) as f32,
            (r.3 - r.1) as f32,
            radius as f32,
        );
        // SAFETY: brush and path created and deleted here.
        unsafe {
            let mut brush: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(argb, &mut brush);
            GdipFillPath(self.0, brush as *mut GpBrush, p);
            GdipDeleteBrush(brush as *mut GpBrush);
            GdipDeletePath(p);
        }
    }

    /// Outlines a rounded rectangle (focus ring).
    pub(crate) fn stroke_round(&self, r: (i32, i32, i32, i32), radius: i32, argb: u32, width: f32) {
        let p = Self::path(
            r.0 as f32,
            r.1 as f32,
            (r.2 - r.0) as f32,
            (r.3 - r.1) as f32,
            radius as f32,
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
}

impl Drop for Graphics {
    fn drop(&mut self) {
        // SAFETY: created in from_hdc.
        unsafe { GdipDeleteGraphics(self.0) };
    }
}
