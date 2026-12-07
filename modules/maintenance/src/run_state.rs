//! State of a maintenance run, shared by the elevated runner (writes it) and the user window
//! (reads it) through `%ProgramData%\AppHub\run\state` (ADR 0011). Pure: no system calls.
//!
//! File format (tab separated, values escaped like run history; unknown lines ignored, so newer versions stay
//! readable):
//! ```text
//! state <TAB> 1 <TAB> <kind> <TAB> running|done <TAB> <start utc> <TAB> <end utc> <TAB> <beat> <TAB> <net> <TAB> <stopping 0|1>
//! row <TAB> <id> <TAB> <state> <TAB> <pct|-> <TAB> <title> <TAB> <detail>
//! reason <TAB> <restart reason>
//! run ...           (the history record so far, `apphub_engine::history` format, always last)
//! ```

use apphub_engine::history::{self, RunRecord, StepRecord, esc, unesc};
use apphub_engine::{Event, Status};
use apphub_ui::RowState;

/// What started the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Manual,
    Auto,
    Dry,
}

impl Kind {
    /// What the window calls a run of this kind ("Running (sign-in run)").
    pub fn noun(self) -> &'static str {
        match self {
            Kind::Manual => "manual run",
            Kind::Auto => "sign-in run",
            Kind::Dry => "test run",
        }
    }

    /// The helper's answer once the run started.
    pub fn started_text(self) -> &'static str {
        match self {
            Kind::Manual => "Run started",
            Kind::Auto => "Sign-in run started",
            Kind::Dry => "Test run started",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Kind::Manual => "manual",
            Kind::Auto => "auto",
            Kind::Dry => "dry",
        }
    }
    fn parse(s: &str) -> Option<Kind> {
        [Kind::Manual, Kind::Auto, Kind::Dry]
            .into_iter()
            .find(|k| k.word() == s)
    }
}

/// One step row as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowView {
    pub id: String,
    pub title: String,
    pub state: RowState,
    pub pct: Option<u8>,
    pub detail: String,
}

/// The whole run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunState {
    pub kind: Kind,
    pub running: bool,
    pub start_utc: i64,
    pub end_utc: i64,
    /// Bumped at every write; a reader that sees it unchanged for 30 s of its own clock calls the run interrupted.
    pub beat: u64,
    /// "offline" / "metered" while download steps are skipped or the auto-run waits for the network.
    pub net: Option<String>,
    pub stopping: bool,
    pub rows: Vec<RowView>,
    pub records: Vec<StepRecord>,
    pub restart: Vec<String>,
}

const VERSION: &str = "1";
/// Longest detail text kept per row (progress lines of tools can be long).
const MAX_DETAIL: usize = 300;

fn state_word(s: RowState) -> &'static str {
    match s {
        RowState::Waiting => "waiting",
        RowState::Running => "running",
        RowState::Ok => "ok",
        RowState::Warn => "warn",
        RowState::Failed => "failed",
        RowState::Skipped => "skipped",
    }
}

fn parse_state(s: &str) -> RowState {
    match s {
        "running" => RowState::Running,
        "ok" => RowState::Ok,
        "warn" => RowState::Warn,
        "failed" => RowState::Failed,
        "skipped" => RowState::Skipped,
        _ => RowState::Waiting,
    }
}

fn clip(s: &str) -> String {
    s.chars().take(MAX_DETAIL).collect()
}

impl RunState {
    pub fn new(kind: Kind, start_utc: i64, rows: Vec<RowView>) -> RunState {
        RunState {
            kind,
            running: true,
            start_utc,
            end_utc: 0,
            beat: 0,
            net: None,
            stopping: false,
            rows,
            records: Vec::new(),
            restart: Vec::new(),
        }
    }

    fn row(&mut self, id: &str) -> Option<&mut RowView> {
        self.rows.iter_mut().find(|r| r.id == id)
    }

    /// Applies one engine event (state only: logging, LastRun and history are the runner's side effects).
    pub fn apply(&mut self, e: &Event, now_utc: i64) {
        match e {
            Event::Started { id } => {
                if let Some(r) = self.row(id) {
                    r.state = RowState::Running;
                    r.detail = "Running...".into();
                }
            }
            Event::Progress { id, pct, text } => {
                if let Some(r) = self.row(id) {
                    r.pct = *pct;
                    r.detail = clip(text);
                }
            }
            Event::Log { .. } => {}
            Event::Finished { id, result, elapsed } => {
                let title = self.row(id).map(|r| r.title.clone()).unwrap_or_default();
                if let Some(r) = self.row(id) {
                    r.state = match result.status {
                        Status::Ok => RowState::Ok,
                        Status::Warn => RowState::Warn,
                        Status::Failed => RowState::Failed,
                        Status::Skipped(_) | Status::Cancelled => RowState::Skipped,
                    };
                    r.pct = None;
                    r.detail = clip(&match &result.status {
                        Status::Skipped(s) => format!("Skipped: {s}"),
                        Status::Cancelled => "Stopped".into(),
                        _ => result.summary.clone(),
                    });
                }
                if let Some(why) = &result.restart
                    && !self.restart.contains(why)
                {
                    self.restart.push(why.clone());
                }
                self.records.push(StepRecord {
                    id: id.to_string(),
                    title,
                    seconds: elapsed.as_secs(),
                    result: result.clone(),
                });
            }
            Event::Done => {
                self.running = false;
                self.end_utc = now_utc;
            }
        }
    }

    /// The history record of this run (for `history::save`).
    pub fn record(&self) -> RunRecord {
        RunRecord {
            start_utc: self.start_utc,
            end_utc: self.end_utc,
            kind: self.kind.word().into(),
            steps: self.records.clone(),
        }
    }

    pub fn render(&self) -> String {
        let mut o = format!(
            "state\t{VERSION}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            self.kind.word(),
            if self.running { "running" } else { "done" },
            self.start_utc,
            self.end_utc,
            self.beat,
            esc(self.net.as_deref().unwrap_or("-")),
            u8::from(self.stopping)
        );
        for r in &self.rows {
            o.push_str(&format!(
                "row\t{}\t{}\t{}\t{}\t{}\n",
                esc(&r.id),
                state_word(r.state),
                r.pct.map_or("-".to_string(), |p| p.to_string()),
                esc(&r.title),
                esc(&r.detail)
            ));
        }
        for why in &self.restart {
            o.push_str(&format!("reason\t{}\n", esc(why)));
        }
        o.push_str(&history::render(&self.record()));
        o
    }

    /// Parses a state file; `None` when the header is missing or broken.
    pub fn parse(text: &str) -> Option<RunState> {
        let mut lines = text.lines();
        let head: Vec<&str> = lines.next()?.split('\t').collect();
        let [tag, _version, kind, phase, start, end, beat, net, stopping, ..] = head.as_slice() else {
            return None;
        };
        if *tag != "state" {
            return None;
        }
        let mut s = RunState {
            kind: Kind::parse(kind)?,
            running: *phase == "running",
            start_utc: start.parse().ok()?,
            end_utc: end.parse().unwrap_or(0),
            beat: beat.parse().unwrap_or(0),
            net: Some(unesc(net)).filter(|n| n != "-"),
            stopping: *stopping == "1",
            rows: Vec::new(),
            records: Vec::new(),
            restart: Vec::new(),
        };
        let mut rest = String::new();
        for line in lines {
            if !rest.is_empty() || line.starts_with("run\t") {
                rest.push_str(line);
                rest.push('\n');
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["row", id, state, pct, title, detail, ..] => s.rows.push(RowView {
                    id: unesc(id),
                    title: unesc(title),
                    state: parse_state(state),
                    pct: pct.parse().ok().map(|p: u8| p.min(100)),
                    detail: unesc(detail),
                }),
                ["reason", why, ..] => s.restart.push(unesc(why)),
                _ => {}
            }
        }
        if let Some(r) = history::parse(&rest) {
            s.records = r.steps;
        }
        Some(s)
    }
}

/// Follows another process's run through its heartbeat, measured on this window's own monotonic clock (wall-clock
/// changes and sleep cannot make a live run look dead, or a dead one alive).
#[derive(Debug, Default)]
pub struct Liveness {
    last: Option<(u64, i64, std::time::Instant)>,
}

/// A run with no new heartbeat for this long is shown as interrupted.
pub const STALE_SECS: u64 = 30;

impl Liveness {
    /// Records the run seen now; returns true while it looks alive.
    pub fn alive(&mut self, s: &RunState) -> bool {
        if !s.running {
            self.last = None;
            return false;
        }
        let key = (s.beat, s.start_utc);
        match self.last {
            Some((b, st, at)) if (b, st) == key => at.elapsed().as_secs() < STALE_SECS,
            _ => {
                self.last = Some((key.0, key.1, std::time::Instant::now()));
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apphub_engine::{Skip, StepResult};
    use std::time::Duration;

    fn rows() -> Vec<RowView> {
        ["restore_point", "cleanup"]
            .iter()
            .map(|id| RowView {
                id: id.to_string(),
                title: format!("Title {id}"),
                state: RowState::Waiting,
                pct: None,
                detail: "Waiting".into(),
            })
            .collect()
    }

    #[test]
    fn events_render_and_parse_back() {
        let mut s = RunState::new(Kind::Manual, 1000, rows());
        s.apply(&Event::Started { id: "cleanup" }, 1001);
        s.apply(
            &Event::Progress {
                id: "cleanup",
                pct: Some(40),
                text: "ลบไฟล์\tชั่วคราว\nline two".into(),
            },
            1002,
        );
        assert_eq!(StateCheck::parse(&s), s);
        s.apply(
            &Event::Finished {
                id: "cleanup",
                result: StepResult::ok("freed 3 MB")
                    .with_change("Deleted Temp files")
                    .with_restart("Windows Update"),
                elapsed: Duration::from_secs(7),
            },
            1009,
        );
        s.apply(
            &Event::Finished {
                id: "restore_point",
                result: StepResult::skipped(Skip::NotDue),
                elapsed: Duration::from_secs(0),
            },
            1009,
        );
        s.net = Some("offline".into());
        s.stopping = true;
        s.beat = 9;
        s.apply(&Event::Done, 1010);
        let back = StateCheck::parse(&s);
        assert_eq!(back, s);
        assert!(!back.running);
        assert_eq!(back.end_utc, 1010);
        assert_eq!(back.restart, vec!["Windows Update".to_string()]);
        assert_eq!(back.records.len(), 2);
        assert_eq!(back.records[0].result.changes, vec!["Deleted Temp files".to_string()]);
        assert_eq!(back.rows[1].detail, "freed 3 MB");
    }

    struct StateCheck;
    impl StateCheck {
        fn parse(s: &RunState) -> RunState {
            RunState::parse(&s.render()).expect("parses")
        }
    }

    #[test]
    fn long_details_are_clipped_and_unknown_lines_ignored() {
        let mut s = RunState::new(Kind::Dry, 5, rows());
        s.apply(
            &Event::Progress {
                id: "cleanup",
                pct: Some(250),
                text: "x".repeat(5000),
            },
            6,
        );
        assert_eq!(s.rows[1].detail.chars().count(), MAX_DETAIL);
        let text = s.render().replace("row\t", "future\tline\nrow\t");
        let back = RunState::parse(&format!("{text}something new\n")).unwrap();
        assert_eq!(back.rows.len(), 2);
        assert_eq!(back.rows[1].pct, Some(100), "pct clamped when read");
    }

    #[test]
    fn broken_or_foreign_text_is_refused() {
        assert_eq!(RunState::parse(""), None);
        assert_eq!(RunState::parse("garbage"), None);
        assert_eq!(RunState::parse("state\t1\tnope\trunning\t1\t0\t0\t-\t0"), None);
        assert_eq!(RunState::parse("state\t1\tmanual\trunning"), None);
        // A newer header with more fields still parses.
        assert!(RunState::parse("state\t2\tauto\tdone\t1\t2\t3\t-\t0\textra").is_some());
    }

    #[test]
    fn liveness_uses_the_heartbeat() {
        let mut s = RunState::new(Kind::Auto, 1, rows());
        let mut l = Liveness::default();
        assert!(l.alive(&s));
        assert!(l.alive(&s), "same beat within 30 s is still alive");
        s.beat += 1;
        assert!(l.alive(&s));
        s.running = false;
        assert!(!l.alive(&s));
    }
}
