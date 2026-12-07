//! GDI fonts for the M3 type scale (Segoe UI Variable) and the icon fonts, created per DPI, deleted on drop.
//!
//! Face rule (measured 2026-12-07, `docs/claude/ui-design.md`): `lfWeight` 600 on a plain family ("Segoe UI Variable
//! Text") picks the Bold instance (w700); the weight-named family ("… Text Semibold", names cut at 31 characters) gives
//! the real Semibold. Thai still renders in either (Uniscribe fallback; in Semibold faces Thai falls back to the
//! regular weight). Without Segoe UI Variable (older systems, CI) "Segoe UI" / "Segoe UI Semibold" are used.

use crate::icons;
use crate::tokens::{Face, Type};
use windows_sys::Win32::Graphics::Gdi::*;

pub(crate) struct Fonts {
    roles: [HFONT; Type::ALL.len()],
    /// Letter on a tile plate without an image.
    pub letter: HFONT,
    /// Icon fonts: (outlined, filled) at 24 and 20 dp.
    pub icon24: (HFONT, HFONT),
    pub icon20: (HFONT, HFONT),
}

fn has_variable() -> bool {
    use std::sync::OnceLock;
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| {
        let f = make("Segoe UI Variable Text", -14, 400);
        let mut buf = [0u16; 64];
        // SAFETY: screen DC borrowed and released here; font deleted here.
        let n = unsafe {
            let dc = GetDC(std::ptr::null_mut());
            let old = SelectObject(dc, f);
            let n = GetTextFaceW(dc, buf.len() as i32, buf.as_mut_ptr());
            SelectObject(dc, old);
            ReleaseDC(std::ptr::null_mut(), dc);
            DeleteObject(f);
            n
        };
        let got = String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize]);
        got.eq_ignore_ascii_case("Segoe UI Variable Text")
    })
}

fn face_name(face: Face, semibold: bool) -> &'static str {
    if !has_variable() {
        return if semibold { "Segoe UI Semibold" } else { "Segoe UI" };
    }
    // GDI family names are cut at 31 characters.
    match (face, semibold) {
        (Face::Display, false) => "Segoe UI Variable Display",
        (Face::Display, true) => "Segoe UI Variable Display Semib",
        (Face::Text, false) => "Segoe UI Variable Text",
        (Face::Text, true) => "Segoe UI Variable Text Semibold",
        (Face::Small, false) => "Segoe UI Variable Small",
        (Face::Small, true) => "Segoe UI Variable Small Semibol",
    }
}

fn make(face: &str, height: i32, weight: i32) -> HFONT {
    make_q(face, height, weight, CLEARTYPE_QUALITY)
}

/// Icons use grayscale antialiasing: ClearType's colour fringes show on large glyphs.
fn make_q(face: &str, height: i32, weight: i32, quality: FONT_QUALITY) -> HFONT {
    let name: Vec<u16> = face.encode_utf16().chain(Some(0)).collect();
    // SAFETY: face name NUL-terminated; the caller deletes the font.
    unsafe {
        CreateFontW(
            height,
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
            quality as u32,
            0,
            name.as_ptr(),
        )
    }
}

impl Fonts {
    pub fn new(dpi: u32) -> Fonts {
        let px = |dp: i32| -(dp * dpi as i32 / 96).max(1);
        let role = |t: Type| {
            let (face, size, _, weight) = t.spec();
            let semibold = weight >= 600;
            make(face_name(face, semibold), px(size), if semibold { 400 } else { weight })
        };
        let icon = |size: i32, filled: bool| make_q(icons::family(filled), px(size), 400, ANTIALIASED_QUALITY);
        Fonts {
            roles: Type::ALL.map(role),
            letter: make(face_name(Face::Display, true), px(26), 400),
            icon24: (icon(24, false), icon(24, true)),
            icon20: (icon(20, false), icon(20, true)),
        }
    }

    pub fn get(&self, t: Type) -> HFONT {
        let i = Type::ALL.iter().position(|x| *x == t).unwrap_or(0);
        self.roles[i]
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: fonts created in new and owned here.
        unsafe {
            for f in self.roles {
                DeleteObject(f);
            }
            for f in [self.letter, self.icon24.0, self.icon24.1, self.icon20.0, self.icon20.1] {
                DeleteObject(f);
            }
        }
    }
}
