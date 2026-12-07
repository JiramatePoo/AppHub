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

/// A scheduled task that starts at sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogonTask {
    /// Full path (`\Folder\Name`).
    pub path: String,
    pub name: String,
    pub enabled: bool,
    /// First action's program, when it is an Exec action.
    pub command: String,
}

/// Every task (hidden ones included) with a logon trigger, in all folders.
pub fn logon_tasks() -> Vec<LogonTask> {
    let mut out = Vec::new();
    let Ok(root) = root() else { return out };
    let mut stack = vec![root];
    // SAFETY: valid folder interfaces; collections indexed within Count (1-based for task collections).
    unsafe {
        while let Some(folder) = stack.pop() {
            if let Ok(subs) = folder.GetFolders(0) {
                for i in 1..=subs.Count().unwrap_or(0) {
                    if let Ok(f) = subs.get_Item(&VARIANT::from(i)) {
                        stack.push(f);
                    }
                }
            }
            let Ok(list) = folder.GetTasks(TASK_ENUM_HIDDEN.0) else {
                continue;
            };
            for i in 1..=list.Count().unwrap_or(0) {
                let Ok(t) = list.get_Item(&VARIANT::from(i)) else {
                    continue;
                };
                let Ok(def) = t.Definition() else { continue };
                let logon = def.Triggers().ok().is_some_and(|tr| {
                    let mut n = 0i32;
                    let _ = tr.Count(&mut n);
                    (1..=n).any(|j| {
                        tr.get_Item(j).is_ok_and(|x| {
                            let mut ty = TASK_TRIGGER_TYPE2(0);
                            x.Type(&mut ty).is_ok() && ty == TASK_TRIGGER_LOGON
                        })
                    })
                });
                if !logon {
                    continue;
                }
                let mut path = BSTR::new();
                let command = def
                    .Actions()
                    .and_then(|a| a.get_Item(1))
                    .and_then(|a| windows::core::Interface::cast::<IExecAction>(&a))
                    .and_then(|e| e.Path(&mut path))
                    .map(|_| String::from_utf16_lossy(&path))
                    .unwrap_or_default();
                out.push(LogonTask {
                    path: t.Path().map(|b| String::from_utf16_lossy(&b)).unwrap_or_default(),
                    name: t.Name().map(|b| String::from_utf16_lossy(&b)).unwrap_or_default(),
                    enabled: t.Enabled().map(|b| b.as_bool()).unwrap_or(false),
                    command,
                });
            }
        }
    }
    out
}

/// `Some(enabled)` when the task exists.
pub fn enabled(name: &str) -> Option<bool> {
    // SAFETY: valid folder and task.
    unsafe {
        let t = root().ok()?.GetTask(&BSTR::from(name)).ok()?;
        Some(t.Enabled().ok()?.as_bool())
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
