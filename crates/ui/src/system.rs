//! What Windows says about the look: light/dark, accent, high contrast, animations (ADR 0010). Read on start and
//! again after WM_SETTINGCHANGE / WM_DWMCOLORIZATIONCOLORCHANGED / WM_SYSCOLORCHANGE / WM_ACTIVATE.

use crate::color::{self, Argb, Scheme};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetColorizationColor,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_REMOTESESSION, SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SystemParametersInfoW,
};

/// The Windows look settings App Hub follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Look {
    pub dark: bool,
    pub accent: Argb,
    pub high_contrast: bool,
    /// Animations off in Windows, or a Remote Desktop session: values jump to their end.
    pub reduce_motion: bool,
}

/// `AppsUseLightTheme` as a bool only (ADR 0003 amendment): 1 = light, missing = light (Windows default), anything
/// else = dark.
pub(crate) fn dark_from_value(v: Option<u32>) -> bool {
    !matches!(v, None | Some(1))
}

fn reg_dword(subkey: &str, value: &str) -> Option<u32> {
    let k: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    let v: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let mut data = 0u32;
    let mut size = 4u32;
    // SAFETY: strings NUL-terminated; output buffer is a u32 with its size; RRF_RT_REG_DWORD rejects other types.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    (r == 0).then_some(data)
}

impl Look {
    pub fn read() -> Look {
        let dark = dark_from_value(reg_dword(
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "AppsUseLightTheme",
        ));
        let mut c = 0u32;
        let mut opaque = 0i32;
        // SAFETY: plain out-parameters.
        let accent = if unsafe { DwmGetColorizationColor(&mut c, &mut opaque) } >= 0 {
            0xFF00_0000 | (c & 0x00FF_FFFF)
        } else {
            color::DEFAULT_SEED
        };
        let mut hc: HIGHCONTRASTW = unsafe { std::mem::zeroed() };
        hc.cbSize = size_of::<HIGHCONTRASTW>() as u32;
        let mut anim = 1i32;
        // SAFETY: structures sized as the API requires.
        let (high_contrast, animations, remote) = unsafe {
            let h = SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                hc.cbSize,
                (&mut hc as *mut HIGHCONTRASTW).cast(),
                0,
            ) != 0
                && hc.dwFlags & HCF_HIGHCONTRASTON != 0;
            // A failed call means "no preference": keep animations on (Chromium does the same).
            if SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut anim as *mut i32).cast(), 0) == 0 {
                anim = 1;
            }
            (h, anim != 0, GetSystemMetrics(SM_REMOTESESSION) != 0)
        };
        let mut look = Look {
            dark,
            accent,
            high_contrast,
            reduce_motion: !animations || remote,
        };
        test_overrides(&mut look);
        look
    }

    /// Color scheme for this look (system colors in high contrast).
    pub fn scheme(&self) -> Scheme {
        if self.high_contrast {
            high_contrast_scheme()
        } else {
            Scheme::new(self.accent, self.dark)
        }
    }
}

/// Debug builds only: `APPHUB_TEST_LOOK=light|dark|hc`, `APPHUB_TEST_ACCENT=RRGGBB`, `APPHUB_TEST_MOTION=off` for
/// screenshot checks without changing Windows settings. Release builds ignore them.
fn test_overrides(look: &mut Look) {
    if !cfg!(debug_assertions) {
        return;
    }
    match std::env::var("APPHUB_TEST_LOOK").as_deref() {
        Ok("light") => look.dark = false,
        Ok("dark") => look.dark = true,
        Ok("hc") => look.high_contrast = true,
        _ => {}
    }
    if let Ok(a) = std::env::var("APPHUB_TEST_ACCENT")
        && let Ok(v) = u32::from_str_radix(a.trim_start_matches('#'), 16)
    {
        look.accent = 0xFF00_0000 | (v & 0x00FF_FFFF);
    }
    if std::env::var("APPHUB_TEST_MOTION").as_deref() == Ok("off") {
        look.reduce_motion = true;
    }
}

fn sys(i: SYS_COLOR_INDEX) -> Argb {
    // SAFETY: plain query.
    color::from_colorref(unsafe { GetSysColor(i) })
}

/// High contrast: every role maps to a system color so the user's contrast theme wins.
fn high_contrast_scheme() -> Scheme {
    let (win, text, hl, hl_text, btn, btn_text, gray) = (
        sys(COLOR_WINDOW),
        sys(COLOR_WINDOWTEXT),
        sys(COLOR_HIGHLIGHT),
        sys(COLOR_HIGHLIGHTTEXT),
        sys(COLOR_BTNFACE),
        sys(COLOR_BTNTEXT),
        sys(COLOR_GRAYTEXT),
    );
    let dark = color::tone_of(win) < 50.0;
    Scheme {
        dark,
        surface: win,
        surface_container_lowest: win,
        surface_container_low: win,
        surface_container: win,
        surface_container_high: win,
        surface_container_highest: win,
        surface_bright: win,
        on_surface: text,
        on_surface_variant: text,
        outline: text,
        outline_variant: gray,
        inverse_surface: text,
        inverse_on_surface: win,
        primary: hl,
        on_primary: hl_text,
        primary_container: btn,
        on_primary_container: btn_text,
        secondary: hl,
        on_secondary: hl_text,
        secondary_container: btn,
        on_secondary_container: btn_text,
        tertiary: hl,
        tertiary_container: btn,
        on_tertiary_container: btn_text,
        error: text,
        error_container: win,
        on_error_container: text,
        ok: text,
        ok_container: win,
        on_ok_container: text,
        warn: text,
        warn_container: win,
        on_warn_container: text,
    }
}

/// Gray text of the contrast theme (disabled content).
pub(crate) fn gray_text() -> Argb {
    sys(COLOR_GRAYTEXT)
}

/// Title bar to match the page: dark/light frame, caption colored like the surface (defaults in high contrast).
pub(crate) fn apply_caption(hwnd: HWND, scheme: &Scheme, high_contrast: bool) {
    const DEFAULT: u32 = 0xFFFF_FFFF; // DWMWA_COLOR_DEFAULT
    let dark: i32 = scheme.dark as i32;
    let (cap, txt) = if high_contrast {
        (DEFAULT, DEFAULT)
    } else {
        (color::colorref(scheme.surface), color::colorref(scheme.on_surface))
    };
    // SAFETY: valid window; each attribute takes a 4-byte value. Failures (older builds) are harmless.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            4,
        );
        DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR as u32, (&cap as *const u32).cast(), 4);
        DwmSetWindowAttribute(hwnd, DWMWA_TEXT_COLOR as u32, (&txt as *const u32).cast(), 4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_value_is_a_bool_only() {
        assert!(!dark_from_value(None));
        assert!(!dark_from_value(Some(1)));
        assert!(dark_from_value(Some(0)));
        assert!(dark_from_value(Some(2)));
        assert!(dark_from_value(Some(u32::MAX)));
    }
}
