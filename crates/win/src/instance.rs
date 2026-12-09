//! Single instance per mode, safe against name squatting (ADR 0003).
//!
//! User mode uses a `Local\` mutex: a program running as the same user can always block it, which is unavoidable.
//! Admin and auto modes create their mutex inside a private namespace whose boundary requires the Administrators SID, so
//! a normal-rights program (Administrators is deny-only in its token) cannot create the namespace or the mutex first.

use crate::wide::wz;
use crate::{Result, WinError};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    CreateWellKnownSid, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, WinBuiltinAdministratorsSid,
};
use windows_sys::Win32::System::Threading::{
    AddSIDToBoundaryDescriptor, CreateBoundaryDescriptorW, CreateMutexW, CreatePrivateNamespaceW,
    DeleteBoundaryDescriptor, OpenPrivateNamespaceW,
};

/// Held for the process lifetime; dropping it releases the instance.
#[derive(Debug)]
pub struct Instance {
    mutex: HANDLE,
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: owned handle.
        unsafe { CloseHandle(self.mutex) };
    }
}

/// Outcome of claiming an instance.
#[derive(Debug)]
pub enum Claim {
    /// This process is the first: keep the guard alive.
    First(Instance),
    /// Another instance of the same mode already runs.
    AlreadyRunning,
}

/// User-mode instance (`Local\AppHub.<name>`).
pub fn claim_user(name: &str) -> Result<Claim> {
    let n = wz(&format!("Local\\AppHub.{name}"));
    // SAFETY: NUL-terminated name; default security.
    let h = unsafe { CreateMutexW(null(), 0, n.as_ptr()) };
    finish(h)
}

/// Admin/auto-mode instance inside the admin-bounded private namespace. Fails when the token has no enabled
/// Administrators SID (not elevated), which is intended.
pub fn claim_admin(name: &str) -> Result<Claim> {
    let ns = admin_namespace()?;
    let n = wz(&format!("AppHub\\{name}"));
    // SAFETY: name refers to the private namespace opened above; the namespace handle is intentionally kept open for the
    // process lifetime so the name stays resolvable.
    let h = unsafe { CreateMutexW(null(), 0, n.as_ptr()) };
    let _ = ns;
    finish(h)
}

/// True when an admin-mode instance named `name` currently runs (used by `--install` to avoid stopping an auto-run).
pub fn admin_running(name: &str) -> bool {
    use windows_sys::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    if admin_namespace().is_err() {
        return false;
    }
    let n = wz(&format!("AppHub\\{name}"));
    // SAFETY: NUL-terminated name.
    let h = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, n.as_ptr()) };
    if h.is_null() {
        false
    } else {
        // SAFETY: handle just opened.
        unsafe { CloseHandle(h) };
        true
    }
}

/// An auto-reset event inside the admin-bounded private namespace: elevated App Hub processes signal each other with
/// it (the sensors helper's lease renewal, ADR 0013); normal-rights programs can neither create nor open it.
#[derive(Debug)]
pub struct AdminEvent(HANDLE);

// SAFETY: an event handle may be used from any thread.
unsafe impl Send for AdminEvent {}

impl Drop for AdminEvent {
    fn drop(&mut self) {
        // SAFETY: owned handle.
        unsafe { CloseHandle(self.0) };
    }
}

impl AdminEvent {
    /// Creates or opens `AppHub\<name>`. Fails when not elevated.
    pub fn open(name: &str) -> Result<AdminEvent> {
        use windows_sys::Win32::System::Threading::CreateEventW;
        admin_namespace()?;
        let n = wz(&format!("AppHub\\{name}"));
        // SAFETY: NUL-terminated name in the private namespace (kept open for the process lifetime); auto-reset,
        // not signalled.
        let h = unsafe { CreateEventW(null(), 0, 0, n.as_ptr()) };
        if h.is_null() {
            return Err(WinError::last());
        }
        Ok(AdminEvent(h))
    }

    pub fn set(&self) {
        use windows_sys::Win32::System::Threading::SetEvent;
        // SAFETY: valid event handle.
        unsafe { SetEvent(self.0) };
    }

    /// Waits up to `ms`; true when the event was signalled (and is reset again).
    pub fn wait(&self, ms: u32) -> bool {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        // SAFETY: valid event handle.
        unsafe { WaitForSingleObject(self.0, ms) == WAIT_OBJECT_0 }
    }
}

fn finish(h: HANDLE) -> Result<Claim> {
    if h.is_null() {
        return Err(WinError::last());
    }
    // SAFETY: GetLastError right after CreateMutexW tells whether it existed.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: handle just created/opened.
        unsafe { CloseHandle(h) };
        return Ok(Claim::AlreadyRunning);
    }
    Ok(Claim::First(Instance { mutex: h }))
}

/// Creates or opens the `AppHub` private namespace bounded by BUILTIN\Administrators. The handle is leaked on purpose
/// (closing it would make later lookups by name fail); it lives as long as the process.
fn admin_namespace() -> Result<HANDLE> {
    use std::sync::OnceLock;
    static NS: OnceLock<std::result::Result<usize, u32>> = OnceLock::new();
    let r = NS.get_or_init(|| {
        // SAFETY: all buffers are sized per the API contracts; handles are checked before use.
        unsafe {
            let boundary_name = wz("AppHub");
            let mut boundary = CreateBoundaryDescriptorW(boundary_name.as_ptr(), 0);
            if boundary.is_null() {
                return Err(GetLastError());
            }
            let mut sid = [0u8; 68];
            let mut cb = sid.len() as u32;
            if CreateWellKnownSid(
                WinBuiltinAdministratorsSid,
                null_mut(),
                sid.as_mut_ptr().cast(),
                &mut cb,
            ) == 0
                || AddSIDToBoundaryDescriptor(&mut boundary, sid.as_mut_ptr().cast()) == 0
            {
                let e = GetLastError();
                DeleteBoundaryDescriptor(boundary);
                return Err(e);
            }
            let alias = wz("AppHub");
            // Only SYSTEM and Administrators may use the namespace.
            let sddl = wz("D:P(A;;GA;;;SY)(A;;GA;;;BA)");
            let mut sd: PSECURITY_DESCRIPTOR = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut())
                == 0
            {
                let e = GetLastError();
                DeleteBoundaryDescriptor(boundary);
                return Err(e);
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let mut ns = CreatePrivateNamespaceW(&sa, boundary as _, alias.as_ptr());
            if ns.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                ns = OpenPrivateNamespaceW(boundary as _, alias.as_ptr());
            }
            let e = GetLastError();
            LocalFree(sd);
            DeleteBoundaryDescriptor(boundary);
            if ns.is_null() { Err(e) } else { Ok(ns as usize) }
        }
    });
    match r {
        Ok(h) => Ok(*h as HANDLE),
        Err(e) => Err(WinError(*e)),
    }
}
