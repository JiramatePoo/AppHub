//! Child processes without `std::process::Command` (its spawn path, environment map and PATH search cost ~23 KB of
//! exe; seen 2026-12-07 with the exe at the 1 MB gate). Executables are always full paths (no PATH search); stdin and
//! stderr go to `NUL`; stdout is an optional pipe. Only the child's own three handles are inherited
//! (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`), so two spawns running at once never leak a pipe end into each other (a leaked
//! write end would keep the other reader from ever seeing end-of-file).

use crate::process::quote_arg;
use crate::wide::wz;
use crate::{Result, WinError};
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::*;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// An owned handle, closed on drop.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: handle owned by this value only.
            unsafe { CloseHandle(self.0) };
        }
    }
}

// SAFETY: kernel handles may be used from any thread.
unsafe impl Send for Owned {}

/// Read end of a child's stdout. `read` returns 0 at end of output (all writers closed).
pub struct Pipe(Owned);

impl std::io::Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: buffer valid for `len` bytes; synchronous handle.
        if unsafe { ReadFile(self.0.0, buf.as_mut_ptr(), len, &mut n, null_mut()) } == 0 {
            // SAFETY: plain query.
            let e = unsafe { GetLastError() };
            return if e == ERROR_BROKEN_PIPE {
                Ok(0)
            } else {
                Err(std::io::Error::from_raw_os_error(e as i32))
            };
        }
        Ok(n as usize)
    }
}

/// A started process.
pub struct Child {
    process: Owned,
    /// Its stdout, when asked for (take it to read on another thread).
    pub stdout: Option<Pipe>,
}

impl Child {
    /// Exit code once it has ended.
    pub fn try_wait(&self) -> Option<u32> {
        self.wait_ms(0)
    }

    /// Waits up to `ms` milliseconds; the exit code once it has ended.
    pub fn wait_ms(&self, ms: u32) -> Option<u32> {
        // SAFETY: process handle owned and open.
        unsafe {
            if WaitForSingleObject(self.process.0, ms) != WAIT_OBJECT_0 {
                return None;
            }
            let mut code = 0u32;
            (GetExitCodeProcess(self.process.0, &mut code) != 0).then_some(code)
        }
    }

    /// Waits until it ends; its exit code.
    pub fn wait(&self) -> Option<u32> {
        self.wait_ms(INFINITE)
    }

    /// Terminates it (exit code 1) and waits up to 5 s for it to go.
    pub fn kill(&self) {
        // SAFETY: process handle owned and open (PROCESS_ALL_ACCESS from CreateProcessW).
        unsafe {
            TerminateProcess(self.process.0, 1);
            WaitForSingleObject(self.process.0, 5000);
        }
    }
}

fn inheritable() -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    }
}

/// Command line: the quoted program path, then each quoted argument (MSVC rules, see `quote_arg`).
pub fn command_line(exe: &Path, args: &[&str]) -> String {
    let mut cmd = quote_arg(&exe.to_string_lossy());
    for a in args {
        cmd.push(' ');
        cmd.push_str(&quote_arg(a));
    }
    cmd
}

/// Starts `exe args`. `hidden` = no console window (CREATE_NO_WINDOW); `stdout` = capture it in `Child::stdout`.
/// The environment and current folder are this process's own.
pub fn spawn(exe: &Path, args: &[&str], hidden: bool, stdout: bool) -> Result<Child> {
    // Batch files run through cmd.exe, whose parsing MSVC quoting does not protect (CVE-2024-24576 class): refused,
    // as std::process::Command does. An embedded NUL would silently cut the command line.
    let ext = exe
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "bat" || ext == "cmd" {
        return Err(WinError(ERROR_BAD_EXE_FORMAT));
    }
    if exe.to_string_lossy().contains('\0') || args.iter().any(|a| a.contains('\0')) {
        return Err(WinError(ERROR_INVALID_PARAMETER));
    }
    let sa = inheritable();
    let nul_name = wz("NUL");
    // SAFETY: every handle created here is owned by an `Owned` (closed on every path); structures are initialised as
    // documented; the attribute list buffer outlives CreateProcessW and is deleted after it.
    unsafe {
        let nul = Owned(CreateFileW(
            nul_name.as_ptr(),
            FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &sa,
            OPEN_EXISTING,
            0,
            null_mut(),
        ));
        if nul.0 == INVALID_HANDLE_VALUE {
            return Err(WinError::last());
        }
        let (read, write) = if stdout {
            let (mut r, mut w) = (null_mut(), null_mut());
            if CreatePipe(&mut r, &mut w, &sa, 0) == 0 {
                return Err(WinError::last());
            }
            let (r, w) = (Owned(r), Owned(w));
            // Our end stays here.
            if SetHandleInformation(r.0, HANDLE_FLAG_INHERIT, 0) == 0 {
                return Err(WinError::last());
            }
            (Some(r), Some(w))
        } else {
            (None, None)
        };
        let out = write.as_ref().map_or(nul.0, |w| w.0);
        let handles: Vec<HANDLE> = if out == nul.0 { vec![nul.0] } else { vec![nul.0, out] };

        let mut size = 0usize;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        // Pointer-aligned buffer (the list holds pointers).
        let mut attr = vec![0usize; size.max(64).div_ceil(size_of::<usize>())];
        let list = attr.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(list, 1, 0, &mut size) == 0 {
            return Err(WinError::last());
        }
        let ok = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            handles.as_ptr().cast(),
            handles.len() * size_of::<HANDLE>(),
            null_mut(),
            null(),
        ) != 0;
        if !ok {
            let e = WinError::last();
            DeleteProcThreadAttributeList(list);
            return Err(e);
        }
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = nul.0;
        si.StartupInfo.hStdOutput = out;
        si.StartupInfo.hStdError = nul.0;
        si.lpAttributeList = list;
        let app = wz(&exe.to_string_lossy());
        let mut cmd = wz(&command_line(exe, args));
        // Children start in System32, never in App Hub's own working folder (it may be user-writable: DLL search).
        let cwd = wz(&crate::paths::system_dir().to_string_lossy());
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let flags =
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | if hidden { CREATE_NO_WINDOW } else { 0 };
        let started = CreateProcessW(
            app.as_ptr(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            1,
            flags,
            null(),
            cwd.as_ptr(),
            &si.StartupInfo,
            &mut pi,
        ) != 0;
        let e = WinError::last();
        DeleteProcThreadAttributeList(list);
        if !started {
            return Err(e);
        }
        CloseHandle(pi.hThread);
        // The child has its copy of the write end: close ours, so reads end when the child (and anything it handed
        // the pipe to) is gone.
        drop(write);
        Ok(Child {
            process: Owned(pi.hProcess),
            stdout: read.map(Pipe),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn cmd() -> std::path::PathBuf {
        crate::paths::system_dir().join("cmd.exe")
    }

    #[test]
    fn captures_output_and_exit_code() {
        let mut c = spawn(&cmd(), &["/d", "/c", "echo hi& exit 7"], true, true).unwrap();
        let mut s = String::new();
        c.stdout.take().unwrap().read_to_string(&mut s).unwrap();
        assert_eq!(s.trim(), "hi");
        assert_eq!(c.wait(), Some(7));
    }

    #[test]
    fn arguments_with_spaces_and_quotes_arrive_whole() {
        // cmd echoes its raw command-line tail: the quoted argument arrives as one piece.
        let mut c = spawn(&cmd(), &["/d", "/c", "echo", "a b"], true, true).unwrap();
        let mut s = String::new();
        c.stdout.take().unwrap().read_to_string(&mut s).unwrap();
        assert_eq!(s.trim(), "\"a b\"");
        assert_eq!(
            command_line(Path::new(r"C:\x y\t.exe"), &["a\"b", ""]),
            r#""C:\x y\t.exe" "a\"b" """#
        );
    }

    #[test]
    fn batch_files_and_nul_are_refused() {
        assert_eq!(
            spawn(Path::new(r"C:\x\run.BAT"), &[], true, false).err(),
            Some(WinError(ERROR_BAD_EXE_FORMAT))
        );
        assert!(spawn(Path::new(r"C:\x\run.cmd"), &[], true, false).is_err());
        assert_eq!(
            spawn(&cmd(), &["a\0b"], true, false).err(),
            Some(WinError(ERROR_INVALID_PARAMETER))
        );
    }

    #[test]
    fn missing_program_is_an_error_and_kill_works() {
        assert!(spawn(Path::new(r"C:\does\not\exist.exe"), &[], true, false).is_err());
        let ping = crate::paths::system_dir().join("ping.exe");
        let c = spawn(&ping, &["-n", "30", "127.0.0.1"], true, false).unwrap();
        assert_eq!(c.try_wait(), None);
        c.kill();
        assert_eq!(c.try_wait(), Some(1));
    }

    #[test]
    fn parallel_spawns_do_not_hold_each_others_pipes() {
        // A long child started while another short child's pipe exists must not keep that pipe open.
        let ping = crate::paths::system_dir().join("ping.exe");
        let mut short = spawn(&cmd(), &["/d", "/c", "echo done"], true, true).unwrap();
        let long = spawn(&ping, &["-n", "30", "127.0.0.1"], true, true).unwrap();
        let t0 = std::time::Instant::now();
        let mut s = String::new();
        short.stdout.take().unwrap().read_to_string(&mut s).unwrap();
        assert!(t0.elapsed() < std::time::Duration::from_secs(10));
        long.kill();
    }
}
