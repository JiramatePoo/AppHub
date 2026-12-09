//! Graphics adapters through the D3DKMT thunks in gdi32 (what Task Manager's GPU page reads): name, dedicated memory
//! size and the driver-reported temperature. Adapter handles are opened, queried and closed on every call: a driver
//! reset or update invalidates handles, and an open handle could keep a hybrid laptop's discrete GPU awake.

use windows_sys::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTERINFO, D3DKMT_ADAPTERREGISTRYINFO, D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2,
    D3DKMT_QUERYADAPTERINFO, D3DKMT_SEGMENTSIZEINFO, D3DKMTCloseAdapter, D3DKMTEnumAdapters2, D3DKMTQueryAdapterInfo,
    KMTQAITYPE_ADAPTERPERFDATA, KMTQAITYPE_ADAPTERREGISTRYINFO, KMTQAITYPE_ADAPTERTYPE, KMTQAITYPE_GETSEGMENTSIZE,
    KMTQUERYADAPTERINFOTYPE,
};

/// One hardware graphics adapter.
#[derive(Debug, Clone, PartialEq)]
pub struct Adapter {
    /// LUID as PDH writes it in instance names: `luid_0x{high:08x}_0x{low:08x}` (lower case).
    pub luid: String,
    pub name: String,
    /// Dedicated video memory in bytes (0 = none reported, e.g. most integrated GPUs).
    pub dedicated: u64,
    /// Main temperature sensor in °C, when the driver reports one (WDDM 2.4+).
    pub temp_c: Option<f32>,
    /// Windows marks the GPUs of hybrid (switchable) laptops; desktops set neither flag.
    pub hybrid_discrete: bool,
    pub hybrid_integrated: bool,
}

/// `D3DKMT_ADAPTERTYPE` bits.
const RENDER_SUPPORTED: u32 = 1 << 0;
const SOFTWARE_DEVICE: u32 = 1 << 2;
const HYBRID_DISCRETE: u32 = 1 << 4;
const HYBRID_INTEGRATED: u32 = 1 << 5;

/// Dedicated GPUs first (owner 2026-12-09): the hybrid-discrete flag, then not hybrid-integrated, then the most
/// dedicated memory (an integrated GPU's BIOS reservation is small: 2 GB vs 24 GB on the dev PC), then the name, so
/// the order never flips between samples.
pub fn order(list: &mut [Adapter]) {
    list.sort_by(|a, b| {
        b.hybrid_discrete
            .cmp(&a.hybrid_discrete)
            .then(a.hybrid_integrated.cmp(&b.hybrid_integrated))
            .then(b.dedicated.cmp(&a.dedicated))
            .then(a.name.cmp(&b.name))
            .then(a.luid.cmp(&b.luid))
    });
}

fn query<T>(h: u32, kind: KMTQUERYADAPTERINFOTYPE, out: &mut T) -> bool {
    let mut q = D3DKMT_QUERYADAPTERINFO {
        hAdapter: h,
        Type: kind,
        pPrivateDriverData: (out as *mut T).cast(),
        PrivateDriverDataSize: size_of::<T>() as u32,
    };
    // SAFETY: `out` is a plain struct of the size given; the handle came from D3DKMTEnumAdapters2.
    unsafe { D3DKMTQueryAdapterInfo(&mut q) >= 0 }
}

/// Hardware adapters that can render (skips Microsoft Basic Render / software and display-only adapters). Empty when
/// the call fails (no WDDM driver, remote sessions without a GPU). Tried twice: an adapter that appears between the
/// count and the fill (eGPU plugged in, driver install or reset) makes the fill call fail once.
pub fn adapters() -> Vec<Adapter> {
    match try_adapters() {
        Some(v) => v,
        None => try_adapters().unwrap_or_default(),
    }
}

fn try_adapters() -> Option<Vec<Adapter>> {
    let mut e = D3DKMT_ENUMADAPTERS2 {
        NumAdapters: 0,
        pAdapters: std::ptr::null_mut(),
    };
    // SAFETY: first call with a null array returns the count.
    if unsafe { D3DKMTEnumAdapters2(&mut e) } < 0 {
        return None;
    }
    if e.NumAdapters == 0 {
        return Some(Vec::new());
    }
    let mut list: Vec<D3DKMT_ADAPTERINFO> = (0..e.NumAdapters.min(64))
        // SAFETY: plain struct, all-zero is valid.
        .map(|_| unsafe { std::mem::zeroed() })
        .collect();
    e.NumAdapters = list.len() as u32;
    e.pAdapters = list.as_mut_ptr();
    // SAFETY: array of NumAdapters entries; the call fills at most that many and opens one handle per entry.
    if unsafe { D3DKMTEnumAdapters2(&mut e) } < 0 {
        return None;
    }
    let n = (e.NumAdapters as usize).min(list.len());
    let mut out = Vec::new();
    for a in &list[..n] {
        let h = a.hAdapter;
        let mut kind = 0u32;
        let hardware =
            query(h, KMTQAITYPE_ADAPTERTYPE, &mut kind) && kind & SOFTWARE_DEVICE == 0 && kind & RENDER_SUPPORTED != 0;
        if hardware {
            out.push(read(a, h, kind));
        }
    }
    // Every enumerated handle is closed, also the skipped ones (a missed close leaks a kernel handle per second).
    for a in &list[..n] {
        let c = D3DKMT_CLOSEADAPTER { hAdapter: a.hAdapter };
        // SAFETY: handle opened by D3DKMTEnumAdapters2 above, closed once.
        unsafe { D3DKMTCloseAdapter(&c) };
    }
    order(&mut out);
    Some(out)
}

fn read(a: &D3DKMT_ADAPTERINFO, h: u32, kind: u32) -> Adapter {
    // SAFETY: plain structs, all-zero is valid.
    let mut reg: D3DKMT_ADAPTERREGISTRYINFO = unsafe { std::mem::zeroed() };
    let name = if query(h, KMTQAITYPE_ADAPTERREGISTRYINFO, &mut reg) {
        let s = &reg.AdapterString;
        let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        String::from_utf16_lossy(&s[..end]).trim().to_string()
    } else {
        String::new()
    };
    // SAFETY: as above.
    let mut seg: D3DKMT_SEGMENTSIZEINFO = unsafe { std::mem::zeroed() };
    let dedicated = if query(h, KMTQAITYPE_GETSEGMENTSIZE, &mut seg) {
        seg.DedicatedVideoMemorySize
    } else {
        0
    };
    // SAFETY: as above.
    let mut perf: D3DKMT_ADAPTER_PERFDATA = unsafe { std::mem::zeroed() };
    // Deci-°C (1 = 0.1 °C, verified on the dev PC: 410 = 41 °C like Task Manager). 0 = not reported.
    let temp_c = (query(h, KMTQAITYPE_ADAPTERPERFDATA, &mut perf) && perf.Temperature > 0 && perf.Temperature < 2000)
        .then(|| perf.Temperature as f32 / 10.0);
    Adapter {
        luid: format!(
            "luid_0x{:08x}_0x{:08x}",
            a.AdapterLuid.HighPart as u32, a.AdapterLuid.LowPart
        ),
        name: if name.is_empty() { "GPU".into() } else { name },
        dedicated,
        temp_c,
        hybrid_discrete: kind & HYBRID_DISCRETE != 0,
        hybrid_integrated: kind & HYBRID_INTEGRATED != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedicated_gpus_come_first() {
        let a = |name: &str, gb: u64, d: bool, i: bool| Adapter {
            luid: name.into(),
            name: name.into(),
            dedicated: gb << 30,
            temp_c: None,
            hybrid_discrete: d,
            hybrid_integrated: i,
        };
        // Dev PC: iGPU listed first by Windows, 2 GB reservation vs the 24 GB card.
        let mut v = vec![
            a("AMD Radeon(TM) Graphics", 2, false, false),
            a("AMD Radeon RX 7900 XTX", 24, false, false),
        ];
        order(&mut v);
        assert_eq!(v[0].name, "AMD Radeon RX 7900 XTX");
        // Hybrid laptop: the flags win over memory sizes.
        let mut v = vec![a("dGPU", 4, true, false), a("iGPU", 8, false, true)];
        order(&mut v);
        assert_eq!(v[0].name, "dGPU");
        let mut v = vec![a("iGPU", 8, false, true), a("other", 1, false, false)];
        order(&mut v);
        assert_eq!(v[0].name, "other");
        // Equal cards: by name, stable.
        let mut v = vec![a("B", 8, false, false), a("A", 8, false, false)];
        order(&mut v);
        assert_eq!(v[0].name, "A");
        order(&mut []);
    }

    #[test]
    fn adapters_never_include_software_ones_and_repeat_without_leaking() {
        // CI runners have only Microsoft Basic Render: the list is empty there, which is the point.
        for _ in 0..50 {
            for a in adapters() {
                assert!(!a.name.contains("Microsoft Basic Render"), "{a:?}");
                assert!(a.luid.starts_with("luid_0x"), "{a:?}");
                if let Some(t) = a.temp_c {
                    assert!((1.0..200.0).contains(&t), "{a:?}");
                }
            }
        }
    }
}
