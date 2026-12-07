//! Task Scheduler COM API: register from XML, run with a parameter, enable/disable, delete. Tasks live in the root
//! folder (the proven "elevated shortcut" layout; a new folder's default security may hide it from the normal token).

use crate::{Result, WinError};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::BSTR;

/// COM apartment for the current thread; uninitialised on drop when this guard initialised it.
#[derive(Debug)]
pub struct Com(bool);

impl Com {
    /// Initialises a single-threaded apartment (UI thread).
    pub fn init() -> Self {
        // SAFETY: paired with CoUninitialize in Drop when it succeeded (S_OK or S_FALSE).
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Com(hr.is_ok())
    }

    /// Initialises the multithreaded apartment (worker threads: WMI, Windows Update Agent, Core Audio).
    pub fn init_mta() -> Self {
        // SAFETY: paired with CoUninitialize in Drop when it succeeded.
        let hr = unsafe { CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        Com(hr.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balanced with a successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Runs `f` on a short-lived thread in the multithreaded apartment and waits for it. Use it for COM calls made from
/// window callbacks: an STA call can pump messages and re-enter the window procedure while its state is borrowed
/// (seen 2026-12-07: access violation in USER32 when the Home page read the Task Scheduler during a click). Blocking
/// the UI thread on a plain join pumps nothing.
pub fn on_mta<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    std::thread::scope(|s| {
        s.spawn(|| {
            let _com = Com::init_mta();
            f()
        })
        .join()
        .unwrap_or_else(|_| std::process::abort())
    })
}

fn err(e: windows::core::Error) -> WinError {
    WinError(e.code().0 as u32)
}

fn service() -> Result<ITaskService> {
    // SAFETY: COM initialised by the caller (Com guard); empty VARIANTs mean "local machine, current user".
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        let e = VARIANT::default();
        s.Connect(&e, &e, &e, &e).map_err(err)?;
        Ok(s)
    }
}

fn root() -> Result<ITaskFolder> {
    // SAFETY: valid service.
    unsafe { service()?.GetFolder(&BSTR::from("\\")).map_err(err) }
}

/// Creates or updates a task in the root folder from task XML, for `user` with an interactive token (the task runs
/// only while that user is signed in, in their session).
pub fn register(name: &str, xml: &str, user: &str) -> Result<()> {
    // SAFETY: valid folder; BSTR/VARIANT arguments live across the call.
    unsafe {
        root()?
            .RegisterTask(
                &BSTR::from(name),
                &BSTR::from(xml),
                TASK_CREATE_OR_UPDATE.0,
                &VARIANT::from(user),
                &VARIANT::default(),
                TASK_LOGON_INTERACTIVE_TOKEN,
                &VARIANT::default(),
            )
            .map_err(err)?;
    }
    Ok(())
}

/// Deletes a task; a missing task is success.
pub fn delete(name: &str) -> Result<()> {
    // SAFETY: valid folder.
    match unsafe { root()?.DeleteTask(&BSTR::from(name), 0) } {
        Ok(()) => Ok(()),
        Err(e) if e.code().0 as u32 == 0x8007_0002 => Ok(()),
        Err(e) => Err(err(e)),
    }
}

/// Starts a task now; `param` fills `$(Arg0)` in its action arguments.
pub fn run(name: &str, param: &str) -> Result<()> {
    // SAFETY: valid folder and task.
    unsafe {
        let t = root()?.GetTask(&BSTR::from(name)).map_err(err)?;
        t.Run(&VARIANT::from(param)).map_err(err)?;
    }
    Ok(())
}

/// `Some(enabled)` when the task exists.
pub fn enabled(name: &str) -> Option<bool> {
    // SAFETY: valid folder and task.
    unsafe {
        let t = root().ok()?.GetTask(&BSTR::from(name)).ok()?;
        Some(t.Enabled().ok()?.as_bool())
    }
}

/// True when a task runs with highest privileges; `None` when it can't be read.
pub fn runs_highest(name: &str) -> Option<bool> {
    // SAFETY: valid folder and task; interfaces released on drop.
    unsafe {
        let t = root().ok()?.GetTask(&BSTR::from(name)).ok()?;
        let p = t.Definition().ok()?.Principal().ok()?;
        let mut level = TASK_RUNLEVEL_LUA;
        p.RunLevel(&mut level).ok()?;
        Some(level == TASK_RUNLEVEL_HIGHEST)
    }
}

/// Enables or disables an existing task.
pub fn set_enabled(name: &str, on: bool) -> Result<()> {
    // SAFETY: valid folder and task.
    unsafe {
        let t = root()?.GetTask(&BSTR::from(name)).map_err(err)?;
        t.SetEnabled(VARIANT_BOOL::from(on)).map_err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_highest_reads_the_run_level() {
        let _com = Com::init_mta();
        assert_eq!(runs_highest("AppHub no such task 7f3e"), None);
        // On a PC with App Hub installed the admin task always runs elevated (CI has no tasks: None).
        if let Some(h) = runs_highest("AppHub Admin") {
            assert!(h);
        }
    }
}
