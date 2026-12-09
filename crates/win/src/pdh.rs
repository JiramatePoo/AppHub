//! Performance counters (PDH) for the Performance page. `pdh.dll` is loaded from System32 on first use, never as a
//! load-time import: windows-sys links through raw-dylib, so a direct call would load pdh.dll (and its dependencies)
//! at every App Hub start, launcher included. Counter paths are English (`PdhAddEnglishCounterW`), so they work on
//! every display language.

use crate::wide::wz;
use crate::{Result, WinError};
use std::ffi::c_void;
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_MORE_DATA,
};

/// Lets a rate counter's raw value pass 100 (`% Processor Utility` with boost); callers clamp.
const PDH_FMT_NOCAP100: u32 = 0x8000;

type OpenQuery = unsafe extern "system" fn(*const u16, usize, *mut *mut c_void) -> u32;
type AddCounter = unsafe extern "system" fn(*mut c_void, *const u16, usize, *mut *mut c_void) -> u32;
type Collect = unsafe extern "system" fn(*mut c_void) -> u32;
type CloseQuery = unsafe extern "system" fn(*mut c_void) -> u32;
type GetValue = unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut PDH_FMT_COUNTERVALUE) -> u32;
type GetArray =
    unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut u32, *mut PDH_FMT_COUNTERVALUE_ITEM_W) -> u32;

struct Api {
    open: OpenQuery,
    add: AddCounter,
    collect: Collect,
    close: CloseQuery,
    value: GetValue,
    array: GetArray,
}

/// The PDH entry points, loaded once (the module stays loaded for the process lifetime).
fn api() -> Result<&'static Api> {
    static API: OnceLock<std::result::Result<Api, u32>> = OnceLock::new();
    let r = API.get_or_init(|| {
        let name = wz("pdh.dll");
        // SAFETY: NUL-terminated name; System32 only (no planted DLL from the current or app folder). Each export is
        // cast to its documented signature (pdh.h).
        unsafe {
            let m = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if m.is_null() {
                return Err(WinError::last().0);
            }
            macro_rules! get {
                ($n:literal, $t:ty) => {
                    match GetProcAddress(m, $n.as_ptr().cast()) {
                        Some(f) => std::mem::transmute::<unsafe extern "system" fn() -> isize, $t>(f),
                        None => return Err(WinError::last().0),
                    }
                };
            }
            Ok(Api {
                open: get!(c"PdhOpenQueryW", OpenQuery),
                add: get!(c"PdhAddEnglishCounterW", AddCounter),
                collect: get!(c"PdhCollectQueryData", Collect),
                close: get!(c"PdhCloseQuery", CloseQuery),
                value: get!(c"PdhGetFormattedCounterValue", GetValue),
                array: get!(c"PdhGetFormattedCounterArrayW", GetArray),
            })
        }
    });
    r.as_ref().map_err(|e| WinError(*e))
}

/// One counter added to a [`Query`]. It remembers which query made it: using it with another query (or after its
/// query was dropped, which frees the counter) is refused instead of reading freed memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counter {
    h: usize,
    query: u64,
}

/// A live counter query. Rate counters need two collections before they have a value: the first `collect` only primes
/// them. Closed on drop. Not `Send`-restricted by PDH, but used from one worker thread.
#[derive(Debug)]
pub struct Query {
    h: *mut c_void,
    /// Unique per query in this process (never reused, unlike handle values).
    id: u64,
}

// SAFETY: a PDH query handle may be used from any thread; App Hub uses each query from one thread at a time.
unsafe impl Send for Query {}

impl Query {
    pub fn open() -> Result<Query> {
        let a = api()?;
        let mut h = std::ptr::null_mut();
        // SAFETY: null data source = live data; out pointer valid.
        let s = unsafe { (a.open)(std::ptr::null(), 0, &mut h) };
        if s != 0 {
            return Err(WinError(s));
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Ok(Query {
            h,
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        })
    }

    /// Adds an English counter path such as `\Processor Information(_Total)\% Processor Utility` (wildcards allowed:
    /// read those with [`Query::array`]). Fails with `PDH_CSTATUS_NO_OBJECT` / `NO_COUNTER` when the counter set is
    /// missing or performance counters are turned off on this PC.
    pub fn add(&mut self, path: &str) -> Result<Counter> {
        let a = api()?;
        let p = wz(path);
        let mut c = std::ptr::null_mut();
        // SAFETY: valid query; NUL-terminated path; out pointer valid. The counter lives as long as the query.
        let s = unsafe { (a.add)(self.h, p.as_ptr(), 0, &mut c) };
        if s != 0 {
            return Err(WinError(s));
        }
        Ok(Counter {
            h: c as usize,
            query: self.id,
        })
    }

    /// Takes one sample of every counter.
    pub fn collect(&mut self) -> Result<()> {
        let a = api()?;
        // SAFETY: valid query.
        match unsafe { (a.collect)(self.h) } {
            0 => Ok(()),
            s => Err(WinError(s)),
        }
    }

    /// The value of a single-instance counter (None: no valid data yet, e.g. right after the first collect).
    pub fn value(&self, c: Counter) -> Option<f64> {
        if c.query != self.id {
            return None;
        }
        let a = api().ok()?;
        let mut v = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the counter belongs to this query; out pointer valid; null type pointer is allowed.
        let s = unsafe {
            (a.value)(
                c.h as *mut c_void,
                PDH_FMT_DOUBLE | PDH_FMT_NOCAP100,
                std::ptr::null_mut(),
                &mut v,
            )
        };
        if s != 0 || !valid(v.CStatus) {
            return None;
        }
        // SAFETY: PDH_FMT_DOUBLE fills the double member.
        Some(unsafe { v.Anonymous.doubleValue })
    }

    /// Every instance of a wildcard counter: (instance name, value). Instances without valid data (new processes, the
    /// first sample) are left out.
    pub fn array(&self, c: Counter) -> Vec<(String, f64)> {
        let Ok(a) = api() else { return Vec::new() };
        if c.query != self.id {
            return Vec::new();
        }
        let h = c.h as *mut c_void;
        let fmt = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;
        // The instance list can grow between the size query and the read: retry a few times.
        for _ in 0..3 {
            let (mut bytes, mut count) = (0u32, 0u32);
            // SAFETY: size query with a null buffer.
            let s = unsafe { (a.array)(h, fmt, &mut bytes, &mut count, std::ptr::null_mut()) };
            if s != PDH_MORE_DATA || bytes == 0 {
                return Vec::new();
            }
            // u64 units: the items hold pointers and doubles (8-byte alignment).
            let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            // SAFETY: buffer of `bytes` bytes, aligned; PDH writes `count` items followed by their names.
            let s = unsafe { (a.array)(h, fmt, &mut bytes, &mut count, items) };
            if s == PDH_MORE_DATA {
                continue;
            }
            if s != 0 {
                return Vec::new();
            }
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count as usize {
                // SAFETY: i < count items written by PDH; szName points into `buf` (NUL-terminated).
                unsafe {
                    let it = &*items.add(i);
                    if !valid(it.FmtValue.CStatus) || it.szName.is_null() {
                        continue;
                    }
                    let mut n = 0;
                    while *it.szName.add(n) != 0 {
                        n += 1;
                    }
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, n));
                    out.push((name, it.FmtValue.Anonymous.doubleValue));
                }
            }
            return out;
        }
        Vec::new()
    }
}

fn valid(status: u32) -> bool {
    status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA
}

impl Drop for Query {
    fn drop(&mut self) {
        if let Ok(a) = api() {
            // SAFETY: owned query handle; closing also frees its counters.
            unsafe { (a.close)(self.h) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_and_disk_counters_have_values_after_two_samples() {
        let mut q = Query::open().unwrap();
        let cpu = q.add(r"\Processor Information(_Total)\% Processor Utility").unwrap();
        let disk = q.add(r"\PhysicalDisk(*)\% Idle Time").unwrap();
        q.collect().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        q.collect().unwrap();
        let v = q.value(cpu).expect("cpu value");
        assert!(v >= 0.0, "{v}");
        let d = q.array(disk);
        assert!(d.iter().any(|(n, _)| n == "_Total"), "{d:?}");
    }

    #[test]
    fn a_counter_of_another_query_is_refused() {
        let mut a = Query::open().unwrap();
        let c = a.add(r"\Processor Information(_Total)\% Processor Utility").unwrap();
        let b = Query::open().unwrap();
        drop(a);
        assert_eq!(b.value(c), None);
        assert!(b.array(c).is_empty());
    }

    #[test]
    fn a_missing_counter_set_is_an_error_not_a_crash() {
        let mut q = Query::open().unwrap();
        assert!(q.add(r"\No Such Object Here(*)\Nothing").is_err());
    }
}
