//! Physical drives for the Performance page: model, bus, SSD or not, temperature. Every handle is opened with access 0
//! (no read/write rights: works without admin and never spins up a sleeping disk by itself), as Microsoft's own
//! drive-geometry sample does. Temperature is read only from buses where the query is known to be safe, and never
//! from a disk Windows reports as powered down.

use crate::wide::wz;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, STORAGE_BUS_TYPE,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    IOCTL_STORAGE_QUERY_PROPERTY, NVMeDataTypeLogPage, PropertyStandardQuery, ProtocolTypeNvme, StorageDeviceProperty,
    StorageDeviceProtocolSpecificProperty, StorageDeviceSeekPenaltyProperty, StorageDeviceTemperatureProperty,
};

/// One physical drive (`\\.\PhysicalDrive<number>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub number: u32,
    /// Product id from the device descriptor ("Samsung SSD 990 PRO with Heatsink 1TB"); may be empty.
    pub model: String,
    pub bus: Bus,
    /// No seek penalty (solid state). None when the drive doesn't say.
    pub ssd: Option<bool>,
}

/// Storage bus of a drive (`STORAGE_BUS_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    Nvme,
    Sata,
    /// ATA, SAS, SCSI, SCM, UFS.
    OtherDirect,
    Usb,
    /// RAID (Intel RST/VMD), Storage Spaces, iSCSI, virtual or file-backed disks, anything else.
    Indirect,
}

impl Bus {
    fn from(t: STORAGE_BUS_TYPE) -> Bus {
        match t {
            17 => Bus::Nvme,
            11 => Bus::Sata,
            1 | 3 | 10 | 18 | 19 => Bus::OtherDirect,
            7 => Bus::Usb,
            _ => Bus::Indirect,
        }
    }

    /// Buses where the temperature query is asked at all. RAID (Intel RST) has been reported to hang the query until a
    /// hard reset; USB bridges can stall for minutes on a sleeping disk; Spaces/virtual disks have no sensor.
    pub fn temperature_safe(self) -> bool {
        matches!(self, Bus::Nvme | Bus::Sata | Bus::OtherDirect)
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: owned handle from CreateFileW.
        unsafe { CloseHandle(self.0) };
    }
}

fn open(number: u32) -> Option<Handle> {
    let p = wz(&format!(r"\\.\PhysicalDrive{number}"));
    // SAFETY: NUL-terminated path; access 0 = query only.
    let h = unsafe {
        CreateFileW(
            p.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(Handle(h))
}

/// `IOCTL_STORAGE_QUERY_PROPERTY` with `input` (query header + parameters); returns the bytes written.
fn ioctl(h: &Handle, input: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut got = 0u32;
    // SAFETY: buffers valid for the given sizes; synchronous handle (no OVERLAPPED).
    let ok = unsafe {
        DeviceIoControl(
            h.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            input.as_ptr().cast(),
            input.len() as u32,
            out.as_mut_ptr().cast(),
            out.len() as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(got as usize)
}

fn standard_query(property: i32) -> [u8; 12] {
    // STORAGE_PROPERTY_QUERY: PropertyId, QueryType, AdditionalParameters[1] (padded to 12).
    let mut q = [0u8; 12];
    q[0..4].copy_from_slice(&property.to_le_bytes());
    q[4..8].copy_from_slice(&PropertyStandardQuery.to_le_bytes());
    q
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Model, bus and SSD flag of drive `number`; None when it doesn't exist.
pub fn drive(number: u32) -> Option<Drive> {
    let h = open(number)?;
    let mut d = [0u8; 1024];
    let got = ioctl(&h, &standard_query(StorageDeviceProperty), &mut d)?;
    let d = &d[..got];
    // STORAGE_DEVICE_DESCRIPTOR: ProductIdOffset at 16, BusType at 28.
    let model = u32_at(d, 16)
        .filter(|&o| o > 0 && (o as usize) < d.len())
        .map(|o| {
            let s = &d[o as usize..];
            let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
            String::from_utf8_lossy(&s[..end]).trim().to_string()
        })
        .unwrap_or_default();
    let bus = Bus::from(u32_at(d, 28).unwrap_or(0) as i32);
    let mut sp = [0u8; 12];
    // DEVICE_SEEK_PENALTY_DESCRIPTOR: Version, Size, IncursSeekPenalty (byte 8).
    let ssd = ioctl(&h, &standard_query(StorageDeviceSeekPenaltyProperty), &mut sp)
        .filter(|&n| n >= 9)
        .map(|_| sp[8] == 0);
    Some(Drive {
        number,
        model,
        bus,
        ssd,
    })
}

/// Drive temperature in °C, or None (unsupported bus, hard disk, powered-down disk, no sensor, query refused).
/// Hard disks are never asked: one spun down by its own standby timer still reports "on" to Windows, and a query
/// could spin it up.
pub fn temperature(d: &Drive) -> Option<f32> {
    if !d.bus.temperature_safe() || d.ssd == Some(false) {
        return None;
    }
    let h = open(d.number)?;
    if !powered_on(&h) {
        return None;
    }
    property_temperature(&h).or_else(|| (d.bus == Bus::Nvme).then(|| nvme_health_temperature(&h)).flatten())
}

fn powered_on(h: &Handle) -> bool {
    use windows_sys::Win32::System::Power::GetDevicePowerState;
    let mut on = 1;
    // SAFETY: valid handle; out pointer valid. If the call fails, assume on (it is only a guard).
    unsafe { GetDevicePowerState(h.0, &mut on) == 0 || on != 0 }
}

/// `StorageDeviceTemperatureProperty`: STORAGE_TEMPERATURE_DATA_DESCRIPTOR, InfoCount at 12, 16-byte
/// STORAGE_TEMPERATURE_INFO entries from byte 24 (Index u16, Temperature i16 °C). The entry with Index 0 is the
/// composite on NVMe; the first entry when none has it.
fn property_temperature(h: &Handle) -> Option<f32> {
    let mut o = [0u8; 512];
    let got = ioctl(h, &standard_query(StorageDeviceTemperatureProperty), &mut o)?;
    let count = u16::from_le_bytes([o[12], o[13]]) as usize;
    let entries: Vec<(u16, i16)> = (0..count)
        .map(|i| 24 + i * 16)
        .take_while(|&at| at + 4 <= got.min(o.len()))
        .map(|at| {
            (
                u16::from_le_bytes([o[at], o[at + 1]]),
                i16::from_le_bytes([o[at + 2], o[at + 3]]),
            )
        })
        .collect();
    let (_, t) = entries.iter().find(|e| e.0 == 0).or(entries.first())?;
    plausible(*t as f32)
}

/// NVMe SMART / Health log (page 0x02) through `StorageDeviceProtocolSpecificProperty`: composite temperature in
/// kelvin at bytes 1-2. Some drives refuse the temperature property (ERROR_IO_DEVICE) but answer this.
fn nvme_health_temperature(h: &Handle) -> Option<f32> {
    const LOG: usize = 512;
    const SPECIFIC: usize = 40; // size of STORAGE_PROTOCOL_SPECIFIC_DATA
    let mut q = vec![0u8; 8 + SPECIFIC + LOG];
    q[0..4].copy_from_slice(&StorageDeviceProtocolSpecificProperty.to_le_bytes());
    q[4..8].copy_from_slice(&PropertyStandardQuery.to_le_bytes());
    let fields: [u32; 6] = [
        ProtocolTypeNvme as u32,
        NVMeDataTypeLogPage as u32,
        0x02, // NVME_LOG_PAGE_HEALTH_INFO
        0,
        SPECIFIC as u32, // ProtocolDataOffset (from the start of STORAGE_PROTOCOL_SPECIFIC_DATA)
        LOG as u32,      // ProtocolDataLength
    ];
    for (i, f) in fields.iter().enumerate() {
        q[8 + i * 4..12 + i * 4].copy_from_slice(&f.to_le_bytes());
    }
    let mut o = vec![0u8; q.len()];
    let got = ioctl(h, &q, &mut o)?;
    // STORAGE_PROTOCOL_DATA_DESCRIPTOR: Version, Size, then the protocol data header; its ProtocolDataOffset at 8 + 16.
    let off = u32_at(&o, 8 + 16)? as usize + 8;
    if got < off + 3 {
        return None;
    }
    let kelvin = u16::from_le_bytes([o[off + 1], o[off + 2]]);
    if kelvin == 0 {
        return None;
    }
    plausible(kelvin as f32 - 273.0)
}

fn plausible(c: f32) -> Option<f32> {
    (-20.0..=150.0).contains(&c).then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_zero_exists_and_temperature_paths_agree() {
        // Every Windows PC (and CI runner) has PhysicalDrive0; the sensor may be missing (VM disks).
        let d = drive(0).expect("PhysicalDrive0");
        let t = temperature(&d);
        if let Some(t) = t {
            assert!((-20.0..=150.0).contains(&t), "{t}");
        }
        if d.bus == Bus::Nvme {
            let h = open(0).unwrap();
            if let (Some(a), Some(b)) = (property_temperature(&h), nvme_health_temperature(&h)) {
                assert!((a - b).abs() <= 3.0, "property {a} vs health log {b}");
            }
        }
        assert!(drive(999).is_none());
    }

    #[test]
    fn unsafe_buses_are_never_asked() {
        for b in [Bus::Usb, Bus::Indirect] {
            assert!(!b.temperature_safe());
            let d = Drive {
                number: 0,
                model: String::new(),
                bus: b,
                ssd: None,
            };
            assert_eq!(temperature(&d), None);
        }
    }
}
