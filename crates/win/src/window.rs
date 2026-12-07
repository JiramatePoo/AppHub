//! Finding and talking to other AppHub windows; simple message boxes (install results).

use crate::wide::wz;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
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

/// Sends `text` with `WM_COPYDATA` (id `data_id`) to a window of `class` owned by an elevated process. Windows of
/// non-elevated processes using the same class name are skipped (they could be impostors). True when delivered.
pub fn forward_to_elevated(class: &str, data_id: usize, text: &str) -> bool {
    let c = wz(class);
    let payload: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: iterates top-level windows; COPYDATASTRUCT points to `payload`, alive during the synchronous send.
    unsafe {
        let mut h = FindWindowExW(null_mut(), null_mut(), c.as_ptr(), null());
        while !h.is_null() {
            if crate::process::window_owner(h as isize).1 {
                let cds = COPYDATASTRUCT {
                    dwData: data_id,
                    cbData: (payload.len() * 2) as u32,
                    lpData: payload.as_ptr() as *mut _,
                };
                let mut result = 0usize;
                let sent = SendMessageTimeoutW(
                    h,
                    WM_COPYDATA,
                    0,
                    &cds as *const COPYDATASTRUCT as isize,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    5000,
                    &mut result,
                );
                return sent != 0 && result == 1;
            }
            h = FindWindowExW(null_mut(), h, c.as_ptr(), null());
        }
    }
    false
}

/// Modal message box (system style). Used only where no AppHub window exists yet (install/uninstall results).
pub fn message_box(title: &str, text: &str, error: bool) {
    let (t, m) = (wz(title), wz(text));
    let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    // SAFETY: NUL-terminated strings; no owner window.
    unsafe { MessageBoxW(null_mut(), m.as_ptr(), t.as_ptr(), MB_OK | icon | MB_SETFOREGROUND) };
}
