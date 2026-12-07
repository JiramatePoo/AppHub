//! Hidden child processes for system tools (DISM, MpCmdRun, store, powershell for one documented cmdlet): stdin
//! closed, stdout streamed line by line (`\r` redraws count as lines, for progress bars), time limit, kill only when
//! allowed. Executables are always given by full path from system locations, never looked up on PATH.

use std::io::Read;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    /// Exit code as unsigned; `None` when still running after the limit (left running, not killed).
    pub code: Option<u32>,
    pub timed_out: bool,
    /// Last non-empty line (for messages).
    pub last_line: String,
    /// All output (bounded to 1 MB, newest kept).
    pub text: String,
}

/// Longest piece passed on as one line (bytes).
const MAX_LINE: usize = 64 * 1024;

/// Tool output as text: UTF-8 when it is valid, else the OEM code page console tools write to pipes (DISM, MpCmdRun
/// on a localized Windows), so `last_line` shows words instead of U+FFFD.
fn decode(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => oem_to_string(b).unwrap_or_else(|| String::from_utf8_lossy(b).into_owned()),
    }
}

fn oem_to_string(b: &[u8]) -> Option<String> {
    use windows_sys::Win32::Globalization::{CP_OEMCP, MultiByteToWideChar};
    let len = i32::try_from(b.len()).ok()?;
    // SAFETY: sizes passed explicitly; the second call fills a buffer of the size the first one reported.
    unsafe {
        let n = MultiByteToWideChar(CP_OEMCP, 0, b.as_ptr(), len, std::ptr::null_mut(), 0);
        if n <= 0 {
            return None;
        }
        let mut w = vec![0u16; n as usize];
        let m = MultiByteToWideChar(CP_OEMCP, 0, b.as_ptr(), len, w.as_mut_ptr(), n);
        (m > 0).then(|| String::from_utf16_lossy(&w[..m as usize]))
    }
}

/// Runs `exe args`, calling `on_line` for every output line (split on `\r` and `\n`). `stop` is polled; when it or the
/// limit fires, the child is killed only if `killable`.
pub fn run(
    exe: &Path,
    args: &[&str],
    limit: Duration,
    killable: bool,
    stop: &dyn Fn() -> bool,
    on_line: &mut dyn FnMut(&str),
) -> std::io::Result<Ended> {
    let mut child =
        crate::spawn::spawn(exe, args, true, true).map_err(|e| std::io::Error::from_raw_os_error(e.0 as i32))?;
    let Some(mut out) = child.stdout.take() else {
        return Err(std::io::Error::other("no output pipe"));
    };
    let (tx, rx) = channel::<String>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match out.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    for &b in &buf[..n] {
                        if b == b'\r' || b == b'\n' {
                            if !pending.is_empty() {
                                let _ = tx.send(decode(&pending));
                                pending.clear();
                            }
                        } else {
                            pending.push(b);
                            // A tool writing a huge blob without line breaks: pass it on in pieces (bounded memory).
                            if pending.len() >= MAX_LINE {
                                let _ = tx.send(decode(&pending));
                                pending.clear();
                            }
                        }
                    }
                }
            }
        }
        if !pending.is_empty() {
            let _ = tx.send(decode(&pending));
        }
    });
    let start = Instant::now();
    let mut text = String::new();
    let mut last = String::new();
    let mut timed_out = false;
    let mut exit: Option<u32> = None;
    let mut exited_at: Option<Instant> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(line) => {
                on_line(&line);
                if !line.trim().is_empty() {
                    last = line.trim().to_string();
                }
                if text.len() > 1 << 20 {
                    // Cut on a character boundary: a cut inside a multi-byte character panicked (release aborts).
                    let mut cut = 1 << 19;
                    while !text.is_char_boundary(cut) {
                        cut += 1;
                    }
                    text.drain(..cut);
                }
                text.push_str(&line);
                text.push('\n');
            }
            Err(RecvTimeoutError::Disconnected) => {
                // Output ended (or the reader failed) while the tool may still run: keep honouring the limit, stop and
                // kill rules instead of waiting forever.
                loop {
                    if let Some(c) = child.wait_ms(250) {
                        exit = Some(c);
                        break;
                    }
                    if start.elapsed() > limit || stop() {
                        timed_out = start.elapsed() > limit;
                        if killable {
                            child.kill();
                            exit = child.try_wait();
                        }
                        break;
                    }
                }
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if exit.is_none()
            && let Some(c) = child.try_wait()
        {
            exit = Some(c);
            exited_at = Some(Instant::now());
        }
        // A grandchild can keep the pipe open after the tool exits: stop reading 3 s after the exit.
        if exited_at.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
            break;
        }
        if exit.is_none() && (start.elapsed() > limit || stop()) {
            timed_out = start.elapsed() > limit;
            if killable {
                child.kill();
                exit = child.try_wait();
            }
            break;
        }
    }
    Ok(Ended {
        code: exit,
        timed_out,
        last_line: last,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_lines_split_on_cr_and_lf() {
        let cmd = crate::paths::system_dir().join("cmd.exe");
        let mut lines = Vec::new();
        let e = run(
            &cmd,
            &["/d", "/c", "echo one& echo two"],
            Duration::from_secs(20),
            true,
            &|| false,
            &mut |l| lines.push(l.trim().to_string()),
        )
        .unwrap();
        assert_eq!(e.code, Some(0));
        assert_eq!(lines, vec!["one", "two"]);
        assert_eq!(e.last_line, "two");
    }

    #[test]
    fn long_non_ascii_output_never_panics() {
        // More than 1 MB of Thai text: the 1 MB trim used to cut inside a character (panic).
        let dir = std::env::temp_dir().join(format!("apphub-child-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("thai.txt");
        let line = "ทดสอบภาษาไทย ".repeat(40) + "\n";
        std::fs::write(&f, line.repeat(1100)).unwrap();
        let cmd = crate::paths::system_dir().join("cmd.exe");
        let fs = f.to_string_lossy().into_owned();
        let e = run(
            &cmd,
            &["/d", "/c", "type", &fs],
            Duration::from_secs(60),
            true,
            &|| false,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(e.code, Some(0));
        assert!(e.text.len() <= (1 << 20) + 64 * 1024);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn not_killable_is_left_running_after_the_limit() {
        let ping = crate::paths::system_dir().join("ping.exe");
        let e = run(
            &ping,
            &["-n", "4", "127.0.0.1"],
            Duration::from_millis(500),
            false,
            &|| false,
            &mut |_| {},
        )
        .unwrap();
        assert!(e.timed_out);
        assert_eq!(e.code, None);
    }
}
