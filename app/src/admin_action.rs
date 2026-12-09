//! `--admin <token>`: one admin action, elevated, without a window (ADR 0011). Started by the user window through the
//! no-prompt task (or a UAC prompt under Administrator Protection). The token was checked by `action::Request::parse`;
//! each action checks its own arguments again against fresh system data. Answers go to `run\result-<id>`, maintenance
//! runs publish `run\state`; after each write every App Hub user window gets a wake-up.

use apphub_core::action::{Action, Request};
use apphub_core::admin::{Outcome, result_path};
use apphub_core::layout::{CLASS_MAIN, run_dir};
use apphub_core::log;
use apphub_engine::Cancel;
use apphub_maintenance::run_state::{Kind, RunState};
use apphub_maintenance::{runner, settings};
use apphub_win::instance::{self, Claim};
use apphub_win::{files, window};
use std::time::{Duration, SystemTime};

/// Answers older than this are deleted at each helper start (nobody waits that long).
const RESULT_KEEP: Duration = Duration::from_secs(10 * 60);

fn write_result(id: u64, o: &Outcome) {
    if let Err(e) = files::write_atomic(&result_path(id), o.render().as_bytes()) {
        log::warn(&format!("admin: could not write the answer ({e})"));
    }
    window::wake_all(CLASS_MAIN);
}

/// Writes the run state for the user window (a failed write never affects the run) and wakes it.
fn publish_state(st: &RunState) {
    use std::sync::atomic::{AtomicBool, Ordering};
    // Logged once per process: it is written several times a second during a run.
    static WARNED: AtomicBool = AtomicBool::new(false);
    if let Err(e) = files::write_atomic(&run_dir().join("state"), st.render().as_bytes())
        && !WARNED.swap(true, Ordering::Relaxed)
    {
        log::warn(&format!(
            "admin: couldn't write the run state; the window can't follow this run ({e})"
        ));
    }
    window::wake_all(CLASS_MAIN);
}

fn clean_old_results() {
    let Ok(rd) = std::fs::read_dir(run_dir()) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > RESULT_KEEP);
        if !old {
            continue;
        }
        // Answers and temp files left by aborted writes. A "running" answer stays a day: a wall clock that jumped
        // forward must not delete the answer a window still waits for.
        let running = name.starts_with("result-")
            && std::fs::read(e.path()).is_ok_and(|b| b.starts_with(b"running"))
            && !e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_some_and(|age| age > Duration::from_secs(24 * 3600));
        if (name.starts_with("result-") && !running) || name.contains(".tmp") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Runs one admin action. Exit code 0 = answered (also when the answer is an error), 65 = not elevated.
pub fn run(req: Request, elevated: bool) -> i32 {
    let token = req.to_token();
    if !elevated {
        log::warn(&format!("refused --admin {token}: process is not elevated"));
        return 65;
    }
    // The sensors lease is renewed every 20 s: no answer file, no log lines per renewal (ADR 0013).
    if req.action == Action::Sensors {
        return apphub_performance::sensors::run();
    }
    clean_old_results();
    log::info(&format!("admin: action {token}"));
    write_result(req.id, &Outcome::Running);
    let _com = apphub_win::tasks::Com::init_mta();
    let r = match req.action {
        Action::RunDue => return run_maintenance(req.id, Kind::Manual, false),
        Action::RunAll => return run_maintenance(req.id, Kind::Manual, true),
        Action::Dry => return run_maintenance(req.id, Kind::Dry, true),
        Action::RunAuto => return run_maintenance(req.id, Kind::Auto, false),
        Action::Stop => stop(),
        Action::Auto(on) => settings::set_auto(on),
        Action::Set { id, value } => settings::apply(&id, value),
        Action::Defaults => settings::reset(),
        Action::Exclude(id) => apphub_updates::admin::exclude(&id),
        Action::Include(id) => apphub_updates::admin::include(&id),
        Action::Hide(id) => apphub_updates::admin::set_hidden(&id, true),
        Action::Unhide(id) => apphub_updates::admin::set_hidden(&id, false),
        Action::Drivers(on) => apphub_updates::admin::drivers(on),
        Action::Hold(on) => apphub_updates::admin::hold(on),
        // Startup apps left App Hub (2026-12-07); the token stays parseable for old windows.
        Action::Startup { .. } => Err("Startup apps are no longer part of App Hub".into()),
        Action::SelfUpdate(tag) => self_update(&tag),
        Action::Sensors => Ok(String::new()), // handled above
    };
    match &r {
        Ok(t) => log::info(&format!("admin: done: {t}")),
        Err(e) => log::warn(&format!("admin: failed: {e}")),
    }
    write_result(
        req.id,
        &match r {
            Ok(t) => Outcome::Ok(t),
            Err(e) => Outcome::Error(e),
        },
    );
    0
}

fn stop() -> Result<String, String> {
    if !apphub_core::install::maintenance_running() {
        return Err("No maintenance run is in progress".into());
    }
    std::fs::write(runner::stop_file(), b"stop").map_err(|e| e.to_string())?;
    Ok("Stopping. Installs that already started will finish first".into())
}

fn self_update(tag: &str) -> Result<String, String> {
    let _guard = match instance::claim_admin("SelfUpdate") {
        Ok(Claim::First(g)) => g,
        Ok(Claim::AlreadyRunning) => return Err("App Hub is already updating itself".into()),
        Err(e) => return Err(format!("couldn't check for other updates ({e})")),
    };
    // Hold "Run" during the swap so no maintenance run starts (and finds AppHub.exe missing) halfway.
    let _run = match instance::claim_admin("Run") {
        Ok(Claim::First(g)) => g,
        Ok(Claim::AlreadyRunning) => return Err("Maintenance is running. Try again when it finishes.".into()),
        Err(e) => return Err(format!("couldn't check for a maintenance run ({e})")),
    };
    apphub_selfupdate::admin_update(tag)
}

fn run_maintenance(id: u64, kind: Kind, all: bool) -> i32 {
    // One run at a time, shared with the sign-in auto-run.
    let _guard = match instance::claim_admin("Run") {
        Ok(Claim::First(g)) => g,
        Ok(Claim::AlreadyRunning) => {
            write_result(id, &Outcome::Error("A maintenance run is already in progress".into()));
            return 0;
        }
        Err(e) => {
            write_result(id, &Outcome::Error(format!("couldn't check for other runs ({e})")));
            return 0;
        }
    };
    // A stale stop request never stops this run; deleted right after claiming, so a Stop sent once the run is known
    // to be going is kept (the runner used to delete it later, after loading its settings).
    let _ = std::fs::remove_file(runner::stop_file());
    let mut answered = false;
    let r = runner::run(kind, all, Cancel::default(), &mut |st: &RunState| {
        publish_state(st);
        if !answered {
            answered = true;
            write_result(id, &Outcome::Ok(st.kind.started_text().into()));
        }
    });
    if let Err(e) = r {
        write_result(id, &Outcome::Error(e));
    }
    0
}
