//! Minimal WMI: connect to a namespace, run a WQL query, read properties as text or numbers, call a method without
//! parameters. Requires a COM apartment on the calling thread (`tasks::Com`, or `Com::init_mta` on workers).

use crate::{Result, WinError};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{
    VARIANT, VT_BOOL, VT_BSTR, VT_I1, VT_I2, VT_I4, VT_I8, VT_NULL, VT_UI1, VT_UI2, VT_UI4, VT_UI8,
};
use windows::Win32::System::Wmi::*;
use windows::core::{BSTR, PCWSTR};

fn err(e: windows::core::Error) -> WinError {
    WinError(e.code().0 as u32)
}

/// A connected WMI namespace.
pub struct Wmi(IWbemServices);

/// One result object.
pub struct Object(IWbemClassObject);

impl Wmi {
    /// Connects to `namespace` (e.g. `root\Microsoft\Windows\Storage`) on this computer.
    pub fn connect(namespace: &str) -> Result<Self> {
        // SAFETY: COM initialised by the caller; arguments are valid BSTRs.
        unsafe {
            let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).map_err(err)?;
            let e = BSTR::new();
            let svc = loc
                .ConnectServer(&BSTR::from(namespace), &e, &e, &e, 0, &e, None)
                .map_err(err)?;
            CoSetProxyBlanket(
                &svc,
                RPC_C_AUTHN_WINNT,
                RPC_C_AUTHZ_NONE,
                PCWSTR::null(),
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )
            .map_err(err)?;
            Ok(Wmi(svc))
        }
    }

    /// Runs a WQL query and collects all objects.
    pub fn query(&self, wql: &str) -> Result<Vec<Object>> {
        // SAFETY: valid service; objects collected until the enumerator is exhausted.
        unsafe {
            let en = self
                .0
                .ExecQuery(
                    &BSTR::from("WQL"),
                    &BSTR::from(wql),
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None,
                )
                .map_err(err)?;
            let mut out = Vec::new();
            loop {
                let mut row = [None];
                let mut n = 0u32;
                let hr = en.Next(WBEM_INFINITE, &mut row, &mut n);
                if hr.is_err() {
                    return Err(WinError(hr.0 as u32));
                }
                if n == 0 {
                    break;
                }
                if let Some(o) = row[0].take() {
                    out.push(Object(o));
                }
            }
            Ok(out)
        }
    }

    /// Calls a method without input parameters on the object at `path` (e.g. an instance's `__PATH`).
    pub fn call(&self, path: &str, method: &str) -> Result<()> {
        // SAFETY: valid service.
        unsafe {
            self.0
                .ExecMethod(
                    &BSTR::from(path),
                    &BSTR::from(method),
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    None,
                    None,
                    None,
                )
                .map_err(err)
        }
    }
}

impl Object {
    fn get(&self, name: &str) -> Option<VARIANT> {
        let n: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut v = VARIANT::default();
        // SAFETY: valid object; VARIANT owned here.
        unsafe { self.0.Get(PCWSTR(n.as_ptr()), 0, &mut v, None, None).ok()? };
        Some(v)
    }

    /// Property as text (strings as is, numbers and booleans formatted); `None` when missing or NULL.
    pub fn text(&self, name: &str) -> Option<String> {
        let v = self.get(name)?;
        let t = v.vt();
        if t == VT_NULL || v.is_empty() {
            return None;
        }
        if t == VT_BSTR {
            return BSTR::try_from(&v).ok().map(|b| String::from_utf16_lossy(&b));
        }
        if t == VT_BOOL {
            return bool::try_from(&v).ok().map(|b| b.to_string());
        }
        self.num(name).map(|n| n.to_string())
    }

    /// Property as a number (WMI returns 64-bit integers as strings; both are handled).
    pub fn num(&self, name: &str) -> Option<i64> {
        let v = self.get(name)?;
        let t = v.vt();
        match t {
            x if x == VT_I1 || x == VT_I2 || x == VT_I4 || x == VT_UI1 || x == VT_UI2 || x == VT_UI4 => {
                i64::try_from(&v).ok().or_else(|| i32::try_from(&v).ok().map(i64::from))
            }
            x if x == VT_I8 || x == VT_UI8 => i64::try_from(&v).ok(),
            x if x == VT_BSTR => BSTR::try_from(&v)
                .ok()
                .and_then(|b| String::from_utf16_lossy(&b).trim().parse().ok()),
            x if x == VT_BOOL => bool::try_from(&v).ok().map(i64::from),
            _ => None,
        }
    }

    pub fn flag(&self, name: &str) -> Option<bool> {
        let v = self.get(name)?;
        bool::try_from(&v).ok()
    }
}
