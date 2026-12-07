//! UTF-16 helpers.

/// UTF-16 with a trailing NUL, for `PCWSTR` parameters.
pub fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 without a NUL, for length-counted APIs.
pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// String from a UTF-16 buffer, stopping at the first NUL. Invalid surrogates become U+FFFD.
pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// String from a NUL-terminated wide pointer.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_pcwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: caller guarantees NUL termination.
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_thai_and_emoji() {
        let s = "โปรเจกต์ 🚀 C:\\Works";
        assert_eq!(from_wide(&wz(s)), s);
        assert_eq!(*wz(s).last().unwrap(), 0);
        assert_eq!(w(s).len() + 1, wz(s).len());
    }

    #[test]
    fn stops_at_nul() {
        assert_eq!(from_wide(&[0x41, 0, 0x42]), "A");
        assert_eq!(from_wide(&[]), "");
    }
}
