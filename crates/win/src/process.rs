//! Processes: elevation relaunch, plain starts, finding and stopping running AppHub copies.

use crate::wide::{from_wide, wz};
use crate::{Result, WinError};
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Quotes one argument for `CommandLineToArgvW`/the Rust runtime parser (MSVC rules).
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in a.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// Starts `exe args` elevated through UAC and waits for it. `Err(1223)` = the user said No.
pub fn run_elevated_and_wait(exe: &Path, args: &[&str]) -> Result<u32> {
    shell_runas(exe, args, true)
}

/// Starts `exe args` elevated through UAC without waiting. `Err(1223)` = the user said No.
pub fn start_elevated(exe: &Path, args: &[&str]) -> Result<()> {
    shell_runas(exe, args, false).map(|_| ())
}

fn shell_runas(exe: &Path, args: &[&str], wait: bool) -> Result<u32> {
    let file = wz(&exe.to_string_lossy());
    let params = wz(&args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" "));
    let verb = wz("runas");
    let mut sei: SHELLEXECUTEINFOW = unsafe_zeroed();
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = params.as_ptr();
    sei.nShow = SW_SHOWNORMAL;
    // SAFETY: struct initialised as documented; strings outlive the call.
    unsafe {
        if ShellExecuteExW(&mut sei) == 0 {
            return Err(WinError::last());
        }
        if sei.hProcess.is_null() {
            return if wait {
                Err(WinError(ERROR_INVALID_HANDLE))
            } else {
                Ok(0)
            };
        }
        if !wait {
            CloseHandle(sei.hProcess);
            return Ok(0);
        }
        WaitForSingleObject(sei.hProcess, INFINITE);
        let mut code = 0u32;
        GetExitCodeProcess(sei.hProcess, &mut code);
        CloseHandle(sei.hProcess);
        Ok(code)
    }
}

/// Opens `file` through the shell (resolves App Execution Aliases such as `wt.exe`, App Paths and PATH) with a raw
/// parameter string and a working directory. No wait. The caller builds and quotes `params`.
pub fn shell_open(file: &str, params: &str, dir: Option<&Path>) -> Result<()> {
    let f = wz(file);
    let p = wz(params);
    let d = dir.map(|d| wz(&d.to_string_lossy()));
    let verb = wz("open");
    let mut sei: SHELLEXECUTEINFOW = unsafe_zeroed();
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = f.as_ptr();
    sei.lpParameters = if params.is_empty() { null() } else { p.as_ptr() };
    sei.lpDirectory = d.as_ref().map_or(null(), |d| d.as_ptr());
    sei.nShow = SW_SHOWNORMAL;
    // SAFETY: strings outlive the call; struct initialised as documented.
    if unsafe { ShellExecuteExW(&mut sei) } == 0 {
        return Err(WinError::last());
    }
    Ok(())
}

/// Starts `exe args` with this process's token (from a non-elevated process: a normal-rights start). No wait.
pub fn spawn(exe: &Path, args: &[&str]) -> Result<()> {
    let mut cmd = quote_arg(&exe.to_string_lossy());
    for a in args {
        cmd.push(' ');
        cmd.push_str(&quote_arg(a));
    }
    let mut cmdw = wz(&cmd);
    let app = wz(&exe.to_string_lossy());
    let mut si: STARTUPINFOW = unsafe_zeroed();
    si.cb = size_of::<STARTUPINFOW>() as u32;
    let mut pi: PROCESS_INFORMATION = unsafe_zeroed();
    // SAFETY: application name given explicitly (no PATH search); command line buffer is mutable as required.
    unsafe {
        if CreateProcessW(
            app.as_ptr(),
            cmdw.as_mut_ptr(),
            null(),
            null(),
            0,
            0,
            null(),
            null(),
            &si,
            &mut pi,
        ) == 0
        {
            return Err(WinError::last());
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(())
}

/// Full image path of a process, if it can be opened for limited query.
pub fn image_path(pid: u32) -> Option<String> {
    // SAFETY: handle closed below; buffer sized by `len`.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        ok.then(|| from_wide(&buf[..len as usize]))
    }
}

/// Parent process id of this process (for an elevated process started through UAC: the process that asked).
pub fn parent_pid() -> Option<u32> {
    // SAFETY: no preconditions.
    let me = unsafe { GetCurrentProcessId() };
    let mut found = None;
    // SAFETY: snapshot handle closed below; entry struct sized.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut e: PROCESSENTRY32W = unsafe_zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e) != 0;
        while more {
            if e.th32ProcessID == me {
                found = Some(e.th32ParentProcessID);
                break;
            }
            more = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    found
}

/// PIDs of running processes whose image is exactly `exe` (case-insensitive), excluding this process and its parent
/// (the non-elevated copy that asked for this elevated one and is waiting for it).
pub fn pids_of(exe: &Path) -> Vec<u32> {
    let want = exe.to_string_lossy().to_lowercase();
    // SAFETY: no preconditions.
    let me = unsafe { GetCurrentProcessId() };
    let parent = parent_pid().unwrap_or(0);
    let mut out = Vec::new();
    // SAFETY: snapshot handle closed below; entry struct sized.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = unsafe_zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e) != 0;
        while more {
            let name = from_wide(&e.szExeFile).to_lowercase();
            if name == "apphub.exe"
                && e.th32ProcessID != me
                && e.th32ProcessID != parent
                && image_path(e.th32ProcessID).is_some_and(|p| p.to_lowercase() == want)
            {
                out.push(e.th32ProcessID);
            }
            more = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

/// Asks windows of the given classes to close, waits up to `wait_ms` for `pids` to exit, then terminates the rest.
/// Returns how many had to be terminated.
pub fn stop(pids: &[u32], classes: &[&str], wait_ms: u32) -> usize {
    for c in classes {
        let cw = wz(c);
        // SAFETY: class name NUL-terminated; FindWindowExW iterates top-level windows.
        unsafe {
            let mut h = FindWindowExW(null_mut(), null_mut(), cw.as_ptr(), null());
            while !h.is_null() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, &mut pid);
                if pids.contains(&pid) {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                }
                h = FindWindowExW(null_mut(), h, cw.as_ptr(), null());
            }
        }
    }
    let mut killed = 0;
    for &pid in pids {
        // SAFETY: handle closed below.
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
            if h.is_null() {
                continue;
            }
            if WaitForSingleObject(h, wait_ms) != WAIT_OBJECT_0 {
                TerminateProcess(h, 1);
                WaitForSingleObject(h, 5000);
                killed += 1;
            }
            CloseHandle(h);
        }
    }
    killed
}

/// Process id owning a window, and whether that process is elevated (used before trusting a found window).
pub fn window_owner(hwnd: isize) -> (u32, bool) {
    let mut pid = 0u32;
    // SAFETY: hwnd is only passed to the system, which validates it; a stale handle makes the calls fail harmlessly.
    unsafe {
        GetWindowThreadProcessId(hwnd as HWND, &mut pid);
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return (pid, false);
        }
        let elevated = crate::token::process_is_elevated(h);
        CloseHandle(h);
        (pid, elevated)
    }
}

fn unsafe_zeroed<T>() -> T {
    // SAFETY: only used for plain-old-data Win32 structs where all-zero is a valid value.
    unsafe { std::mem::zeroed() }
}

#[cfg(test)]
mod tests {
    use super::quote_arg;

    #[test]
    fn quoting_follows_msvc_rules() {
        assert_eq!(quote_arg("simple"), "simple");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(
            quote_arg(r"C:\Program Files\AppHub\AppHub.exe"),
            r#""C:\Program Files\AppHub\AppHub.exe""#
        );
        assert_eq!(quote_arg(r"C:\dir with space\"), r#""C:\dir with space\\""#);
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_arg("โฟลเดอร์ ไทย"), "\"โฟลเดอร์ ไทย\"");
    }
}
