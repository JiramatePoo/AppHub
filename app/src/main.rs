//! AppHub.exe: picks the mode from the command line (strict allow-list, `apphub_core::mode`) and runs it.
#![windows_subsystem = "windows"]
#![forbid(unsafe_code)]

mod admin_action;
mod auto_ui;
mod main_ui;
#[cfg(debug_assertions)]
mod selftest;

use apphub_core::install::{self, exit};
use apphub_core::layout::*;
use apphub_core::log;
use apphub_core::mode::{self, Mode};
use apphub_ui::{RunOptions, Show};
use apphub_win::instance::{self, Claim};
use apphub_win::{env, paths, process, token, window};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = paths::current_exe();
    let parsed = mode::parse(&args);
    let elevated = token::is_elevated();

    // Any elevated process, whatever its arguments (also refused ones), writes only to admin-owned places: appending
    // to a log in the user's folder would let a planted link redirect an elevated write (found at deploy point 1).
    if elevated {
        if let Err(e) = prepare_elevated() {
            // Untrusted admin folders: writing results, state, history or temp files through them could be redirected
            // by a user-made junction. Stop before doing anything; App Hub's log lives in those folders, so the reason
            // goes to the Windows Application log instead.
            apphub_win::events::report_warning(&format!(
                "App Hub stopped an admin action: its folders in ProgramData can't be trusted ({e}). Reinstall App Hub."
            ));
            std::process::exit(66);
        }
    } else {
        prepare_user_log();
    }

    let mode = match parsed {
        Ok(m) => m,
        Err(r) => {
            log::warn(&format!("refused command line: {r}"));
            std::process::exit(64);
        }
    };
    let code = match mode {
        Mode::User { measure } => run_user(measure),
        Mode::AdminAction(req) => admin_action::run(req, elevated),
        Mode::Auto => run_auto(elevated),
        #[cfg(debug_assertions)]
        Mode::SelfTest => selftest::run(elevated),
        #[cfg(not(debug_assertions))]
        Mode::SelfTest => 64,
        Mode::Install => run_install(&exe, elevated),
        Mode::Uninstall => run_uninstall(&exe, elevated),
        Mode::PostUpdate => run_post_update(elevated),
    };
    std::process::exit(code);
}

/// Elevated start (ADR 0003): trusted admin folders first, then a clean environment built from OS facts. `Err` when
/// the admin folders cannot be made trustworthy: the caller exits.
fn prepare_elevated() -> Result<(), String> {
    install::ensure_data_dirs()?;
    log::init(admin_log_dir().join("admin.log"));
    env::apply(&env::clean_vars(&env::gather(&admin_temp_dir())));
    // Left over from a self-update whose old exe was still running (ignored while it still runs).
    let old = install_dir().join(apphub_selfupdate::swap::OLD);
    if old.exists() && std::fs::remove_file(&old).is_ok() {
        log::info("selfupdate: removed the previous exe");
    }
    Ok(())
}

/// `--post-update` (started by the self-update in the admin helper, elevated): the new version's start check.
fn run_post_update(elevated: bool) -> i32 {
    if !elevated {
        log::warn("refused --post-update: process is not elevated");
        return 65;
    }
    log::info(&format!("post-update: version {}", apphub_core::VERSION));
    match install::post_update() {
        Ok(()) => 0,
        Err((code, m)) => {
            log::error(&format!("post-update: {m}"));
            code
        }
    }
}

fn prepare_user_log() {
    if let Some(dir) = user_dir() {
        let logs = dir.join("logs");
        if std::fs::create_dir_all(&logs).is_ok() {
            log::init(logs.join("apphub.log"));
        }
    }
}

fn run_user(measure: Option<PathBuf>) -> i32 {
    // COM apartment for the UI thread (task start, folder dialog).
    let _com = apphub_win::tasks::Com::init();
    let guard = if measure.is_none() {
        match instance::claim_user("Main") {
            Ok(Claim::AlreadyRunning) => {
                window::focus_existing(CLASS_MAIN);
                return 0;
            }
            Ok(Claim::First(g)) => Some(g),
            Err(e) => {
                log::warn(&format!("single instance unavailable: {e}"));
                None
            }
        }
    } else {
        None
    };
    let restart = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let code = apphub_ui::run(
        Box::new(main_ui::MainUi::new(restart.clone())),
        RunOptions {
            class: CLASS_MAIN,
            size: (920, 600),
            show: Show::Normal,
            measure,
        },
    );
    if restart.load(std::sync::atomic::Ordering::Relaxed) {
        // After a self-update: release the single-instance name first, or the new copy would only focus this one.
        drop(guard);
        log::info("restarting into the updated App Hub");
        if let Err(e) = process::spawn(&installed_exe(), &[]) {
            log::warn(&format!("could not restart App Hub ({e})"));
        }
    }
    code
}

/// `--auto` (task "AppHub Auto-run", at sign-in): runs the due steps in a window shown without taking focus, then stays open
/// with what changed. Nothing due: the window opens anyway and says when the next run is (owner's choice 2026-12-07).
fn run_auto(elevated: bool) -> i32 {
    if !elevated {
        log::warn("refused --auto: process is not elevated");
        return 65;
    }
    let _guard = match instance::claim_admin("Auto") {
        Ok(Claim::AlreadyRunning) => {
            log::info("auto: already running");
            return 0;
        }
        Ok(Claim::First(g)) => Some(g),
        Err(e) => {
            log::warn(&format!("auto: single instance unavailable ({e}); starting anyway"));
            None
        }
    };
    let due = apphub_maintenance::runner::due_ids(&apphub_maintenance::settings::load_config());
    if due.is_empty() {
        log::info("auto: nothing is due; window shows the next run");
    } else {
        log::info(&format!("auto: due steps {due:?}"));
    }
    let _com = apphub_win::tasks::Com::init();
    apphub_ui::run(
        Box::new(auto_ui::AutoUi::new(due.is_empty())),
        RunOptions {
            class: CLASS_AUTO,
            size: (860, 640),
            show: Show::NormalNoActivate,
            measure: None,
        },
    )
}

fn run_install(exe: &Path, elevated: bool) -> i32 {
    if !elevated {
        return match process::run_elevated_and_wait(exe, &["--install"]) {
            Ok(0) => {
                if let Err(e) = process::spawn(&installed_exe(), &[]) {
                    log::warn(&format!("install: could not start AppHub ({e})"));
                }
                0
            }
            Ok(c) if c == exit::AUTO_RUNNING as u32 => {
                window::message_box("App Hub", "Maintenance is running. Try again when it finishes.", true);
                c as i32
            }
            Ok(c) => {
                let log = admin_log_dir().join("admin.log");
                window::message_box(
                    "App Hub",
                    &format!("Install failed (code {c}).\nDetails: {}", log.display()),
                    true,
                );
                c as i32
            }
            Err(e) if e.0 == 1223 => {
                log::info("install: UAC prompt declined");
                1223
            }
            Err(e) => {
                window::message_box("App Hub", &format!("Couldn't start the installer: {e}"), true);
                1
            }
        };
    }
    let _guard = match instance::claim_admin("Install") {
        Ok(Claim::AlreadyRunning) => return 0,
        Ok(Claim::First(g)) => Some(g),
        Err(_) => None,
    };
    match install::install(exe) {
        Ok(()) => exit::OK,
        Err((code, msg)) => {
            log::error(&format!("install failed: {msg}"));
            code
        }
    }
}

fn run_uninstall(exe: &Path, elevated: bool) -> i32 {
    if !elevated {
        return match process::run_elevated_and_wait(exe, &["--uninstall"]) {
            Ok(0) => {
                window::message_box(
                    "App Hub",
                    "App Hub was uninstalled. Its folder will be deleted when you restart your PC.",
                    false,
                );
                0
            }
            Ok(c) => {
                window::message_box(
                    "App Hub",
                    &format!("Uninstall finished with problems (code {c})."),
                    true,
                );
                c as i32
            }
            Err(e) if e.0 == 1223 => 1223,
            Err(e) => {
                window::message_box("App Hub", &format!("Couldn't start the uninstaller: {e}"), true);
                1
            }
        };
    }
    let _guard = match instance::claim_admin("Install") {
        Ok(Claim::AlreadyRunning) => return 0,
        Ok(Claim::First(g)) => Some(g),
        Err(_) => None,
    };
    match install::uninstall(exe) {
        Ok(()) => exit::OK,
        Err((code, msg)) => {
            log::error(&format!("uninstall: {msg}"));
            code
        }
    }
}
