//! Tile images: decoded off the UI thread into plain premultiplied BGRA pixels (`TileImage`), drawn by the window with
//! GDI+ high-quality scaling. Sources: image files (PNG/JPG/BMP/GIF via GDI+) and exe icons (256 px).
//!
//! Composition follows the old picker: an opaque square source covers the whole rounded tile (centre crop); a source
//! with transparent corners sits inset on a plain plate so its own shape is never cut off.

use crate::tokens::ICON_CORNER_FRAC;
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::GdiPlus::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO, PrivateExtractIconsW};

/// Side of the composed tile image in pixels (sharp up to ~200 % scaling of a 60 px icon).
pub const TILE_PX: i32 = 128;

/// A composed tile image: `TILE_PX`² premultiplied BGRA pixels (GDI+ `PixelFormat32bppPARGB`). Plain data, `Send`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileImage {
    pub size: i32,
    pub pixels: Vec<u32>,
    /// Transparent-cornered icon: the window draws a plate in the theme color behind it (never baked in, so a theme
    /// change needs no re-compose).
    pub plate: bool,
}

/// Straight-alpha ARGB source pixels.
struct Source {
    w: i32,
    h: i32,
    argb: Vec<u32>,
}

/// Starts GDI+ for the rest of the process (for tools and tests that decode without a window; `run` does it itself).
pub fn start_gdiplus() {
    std::mem::forget(crate::gfx::GdiPlus::start());
}

/// GDI+ must be started in the process (the UI's `run` does it) before calling the loaders. They are safe to call from
/// a worker thread: every GDI+ object is created and destroyed inside the call.
pub fn tile_from_file(path: &std::path::Path) -> Option<TileImage> {
    compose(&source_from_file(path)?)
}

/// Tile from the large icon of an exe.
pub fn tile_from_exe(path: &std::path::Path) -> Option<TileImage> {
    compose(&source_from_exe(path, 0, 256)?)
}

/// List-row icon: icon `index` of `file` (exe, dll or ico) fitted into `size`² pixels, kept as drawn (no plate).
pub(crate) fn small_icon(file: &str, index: i32, size: i32) -> Option<TileImage> {
    fit(&source_from_exe(std::path::Path::new(file), index, size)?, size)
}

fn source_from_file(path: &std::path::Path) -> Option<Source> {
    let w: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: GDI+ objects created and disposed here; the file lock ends when the bitmap is disposed (right after the
    // pixels are copied), so the image is never left locked for Unity.
    unsafe {
        let mut bmp: *mut GpBitmap = null_mut();
        if GdipCreateBitmapFromFile(w.as_ptr(), &mut bmp) != Ok || bmp.is_null() {
            return None;
        }
        let out = read_argb(bmp);
        GdipDisposeImage(bmp as *mut GpImage);
        out
    }
}

/// Copies a GDI+ bitmap into straight ARGB (bounded to 4096² to avoid absurd allocations).
unsafe fn read_argb(bmp: *mut GpBitmap) -> Option<Source> {
    // SAFETY: valid bitmap from the caller; LockBits/UnlockBits paired.
    unsafe {
        let (mut w, mut h) = (0u32, 0u32);
        GdipGetImageWidth(bmp as *mut GpImage, &mut w);
        GdipGetImageHeight(bmp as *mut GpImage, &mut h);
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return None;
        }
        let rect = Rect {
            X: 0,
            Y: 0,
            Width: w as i32,
            Height: h as i32,
        };
        let mut data: BitmapData = std::mem::zeroed();
        if GdipBitmapLockBits(bmp, &rect, ImageLockModeRead as u32, PIXEL_FORMAT_32BPP_ARGB, &mut data) != Ok {
            return None;
        }
        let mut argb = Vec::with_capacity((w * h) as usize);
        for y in 0..h as isize {
            let row = (data.Scan0 as *const u8).offset(y * data.Stride as isize) as *const u32;
            argb.extend_from_slice(std::slice::from_raw_parts(row, w as usize));
        }
        GdipBitmapUnlockBits(bmp, &mut data);
        Some(Source {
            w: w as i32,
            h: h as i32,
            argb,
        })
    }
}

const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;
const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000E_200B;

fn source_from_exe(path: &std::path::Path, index: i32, px: i32) -> Option<Source> {
    let w: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: icon handle destroyed below; icon bitmaps deleted; DIB read with a matching BITMAPINFO.
    unsafe {
        let mut icon: HICON = null_mut();
        let mut id = 0u32;
        let n = PrivateExtractIconsW(w.as_ptr(), index, px, px, &mut icon, &mut id, 1, 0);
        if n == 0 || n == u32::MAX || icon.is_null() {
            return None;
        }
        let mut info: ICONINFO = std::mem::zeroed();
        let ok = GetIconInfo(icon, &mut info) != 0;
        let mut out = None;
        if ok && !info.hbmColor.is_null() {
            let mut bm: BITMAP = std::mem::zeroed();
            GetObjectW(
                info.hbmColor,
                size_of::<BITMAP>() as i32,
                (&mut bm as *mut BITMAP).cast(),
            );
            let (bw, bh) = (bm.bmWidth, bm.bmHeight);
            if bw > 0 && bh > 0 && bw <= 1024 && bh <= 1024 {
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                bi.bmiHeader.biWidth = bw;
                bi.bmiHeader.biHeight = -bh;
                bi.bmiHeader.biPlanes = 1;
                bi.bmiHeader.biBitCount = 32;
                bi.bmiHeader.biCompression = BI_RGB;
                let mut px = vec![0u32; (bw * bh) as usize];
                let dc = GetDC(null_mut());
                let lines = GetDIBits(
                    dc,
                    info.hbmColor,
                    0,
                    bh as u32,
                    px.as_mut_ptr().cast(),
                    &mut bi,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(null_mut(), dc);
                if lines == bh {
                    // Old-style icons have no alpha channel: their AND mask says what is transparent (white = see
                    // through). Without it they showed on a black square.
                    if px.iter().all(|p| p >> 24 == 0) {
                        let mut mask = vec![0u32; (bw * bh) as usize];
                        let mut mi = bi;
                        mi.bmiHeader.biHeight = -bh;
                        let dc = GetDC(null_mut());
                        let ml = if info.hbmMask.is_null() {
                            0
                        } else {
                            GetDIBits(
                                dc,
                                info.hbmMask,
                                0,
                                bh as u32,
                                mask.as_mut_ptr().cast(),
                                &mut mi,
                                DIB_RGB_COLORS,
                            )
                        };
                        ReleaseDC(null_mut(), dc);
                        let use_mask = ml == bh;
                        for (p, m) in px.iter_mut().zip(&mask) {
                            let clear = use_mask && (m & 0x00FF_FFFF) != 0;
                            *p = if clear { 0 } else { *p | 0xFF00_0000 };
                        }
                    }
                    out = Some(Source { w: bw, h: bh, argb: px });
                }
            }
        }
        if ok {
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask);
            }
        }
        DestroyIcon(icon);
        out
    }
}

/// Opaque when all four corner probes (3 % in) have alpha >= 250 (same test as the old picker).
fn is_opaque(s: &Source) -> bool {
    let m = (s.w as f32 * 0.03).max(1.0) as i32;
    let probe = |x: i32, y: i32| (s.argb[(y * s.w + x) as usize] >> 24) >= 250;
    probe(m, m) && probe(s.w - 1 - m, m) && probe(m, s.h - 1 - m) && probe(s.w - 1 - m, s.h - 1 - m)
}

fn compose(s: &Source) -> Option<TileImage> {
    let size = TILE_PX;
    let mut out = vec![0u32; (size * size) as usize];
    let plate = !is_opaque(s);
    // SAFETY: both GDI+ bitmaps wrap Vec buffers that outlive them; all objects disposed before returning.
    unsafe {
        let mut src_bmp: *mut GpBitmap = null_mut();
        GdipCreateBitmapFromScan0(
            s.w,
            s.h,
            s.w * 4,
            PIXEL_FORMAT_32BPP_ARGB,
            s.argb.as_ptr() as *mut u8,
            &mut src_bmp,
        );
        let mut dst: *mut GpBitmap = null_mut();
        GdipCreateBitmapFromScan0(
            size,
            size,
            size * 4,
            PIXEL_FORMAT_32BPP_PARGB,
            out.as_mut_ptr().cast(),
            &mut dst,
        );
        if src_bmp.is_null() || dst.is_null() {
            if !src_bmp.is_null() {
                GdipDisposeImage(src_bmp as *mut GpImage);
            }
            if !dst.is_null() {
                GdipDisposeImage(dst as *mut GpImage);
            }
            return None;
        }
        let mut g: *mut GpGraphics = null_mut();
        GdipGetImageGraphicsContext(dst as *mut GpImage, &mut g);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
        GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
        let r = size as f32 * ICON_CORNER_FRAC;
        let path = round_path(0.0, 0.0, size as f32, size as f32, r);
        if !plate {
            // Cover: centre square of the source, scaled, clipped to the rounded shape (anti-aliased via a texture fill).
            let side = s.w.min(s.h);
            let mut scaled_px = vec![0u32; (size * size) as usize];
            let mut scaled: *mut GpBitmap = null_mut();
            GdipCreateBitmapFromScan0(
                size,
                size,
                size * 4,
                PIXEL_FORMAT_32BPP_PARGB,
                scaled_px.as_mut_ptr().cast(),
                &mut scaled,
            );
            let mut sg: *mut GpGraphics = null_mut();
            GdipGetImageGraphicsContext(scaled as *mut GpImage, &mut sg);
            GdipSetInterpolationMode(sg, InterpolationModeHighQualityBicubic);
            GdipSetPixelOffsetMode(sg, PixelOffsetModeHighQuality);
            GdipDrawImageRectRectI(
                sg,
                src_bmp as *mut GpImage,
                0,
                0,
                size,
                size,
                (s.w - side) / 2,
                (s.h - side) / 2,
                side,
                side,
                UnitPixel,
                null_mut(),
                0,
                null_mut(),
            );
            GdipDeleteGraphics(sg);
            let mut tex: *mut GpTexture = null_mut();
            GdipCreateTexture(scaled as *mut GpImage, WrapModeTile, &mut tex);
            GdipFillPath(g, tex as *mut GpBrush, path);
            GdipDeleteBrush(tex as *mut GpBrush);
            GdipDisposeImage(scaled as *mut GpImage);
            drop(scaled_px);
        } else {
            let inset = (size as f32 * 0.16) as i32;
            let bx = size - 2 * inset;
            let k = (bx as f32 / s.w as f32).min(bx as f32 / s.h as f32);
            let (w, h) = ((s.w as f32 * k) as i32, (s.h as f32 * k) as i32);
            GdipDrawImageRectI(
                g,
                src_bmp as *mut GpImage,
                inset + (bx - w) / 2,
                inset + (bx - h) / 2,
                w,
                h,
            );
        }
        GdipDeletePath(path);
        GdipDeleteGraphics(g);
        GdipDisposeImage(dst as *mut GpImage);
        GdipDisposeImage(src_bmp as *mut GpImage);
    }
    Some(TileImage {
        size,
        pixels: out,
        plate,
    })
}

/// Scales a source to fit `size`² (aspect kept, centred, transparent around).
fn fit(s: &Source, size: i32) -> Option<TileImage> {
    let mut out = vec![0u32; (size * size) as usize];
    // SAFETY: both GDI+ bitmaps wrap Vec buffers that outlive them; all objects disposed before returning.
    unsafe {
        let mut src_bmp: *mut GpBitmap = null_mut();
        GdipCreateBitmapFromScan0(
            s.w,
            s.h,
            s.w * 4,
            PIXEL_FORMAT_32BPP_ARGB,
            s.argb.as_ptr() as *mut u8,
            &mut src_bmp,
        );
        let mut dst: *mut GpBitmap = null_mut();
        GdipCreateBitmapFromScan0(
            size,
            size,
            size * 4,
            PIXEL_FORMAT_32BPP_PARGB,
            out.as_mut_ptr().cast(),
            &mut dst,
        );
        let mut ok = false;
        if !src_bmp.is_null() && !dst.is_null() {
            let mut g: *mut GpGraphics = null_mut();
            GdipGetImageGraphicsContext(dst as *mut GpImage, &mut g);
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
            let k = (size as f32 / s.w as f32).min(size as f32 / s.h as f32);
            let (w, h) = (((s.w as f32 * k) as i32).max(1), ((s.h as f32 * k) as i32).max(1));
            GdipDrawImageRectI(g, src_bmp as *mut GpImage, (size - w) / 2, (size - h) / 2, w, h);
            GdipDeleteGraphics(g);
            ok = true;
        }
        if !dst.is_null() {
            GdipDisposeImage(dst as *mut GpImage);
        }
        if !src_bmp.is_null() {
            GdipDisposeImage(src_bmp as *mut GpImage);
        }
        if !ok {
            return None;
        }
    }
    Some(TileImage {
        size,
        pixels: out,
        plate: false,
    })
}

pub(crate) fn round_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
    let mut path: *mut GpPath = null_mut();
    let d = (r * 2.0).min(w).min(h).max(1.0);
    // SAFETY: path returned to the caller, who deletes it.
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

/// Draws a composed tile image scaled into a square at (x, y) of side `side`.
pub(crate) fn draw(g: *mut GpGraphics, img: &TileImage, x: i32, y: i32, side: i32) {
    // SAFETY: bitmap wraps the image's pixels only for the duration of the draw.
    unsafe {
        let mut bmp: *mut GpBitmap = null_mut();
        GdipCreateBitmapFromScan0(
            img.size,
            img.size,
            img.size * 4,
            PIXEL_FORMAT_32BPP_PARGB,
            img.pixels.as_ptr() as *mut u8,
            &mut bmp,
        );
        if bmp.is_null() {
            return;
        }
        GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
        GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
        GdipDrawImageRectI(g, bmp as *mut GpImage, x, y, side, side);
        GdipDisposeImage(bmp as *mut GpImage);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(w: i32, h: i32, f: impl Fn(i32, i32) -> u32) -> Source {
        let mut argb = Vec::new();
        for y in 0..h {
            for x in 0..w {
                argb.push(f(x, y));
            }
        }
        Source { w, h, argb }
    }

    #[test]
    fn small_icons_from_system_files() {
        start_gdiplus();
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let img = small_icon(&format!("{sys}\\notepad.exe"), 0, 48).expect("notepad icon");
        assert_eq!((img.size, img.pixels.len()), (48, 48 * 48));
        assert!(img.pixels.iter().any(|p| p >> 24 != 0), "some visible pixels");
        // shell32 icon by index; a missing file gives nothing.
        assert!(small_icon(&format!("{sys}\\System32\\shell32.dll"), 3, 48).is_some());
        assert!(small_icon(r"C:\does\not\exist.exe", 0, 48).is_none());
        // Old-style icon without alpha: its mask's transparent area must stay transparent (was a black square).
        if let Some(old) = small_icon(&format!("{sys}\\System32\\moricons.dll"), 0, 48) {
            let clear = old.pixels.iter().filter(|p| *p >> 24 == 0).count();
            assert!(clear > 100, "{clear} transparent pixels");
        }
    }

    #[test]
    fn opaque_detection_uses_corners() {
        assert!(is_opaque(&src(64, 64, |_, _| 0xFF11_2233)));
        // Transparent corner (rounded exe icon).
        assert!(!is_opaque(&src(64, 64, |x, y| if x < 4 && y < 4 {
            0
        } else {
            0xFF11_2233
        })));
        // Tiny image: margin clamps to 1.
        assert!(is_opaque(&src(3, 3, |_, _| 0xFFFF_FFFF)));
    }
}
