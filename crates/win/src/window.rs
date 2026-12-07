//! Finding and waking other App Hub windows; simple message boxes (install results).

use crate::wide::wz;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn find(class: &str) -> HWND {
    let c = wz(class);
    // SAFETY: NUL-terminated class name.
    unsafe { FindWindowW(c.as_ptr(), null()) }
}

/// Brings the first window of `class` to the front. False when none exists.
pub fn focus_existing(class: &str) -> bool {
    let h = find(class);
    if h.is_null() {
        return false;
    }
    // SAFETY: window handle may go stale; calls then fail harmlessly.
    unsafe {
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
    }
    true
}

/// Posts `WM_APP + 1` (the widget kit's wake-up) to every top-level window of `class`: the elevated admin helper tells
/// the user window that a result or the run state changed (higher to lower integrity is allowed by UIPI). A window of
/// another program using the class only gets a harmless wake-up; it is never sent any data.
pub fn wake_all(class: &str) {
    let c = wz(class);
    // SAFETY: iterates top-level windows of the class; PostMessageW fails harmlessly on a window that just closed.
    unsafe {
        let mut h = FindWindowExW(null_mut(), null_mut(), c.as_ptr(), null());
        while !h.is_null() {
            PostMessageW(h, WM_APP + 1, 0, 0);
            h = FindWindowExW(null_mut(), h, c.as_ptr(), null());
        }
    }
}
/// Modal message box (system style). Used only where no AppHub window exists yet (install/uninstall results).
pub fn message_box(title: &str, text: &str, error: bool) {
    let (t, m) = (wz(title), wz(text));
    let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    // SAFETY: NUL-terminated strings; no owner window.
    unsafe { MessageBoxW(null_mut(), m.as_ptr(), t.as_ptr(), MB_OK | icon | MB_SETFOREGROUND) };
}
