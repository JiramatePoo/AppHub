//! Cryptographically secure random bytes from Windows (system-preferred RNG). Used only by the key generator tool.

use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

/// Fills `buf` from the system RNG. `false` when Windows refused (never happens on a working system).
pub fn fill(buf: &mut [u8]) -> bool {
    // SAFETY: null algorithm handle is allowed with BCRYPT_USE_SYSTEM_PREFERRED_RNG; buffer length passed.
    unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        ) == 0
    }
}
