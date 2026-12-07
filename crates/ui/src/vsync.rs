//! Frame pacing at the display's refresh rate: a thread waits for each composition (vblank) and posts one frame
//! message to the window, so animations run at 60, 120, 144 Hz ... whatever the screen does. A plain `SetTimer(16)` is
//! limited to the ~15.6 ms system tick and low-priority WM_TIMER (seen 2026-12-07: visibly choppy on a high-refresh
//! screen).
//!
//! Wait: `DCompositionWaitForCompositorClock` (Windows 11; loaded at runtime from System32 only, never linked, so the
//! exe still starts where it is missing), else `DwmFlush`. Both return at once when the monitor sleeps, the window is
//! hidden or nothing is composed: every wait then sleeps at least one refresh period, so the thread never spins.
//! Chromium and Zed's GPUI pace frames the same way.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HANDLE, HWND};
use windows_sys::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

/// `DCompositionWaitForCompositorClock(count, handles, timeout_ms) -> WAIT_*`.
type WaitClock = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;

/// Looked up once per frame thread (microseconds; the thread lives only while something moves).
fn compositor_clock() -> Option<WaitClock> {
    let name: Vec<u16> = "dcomp.dll".encode_utf16().chain(Some(0)).collect();
    // SAFETY: System32-only load (no DLL planting from the exe or current folder); the module is never freed; the
    // symbol name is NUL-terminated; the export has the `WaitClock` signature.
    unsafe {
        let m = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if m.is_null() {
            return None;
        }
        GetProcAddress(m, c"DCompositionWaitForCompositorClock".as_ptr().cast())
            .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, WaitClock>(f))
    }
}

/// Refresh period of the display DWM composes for (60 Hz when unknown or implausible).
pub(crate) fn refresh_period() -> Duration {
    // SAFETY: structure sized as required; a null window asks for the desktop's timing (Windows 8.1+).
    let rate = unsafe {
        let mut t: DWM_TIMING_INFO = std::mem::zeroed();
        t.cbSize = size_of::<DWM_TIMING_INFO>() as u32;
        if DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut t) < 0 {
            None
        } else {
            let r = t.rateRefresh; // packed struct: copy the field out
            (r.uiDenominator > 0).then(|| r.uiNumerator as f64 / r.uiDenominator as f64)
        }
    };
    period_from_rate(rate)
}

/// Period for a refresh rate in Hz; implausible rates (DWM has reported nonsense) fall back to 60 Hz.
pub(crate) fn period_from_rate(rate: Option<f64>) -> Duration {
    match rate {
        Some(hz) if hz.is_finite() && (24.0..=1000.0).contains(&hz) => Duration::from_nanos((1e9 / hz) as u64),
        _ => Duration::from_micros(16_667),
    }
}

/// Blocks until the next composition. Returns how long it waited.
fn wait_vblank(clock: Option<WaitClock>, period: Duration) -> Duration {
    let t0 = Instant::now();
    // SAFETY: no handles passed; timeout bounds the wait. DwmFlush has no arguments.
    unsafe {
        match clock {
            Some(wait) => {
                wait(0, std::ptr::null(), 100);
            }
            None => {
                DwmFlush();
            }
        }
    }
    let waited = t0.elapsed();
    // Early return (monitor asleep, window hidden, nothing composed): never spin.
    if waited < Duration::from_millis(1) {
        std::thread::sleep(period);
    }
    t0.elapsed()
}

/// A frame clock for one window. Dropping it (or `stop`) ends the thread at its next tick.
pub(crate) struct FrameClock {
    running: Arc<AtomicBool>,
    /// A frame message is queued and not handled yet: never queue a second one (slow paints drop frames instead of
    /// piling up messages).
    pending: Arc<AtomicBool>,
}

impl FrameClock {
    /// Starts posting `msg` to `hwnd` once per refresh.
    pub fn start(hwnd: HWND, msg: u32) -> FrameClock {
        let running = Arc::new(AtomicBool::new(true));
        let pending = Arc::new(AtomicBool::new(false));
        let (r, p) = (running.clone(), pending.clone());
        let h = hwnd as isize;
        std::thread::spawn(move || {
            let period = refresh_period();
            let clock = compositor_clock();
            while r.load(Ordering::Acquire) {
                wait_vblank(clock, period);
                if !r.load(Ordering::Acquire) {
                    break;
                }
                if !p.swap(true, Ordering::AcqRel) {
                    // SAFETY: PostMessageW validates the handle; a closed window simply fails.
                    if unsafe { PostMessageW(h as HWND, msg, 0, 0) } == 0 {
                        break;
                    }
                }
            }
        });
        FrameClock { running, pending }
    }

    /// The UI thread took the frame message.
    pub fn frame_taken(&self) {
        self.pending.store(false, Ordering::Release);
    }
}

impl Drop for FrameClock {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods() {
        assert_eq!(period_from_rate(Some(144.0)).as_micros(), 6944);
        assert_eq!(period_from_rate(Some(60.0)).as_micros(), 16_666);
        for bad in [None, Some(0.0), Some(f64::NAN), Some(5.0), Some(1e9)] {
            assert_eq!(period_from_rate(bad).as_micros(), 16_667, "{bad:?}");
        }
    }

    #[test]
    fn waiting_never_spins() {
        // Whatever the machine (CI has no real display), ten waits take at least a few milliseconds in total.
        let p = refresh_period();
        let c = compositor_clock();
        let t0 = Instant::now();
        for _ in 0..10 {
            wait_vblank(c, p);
        }
        assert!(t0.elapsed() >= Duration::from_millis(5), "{:?}", t0.elapsed());
    }
}
