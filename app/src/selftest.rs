//! Debug builds only (`--selftest`, started elevated through UAC): runs the admin-window checks of the plan without
//! clicks, through the same functions the buttons call, and undoes every change. Results: `selftest:` lines in the
//! admin log; exit code = number of failed checks. Never compiled into release builds.

use apphub_apps::{Action, QState, run_action};
use apphub_core::log;
use apphub_updates::policy;
use apphub_win::reg::{self, Root};
use apphub_win::{tasks, wua};
use apphub_winget::args::PinKind;
use apphub_winget::{rows, run};
use std::time::Duration;

struct T {
    failed: i32,
}

impl T {
    fn check(&mut self, name: &str, ok: bool, detail: &str) {
        log::line(
            if ok { "info" } else { "error" },
            &format!("selftest: {} {name}: {detail}", if ok { "PASS" } else { "FAIL" }),
        );
        if !ok {
            self.failed += 1;
        }
    }
}

fn wg(args: &[&str]) -> String {
    let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    run::winget()
        .ok()
        .and_then(|w| run::run(&w, &a, Duration::from_secs(300), true, &|| false).ok())
        .map(|o| o.text)
        .unwrap_or_default()
}

fn installed_version(id: &str) -> Option<String> {
    rows::parse_list(&wg(&["list", "--id", id, "--exact", "--disable-interactivity"]))
        .into_iter()
        .find(|r| r.id.eq_ignore_ascii_case(id))
        .map(|r| r.version)
}

fn pin_of(id: &str) -> Option<rows::PinType> {
    rows::parse_pins(&wg(&["pin", "list", "--disable-interactivity"]))
        .into_iter()
        .find(|p| p.id.eq_ignore_ascii_case(id))
        .map(|p| p.pin_type)
}

/// Asks Windows Update to read its policies again (a search re-reads them).
fn wu_scan() {
    let _ = tasks::on_mta(|| {
        wua::Session::new("AppHub")
            .and_then(|s| s.search("IsInstalled=0 and Type='Driver'"))
            .map(|v| v.len())
    });
}

pub fn run(elevated: bool) -> i32 {
    if !elevated {
        log::warn("selftest: refused, not elevated");
        return 65;
    }
    let mut t = T { failed: 0 };
    log::info("selftest: start");
    let key_was_missing = reg::key_missing(Root::LocalMachine, policy::KEY);

    // 1. Drivers policy (A2.5).
    let before = policy::policy_state();
    t.check(
        "drivers on",
        policy::set_drivers_excluded(true).is_ok() && policy::drivers_excluded(),
        "ExcludeWUDriversInQualityUpdate=1 written",
    );
    wu_scan();
    let after = policy::policy_state();
    t.check(
        "drivers read by Windows Update",
        after != before,
        &format!("PolicyState before {before:?}, after {after:?}"),
    );
    t.check(
        "drivers off",
        policy::set_drivers_excluded(false).is_ok() && !policy::drivers_excluded(),
        "value removed",
    );

    // 2. Version hold (A2.5): Home support check.
    let before = policy::policy_state();
    let ok = policy::set_feature_hold(true).is_ok();
    t.check(
        "version hold on",
        ok && policy::feature_hold().is_some(),
        &format!("held at {:?}", policy::feature_hold()),
    );
    wu_scan();
    let after = policy::policy_state();
    let honoured = after.iter().any(|s| {
        s.starts_with("TargetReleaseVersion")
            || s.starts_with("ProductVersion")
            || s.starts_with("TargetProductVersion")
    });
    log::info(&format!(
        "selftest: version hold PolicyState before {before:?}, after {after:?}; Home reads it: {honoured}"
    ));
    if !honoured {
        let _ = reg::set_dword(Root::LocalMachine, r"SOFTWARE\AppHub", "FeatureHoldUnsupported", 1);
        log::info(
            "selftest: version hold not reflected by Windows Update on this edition: control hidden (FeatureHoldUnsupported=1)",
        );
    }
    t.check(
        "version hold off",
        policy::set_feature_hold(false).is_ok() && policy::feature_hold().is_none(),
        "values removed",
    );
    let key_missing_now = reg::key_missing(Root::LocalMachine, policy::KEY);
    t.check(
        "policy key cleanup",
        key_missing_now == key_was_missing,
        &format!("key missing before {key_was_missing}, now {key_missing_now}"),
    );

    // 3. Windows Update hide/unhide (A2.5) on one non-mandatory update.
    let candidate = tasks::on_mta(|| {
        wua::Session::new("AppHub")
            .and_then(|s| s.search("IsInstalled=0 and IsHidden=0"))
            .map(|v| v.into_iter().find(|u| !u.mandatory).map(|u| (u.id, u.title)))
    });
    match candidate {
        Ok(Some((id, title))) => {
            let hid = tasks::on_mta(|| wua::Session::new("AppHub").and_then(|s| s.set_hidden_by_id(&id, true)));
            let is_hidden = tasks::on_mta(|| {
                wua::Session::new("AppHub")
                    .and_then(|s| s.search("IsInstalled=0 and IsHidden=1"))
                    .map(|v| v.iter().any(|u| u.id == id))
            });
            t.check("WU hide", hid.is_ok() && is_hidden == Ok(true), &title);
            let un = tasks::on_mta(|| wua::Session::new("AppHub").and_then(|s| s.set_hidden_by_id(&id, false)));
            let still = tasks::on_mta(|| {
                wua::Session::new("AppHub")
                    .and_then(|s| s.search("IsInstalled=0 and IsHidden=1"))
                    .map(|v| v.iter().any(|u| u.id == id))
            });
            t.check("WU unhide", un.is_ok() && still == Ok(false), &title);
        }
        Ok(None) => log::info("selftest: SKIP WU hide/unhide: no pending non-mandatory update right now"),
        Err(e) => t.check("WU search", false, &e.to_string()),
    }

    // 4. Apps round trip with the D7 apps (A2.4).
    if installed_version("jqlang.jq").is_none() {
        let (st, _) = run_action(&Action::Install {
            id: "jqlang.jq".into(),
            source: "winget".into(),
            version: None,
        });
        t.check("jq install", matches!(st, QState::Done(_)), &format!("{st:?}"));
    }
    let (st, _) = run_action(&Action::Rollback {
        id: "jqlang.jq".into(),
        source: "winget".into(),
        version: "1.8.1".into(),
    });
    let v = installed_version("jqlang.jq");
    t.check(
        "jq roll back to 1.8.1",
        matches!(st, QState::Done(_)) && v.as_deref() == Some("1.8.1"),
        &format!("{st:?}, installed {v:?}"),
    );
    t.check(
        "jq blocked after roll back",
        pin_of("jqlang.jq") == Some(rows::PinType::Blocking),
        &format!("{:?}", pin_of("jqlang.jq")),
    );
    let (st, _) = run_action(&Action::Install {
        id: "sharkdp.fd".into(),
        source: "winget".into(),
        version: None,
    });
    t.check(
        "fd install",
        matches!(st, QState::Done(_)) && installed_version("sharkdp.fd").is_some(),
        &format!("{st:?}"),
    );
    let (st, _) = run_action(&Action::Pin {
        id: "sharkdp.fd".into(),
        source: "winget".into(),
        kind: PinKind::Gating("10.*".into()),
    });
    t.check(
        "fd gating pin",
        matches!(st, QState::Done(_)) && pin_of("sharkdp.fd") == Some(rows::PinType::Gating),
        &format!("{st:?}"),
    );
    // Clean up: pins first, then both apps.
    for id in ["jqlang.jq", "sharkdp.fd"] {
        let _ = wg(&[
            "pin",
            "remove",
            "--id",
            id,
            "--exact",
            "--source",
            "winget",
            "--disable-interactivity",
        ]);
        let (st, _) = run_action(&Action::Uninstall {
            id: id.into(),
            source: "winget".into(),
        });
        t.check(
            &format!("{id} uninstall"),
            matches!(st, QState::Done(_)) && installed_version(id).is_none() && pin_of(id).is_none(),
            &format!("{st:?}"),
        );
    }

    log::info(&format!("selftest: done, {} failed", t.failed));
    t.failed
}
