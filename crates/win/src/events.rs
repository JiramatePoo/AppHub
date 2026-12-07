//! Event Log queries (wevtapi). Returns provider, event id, UTC time and the first data value of each event.

use crate::wide::{from_wide, wz};
use crate::{Result, WinError};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, GetLastError};
use windows_sys::Win32::System::EventLog::*;

/// One event, from its XML rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub provider: String,
    pub id: u32,
    /// `SystemTime` attribute as written by Windows (ISO 8601 UTC).
    pub time: String,
    /// First `<Data>` value (for Application Error: the faulting application name).
    pub first_data: String,
}

struct EvtH(EVT_HANDLE);
impl Drop for EvtH {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: owned handle.
            unsafe { EvtClose(self.0) };
        }
    }
}

/// Runs an XPath query on a channel (e.g. `System`). An empty result is `Ok(vec![])`, never an error.
/// Writes a warning to the Windows Application log (source "AppHub", event 1). For the one case where App Hub's own log
/// can't be used: an elevated start refused because its admin folders can't be trusted. Best effort.
pub fn report_warning(message: &str) {
    let source = wz("AppHub");
    let text = wz(message);
    // SAFETY: strings NUL-terminated and alive for the call; the handle is closed below.
    unsafe {
        let h = RegisterEventSourceW(std::ptr::null(), source.as_ptr());
        if h.is_null() {
            return;
        }
        let strings = [text.as_ptr()];
        ReportEventW(
            h,
            EVENTLOG_WARNING_TYPE,
            0,
            1,
            std::ptr::null_mut(),
            1,
            0,
            strings.as_ptr(),
            std::ptr::null(),
        );
        DeregisterEventSource(h);
    }
}

pub fn query(channel: &str, xpath: &str, max: usize) -> Result<Vec<Event>> {
    let (c, q) = (wz(channel), wz(xpath));
    // SAFETY: local session; handles closed by EvtH.
    unsafe {
        let rs = EvtH(EvtQuery(
            0,
            c.as_ptr(),
            q.as_ptr(),
            EvtQueryChannelPath | EvtQueryReverseDirection,
        ));
        if rs.0 == 0 {
            return Err(WinError(GetLastError()));
        }
        let mut out = Vec::new();
        loop {
            let mut batch = [0isize; 16];
            let mut got = 0u32;
            if EvtNext(rs.0, batch.len() as u32, batch.as_mut_ptr(), 5000, 0, &mut got) == 0 {
                let e = GetLastError();
                if e == ERROR_NO_MORE_ITEMS {
                    break;
                }
                return Err(WinError(e));
            }
            for &h in batch.iter().take(got as usize) {
                let ev = EvtH(h);
                if out.len() < max
                    && let Some(xml) = render_xml(ev.0)
                {
                    out.push(parse_xml(&xml));
                }
            }
            if out.len() >= max {
                break;
            }
        }
        Ok(out)
    }
}

fn render_xml(h: EVT_HANDLE) -> Option<String> {
    let mut used = 0u32;
    let mut props = 0u32;
    // SAFETY: first call sizes the buffer, second fills it.
    unsafe {
        EvtRender(0, h, EvtRenderEventXml, 0, std::ptr::null_mut(), &mut used, &mut props);
        let mut buf = vec![0u16; (used as usize).div_ceil(2) + 1];
        if EvtRender(
            0,
            h,
            EvtRenderEventXml,
            (buf.len() * 2) as u32,
            buf.as_mut_ptr().cast(),
            &mut used,
            &mut props,
        ) == 0
        {
            return None;
        }
        Some(from_wide(&buf))
    }
}

fn attr(xml: &str, tag: &str, name: &str) -> String {
    let Some(i) = xml.find(&format!("<{tag} ")) else {
        return String::new();
    };
    let rest = &xml[i..];
    let end = rest.find('>').unwrap_or(rest.len());
    let el = &rest[..end];
    let key = format!("{name}='");
    let key2 = format!("{name}=\"");
    for k in [key, key2] {
        if let Some(j) = el.find(&k) {
            let v = &el[j + k.len()..];
            let q = k.chars().last().unwrap();
            return v[..v.find(q).unwrap_or(v.len())].to_string();
        }
    }
    String::new()
}

fn element(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let Some(i) = xml.find(&open) else { return String::new() };
    let rest = &xml[i..];
    let Some(gt) = rest.find('>') else { return String::new() };
    if rest[..gt].ends_with('/') {
        return String::new();
    }
    let body = &rest[gt + 1..];
    body[..body.find(&format!("</{tag}>")).unwrap_or(0)].to_string()
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Parses the fields AppHub needs from an event's XML.
pub fn parse_xml(xml: &str) -> Event {
    let id_text = element(xml, "EventID");
    Event {
        provider: attr(xml, "Provider", "Name"),
        id: id_text.trim().parse().unwrap_or(0),
        time: attr(xml, "TimeCreated", "SystemTime"),
        first_data: unescape(&element(xml, "Data")),
    }
}

/// XPath time filter for events newer than an ISO UTC time (`2026-12-07T00:00:00Z`).
pub fn since(iso_utc: &str) -> String {
    format!("TimeCreated[@SystemTime>='{iso_utc}']")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_application_error_xml() {
        let xml = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Application Error' Guid='{x}'/><EventID Qualifiers='0'>1000</EventID><TimeCreated SystemTime='2026-12-06T10:11:12.1234567Z'/></System><EventData><Data Name='AppName'>Unity &amp; Co.exe</Data><Data>x</Data></EventData></Event>";
        let e = parse_xml(xml);
        assert_eq!(e.provider, "Application Error");
        assert_eq!(e.id, 1000);
        assert_eq!(e.time, "2026-12-06T10:11:12.1234567Z");
        assert_eq!(e.first_data, "Unity & Co.exe");
    }

    #[test]
    fn missing_parts_are_empty() {
        let e = parse_xml("<Event><System><EventID>41</EventID></System></Event>");
        assert_eq!((e.id, e.provider.as_str(), e.first_data.as_str()), (41, "", ""));
    }

    #[test]
    fn live_query_on_this_pc_does_not_fail() {
        // Reading the System log works for normal users; zero matches is a normal empty result.
        let r = query(
            "System",
            &format!("*[System[EventID=999999 and {}]]", since("2000-01-01T00:00:00Z")),
            5,
        );
        assert_eq!(r, Ok(vec![]));
    }
}
