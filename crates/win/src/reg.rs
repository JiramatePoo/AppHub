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

/// Reads a REG_MULTI_SZ as its strings. `None` when missing or another type.
pub fn get_multi(root: Root, key: &str, name: &str) -> Option<Vec<String>> {
    let (k, n) = (wz(key), wz(name));
    let mut cb = 0u32;
    // SAFETY: first call sizes, second fills a buffer of that size.
    unsafe {
        let rc = RegGetValueW(
            root.hkey(),
            k.as_ptr(),
            n.as_ptr(),
            RRF_RT_REG_MULTI_SZ,
            null_mut(),
            null_mut(),
            &mut cb,
        );
        if rc != ERROR_SUCCESS || cb == 0 {
            return None;
        }
        let mut buf: Vec<u16> = vec![0; (cb as usize).div_ceil(2) + 1];
        let mut cb2 = (buf.len() * 2) as u32;
        if RegGetValueW(
            root.hkey(),
            k.as_ptr(),
            n.as_ptr(),
            RRF_RT_REG_MULTI_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut cb2,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        Some(
            buf.split(|&c| c == 0)
                .filter(|p| !p.is_empty())
                .map(String::from_utf16_lossy)
                .collect(),
        )
    }
}

/// Writes a REG_MULTI_SZ (empty list = an empty value).
pub fn set_multi(root: Root, key: &str, name: &str, values: &[String]) -> Result<()> {
    let (k, n) = (wz(key), wz(name));
    let mut data: Vec<u16> = Vec::new();
    for v in values.iter().filter(|v| !v.is_empty()) {
        data.extend(v.encode_utf16());
        data.push(0);
    }
    data.push(0);
    // SAFETY: data pointer valid for the byte count.
    let rc = unsafe {
        RegSetKeyValueW(
            root.hkey(),
            k.as_ptr(),
            n.as_ptr(),
            REG_MULTI_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        )
    };
    ok(rc)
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

/// Every string value (REG_SZ / REG_MULTI_SZ parts) of a key; `None` when the key cannot be opened (access denied).
pub fn multi_string_values(root: Root, key: &str) -> Option<Vec<String>> {
    let k = wz(key);
    let mut out = Vec::new();
    // SAFETY: key handle closed below; buffers sized per call.
    unsafe {
        let mut h: HKEY = null_mut();
        if RegOpenKeyExW(root.hkey(), k.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut h) != ERROR_SUCCESS {
            return None;
        }
        let mut i = 0u32;
        loop {
            let mut name = vec![0u16; 512];
            let mut name_len = name.len() as u32;
            let mut ty = 0u32;
            let mut data = vec![0u8; 8192];
            let mut data_len = data.len() as u32;
            let rc = RegEnumValueW(
                h,
                i,
                name.as_mut_ptr(),
                &mut name_len,
                null_mut(),
                &mut ty,
                data.as_mut_ptr(),
                &mut data_len,
            );
            if rc == windows_sys::Win32::Foundation::ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc != ERROR_SUCCESS {
                // Access denied or a value too large: the answer is unknown, never "no values".
                RegCloseKey(h);
                return None;
            }
            if ty == REG_SZ || ty == REG_MULTI_SZ || ty == REG_EXPAND_SZ {
                let w: Vec<u16> = data[..data_len as usize]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                for part in w.split(|&c| c == 0).filter(|p| !p.is_empty()) {
                    out.push(String::from_utf16_lossy(part));
                }
            }
            i += 1;
        }
        RegCloseKey(h);
    }
    Some(out)
}

/// Every value of a key as (name, type, raw data); `None` when the key cannot be opened or read.
pub fn enum_values(root: Root, key: &str) -> Option<Vec<(String, u32, Vec<u8>)>> {
    let k = wz(key);
    let mut out = Vec::new();
    // SAFETY: key handle closed below; buffers sized per call (data up to 64 KB).
    unsafe {
        let mut h: HKEY = null_mut();
        if RegOpenKeyExW(root.hkey(), k.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut h) != ERROR_SUCCESS {
            return None;
        }
        let mut i = 0u32;
        loop {
            let mut name = vec![0u16; 16_384];
            let mut name_len = name.len() as u32;
            let mut ty = 0u32;
            let mut data = vec![0u8; 65_536];
            let mut data_len = data.len() as u32;
            let rc = RegEnumValueW(
                h,
                i,
                name.as_mut_ptr(),
                &mut name_len,
                null_mut(),
                &mut ty,
                data.as_mut_ptr(),
                &mut data_len,
            );
            if rc == windows_sys::Win32::Foundation::ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc != ERROR_SUCCESS {
                RegCloseKey(h);
                return None;
            }
            data.truncate(data_len as usize);
            out.push((String::from_utf16_lossy(&name[..name_len as usize]), ty, data));
            i += 1;
        }
        RegCloseKey(h);
    }
    Some(out)
}

/// Names of the subkeys of a key (empty when it cannot be opened).
pub fn enum_keys(root: Root, key: &str) -> Vec<String> {
    let k = wz(key);
    let mut out = Vec::new();
    // SAFETY: key handle closed below; name buffer holds the longest key name (255 chars).
    unsafe {
        let mut h: HKEY = null_mut();
        if RegOpenKeyExW(root.hkey(), k.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut h) != ERROR_SUCCESS {
            return out;
        }
        let mut name = [0u16; 256];
        for i in 0.. {
            let mut len = name.len() as u32;
            let rc = RegEnumKeyExW(
                h,
                i,
                name.as_mut_ptr(),
                &mut len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            if rc != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        RegCloseKey(h);
    }
    out
}

/// UTF-16 registry string data (REG_SZ/REG_EXPAND_SZ) to text, NUL-trimmed.
pub fn data_to_string(data: &[u8]) -> String {
    let w: Vec<u16> = data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    from_wide(&w)
}

/// Reads a REG_BINARY. `None` when missing.
pub fn get_binary(root: Root, key: &str, name: &str) -> Option<Vec<u8>> {
    enum_values(root, key)?
        .into_iter()
        .find(|(n, t, _)| n.eq_ignore_ascii_case(name) && *t == REG_BINARY)
        .map(|(_, _, d)| d)
}

/// Writes a REG_BINARY, creating the key if needed.
pub fn set_binary(root: Root, key: &str, name: &str, data: &[u8]) -> Result<()> {
    let (k, n) = (wz(key), wz(name));
    // SAFETY: data pointer valid for its length.
    let rc = unsafe {
        RegSetKeyValueW(
            root.hkey(),
            k.as_ptr(),
            n.as_ptr(),
            REG_BINARY,
            data.as_ptr().cast(),
            data.len() as u32,
        )
    };
    ok(rc)
}

/// Number of values in a key (`None` when it cannot be opened).
pub fn value_count(root: Root, key: &str) -> Option<u32> {
    let k = wz(key);
    // SAFETY: handle closed below; only the value count is requested.
    unsafe {
        let mut h: HKEY = null_mut();
        if RegOpenKeyExW(root.hkey(), k.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut h) != ERROR_SUCCESS {
            return None;
        }
        let mut n = 0u32;
        let rc = RegQueryInfoKeyW(
            h,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut n,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        RegCloseKey(h);
        (rc == ERROR_SUCCESS).then_some(n)
    }
}

/// True only when the key definitely does not exist (access denied is NOT missing).
pub fn key_missing(root: Root, key: &str) -> bool {
    let k = wz(key);
    // SAFETY: NUL-terminated string; handle closed when opened.
    unsafe {
        let mut h: HKEY = null_mut();
        let rc = RegOpenKeyExW(root.hkey(), k.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut h);
        if rc == ERROR_SUCCESS {
            RegCloseKey(h);
        }
        rc == ERROR_FILE_NOT_FOUND
    }
}

/// True when the key exists and can be opened for reading.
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
