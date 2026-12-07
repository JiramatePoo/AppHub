//! HTTPS GET through WinHTTP (no extra crates): system proxy, TLS from Windows, redirects followed (HTTPS only),
//! time limits, size cap. Used by the self-update (GitHub API and release downloads).

use crate::wide::wz;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

/// Why a download did not produce a body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// Only `https://host/path` is accepted.
    BadUrl,
    /// WinHTTP error code (no connection, name not resolved, TLS failure, timeout...).
    Net(u32),
    /// Non-200 status (404 = not found, 403/429 = GitHub rate limit).
    Status(u32),
    /// Body larger than the cap.
    TooLarge,
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpError::BadUrl => write!(f, "unsupported address"),
            HttpError::Net(12002) => write!(f, "the connection timed out"),
            HttpError::Net(12007) => write!(f, "server name not found (offline?)"),
            HttpError::Net(12029) => write!(f, "could not connect (offline?)"),
            HttpError::Net(e) => write!(f, "network error {e}"),
            HttpError::Status(403) | HttpError::Status(429) => {
                write!(f, "GitHub limits checks to 60 an hour: try again later")
            }
            HttpError::Status(s) => write!(f, "server answered {s}"),
            HttpError::TooLarge => write!(f, "file larger than expected"),
        }
    }
}

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: handle from WinHttpOpen/Connect/OpenRequest, closed once.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn last() -> HttpError {
    // SAFETY: plain thread-local read.
    HttpError::Net(unsafe { GetLastError() })
}

fn check(h: *mut core::ffi::c_void) -> Result<Handle, HttpError> {
    if h.is_null() { Err(last()) } else { Ok(Handle(h)) }
}

/// Splits `https://host/path?query` (no port, no user info).
fn split(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let ok = !host.is_empty()
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !path.chars().any(|c| c.is_control() || c == ' ');
    ok.then_some((host, path))
}

/// GET `url` and return the body when the final status is 200 and the body is at most `max` bytes.
/// `accept` is sent as the Accept header; `user_agent` must name the app only (no personal data).
pub fn get(url: &str, accept: &str, user_agent: &str, max: usize) -> Result<Vec<u8>, HttpError> {
    let (host, path) = split(url).ok_or(HttpError::BadUrl)?;
    let ua = wz(user_agent);
    // SAFETY: every pointer below is a NUL-terminated buffer that outlives the call; handles are owned by `Handle`.
    unsafe {
        let session = check(WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        // resolve, connect, send, receive (ms)
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 60_000);
        let h = wz(host);
        let conn = check(WinHttpConnect(session.0, h.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let verb = wz("GET");
        let p = wz(path);
        let req = check(WinHttpOpenRequest(
            conn.0,
            verb.as_ptr(),
            p.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        // Never follow a redirect from HTTPS to HTTP (also the default; set explicitly).
        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        WinHttpSetOption(req.0, WINHTTP_OPTION_REDIRECT_POLICY, (&policy as *const u32).cast(), 4);
        let headers = wz(&format!("Accept: {accept}\r\n"));
        if WinHttpAddRequestHeaders(req.0, headers.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD) == 0 {
            return Err(last());
        }
        if WinHttpSendRequest(req.0, null(), 0, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(req.0, null_mut()) == 0
        {
            return Err(last());
        }
        let mut status = 0u32;
        let mut len = 4u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut len,
            null_mut(),
        ) == 0
        {
            return Err(last());
        }
        if status != 200 {
            return Err(HttpError::Status(status));
        }
        let mut body = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut got = 0u32;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut got) == 0 {
                return Err(last());
            }
            if got == 0 {
                break;
            }
            if body.len() + got as usize > max {
                return Err(HttpError::TooLarge);
            }
            body.extend_from_slice(&buf[..got as usize]);
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_https_urls() {
        assert_eq!(
            split("https://api.github.com/repos/a/b/releases?per_page=20"),
            Some(("api.github.com", "/repos/a/b/releases?per_page=20"))
        );
        assert_eq!(split("https://github.com"), Some(("github.com", "/")));
        assert_eq!(split("http://github.com/x"), None);
        assert_eq!(split("https://user@github.com/x"), None);
        assert_eq!(split("https://github.com:444/x"), None);
        assert_eq!(split("https://github.com/a b"), None);
        assert_eq!(split("https:///x"), None);
    }
}
