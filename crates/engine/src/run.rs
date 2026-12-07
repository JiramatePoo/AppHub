//! The scheduler: validates the plan, then starts each step on its own thread once its `after` steps have finished
//! and none of its locks is held by a running step. Ready steps start in list order.

use crate::{Cancel, Lock, Step, StepCtx, StepResult};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Engine events, in order of occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Started {
        id: &'static str,
    },
    Progress {
        id: &'static str,
        pct: Option<u8>,
        text: String,
    },
    Log {
        id: &'static str,
        text: String,
    },
    Finished {
        id: &'static str,
        result: StepResult,
        elapsed: Duration,
    },
    /// Every step has finished (or was cancelled before starting).
    Done,
}

/// A running engine: events to read, a cancel switch.
pub struct Handle {
    pub events: Receiver<Event>,
    pub cancel: Cancel,
}

pub struct Engine;

/// Plan problems found before anything runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    DuplicateId(&'static str),
    Cycle(Vec<&'static str>),
}

impl Engine {
    /// Checks ids are unique and `after` rules have no cycle (ids outside the plan are ignored).
    pub fn validate(steps: &[Arc<dyn Step>]) -> Result<(), PlanError> {
        let mut ids = HashSet::new();
        for s in steps {
            if !ids.insert(s.id()) {
                return Err(PlanError::DuplicateId(s.id()));
            }
        }
        // Kahn's algorithm over in-plan edges.
        let mut indeg: HashMap<&str, usize> = steps.iter().map(|s| (s.id(), 0)).collect();
        for s in steps {
            for a in s.after().iter().filter(|a| ids.contains(*a)) {
                let _ = a;
                *indeg.get_mut(s.id()).unwrap() += 1;
            }
        }
        let mut ready: Vec<&str> = indeg.iter().filter(|(_, d)| **d == 0).map(|(k, _)| *k).collect();
        let mut seen = 0;
        while let Some(id) = ready.pop() {
            seen += 1;
            for s in steps.iter().filter(|s| s.after().contains(&id)) {
                let d = indeg.get_mut(s.id()).unwrap();
                *d -= 1;
                if *d == 0 {
                    ready.push(s.id());
                }
            }
        }
        if seen != steps.len() {
            let mut stuck: Vec<&'static str> = steps
                .iter()
                .map(|s| s.id())
                .filter(|id| indeg.get(id).is_some_and(|d| *d > 0))
                .collect();
            stuck.sort();
            return Err(PlanError::Cycle(stuck));
        }
        Ok(())
    }

    /// Starts the run on a coordinator thread.
    pub fn start(steps: Vec<Arc<dyn Step>>, dry_run: bool) -> Result<Handle, PlanError> {
        Self::start_with(steps, dry_run, Cancel::default())
    }

    /// Like [Engine::start] with a cancel token made earlier (a runner that can be stopped before the engine starts,
    /// e.g. while it waits for the network).
    pub fn start_with(steps: Vec<Arc<dyn Step>>, dry_run: bool, cancel: Cancel) -> Result<Handle, PlanError> {
        Self::validate(&steps)?;
        let (tx, rx) = channel();
        let c2 = cancel.clone();
        std::thread::spawn(move || coordinate(steps, dry_run, tx, c2));
        Ok(Handle { events: rx, cancel })
    }

    /// Runs to the end on the calling thread's behalf and returns every event (tests, `--auto` summaries).
    pub fn run_blocking(steps: Vec<Arc<dyn Step>>, dry_run: bool) -> Result<Vec<Event>, PlanError> {
        let h = Self::start(steps, dry_run)?;
        let mut out = Vec::new();
        for e in h.events.iter() {
            let done = e == Event::Done;
            out.push(e);
            if done {
                break;
            }
        }
        Ok(out)
    }
}

enum Internal {
    Finished(usize, StepResult, Duration),
}

fn coordinate(steps: Vec<Arc<dyn Step>>, dry_run: bool, tx: Sender<Event>, cancel: Cancel) {
    let ids: HashSet<&'static str> = steps.iter().map(|s| s.id()).collect();
    let mut pending: Vec<usize> = (0..steps.len()).collect();
    let mut running: HashMap<usize, Vec<Lock>> = HashMap::new();
    let mut finished: HashSet<&'static str> = HashSet::new();
    let (itx, irx) = channel::<Internal>();

    loop {
        if cancel.is_cancelled() {
            // Steps not started yet never start.
            for i in pending.drain(..) {
                let _ = tx.send(Event::Finished {
                    id: steps[i].id(),
                    result: StepResult::cancelled(),
                    elapsed: Duration::ZERO,
                });
                finished.insert(steps[i].id());
            }
        }
        // Start every ready step, in list order.
        let mut k = 0;
        while k < pending.len() {
            let i = pending[k];
            let s = &steps[i];
            let deps_done = s.after().iter().all(|a| !ids.contains(a) || finished.contains(a));
            let held: HashSet<Lock> = running.values().flatten().copied().collect();
            let free = s.locks().iter().all(|l| !held.contains(l));
            if deps_done && free {
                pending.remove(k);
                running.insert(i, s.locks().to_vec());
                let _ = tx.send(Event::Started { id: s.id() });
                let step = Arc::clone(s);
                let ctx = StepCtx {
                    id: s.id(),
                    tx: tx.clone(),
                    cancel: cancel.clone(),
                    dry_run,
                };
                let itx = itx.clone();
                std::thread::spawn(move || {
                    let t = Instant::now();
                    // A panicking step must not stall the run: catch it and report a failure.
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step.run(&ctx)))
                        .unwrap_or_else(|_| StepResult::failed("the step crashed"));
                    let _ = itx.send(Internal::Finished(i, r, t.elapsed()));
                });
            } else {
                k += 1;
            }
        }
        if running.is_empty() && pending.is_empty() {
            let _ = tx.send(Event::Done);
            return;
        }
        if running.is_empty() {
            // Nothing runs and nothing can start: only possible with a lock/after deadlock, which validate rules out.
            for i in pending.drain(..) {
                let _ = tx.send(Event::Finished {
                    id: steps[i].id(),
                    result: StepResult::failed("could not be scheduled"),
                    elapsed: Duration::ZERO,
                });
            }
            let _ = tx.send(Event::Done);
            return;
        }
        // Wait for a step to finish (poll the cancel flag twice a second).
        match irx.recv_timeout(Duration::from_millis(500)) {
            Ok(Internal::Finished(i, r, elapsed)) => {
                running.remove(&i);
                finished.insert(steps[i].id());
                // Results are reported as the step returned them (a killable step that saw the cancel says so).
                let _ = tx.send(Event::Finished {
                    id: steps[i].id(),
                    result: r,
                    elapsed,
                });
            }
            Err(_) => continue,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Lock, Needs, Status, StepCtx};
    use std::sync::Mutex;

    /// Fake step: sleeps `ms`, records start/end order in a shared log.
    struct Fake {
        id: &'static str,
        ms: u64,
        locks: Vec<Lock>,
        after: Vec<&'static str>,
        log: Arc<Mutex<Vec<String>>>,
        panic: bool,
        killable: bool,
    }

    impl Step for Fake {
        fn id(&self) -> &'static str {
            self.id
        }
        fn title(&self) -> String {
            self.id.to_string()
        }
        fn needs(&self) -> Needs {
            Needs::default()
        }
        fn locks(&self) -> &[Lock] {
            &self.locks
        }
        fn after(&self) -> &[&'static str] {
            &self.after
        }
        fn killable(&self) -> bool {
            self.killable
        }
        fn run(&self, ctx: &StepCtx) -> StepResult {
            self.log.lock().unwrap().push(format!("start {}", self.id));
            if self.panic {
                panic!("boom");
            }
            ctx.progress(Some(50), "half");
            let end = Instant::now() + Duration::from_millis(self.ms);
            while Instant::now() < end {
                if self.killable && ctx.cancelled() {
                    self.log.lock().unwrap().push(format!("cancel {}", self.id));
                    return StepResult::cancelled();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            self.log.lock().unwrap().push(format!("end {}", self.id));
            if ctx.dry_run() {
                StepResult::ok("would do it")
            } else {
                StepResult::ok("done").with_change(self.id)
            }
        }
    }

    fn fake(
        log: &Arc<Mutex<Vec<String>>>,
        id: &'static str,
        ms: u64,
        locks: &[Lock],
        after: &[&'static str],
    ) -> Arc<dyn Step> {
        Arc::new(Fake {
            id,
            ms,
            locks: locks.to_vec(),
            after: after.to_vec(),
            log: log.clone(),
            panic: false,
            killable: true,
        })
    }

    fn pos(log: &[String], what: &str) -> usize {
        log.iter()
            .position(|l| l == what)
            .unwrap_or_else(|| panic!("{what} missing in {log:?}"))
    }

    #[test]
    fn same_lock_never_overlaps() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let steps = vec![
            fake(&log, "windows_update", 60, &[Lock::CbsServicing], &[]),
            fake(&log, "dism", 30, &[Lock::CbsServicing], &[]),
        ];
        Engine::run_blocking(steps, false).unwrap();
        let l = log.lock().unwrap();
        assert!(pos(&l, "end windows_update") < pos(&l, "start dism"), "{l:?}");
    }

    #[test]
    fn independent_steps_run_in_parallel() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let steps = vec![
            fake(&log, "a", 80, &[Lock::AppPackages], &[]),
            fake(&log, "b", 80, &[Lock::CbsServicing], &[]),
        ];
        let t = Instant::now();
        Engine::run_blocking(steps, false).unwrap();
        assert!(t.elapsed() < Duration::from_millis(150), "took {:?}", t.elapsed());
        let l = log.lock().unwrap();
        assert!(pos(&l, "start b") < pos(&l, "end a"), "{l:?}");
    }

    #[test]
    fn after_rule_orders_and_missing_ids_count_as_done() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let steps = vec![
            fake(
                &log,
                "defender_scan",
                10,
                &[Lock::Defender],
                &["defender_signatures", "not_in_this_run"],
            ),
            fake(&log, "defender_signatures", 40, &[], &[]),
        ];
        Engine::run_blocking(steps, false).unwrap();
        let l = log.lock().unwrap();
        assert!(pos(&l, "end defender_signatures") < pos(&l, "start defender_scan"));
    }

    #[test]
    fn cycles_and_duplicates_are_rejected() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let cyc = vec![
            fake(&log, "a", 1, &[], &["b"]),
            fake(&log, "b", 1, &[], &["a"]),
            fake(&log, "c", 1, &[], &[]),
        ];
        assert_eq!(Engine::validate(&cyc), Err(PlanError::Cycle(vec!["a", "b"])));
        let dup = vec![fake(&log, "a", 1, &[], &[]), fake(&log, "a", 1, &[], &[])];
        assert_eq!(Engine::validate(&dup), Err(PlanError::DuplicateId("a")));
        assert!(Engine::validate(&[]).is_ok());
    }

    #[test]
    fn empty_plan_finishes_immediately() {
        assert_eq!(Engine::run_blocking(Vec::new(), false).unwrap(), vec![Event::Done]);
    }

    #[test]
    fn dry_run_flag_reaches_steps_and_changes_nothing() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let ev = Engine::run_blocking(vec![fake(&log, "cleanup", 5, &[], &[])], true).unwrap();
        let fin = ev
            .iter()
            .find_map(|e| {
                if let Event::Finished { result, .. } = e {
                    Some(result.clone())
                } else {
                    None
                }
            })
            .unwrap();
        assert_eq!(fin.summary, "would do it");
        assert!(fin.changes.is_empty());
        assert!(ev.iter().any(|e| matches!(e, Event::Progress { pct: Some(50), .. })));
    }

    #[test]
    fn cancel_stops_pending_and_killable_but_not_installs() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let install: Arc<dyn Step> = Arc::new(Fake {
            id: "winget",
            ms: 150,
            locks: vec![Lock::AppPackages],
            after: vec![],
            log: log.clone(),
            panic: false,
            killable: false,
        });
        let steps = vec![
            install,
            fake(&log, "cleanup", 2000, &[], &[]),
            fake(&log, "store", 10, &[Lock::AppPackages], &[]),
        ];
        let h = Engine::start(steps, false).unwrap();
        std::thread::sleep(Duration::from_millis(40));
        h.cancel.cancel();
        let ev: Vec<Event> = h.events.iter().take_while(|e| *e != Event::Done).collect();
        let status = |id: &str| {
            ev.iter()
                .find_map(|e| match e {
                    Event::Finished { id: i, result, .. } if *i == id => Some(result.status.clone()),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(status("winget"), Status::Ok, "installs run to the end");
        assert_eq!(status("cleanup"), Status::Cancelled);
        assert_eq!(status("store"), Status::Cancelled, "never started");
        assert!(!log.lock().unwrap().contains(&"start store".to_string()));
    }

    #[test]
    fn a_panicking_step_is_reported_and_the_run_finishes() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let bad: Arc<dyn Step> = Arc::new(Fake {
            id: "bad",
            ms: 0,
            locks: vec![],
            after: vec![],
            log: log.clone(),
            panic: true,
            killable: true,
        });
        let ev = Engine::run_blocking(vec![bad, fake(&log, "next", 5, &[], &["bad"])], false).unwrap();
        assert!(
            ev.iter()
                .any(|e| matches!(e, Event::Finished { id: "bad", result, .. } if result.status == Status::Failed))
        );
        assert!(
            ev.iter()
                .any(|e| matches!(e, Event::Finished { id: "next", result, .. } if result.status == Status::Ok))
        );
    }
}
