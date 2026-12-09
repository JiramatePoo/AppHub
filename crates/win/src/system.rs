//! Small system facts and actions for maintenance: Recycle Bin, fixed-drive free space, restore points, volume.

use crate::wide::wz;
use crate::{Result, WinError};
use std::ptr::null;
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows_sys::Win32::System::Restore::*;
use windows_sys::Win32::UI::Shell::{
    SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHQUERYRBINFO, SHQueryRecycleBinW,
};

/// Recycle Bin size in bytes, all drives (counts deleted folders too).
pub fn recycle_bin_size() -> u64 {
    let mut q = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    // SAFETY: struct sized; null root = all drives.
    if unsafe { SHQueryRecycleBinW(null(), &mut q) } == 0 {
        q.i64Size.max(0) as u64
    } else {
        0
    }
}

/// Empties the Recycle Bin of every drive without UI.
pub fn empty_recycle_bin() -> Result<()> {
    // SAFETY: null window and root = all drives.
    let hr = unsafe {
        SHEmptyRecycleBinW(
            std::ptr::null_mut(),
            null(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        )
    };
    // E_UNEXPECTED (0x8000FFFF) is returned when the bin is already empty.
    if hr >= 0 || hr as u32 == 0x8000_FFFF {
        Ok(())
    } else {
        Err(WinError(hr as u32))
    }
}

/// Fixed drive letter, total and free bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveSpace {
    pub letter: char,
    pub total: u64,
    pub free: u64,
}

/// Every fixed drive with a size.
pub fn fixed_drives() -> Vec<DriveSpace> {
    // SAFETY: plain query.
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = wz(&format!("{letter}:\\"));
        // SAFETY: NUL-terminated root path.
        if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
            continue; // DRIVE_FIXED only
        }
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        // SAFETY: out pointers valid.
        if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) } != 0 && total > 0 {
            out.push(DriveSpace {
                letter,
                total,
                free: avail,
            });
        }
    }
    out
}

/// System Protection state of a drive from `SPP\Clients` (values contain `...:(C%3A)`). `None` = unknown (access
/// denied: try anyway, never treat as off).
pub fn system_protection_on(letter: char) -> Option<bool> {
    use crate::reg::{Root, key_missing};
    let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\SPP\Clients";
    if key_missing(Root::LocalMachine, key) {
        return Some(false);
    }
    // Admin-only key: access denied means unknown (found by the dry-run comparison with the old script).
    let values = crate::reg::multi_string_values(Root::LocalMachine, key)?;
    let needle = format!("({}%3A)", letter.to_ascii_uppercase());
    Some(values.iter().any(|v| v.to_ascii_uppercase().contains(&needle)))
}

/// Creates an application-install restore point. Returns the sequence number Windows reports; when Windows skipped
/// creation (a point exists from the last 24 h) this is the previous point's number.
pub fn create_restore_point(description: &str) -> Result<i64> {
    let mut info: RESTOREPOINTINFOW = unsafe_zeroed();
    info.dwEventType = BEGIN_SYSTEM_CHANGE;
    info.dwRestorePtType = APPLICATION_INSTALL;
    // Packed struct: build the description separately and assign the whole field.
    let mut desc = [0u16; MAX_DESC_W as usize];
    for (i, c) in description.encode_utf16().take(desc.len() - 1).enumerate() {
        desc[i] = c;
    }
    info.szDescription = desc;
    let mut st: STATEMGRSTATUS = unsafe_zeroed();
    // SAFETY: structs initialised; BEGIN is paired with END below using the returned sequence number.
    unsafe {
        if SRSetRestorePointW(&info, &mut st) == 0 {
            return Err(WinError(st.nStatus));
        }
        let seq = st.llSequenceNumber;
        let mut end: RESTOREPOINTINFOW = unsafe_zeroed();
        end.dwEventType = END_SYSTEM_CHANGE;
        end.dwRestorePtType = APPLICATION_INSTALL;
        end.llSequenceNumber = seq;
        let mut st2: STATEMGRSTATUS = unsafe_zeroed();
        SRSetRestorePointW(&end, &mut st2);
        Ok(seq)
    }
}

/// Deletes the restore point with sequence number `seq` (`SRRemoveRestorePoint`). SrClient.dll is loaded from System32
/// on demand, as Microsoft advises (no load-time import: the launcher never pays for it). Needs admin rights.
pub fn remove_restore_point(seq: u32) -> Result<()> {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    type Remove = unsafe extern "system" fn(u32) -> u32;
    let name = wz("srclient.dll");
    // SAFETY: NUL-terminated name; System32 only (no planted DLL from the current or app folder).
    let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return Err(WinError::last());
    }
    // SAFETY: valid module; the export has this documented signature (DWORD WINAPI SRRemoveRestorePoint(DWORD)).
    let r = unsafe {
        match GetProcAddress(module, c"SRRemoveRestorePoint".as_ptr().cast()) {
            Some(f) => {
                let f: Remove = std::mem::transmute(f);
                Ok(f(seq))
            }
            None => Err(WinError::last()),
        }
    };
    // SAFETY: loaded above; no pointer into the module outlives this call.
    unsafe { FreeLibrary(module) };
    match r? {
        0 => Ok(()),
        e => Err(WinError(e)),
    }
}

/// Physical memory: (total bytes, available bytes). Task Manager's "In use" is total − available.
pub fn memory() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m: MEMORYSTATUSEX = unsafe_zeroed();
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: struct sized and its length set as the API requires.
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0 && m.ullTotalPhys > 0)
        .then(|| (m.ullTotalPhys, m.ullAvailPhys.min(m.ullTotalPhys)))
}

/// The raw SMBIOS table (`GetSystemFirmwareTable('RSMB')`, no admin needed): the bytes after the 8-byte
/// `RawSMBIOSData` header. None when the firmware has none (some VMs) or the call fails.
pub fn smbios() -> Option<Vec<u8>> {
    use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
    // SAFETY: size query with a null buffer.
    let n = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
    if n <= 8 || n > 16 * 1024 * 1024 {
        return None;
    }
    let mut b = vec![0u8; n as usize];
    // SAFETY: buffer of n bytes.
    let got = unsafe { GetSystemFirmwareTable(RSMB, 0, b.as_mut_ptr().cast(), n) };
    if got == 0 || got > n {
        return None;
    }
    let len = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
    b.get(8..8 + len.min(got as usize - 8)).map(<[u8]>::to_vec)
}

fn unsafe_zeroed<T>() -> T {
    // SAFETY: only used for plain-old-data Win32 structs where all-zero is valid.
    unsafe { std::mem::zeroed() }
}

/// Default output device volume (0.0-1.0) and mute state. Needs a COM apartment.
pub fn volume() -> Result<(f32, bool)> {
    let ep = endpoint()?;
    // SAFETY: valid endpoint interface.
    unsafe {
        let v = ep.GetMasterVolumeLevelScalar().map_err(com_err)?;
        let m = ep.GetMute().map_err(com_err)?.as_bool();
        Ok((v, m))
    }
}

/// Sets the default output device volume (0.0-1.0). Needs a COM apartment.
pub fn set_volume(level: f32) -> Result<()> {
    let ep = endpoint()?;
    // SAFETY: valid endpoint interface; null event context.
    unsafe {
        ep.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null())
            .map_err(com_err)
    }
}

fn com_err(e: windows::core::Error) -> WinError {
    WinError(e.code().0 as u32)
}

fn endpoint() -> Result<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume> {
    use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
    use windows::Win32::System::Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, CoCreateInstance};
    // SAFETY: COM initialised by the caller.
    unsafe {
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).map_err(com_err)?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).map_err(com_err)?;
        dev.Activate(CLSCTX_ALL, None).map_err(com_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_restore_point_loads_srclient_and_refuses_an_unknown_point() {
        // Never a real point (sequence numbers count up from 1): proves the on-demand load and the export lookup.
        let r = remove_restore_point(u32::MAX);
        if !crate::paths::system_dir().join("srclient.dll").exists() {
            // Windows Server (CI runners) has no System Restore: the load fails cleanly with "module not found".
            assert!(matches!(r, Err(WinError(126))), "{r:?}");
            return;
        }
        // Not "module not found" (126) or "procedure not found" (127): the call itself answered.
        assert!(matches!(r, Err(WinError(c)) if c != 126 && c != 127), "{r:?}");
    }
}
