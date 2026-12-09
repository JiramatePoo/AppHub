//! Processor identity from CPUID (no system call): vendor, family and model, as the Linux k10temp driver and
//! LibreHardwareMonitor decode them. Used to pick the temperature registers of AMD processors.

/// Vendor, display family and display model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuId {
    pub amd: bool,
    pub intel: bool,
    pub family: u32,
    pub model: u32,
}

/// Reads CPUID leaves 0 and 1.
pub fn id() -> CpuId {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        #[allow(unused_unsafe)]
        // SAFETY: CPUID exists on every x86_64 processor; leaves 0 and 1 are always valid.
        let (l0, l1) = unsafe { (__cpuid(0), __cpuid(1)) };
        let mut vendor = [0u8; 12];
        vendor[0..4].copy_from_slice(&l0.ebx.to_le_bytes());
        vendor[4..8].copy_from_slice(&l0.edx.to_le_bytes());
        vendor[8..12].copy_from_slice(&l0.ecx.to_le_bytes());
        let (family, model) = decode(l1.eax);
        CpuId {
            amd: &vendor == b"AuthenticAMD",
            intel: &vendor == b"GenuineIntel",
            family,
            model,
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        CpuId {
            amd: false,
            intel: false,
            family: 0,
            model: 0,
        }
    }
}

/// Display family and model from CPUID leaf 1 EAX (extended fields apply when the base family is 0xF, and for the
/// model also on Intel family 6).
pub fn decode(eax: u32) -> (u32, u32) {
    let base_family = (eax >> 8) & 0xF;
    let base_model = (eax >> 4) & 0xF;
    let ext_family = (eax >> 20) & 0xFF;
    let ext_model = (eax >> 16) & 0xF;
    let family = if base_family == 0xF {
        base_family + ext_family
    } else {
        base_family
    };
    let model = if base_family == 0xF || base_family == 6 {
        (ext_model << 4) | base_model
    } else {
        base_model
    };
    (family, model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_known_processors() {
        // Ryzen 9 9950X (Granite Ridge): family 0x1A model 0x44 (EAX 0x00B40F40).
        assert_eq!(decode(0x00B4_0F40), (0x1A, 0x44));
        // Ryzen 7 5800X (Vermeer): family 0x19 model 0x21 (EAX 0x00A20F10).
        assert_eq!(decode(0x00A2_0F10), (0x19, 0x21));
        // Core i7-12700K (Alder Lake): family 6 model 0x97 (EAX 0x00090672).
        assert_eq!(decode(0x0009_0672), (6, 0x97));
    }

    #[test]
    fn this_processor_has_a_vendor() {
        let c = id();
        assert!(c.amd || c.intel || c.family == 0, "{c:?}");
    }
}
