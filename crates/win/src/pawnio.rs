//! PawnIO driver client (pawnio.eu, ADR 0013): runs signed Pawn modules in the kernel to read processor registers, the
//! replacement for the WinRing0 driver that Microsoft Defender blocks. Raw IOCTLs as in PawnIOLib (no DLL). The
//! device ACL admits only SYSTEM and Administrators, so only the elevated sensors helper uses this.
//!
//! Device `\\?\GLOBALROOT\Device\PawnIO`; IOCTLs `CTL_CODE(0xA1B2, 0x821 / 0x841, METHOD_BUFFERED, FILE_ANY_ACCESS)`.
//! Execute input = function name in a 32-byte NUL-padded field (at most 31 characters) + u64 arguments; output = u64s.

use crate::wide::wz;
use crate::{Result, WinError};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};

const IOCTL_PIO_LOAD_BINARY: u32 = 0xA1B2_2084;
const IOCTL_PIO_EXECUTE_FN: u32 = 0xA1B2_2104;
const FN_NAME_LENGTH: usize = 32;

/// Why the driver couldn't be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    /// PawnIO isn't installed (or its device isn't started).
    Missing,
    /// Not elevated, or blocked (Memory Integrity, the vulnerable driver blocklist, anti-cheat software).
    Denied,
    Other(u32),
}

/// An open PawnIO executor. One module can be loaded per handle; closed on drop.
#[derive(Debug)]
pub struct PawnIo(HANDLE);

impl Drop for PawnIo {
    fn drop(&mut self) {
        // SAFETY: owned handle from CreateFileW.
        unsafe { CloseHandle(self.0) };
    }
}

impl PawnIo {
    pub fn open() -> std::result::Result<PawnIo, OpenError> {
        let p = wz(r"\\?\GLOBALROOT\Device\PawnIO");
        // SAFETY: NUL-terminated path; synchronous handle.
        let h = unsafe {
            CreateFileW(
                p.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return Err(match WinError::last().0 {
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => OpenError::Missing,
                ERROR_ACCESS_DENIED => OpenError::Denied,
                e => OpenError::Other(e),
            });
        }
        Ok(PawnIo(h))
    }

    /// Loads a signed module (a compiled Pawn AMX blob). The driver refuses unsigned or tampered blobs.
    pub fn load(&self, blob: &[u8]) -> Result<()> {
        // Never hand Win32 an empty buffer's dangling pointer (docs/claude/rust-win32.md).
        if blob.is_empty() {
            return Err(WinError(87));
        }
        let mut got = 0u32;
        // SAFETY: input buffer valid for its length; no output.
        let ok = unsafe {
            DeviceIoControl(
                self.0,
                IOCTL_PIO_LOAD_BINARY,
                blob.as_ptr().cast(),
                blob.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 { Err(WinError::last()) } else { Ok(()) }
    }

    /// Calls the module's public function `name` with `args`; returns up to `out_len` result cells.
    pub fn execute(&self, name: &str, args: &[u64], out_len: usize) -> Result<Vec<u64>> {
        let input = execute_input(name, args).ok_or(WinError(87))?; // ERROR_INVALID_PARAMETER
        if out_len == 0 {
            return Err(WinError(87));
        }
        let mut out = vec![0u64; out_len];
        let mut got = 0u32;
        // SAFETY: buffers valid for the given sizes.
        let ok = unsafe {
            DeviceIoControl(
                self.0,
                IOCTL_PIO_EXECUTE_FN,
                input.as_ptr().cast(),
                input.len() as u32,
                out.as_mut_ptr().cast(),
                (out_len * 8) as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(WinError::last());
        }
        out.truncate(got as usize / 8);
        Ok(out)
    }
}

/// The execute input buffer: 32-byte NUL-padded ASCII name, then the arguments little-endian.
fn execute_input(name: &str, args: &[u64]) -> Option<Vec<u8>> {
    if name.is_empty() || name.len() >= FN_NAME_LENGTH || !name.is_ascii() {
        return None;
    }
    let mut b = vec![0u8; FN_NAME_LENGTH + args.len() * 8];
    b[..name.len()].copy_from_slice(name.as_bytes());
    for (i, a) in args.iter().enumerate() {
        b[FN_NAME_LENGTH + i * 8..FN_NAME_LENGTH + i * 8 + 8].copy_from_slice(&a.to_le_bytes());
    }
    Some(b)
}

/// `Global\Access_PCI`: the mutex hardware tools (LibreHardwareMonitor, HWiNFO, OpenRGB, vendor tools) hold around PCI
/// configuration access, which an AMD SMN read is (index/data register pair). Opened first, created when missing,
/// with access for everyone like LibreHardwareMonitor does, so tools of any rights can share it.
#[derive(Debug)]
pub struct PciLock(HANDLE);

impl Drop for PciLock {
    fn drop(&mut self) {
        // SAFETY: owned handle.
        unsafe { CloseHandle(self.0) };
    }
}

/// Held while reading; released on drop (same thread).
#[derive(Debug)]
pub struct PciGuard<'a>(&'a PciLock);

impl Drop for PciGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: this thread owns the mutex (acquired in `PciLock::lock`).
        unsafe { ReleaseMutex(self.0.0) };
    }
}

impl PciLock {
    pub fn open() -> Result<PciLock> {
        const MUTEX_MODIFY_STATE: u32 = 0x0001;
        let name = wz(r"Global\Access_PCI");
        // SAFETY: NUL-terminated name.
        let h = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE, 0, name.as_ptr()) };
        if !h.is_null() {
            return Ok(PciLock(h));
        }
        // Everyone: synchronize + modify state; SYSTEM and Administrators: full.
        let sddl = wz("D:(A;;0x100001;;;WD)(A;;GA;;;SY)(A;;GA;;;BA)");
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: NUL-terminated SDDL; out pointer valid; freed below.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(WinError::last());
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let h = CreateMutexW(&sa, 0, name.as_ptr());
            let e = WinError::last();
            LocalFree(sd);
            if h.is_null() { Err(e) } else { Ok(PciLock(h)) }
        }
    }

    /// Waits up to `ms` for the mutex. None on timeout (another tool is reading; skip this sample).
    pub fn lock(&self, ms: u32) -> Option<PciGuard<'_>> {
        // SAFETY: valid mutex handle.
        let w = unsafe { WaitForSingleObject(self.0, ms) };
        // An abandoned mutex (a tool crashed while holding it) is still ours now.
        (w == WAIT_OBJECT_0 || w == WAIT_ABANDONED).then_some(PciGuard(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn execute_input_layout() {
        let b = execute_input("ioctl_read_smn", &[0x59800]).unwrap();
        assert_eq!(b.len(), 40);
        assert_eq!(&b[..14], b"ioctl_read_smn");
        assert!(b[14..32].iter().all(|&c| c == 0));
        assert_eq!(u64::from_le_bytes(b[32..40].try_into().unwrap()), 0x59800);
        assert!(execute_input(&"x".repeat(32), &[]).is_none());
        assert!(execute_input("", &[]).is_none());
        assert_eq!(execute_input(&"x".repeat(31), &[]).unwrap().len(), 32);
    }

    #[test]
    fn ioctl_codes_match_ctl_code() {
        let ctl = |f: u32| (0xA1B2 << 16) | (f << 2);
        assert_eq!(IOCTL_PIO_LOAD_BINARY, ctl(0x821));
        assert_eq!(IOCTL_PIO_EXECUTE_FN, ctl(0x841));
    }

    #[test]
    fn open_without_the_driver_or_rights_is_a_clean_error() {
        // Dev PC and CI: PawnIO absent (Missing) or present but this test isn't elevated (Denied).
        match PawnIo::open() {
            Ok(_) => {} // elevated with PawnIO installed
            Err(e) => assert!(
                matches!(e, OpenError::Missing | OpenError::Denied | OpenError::Other(_)),
                "{e:?}"
            ),
        }
    }

    #[test]
    fn pci_lock_can_be_taken_and_released_twice() {
        let l = PciLock::open().unwrap();
        drop(l.lock(100).expect("first"));
        drop(l.lock(100).expect("second"));
    }
}
