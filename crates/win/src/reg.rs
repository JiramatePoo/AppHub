//! Registry access (64-bit view). HKLM values are admin-write only; elevated code reads behaviour only from HKLM.

use crate::wide::{from_wide, wz};
use crate::{Result, WinError};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;

/// Registry root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
    LocalMachine,
    CurrentUser,
}

impl Root {
    fn hkey(self) -> HKEY {
        match self {
            Root::LocalMachine => HKEY_LOCAL_MACHINE,
            Root::CurrentUser => HKEY_CURRENT_USER,
        }
    }
}

/// Reads a DWORD. `None` when the key or value is missing or has another type.
pub fn get_dword(root: Root, key: &str, name: &str) -> Option<u32> {
    let (k, n) = (wz(key), wz(name));
    let mut v: u32 = 0;
    let mut cb = 4u32;
    // SAFETY: buffers are valid for the sizes given; strings are NUL-terminated.
    let rc = unsafe {
        RegGetValueW(
            root.hkey(),
            k.as_ptr(),
            n.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut v as *mut u32).cast(),
            &mut cb,
        )
    };
    (rc == ERROR_SUCCESS).then_some(v)
}

/// Reads a REG_SZ or REG_EXPAND_SZ (not expanded). `None` when missing or another type.
pub fn get_string(root: Root, key: &str, name: &str) -> Option<String> {
    let (k, n) = (wz(key), wz(name));
    let mut buf: Vec<u16> = vec![0; 260];
    loop {
        let mut cb = (buf.len() * 2) as u32;
        // SAFETY: buffer valid for cb bytes; RRF_NOEXPAND keeps REG_EXPAND_SZ raw.
        let rc = unsafe {
            RegGetValueW(
                root.hkey(),
                k.as_ptr(),
                n.as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut cb,
            )
        };
        match rc {
            ERROR_SUCCESS => return Some(from_wide(&buf)),
            ERROR_MORE_DATA if buf.len() < 32 * 1024 => buf.resize((cb as usize).div_ceil(2) + 1, 0),
            _ => return None,
        }
    }
}

/// Writes a REG_SZ, creating the key if needed.
pub fn set_string(root: Root, key: &str, name: &str, value: &str) -> Result<()> {
    let (k, n, v) = (wz(key), wz(name), wz(value));
    // SAFETY: data pointer valid for the byte count (including the NUL).
    let rc = unsafe {
        RegSetKeyValueW(
            root.hkey(),
            k.as_ptr(),
            n.as_ptr(),
            REG_SZ,
            v.as_ptr().cast(),
            (v.len() * 2) as u32,
        )
    };
    ok(rc)
}

/// Writes a REG_DWORD, creating the key if needed.
pub fn set_dword(root: Root, key: &str, name: &str, value: u32) -> Result<()> {
    let (k, n) = (wz(key), wz(name));
    // SAFETY: data pointer valid for 4 bytes.
    let rc = unsafe {
        RegSetKeyValueW(
            root.hkey(),
            k.as_ptr(),
            n.as_ptr(),
            REG_DWORD,
            (&value as *const u32).cast(),
            4,
        )
    };
    ok(rc)
}

/// Deletes one value. Missing value or key is success.
pub fn delete_value(root: Root, key: &str, name: &str) -> Result<()> {
    let (k, n) = (wz(key), wz(name));
    // SAFETY: NUL-terminated strings.
    let rc = unsafe { RegDeleteKeyValueW(root.hkey(), k.as_ptr(), n.as_ptr()) };
    if rc == ERROR_FILE_NOT_FOUND { Ok(()) } else { ok(rc) }
}

/// Deletes a key and everything below it. Missing key is success.
pub fn delete_tree(root: Root, key: &str) -> Result<()> {
    let k = wz(key);
    // SAFETY: NUL-terminated string. Opening with KEY_WOW64_64KEY keeps us in the 64-bit view.
    unsafe {
        let mut h: HKEY = null_mut();
        let rc = RegOpenKeyExW(root.hkey(), k.as_ptr(), 0, KEY_ALL_ACCESS | KEY_WOW64_64KEY, &mut h);
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        ok(rc)?;
        let rc = RegDeleteTreeW(h, null());
        RegCloseKey(h);
        ok(rc)?;
        let rc = RegDeleteKeyExW(root.hkey(), k.as_ptr(), KEY_WOW64_64KEY, 0);
        if rc == ERROR_FILE_NOT_FOUND { Ok(()) } else { ok(rc) }
    }
}

/// True when the key exists.
pub fn key_exists(root: Root, key: &str) -> bool {
    let k = wz(key);
    // SAFETY: NUL-terminated string; handle closed below.
    unsafe {
        let mut h: HKEY = null_mut();
        let rc = RegOpenKeyExW(root.hkey(), k.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut h);
        if rc == ERROR_SUCCESS {
            RegCloseKey(h);
            true
        } else {
            false
        }
    }
}

fn ok(rc: u32) -> Result<()> {
    if rc == ERROR_SUCCESS { Ok(()) } else { Err(WinError(rc)) }
}
