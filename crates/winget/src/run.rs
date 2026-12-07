//! Running winget: hidden window, stdin closed (a prompt can never wait), stdout read on a thread (a full pipe can
//! never block winget), UTF-8 decoding, time limit. An installer started by winget can inherit the output pipe and
//! keep it open after winget exits: then the output is taken 3 s after the exit without the rest (old script rule).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Result of one winget run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// Process exit code as unsigned (winget codes are 0x8A15xxxx).
    pub code: u32,
    pub text: String,
    /// The time limit passed; the process was killed only when `kill_on_timeout` was set.
    pub timed_out: bool,
    /// Given up waiting while winget (and its installer) still runs: `code` is not an exit code then. Callers must not
    /// start the next install (two installers at once fail with MSI 1618).
    pub still_running: bool,
}

/// Why winget could not be run at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// App Installer missing or not registered for this user.
    NotFound,
    Start(String),
}

/// The winget executable (App Installer package, never PATH).
pub fn winget() -> Result<PathBuf, RunError> {
    apphub_win::package::winget_exe().ok_or(RunError::NotFound)
}

/// Runs `exe args`. `cancelled` is polled every 200 ms; when it returns true or the limit passes, the process is
/// killed only if `kill_on_timeout` (never for installs: an interrupted installer can break the app).
pub fn run(
    exe: &Path,
    args: &[String],
    limit: Duration,
    kill_on_timeout: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<Output, RunError> {
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut child = apphub_win::spawn::spawn(exe, &argv, true, true).map_err(|e| RunError::Start(e.to_string()))?;
    let buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let done = Arc::new(Mutex::new(false));
    let Some(mut out) = child.stdout.take() else {
        return Err(RunError::Start("no output pipe".into()));
    };
    let (b2, d2) = (Arc::clone(&buf), Arc::clone(&done));
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match out.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut b) = b2.lock() {
                        // Bound memory: winget outputs are small; keep the last 4 MB at most.
                        if b.len() > 4 << 20 {
                            b.drain(..1 << 20);
                        }
                        b.extend_from_slice(&chunk[..n]);
                    }
                }
            }
        }
        if let Ok(mut d) = d2.lock() {
            *d = true;
        }
    });
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        if let Some(c) = child.try_wait() {
            break Some(c);
        }
        if start.elapsed() > limit || cancelled() {
            timed_out = start.elapsed() > limit;
            if kill_on_timeout {
                child.kill();
                break child.try_wait();
            }
            // Not killable: keep waiting for it to finish on its own.
            if !kill_on_timeout && start.elapsed() > limit * 4 {
                break None;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    // Output reader: wait up to 3 s after the exit for the pipe to close.
    let exit_seen = Instant::now();
    while !*done.lock().unwrap_or_else(|e| e.into_inner()) && exit_seen.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let bytes = buf.lock().map(|b| b.clone()).unwrap_or_default();
    let still_running = status.is_none() && !kill_on_timeout;
    let code = status.unwrap_or(u32::MAX);
    Ok(Output {
        code,
        text: String::from_utf8_lossy(&bytes).into_owned(),
        timed_out,
        still_running,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_a_system_tool_and_captures_utf8() {
        let cmd = apphub_win::paths::system_dir().join("cmd.exe");
        let args: Vec<String> = ["/d", "/c", "echo hello"].iter().map(|s| s.to_string()).collect();
        let o = run(&cmd, &args, Duration::from_secs(20), true, &|| false).unwrap();
        assert_eq!(o.code, 0);
        assert!(o.text.contains("hello"));
        assert!(!o.timed_out);
    }

    #[test]
    fn exit_codes_survive_as_unsigned() {
        let cmd = apphub_win::paths::system_dir().join("cmd.exe");
        let args: Vec<String> = ["/d", "/c", "exit -1978335212"].iter().map(|s| s.to_string()).collect();
        let o = run(&cmd, &args, Duration::from_secs(20), true, &|| false).unwrap();
        assert_eq!(o.code, 0x8A15_0014);
    }

    #[test]
    fn time_limit_kills_when_allowed() {
        let ping = apphub_win::paths::system_dir().join("ping.exe");
        let args: Vec<String> = ["-n", "30", "127.0.0.1"].iter().map(|s| s.to_string()).collect();
        let t = Instant::now();
        let o = run(&ping, &args, Duration::from_millis(600), true, &|| false).unwrap();
        assert!(o.timed_out);
        assert!(t.elapsed() < Duration::from_secs(8));
    }

    #[test]
    fn missing_exe_is_a_start_error() {
        let r = run(
            Path::new(r"C:\definitely\not\here.exe"),
            &[],
            Duration::from_secs(1),
            true,
            &|| false,
        );
        assert!(matches!(r, Err(RunError::Start(_))));
    }

    #[test]
    fn real_winget_search_round_trip() {
        // Skipped where App Installer is missing (CI runner images may not have it).
        let Ok(wg) = winget() else { return };
        let a = crate::args::search("jqlang.jq").unwrap();
        let o = run(&wg, &a, Duration::from_secs(120), true, &|| false).unwrap();
        if o.code == 0 {
            assert!(crate::rows::parse_search(&o.text).iter().any(|r| r.id == "jqlang.jq"));
        }
    }
}
