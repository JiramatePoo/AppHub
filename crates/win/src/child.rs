//! Hidden child processes for system tools (DISM, MpCmdRun, store, powershell for one documented cmdlet): stdin
//! closed, stdout streamed line by line (`\r` redraws count as lines, for progress bars), time limit, kill only when
//! allowed. Executables are always given by full path from system locations, never looked up on PATH.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let mut out = child.stdout.take().expect("piped");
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
                                let _ = tx.send(String::from_utf8_lossy(&pending).into_owned());
                                pending.clear();
                            }
                        } else {
                            pending.push(b);
                        }
                    }
                }
            }
        }
        if !pending.is_empty() {
            let _ = tx.send(String::from_utf8_lossy(&pending).into_owned());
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
                    text.drain(..1 << 19);
                }
                text.push_str(&line);
                text.push('\n');
            }
            Err(RecvTimeoutError::Disconnected) => {
                if exit.is_none() {
                    exit = child.wait().ok().and_then(|s| s.code()).map(|c| c as u32);
                }
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if exit.is_none()
            && let Ok(Some(s)) = child.try_wait()
        {
            exit = s.code().map(|c| c as u32);
            exited_at = Some(Instant::now());
        }
        // A grandchild can keep the pipe open after the tool exits: stop reading 3 s after the exit.
        if exited_at.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
            break;
        }
        if exit.is_none() && (start.elapsed() > limit || stop()) {
            timed_out = start.elapsed() > limit;
            if killable {
                let _ = child.kill();
                exit = child.wait().ok().and_then(|s| s.code()).map(|c| c as u32);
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
