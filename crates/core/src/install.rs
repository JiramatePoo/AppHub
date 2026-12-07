//! `--install` / `--uninstall` (elevated). ADR 0004: exe in Program Files, all-users Start menu shortcut, uninstall
//! entry, both tasks. Every step is logged to the admin log; the first failure stops the install and is returned.

use crate::layout::*;
use crate::{log, task_xml};
use apphub_win::{files, instance, paths, process, reg, reg::Root, secure_dir, shortcut, tasks, token};
use std::path::Path;

/// Install result shown to the user by the non-elevated caller (through the exit code) and logged.
pub type Outcome = Result<(), String>;

/// Exit codes of the elevated `--install`/`--uninstall` process.
pub mod exit {
    pub const OK: i32 = 0;
    pub const FAILED: i32 = 2;
    pub const AUTO_RUNNING: i32 = 3;
    pub const NOT_ELEVATED: i32 = 4;
}

/// Prepares the admin-owned data folders (also used at every elevated start).
pub fn ensure_data_dirs() -> Outcome {
    secure_dir::ensure(&data_dir(), secure_dir::ADMIN_WRITE_USERS_READ).map_err(|e| format!("data folder: {e}"))?;
    secure_dir::ensure(&admin_log_dir(), secure_dir::ADMIN_WRITE_USERS_READ).map_err(|e| format!("log folder: {e}"))?;
    secure_dir::ensure(&run_dir(), secure_dir::ADMIN_WRITE_USERS_READ).map_err(|e| format!("run folder: {e}"))?;
    secure_dir::ensure(&data_dir().join("history"), secure_dir::ADMIN_WRITE_USERS_READ)
        .map_err(|e| format!("history folder: {e}"))?;
    secure_dir::ensure(&admin_temp_dir(), secure_dir::ADMIN_ONLY).map_err(|e| format!("temp folder: {e}"))?;
    Ok(())
}

fn step<T>(name: &str, r: Result<T, impl std::fmt::Display>) -> Result<T, String> {
    match r {
        Ok(v) => {
            log::info(&format!("install: {name}: ok"));
            Ok(v)
        }
        Err(e) => {
            let m = format!("{name}: {e}");
            log::error(&format!("install: {m}"));
            Err(m)
        }
    }
}

/// A maintenance run (manual helper or sign-in auto-run) is working: stopping it would cut DISM or winget off in the
/// middle (the manual helper has no window to close).
pub fn maintenance_running() -> bool {
    // Only the run itself: the sign-in window of 1.2.1 and earlier held "Auto" for as long as it stayed open, also when nothing ran.
    instance::admin_running("Run")
}

/// A self-update is replacing the exe: install and uninstall wait for it.
pub fn self_update_running() -> bool {
    instance::admin_running("SelfUpdate")
}

/// Stops other running AppHub copies of the installed exe (windows asked to close first, then terminated).
fn stop_running() {
    let pids = process::pids_of(&installed_exe());
    if !pids.is_empty() {
        let killed = process::stop(&pids, &[CLASS_MAIN, CLASS_ADMIN, CLASS_AUTO], 5000);
        log::info(&format!(
            "install: stopped {} running copies ({killed} terminated)",
            pids.len()
        ));
    }
}

/// Installs or repairs from `source` (normally the running exe).
pub fn install(source: &Path) -> Result<(), (i32, String)> {
    install_with(source, true)
}

/// `--post-update`: the new exe is already in place (self-update swap); the admin helper that started it and the user
/// window keep running (the user restarts into the new version), so other copies are not stopped. Re-registers tasks, shortcut and the uninstall entry for the new version.
pub fn post_update() -> Result<(), (i32, String)> {
    install_with(&installed_exe(), false)
}

fn install_with(source: &Path, stop_others: bool) -> Result<(), (i32, String)> {
    let fail = |m: String| (exit::FAILED, m);
    if !token::is_elevated() {
        return Err((exit::NOT_ELEVATED, "install needs administrator rights".into()));
    }
    if stop_others && (maintenance_running() || self_update_running()) {
        return Err((
            exit::AUTO_RUNNING,
            "maintenance or an App Hub update is running; install again when it has finished".into(),
        ));
    }
    log::info(&format!(
        "install: version {} from {}",
        crate::VERSION,
        source.display()
    ));
    if stop_others {
        stop_running();
    }

    let dir = install_dir();
    let target = installed_exe();
    step("create install folder", std::fs::create_dir_all(&dir)).map_err(fail)?;
    let same = source.to_string_lossy().eq_ignore_ascii_case(&target.to_string_lossy());
    if !same {
        let staged = dir.join("AppHub.exe.new");
        step("copy exe", std::fs::copy(source, &staged)).map_err(fail)?;
        if files::replace(&staged, &target).is_err() {
            // A copy still runs (or AV holds it): a running exe can be renamed, not overwritten.
            let old = dir.join("AppHub.old.exe");
            let _ = std::fs::remove_file(&old);
            step("move old exe aside", files::replace(&target, &old)).map_err(fail)?;
            step("move new exe in", files::replace(&staged, &target)).map_err(fail)?;
            let _ = files::delete_on_reboot(&old);
        } else {
            log::info("install: exe replaced");
        }
    }

    step("data folders", ensure_data_dirs()).map_err(fail)?;

    // COM for the shortcut (IShellLinkW) and the tasks below: one apartment for the whole install (1.3.0 created it
    // after the shortcut, which then failed with CO_E_NOTINITIALIZED and every self-update to 1.3.0 rolled back).
    let _com = tasks::Com::init();
    let programs = step("start menu folder", paths::common_programs()).map_err(fail)?;
    step(
        "start menu shortcut",
        shortcut::create(&programs.join(SHORTCUT_NAME), &target, "App Hub"),
    )
    .map_err(fail)?;
    let old_lnk = programs.join(OLD_SHORTCUT_NAME);
    if old_lnk.exists() && std::fs::remove_file(&old_lnk).is_ok() {
        log::info("install: removed the old AppHub shortcut");
    }

    let s = |n: &str, v: &str| reg::set_string(Root::LocalMachine, UNINSTALL_KEY, n, v);
    let d = |n: &str, v: u32| reg::set_dword(Root::LocalMachine, UNINSTALL_KEY, n, v);
    let quoted = format!("\"{}\"", target.display());
    step(
        "uninstall entry",
        s("DisplayName", "App Hub")
            .and(s("DisplayVersion", crate::VERSION))
            .and(s("Publisher", "JiramatePoo"))
            .and(s("InstallLocation", &dir.to_string_lossy()))
            .and(s("DisplayIcon", &format!("{quoted},0")))
            .and(s("UninstallString", &format!("{quoted} --uninstall")))
            .and(s("URLInfoAbout", "https://github.com/JiramatePoo/AppHub"))
            .and(d("NoModify", 1))
            .and(d("NoRepair", 1))
            .and(d(
                "EstimatedSize",
                (std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0) / 1024) as u32,
            )),
    )
    .map_err(fail)?;
    step(
        "settings key",
        reg::set_string(Root::LocalMachine, HKLM_KEY, "InstalledVersion", crate::VERSION).and(reg::set_string(
            Root::LocalMachine,
            HKLM_KEY,
            "InstallDir",
            &dir.to_string_lossy(),
        )),
    )
    .map_err(fail)?;
    // Tasks last: a self-update whose start check fails earlier puts the old exe back, and the old exe must still
    // find the task it registered (an old exe with the new normal-rights sign-in task refuses `--auto`).
    let user = token::session_user().ok_or_else(|| fail("cannot read the signed-in user".into()))?;
    // The auto-run is on after the first install that configures it; later repairs keep whatever the user chose.
    let configured = reg::get_dword(Root::LocalMachine, HKLM_KEY, "AutoRunConfigured") == Some(1);
    let auto_on = if configured {
        tasks::enabled(TASK_AUTO).unwrap_or(false)
    } else {
        true
    };
    if let Err(e) = reg::set_dword(Root::LocalMachine, HKLM_KEY, "AutoRunConfigured", 1) {
        // A later repair would then turn the auto-run back on even if the user turned it off.
        log::warn(&format!("install: couldn't note the auto-run choice ({e})"));
    }
    step(
        "task AppHub Admin",
        tasks::register(TASK_ADMIN, &task_xml::admin(&target, &user), &user),
    )
    .map_err(fail)?;
    step(
        "task AppHub Auto-run",
        tasks::register(TASK_AUTO, &task_xml::auto(&target, &user, auto_on), &user),
    )
    .map_err(fail)?;

    log::info("install: done");
    Ok(())
}

/// Removes everything `install` created. The running exe and its folder are deleted at the next restart when the
/// uninstall runs from the installed copy.
pub fn uninstall(running: &Path) -> Result<(), (i32, String)> {
    if !token::is_elevated() {
        return Err((exit::NOT_ELEVATED, "uninstall needs administrator rights".into()));
    }
    if maintenance_running() || self_update_running() {
        return Err((
            exit::AUTO_RUNNING,
            "maintenance or an App Hub update is running; uninstall when it has finished".into(),
        ));
    }
    log::info("uninstall: start");
    stop_running();
    let mut errors = Vec::new();
    let mut note = |name: &str, r: apphub_win::Result<()>| {
        if let Err(e) = r {
            log::error(&format!("uninstall: {name}: {e}"));
            errors.push(format!("{name}: {e}"));
        }
    };
    {
        let _com = tasks::Com::init();
        note("task AppHub Admin", tasks::delete(TASK_ADMIN));
        note("task AppHub Auto-run", tasks::delete(TASK_AUTO));
    }
    if let Ok(p) = paths::common_programs() {
        let _ = std::fs::remove_file(p.join(OLD_SHORTCUT_NAME));
        let lnk = p.join(SHORTCUT_NAME);
        if lnk.exists() {
            note(
                "start menu shortcut",
                std::fs::remove_file(&lnk).map_err(|e| apphub_win::WinError(e.raw_os_error().unwrap_or(0) as u32)),
            );
        }
    }
    note("uninstall entry", reg::delete_tree(Root::LocalMachine, UNINSTALL_KEY));
    note("settings key", reg::delete_tree(Root::LocalMachine, HKLM_KEY));
    log::info("uninstall: removing files");
    let _ = std::fs::remove_dir_all(data_dir());

    let dir = install_dir();
    let inside = running.starts_with(&dir);
    if inside {
        for f in ["AppHub.exe", "AppHub.old.exe", "AppHub.exe.new"] {
            let p = dir.join(f);
            if p.exists() {
                let _ = files::delete_on_reboot(&p);
            }
        }
        let _ = files::delete_on_reboot(&dir);
    } else if dir.exists() {
        note(
            "install folder",
            std::fs::remove_dir_all(&dir).map_err(|e| apphub_win::WinError(e.raw_os_error().unwrap_or(0) as u32)),
        );
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err((exit::FAILED, errors.join("; ")))
    }
}
