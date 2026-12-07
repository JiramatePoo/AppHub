//! Run history: one small text file per run (`<YYYYMMDDTHHMMSSZ>.run`), newest kept up to a limit. Read by the
//! Home dashboard and Maintenance > History; written by the elevated maintenance run into an admin-owned folder.
//!
//! Format (line based, tab separated, values escaped so a tab or newline in a message cannot break a record):
//! ```text
//! run <TAB> <start utc> <TAB> <end utc> <TAB> <kind: auto|manual|dry>
//! step <TAB> <id> <TAB> <status> <TAB> <seconds> <TAB> <title> <TAB> <summary>
//! change <TAB> <id> <TAB> <text>
//! restart <TAB> <id> <TAB> <reason>
//! freed <TAB> <id> <TAB> <bytes>
//! ```

use crate::{Skip, Status, StepResult};
use std::path::{Path, PathBuf};

/// One step's line in a run record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRecord {
    pub id: String,
    pub title: String,
    pub seconds: u64,
    pub result: StepResult,
}

/// One maintenance run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRecord {
    pub start_utc: i64,
    pub end_utc: i64,
    pub kind: String,
    pub steps: Vec<StepRecord>,
}

impl RunRecord {
    /// Every change of every step, in order (the "What changed" list).
    pub fn changes(&self) -> Vec<String> {
        self.steps
            .iter()
            .flat_map(|s| s.result.changes.iter().cloned())
            .collect()
    }
    /// Restart reasons, if any step needs one.
    pub fn restart_reasons(&self) -> Vec<String> {
        self.steps.iter().filter_map(|s| s.result.restart.clone()).collect()
    }
    pub fn freed_bytes(&self) -> u64 {
        self.steps.iter().map(|s| s.result.freed_bytes).sum()
    }
    /// Worst status word across steps (failed > warn > ok), ignoring skips.
    pub fn overall(&self) -> &'static str {
        let mut worst = "ok";
        for s in &self.steps {
            match s.result.status {
                Status::Failed => return "failed",
                Status::Warn => worst = "warn",
                _ => {}
            }
        }
        worst
    }
}

/// Escapes tabs, newlines and backslashes (tab-separated record lines).
pub fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// Reverses [esc].
pub fn unesc(s: &str) -> String {
    let mut o = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => o.push('\t'),
                Some('n') => o.push('\n'),
                Some('r') => o.push('\r'),
                Some(x) => o.push(x),
                None => {}
            }
        } else {
            o.push(c);
        }
    }
    o
}

fn status_text(s: &Status) -> String {
    match s {
        Status::Skipped(Skip::NotDue) => "skipped:notdue".into(),
        Status::Skipped(Skip::Offline) => "skipped:offline".into(),
        Status::Skipped(Skip::Metered) => "skipped:metered".into(),
        Status::Skipped(Skip::NotApplicable(r)) => format!("skipped:na:{}", esc(r)),
        other => other.word().into(),
    }
}

fn parse_status(s: &str) -> Status {
    match s {
        "ok" => Status::Ok,
        "warn" => Status::Warn,
        "cancelled" => Status::Cancelled,
        "skipped:notdue" => Status::Skipped(Skip::NotDue),
        "skipped:offline" => Status::Skipped(Skip::Offline),
        "skipped:metered" => Status::Skipped(Skip::Metered),
        s if s.starts_with("skipped:na:") => Status::Skipped(Skip::NotApplicable(unesc(&s[11..]))),
        _ => Status::Failed,
    }
}

pub fn render(r: &RunRecord) -> String {
    let mut o = format!("run\t{}\t{}\t{}\n", r.start_utc, r.end_utc, esc(&r.kind));
    for s in &r.steps {
        o.push_str(&format!(
            "step\t{}\t{}\t{}\t{}\t{}\n",
            esc(&s.id),
            status_text(&s.result.status),
            s.seconds,
            esc(&s.title),
            esc(&s.result.summary)
        ));
        for c in &s.result.changes {
            o.push_str(&format!("change\t{}\t{}\n", esc(&s.id), esc(c)));
        }
        if let Some(why) = &s.result.restart {
            o.push_str(&format!("restart\t{}\t{}\n", esc(&s.id), esc(why)));
        }
        if s.result.freed_bytes > 0 {
            o.push_str(&format!("freed\t{}\t{}\n", esc(&s.id), s.result.freed_bytes));
        }
    }
    o
}

/// Parses a record; `None` when the header is missing. Unknown lines are ignored (newer formats stay readable).
pub fn parse(text: &str) -> Option<RunRecord> {
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next()?.split('\t').collect();
    if head.len() < 4 || head[0] != "run" {
        return None;
    }
    let mut r = RunRecord {
        start_utc: head[1].parse().ok()?,
        end_utc: head[2].parse().ok()?,
        kind: unesc(head[3]),
        steps: Vec::new(),
    };
    for line in lines {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["step", id, status, secs, title, summary] => r.steps.push(StepRecord {
                id: unesc(id),
                title: unesc(title),
                seconds: secs.parse().unwrap_or(0),
                result: StepResult {
                    status: parse_status(status),
                    ..StepResult::ok(unesc(summary))
                },
            }),
            ["change", id, text] => {
                if let Some(s) = r.steps.iter_mut().rev().find(|s| s.id == unesc(id)) {
                    s.result.changes.push(unesc(text));
                }
            }
            ["restart", id, why] => {
                if let Some(s) = r.steps.iter_mut().rev().find(|s| s.id == unesc(id)) {
                    s.result.restart = Some(unesc(why));
                }
            }
            ["freed", id, bytes] => {
                if let Some(s) = r.steps.iter_mut().rev().find(|s| s.id == unesc(id)) {
                    s.result.freed_bytes = bytes.parse().unwrap_or(0);
                }
            }
            _ => {}
        }
    }
    Some(r)
}

/// File name for a run started at `start_utc` (sorts by time).
pub fn file_name(start_utc: i64) -> String {
    let iso = iso_compact(start_utc);
    format!("{iso}.run")
}

fn iso_compact(t: i64) -> String {
    // Days-to-civil (same algorithm as apphub-core::time, kept local to avoid a dependency).
    let days = t.div_euclid(86_400);
    let rem = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Writes a run into `dir` (atomic: temp file + rename) and keeps only the newest `keep` runs.
pub fn save(dir: &Path, r: &RunRecord, keep: usize) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(file_name(r.start_utc));
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, render(r))?;
    std::fs::rename(&tmp, &path)?;
    let mut runs = list(dir);
    runs.sort();
    let excess = runs.len().saturating_sub(keep);
    for old in runs.into_iter().take(excess) {
        let _ = std::fs::remove_file(old);
    }
    Ok(path)
}

/// Run files in `dir`, unsorted.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "run"))
                .collect()
        })
        .unwrap_or_default()
}

/// Newest run records first (unreadable files skipped), at most `max`.
pub fn load_recent(dir: &Path, max: usize) -> Vec<RunRecord> {
    let mut runs = list(dir);
    runs.sort();
    runs.reverse();
    runs.into_iter()
        .filter_map(|p| std::fs::read_to_string(p).ok().and_then(|t| parse(&t)))
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> RunRecord {
        RunRecord {
            start_utc: 1_796_601_600,
            end_utc: 1_796_602_000,
            kind: "auto".into(),
            steps: vec![
                StepRecord {
                    id: "winget".into(),
                    title: "App updates".into(),
                    seconds: 120,
                    result: StepResult::ok("2 apps updated")
                        .with_change("Git 2.56.0 -> 2.56.1")
                        .with_change("Name\twith tab\nand newline \\ backslash")
                        .with_restart("winget: restart to finish"),
                },
                StepRecord {
                    id: "restore_point".into(),
                    title: "Restore point".into(),
                    seconds: 0,
                    result: StepResult::skipped(Skip::NotApplicable("System Protection is off".into())),
                },
                StepRecord {
                    id: "cleanup".into(),
                    title: "Cleanup".into(),
                    seconds: 3,
                    result: StepResult::warn("locked files").with_freed(1234),
                },
                StepRecord {
                    id: "store".into(),
                    title: "Store".into(),
                    seconds: 0,
                    result: StepResult::skipped(Skip::Metered),
                },
            ],
        }
    }

    #[test]
    fn round_trip() {
        let r = sample();
        assert_eq!(parse(&render(&r)), Some(r));
    }

    #[test]
    fn summaries() {
        let r = sample();
        assert_eq!(r.changes().len(), 2);
        assert_eq!(r.restart_reasons(), vec!["winget: restart to finish".to_string()]);
        assert_eq!(r.freed_bytes(), 1234);
        assert_eq!(r.overall(), "warn");
    }

    #[test]
    fn garbage_and_unknown_lines() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("hello\nworld"), None);
        let r = parse("run\t1\t2\tmanual\nfuture\tline\nstep\ta\tweird\t1\tA\tx\n").unwrap();
        assert_eq!(
            r.steps[0].result.status,
            Status::Failed,
            "unknown status reads as failed, never as ok"
        );
    }

    #[test]
    fn file_names_sort_by_time_and_save_keeps_newest() {
        assert_eq!(file_name(1_796_601_600), "20261207T000000Z.run");
        let dir = std::env::temp_dir().join(format!("apphub-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for i in 0..5 {
            let mut r = sample();
            r.start_utc += i * 60;
            save(&dir, &r, 3).unwrap();
        }
        let recent = load_recent(&dir, 10);
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].start_utc, 1_796_601_600 + 240);
        let _ = std::fs::remove_dir_all(dir);
    }
}
