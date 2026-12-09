# Plan: AppHub, one lightweight Windows 11 app (full rewrite), single-session runbook

Date: 2026-12-07. Working name **AppHub**. **Status: COMPLETE 2026-12-07. Steps 0-14 done (Step 11 skipped by the owner); App Hub 1.0.1 installed and in use (1.0.1: auto-run window at every sign-in).**
Goal of this layout: one Claude Code session builds everything from Step 1 to Step 14 without stopping for decisions.
All decisions and approvals are collected in **Part A** at the start; Part B is the ordered runbook; Part C is reference.

**How Claude uses this file**
- Session start, and again after every context summary: read Part A and Part B only. Open a Part C section only when a step points to it.
- After each step: tick its box, update the Status line, commit (approval A2.1). The repo copy (`docs/PLAN.md`, from Step 1 on) is the live one;
  this desktop file then only points to it.
- Never ask a question that Part A already answers. Ask only when something breaks a decision here, then record the answer in A1.
- Blocked step (tool missing, test failing for an outside reason): note it under the step, continue with the next independent step, report at the end.

---

# Part A: everything needed from the user, collected before Step 1

## A1. Decisions (answer all at session start; Claude writes the answers here)

| # | Question | Default if you say "defaults" |
|---|---|---|
| D1 | Icon (Start menu, window, tray) | Microsoft Fluent Emoji "Toolbox" 3D (MIT; `app/icon/README.md`), `app/AppHub.ico` 16/24/32/48/256 px embedded as resource 1 (2026-12-07; ~39 KB of exe) |
| D2 | Schedule of each maintenance step (see table below) | the placeholder column |
| D3 | Project roots for the launcher | `C:\Works` |
| D4 | Global hotkey | `Win+Alt+H` (checked free on first run) |
| D5 | Tray icon on by default | off |
| D6 | Volume target for the Volume step | today's value from `maintenance.ps1` |
| D7 | Two small winget apps for the install/rollback/app-set tests | proposed by Claude at session start (small, harmless, not installed now), you confirm |
| D8 | Old scripts and shortcuts after cutover (Step 13) | keep them disabled (renamed "(old)") for rollback; delete later in a separate request |
| D9 | GitHub CLI | installed at Step 1 (`winget install --id GitHub.cli --exact`, one UAC prompt); user runs `gh auth login --web`, then `gh auth setup-git` |
| D10 | Commit author email (public repo) | GitHub noreply address, repo-local `git config user.email`; global config untouched |
| D11 | Administrator Protection (Windows 11, off on this PC: `TypeOfAdminApprovalMode=1`) | detect at start; when on, admin actions (ADR 0011) run through a normal UAC prompt instead of the task; elevated code never reads the caller's HKCU/LOCALAPPDATA/TEMP; winget steps run from the user process (ADR 0007) |

**Answers (2026-12-07):** all defaults. D6 = **10 %** (maintenance.ps1 `$TargetVolume = 10`). D7 = **jqlang.jq** (rollback 1.8.2 -> 1.8.1)
and **sharkdp.fd** (10.1.0 -> 10.0.0), neither installed. D9-D11 as in the table. Research notes: ADRs 0001-0008 and `docs/claude/rust-win32.md`.

Maintenance schedule (D2), due times stored as UTC in HKLM. Superseded by the owner: every step daily (2026-12-07), then every
8 hours (2026-12-08; choices off, 8 hours, daily, 2, 3 days, weekly, 2 weeks, 30 days). The original placeholders:

| Step | Placeholder |
|---|---|
| App updates (winget, Store) | every day |
| Windows Update | every day |
| Defender signature + quick scan | every day |
| Crash check | every day |
| Drive health | every day |
| Volume | every day |
| Restore point | before any install that day (Windows skips it within 24 h anyway) |
| Temp / thumbnail / Recycle Bin cleanup | every 3 days |
| Delivery Optimization cache + DISM component cleanup | weekly |

## A2. Approvals (one yes each, given once at session start; scope is exactly what is written)

**Approved 2026-12-07: all eight.**

1. **Commit and push to `main`** of `JiramatePoo/AppHub` after each step whose checks pass (public repo).
2. **Install to `C:\Program Files\AppHub`**, Start menu shortcut, uninstall entry, scheduled tasks "AppHub Admin" and "AppHub Auto-run" (UAC each deploy, see A3).
3. **Real (not dry-run) maintenance run** on this PC once, at Step 7 (updates apps, Windows, Defender, cleans Temp/Recycle Bin/DO cache, DISM cleanup).
4. **Install / uninstall / roll back the two D7 test apps** with winget (Steps 9 and 12), removed again at the end.
5. **Temporary policy writes for tests** (Step 8): set and then remove `ExcludeWUDriversInQualityUpdate` and the feature-version hold
   (`ProductVersion`/`TargetReleaseVersion`/`TargetReleaseVersionInfo`) to check Home edition behaviour; one WUA hide + unhide on a non-mandatory update.
6. **Startup toggle test** (Step 10): turn one harmless startup entry off and on again via StartupApproved, compared with Settings.
7. **GitHub Actions secret + releases** (Step 12): create the release workflow, publish test releases `v0.0.1-test` / `v0.0.2-test`
   (deleted afterwards), and the real `v1.0.0` at Step 13.
8. **Cutover** (Step 13): replace the "Claude Code" and "Maintenance" Start menu shortcuts with AppHub, disable the old shortcuts per D8 (no old scheduled task exists, checked 2026-12-07).
9. **Trying a change** (owner, 2026-12-07, replaces "always tag"): when a change is done, build, push, and open the local
   build (`target\release\AppHub.exe`, after closing the running App Hub). Tag `vX.Y.Z` and publish a release only when
   the owner asks (annotated "App Hub X.Y.Z: <summary>" on a green-CI commit, then watch `release.yml`).
   Before that final build: `tools/clean-stale.ps1` (stale build output of our crates; it cannot delete an exe that is open).

## A3. What only you can do (Claude prepares each one with exact instructions and waits)

| When | What | Why Claude cannot |
|---|---|---|
| Deploy points: end of Steps 2, 7, 10, 12, 13 | Click **Yes** on the UAC prompt of `AppHub.exe --install` (redeploy to Program Files) | UAC clicks are yours |
| Step 12 | Paste the Ed25519 private key (Claude generates it into a scratchpad file) into GitHub > Settings > Secrets > Actions as `APPHUB_SIGNING_KEY`; keep an offline copy (password manager / USB); Claude then deletes the file | secrets never typed by Claude |
| Step 14 (after the session's work) | Sign out/in, then Shut down + power on; then run `claude --continue` and say "check" | ends the session; the results are read afterwards from AppHub's log |

Admin-code testing between deploy points runs without elevation where possible (`--dry-run`, parsers, engine, UI in a test mode),
so you are needed only at the five deploy points. Plan for being near the PC at those times; Claude says in chat when one is coming.

---

# Part B: runbook

Every step ends with the **step check** (unless the step says otherwise): `cargo build --release`, `cargo test`, `cargo clippy -- -D warnings`,
`cargo fmt --check`, footprint gate (C9), update the folder `CLAUDE.md` maps and `docs/claude/` docs the step touched, tick the box, commit + push.
References like (C5.2) point to Part C.

- [x] **Step 0. Gate: Rust.** Done 2026-12-07: Rust 1.100.1, `windows-sys` 0.101, tile bench 236 KB / 2.33 MB private / 29 ms (C3.2).
- [x] **Step 1. Repo and docs.** Done 2026-12-07: CI green on first push (run 47741277973); gh 2.106.1 installed (D9); audit job on ubuntu. `git init` in `C:\Works\AppHub`, remote `https://github.com/JiramatePoo/AppHub` (public; Secret Protection +
  push protection on since 2026-12-07). Cargo workspace skeleton (C4), `.gitignore`, `.claude/rules/project-facts.md`, ADRs 0001-0008 +
  index (C5.8), CI workflow (C5.8), this plan as `docs/PLAN.md`.
  Record the Step 0 gotchas in `docs/claude/rust-win32.md`: `BOOL` not found under `Win32::Foundation` in `windows-sys` 0.101 (use `i32`);
  Rust 2024 refuses `format!` on a `static mut` (copy to a local first).
  *Done when:* CI is green on GitHub for the first push.
- [x] **Step 2. Core shell, widget kit basics, install.** Done 2026-12-07: exe 344 KB, first paint ~30 ms, 2.7 MB private; deploy point 1 passed (task runs from the normal token with no SD change; unknown/smuggled ids refused and logged; UIPI blocks posted input, error 5); fixed elevated logging into the user folder (incident in docs/claude/rust-win32.md); auto-run task registered disabled until Step 7. `crates/core`, `crates/ui`, `crates/win`; dark window < 60 ms, < 5 MB private RAM;
  `--install` / `--uninstall` (Program Files, Start menu, uninstall entry, **both scheduled tasks registered here**, AppHub Admin task with
  the page-id allow-list (C3.3)); elevated environment rebuild (C3.3); single instance per mode.
  *Done when:* **deploy point 1** (UAC): installed, Start menu opens the window, AppHub Admin task opens an empty admin page with no prompt,
  an unknown page id is refused and logged.
- [x] **Step 3. Launcher** Done 2026-12-07: parity incl. Unity icons (cold scan 0.5 s after texture-meta filter), multiple roots + missing-root header, right-click menu, real wt runs verified for `[x] a;b & c's`/Thai/emoji/`C:\`; screenshots 100 % and 150 % (debug `APPHUB_TEST_DPI`); 38 ms / 3.2 MB / 484 KB. Not testable here: wt missing (code path only), second monitor DPI change. (C5.1), full parity with `claude-pick.ps1`, unit tests (wt arguments, Unity GUID, Thai letter, cache).
  *Done when:* every edge case in C8 Launcher passes; screenshots at 100 % and 150 % look right.
- [x] **Step 4. Engine** Done 2026-12-07: 18 unit tests (locks, parallel, after, cycles, cancel vs non-killable, dry run, crash, due/clock rules, history round trip). Note: release `panic = "abort"`, so steps must not panic. (C4.2): phases from locks + `after`, dry-run, progress, cancel, log + run history, per-step due check (D2 schedule).
- [x] **Step 5. winget adapter** Done 2026-12-07: 23 tests on real captures (pins with empty/`>` versions, search, versions, error outputs) + synthetic upgrade table (Thai width, second table, cut-off id); exit codes verified against returnCodes.md; CLI-only in v1 (ADR 0005 amendment, no COM bindings). `crates/winget` (C3.4, C5.4): CLI table parser with captured real outputs (Thai/odd names, `> 3.22`,
  second table, error lines), COM search where available.
- [x] **Step 6. Maintenance steps** Done 2026-12-07: 11 steps; dry run matches `maintenance.ps1 -DryRun` on this PC (one bug found and fixed: unreadable SPP key read as "off"); link-safe delete suite 9 tests incl. junction swap race, redirected root, hard links, >260 chars (long-path bug found and fixed). (C5.2), one file each, each with `--dry-run`, compared with `maintenance.ps1 -DryRun` on this PC;
  link-safe delete port + its security tests (junction swap race, hard links, redirected root).
- [x] **Step 7. Auto-run** Done 2026-12-07: deploy point 2 ok, auto-run task enabled; real run (A2.3) 42 s, all 11 steps ok, history = log (KB2267602 installed, 530 MB freed). Drive counters bug (association needed) fixed, verify at deploy point 3. Reboot/sign-in test of `--auto` is Step 14. (C5.2): `--auto`, network wait, metered check, What changed window, restart-needed reasons + Restart now.
  *Done when:* **deploy point 2** (UAC), then the **one real run** (A2.3) from the Maintenance page; What changed matches the log.
- [x] **Step 8. Updates module** Done 2026-12-07 (code): pins verified on the CLI (add/overwrite with --force/remove; pins are per user, so pin changes live in the user window), WU hide by UpdateID, drivers policy and version hold with PolicyState check, WU history, Blocked list. **Pending at deploy point 3:** A2.5 policy tests on Home (drivers, version hold) and one WU hide/unhide (needs a pending non-mandatory update). (C5.3): winget pins first, then WUA hide/unhide, drivers policy, feature-version hold test on Home
  (A2.5; hide the control if Home ignores it), history, Blocked tab.
- [x] **Step 9. Apps module** Done 2026-12-07 (code): search/installed/app sets, admin queue with rollback, set file = winget export + `AppHub` key; `winget import` ignores the extra key (verified: jq 1.8.2 installed from a set). CI step imports the set on the clean runner (informational). **Pending at deploy point 3:** queue round trip with jq/fd (rollback jq to 1.8.1 + pin, uninstall both). (C5.4): search, installed list, install/uninstall queue in the admin window, rollback, app sets.
  Test round trip with the D7 apps (A2.4), plus `winget import` on the exported set (checks the extra-key question).
  Fresh-Windows test: **Windows Sandbox is not available on Home** (C8), so the fresh-PC check is done on the GitHub `windows-latest`
  runner for the parts that need no UI (set parsing, `winget import` of the set if winget is present there), the rest marked out of scope.
- [x] **Step 10. Home dashboard + Startup apps + Disk space finder** (C5.0, C5.5, C5.6). StartupApproved toggle verified against Settings
  (A2.6) before writes are enabled. *Done when:* **deploy point 3** (UAC); UIPI test: a normal-rights test program cannot click/type into the
  admin window.
  *Done 2026-12-07:* deploy point 3 installed; `--selftest` (debug only, one UAC) ran the Step 8-9 admin checks: drivers
  policy and hold write/remove ok, hold unsupported on Home (hidden), WU hide/unhide ok, drive health counters ok. winget
  refuses per-user packages elevated (0x8A15007D): Apps queue moved to the user window too (ADR 0009), round trip passed
  unelevated. Startup toggle matched Settings. UIPI: medium-integrity PostMessage to the admin window fails (error 5).
  Fixed: empty-text DrawTextW crash, COM re-entrancy (`tasks::on_mta`), 8.3 names in the safe-delete root check.
- [-] **Step 11. Shell features** (C5.7): tray, hotkey, Ctrl+K command box; app sets carrying AppHub settings.
  *Skipped 2026-12-07 by the owner (not needed). C5.7 stays as a possible later feature; D5 (tray) no longer applies.*
- [x] **Step 12. Self-update** (C5.9): keygen tool, hand-off of the key (A3), release workflow, Check for updates / Update now / Update from file,
  swap + rollback. Tests: bad signature, wrong hash, older version, new version that fails its start check (test releases, A2.7, deleted after).
  *Done when:* **deploy point 4** (UAC); update from `v0.0.1-test` to `v0.0.2-test` works through the UI.
  *Done 2026-12-07:* key made locally, pasted by the owner, file deleted. Release workflow signed v0.0.1-test and v0.0.2-test;
  deploy point 4 installed v0.0.1-test (byte-identical to the release); the owner updated to v0.0.2-test in the admin window
  (verify, swap, `--post-update` ok). Bad signature, wrong hash, older version, tag mismatch and failed start check (old exe
  restored) are unit-tested. Test releases and tags deleted. ed25519-compact + CNG SHA-256 instead of dalek (-67 KB, ADR 0008).
- [x] **Added 2026-12-07 (owner):** display name "App Hub" (internal ids unchanged); Maintenance settings in the admin window:
  per-step schedule (default daily; every 8 hours since 2026-12-08, can be off), volume (default 10 %), Temp age, drive warning limits, reset to defaults.
- [x] **Step 13. Cutover.** Tag `v1.0.0`, release, **deploy point 5** (UAC), switch Start menu shortcuts (A2.8), old scripts per D8,
  move `LastCrashCheck` from the old HKLM value; uninstall the D7 test apps; final footprint check on this PC (hard limits, C9).
  *Done 2026-12-07:* v1.0.0 released and installed through the self-update from 0.0.2-test (no UAC needed, so deploy point 5
  was not used); Start menu: "App Hub" (all users); old "Claude Code"/"Maintenance" shortcuts moved next to their scripts as
  "(old)" and the scripts renamed "(old)" (undo: rename back, move the shortcut to the Start menu). LastCrashCheck already
  migrated by the first run; D7 apps already removed. Footprint on this PC: window 40 ms, private RAM 3.3-4.0 MB, exe 944 KB.
- [x] **Step 14. Reboot checks (you, A3).** Sign out/in and Shut down + power on with the auto-run task; afterwards `claude --continue`:
  Claude reads the run history and closes the plan.
  *Done 2026-12-07:* owner signed out, shut down and powered on (System log: logoff 05:56:29Z, shutdown 05:56:30Z, boot
  05:57:11Z, sign-in 05:57:13Z). The auto-run task fired at 05:59:14Z (2 min after sign-in), exit 0, "nothing is due"
  (all steps ran at 04:22Z, daily schedule). A sign-out/in without reboot uses the same logon trigger (not run separately).

- [ ] **Added 2026-12-07 (owner): Material 3 Expressive restyle** (ADR 0010, `docs/claude/ui-design.md`): follows the
  Windows theme, accent, high contrast and animation settings; Material Symbols icons; spring motion; all windows.
  Baseline before the change: exe 967,168 B, first paint 39 ms, private 3.3 MB, GDI 28 / USER 18-20 flat over 100 page
  switches. Size per step:

  | Step | Exe (B) |
  |---|---|
  | Baseline | 967,168 |
  | First full build (tokens, HCT color, icons, motion, components) | 1,055,232 (over the gate) |
  | Own math instead of CRT pow/exp/log/trig (-38 KB) | 1,017,344 |

  After: first paint 44-47 ms, private 3.9-4.2 MB (Segoe UI Variable +0.65 MB), GDI 40 / USER 18-21 flat over 300 page
  switches, debug frame 2.6 ms median. Light/dark/high contrast/grey accent/150 % checked by screenshot (`tools/ui-shots.ps1`).
  Context menu corners: rounded since 1.1.5 (DWM small radius set on the `#32768` window from a CBT hook).

- [x] **Added 2026-12-07 (owner): one window + centered windows** (ADR 0011). No admin window: admin actions go
  through the no-prompt task as action tokens and answer through `%ProgramData%\AppHub\run`; maintenance runs headless
  (`runner.rs`) and publish `run\state` (the sign-in window too, until ADR 0012); update from folder removed. Windows open centered on
  the monitor under the mouse; per-monitor DPI v2 manifest embedded (the exe had none: it was DPI-unaware).
  Exe 1,041,408 B (7 KB under the gate: the next feature must make room). First paint 43 ms, private 4.1 MB.
  Deployed as v1.1.0 (released and self-updated 2026-12-07). **Pending:** check every action on the installed copy
  (ADR 0011 checks).

- [x] **Added 2026-12-07 (owner): smoother feel.** Frames paced by the display (`vsync.rs`, 121 frames/s measured at
  120 Hz; was a 16 ms timer, ~60 fps at best), smooth wheel/keyboard scrolling with the Windows lines-per-notch setting,
  edge bounce, Page Up/Down/Home/End, draggable scrollbar, press ripples, page fade-in (ADR 0010 amendment).
  Exe 1,047,552 B (1 KB under the gate: the next feature must make room first).

- [x] **Added 2026-12-07 (owner): expressive selection, app rows.** Connected buttons morph to the pill when selected
  (colors, check, 15 % press widening), progress values glide, text field focus fades. App rows (`Node::Entry`) on
  Startup, Apps and Updates: icon first (exe icon / Uninstall `DisplayIcon`), short name, one-line detail.
  `std::process::Command` replaced by `win::spawn` (-59 KB). Exe 1,010,176 B.
  Fixed in 1.1.3: endless frames after scrolling a long list (f32 spring tolerance), off-screen rows not painted,
  cached text measuring (13.6 -> 3.8 ms per frame at 400 rows), segmented labels no longer flash an ellipsis.
  Exe 1,015,296 B.
  1.1.4: usage-hint lines removed from every page (owner); a deselected button's fading check no longer shows
  outside its shape.

- [x] **Added 2026-12-07 (owner): common wording.** Every user-facing string reviewed against the Windows app writing
  style and Windows 11 Settings terms (contractions, "select", no "(s)" plurals via `names::count`, one "…", "Check for
  updates", "You're up to date", "Test run", "Install or repair", "security intelligence"). Rule for new text:
  `.claude/rules/ui-wording.md` (search common wording first).

- [x] **Added 2026-12-07 (owner): all options in Settings.** Settings tabs General / Claude Code / Maintenance / Updates;
  Maintenance options grouped (Auto-run, Schedule, Sound, Cleanup, Warnings, Exclusions with Include), Updates policies
  (drivers, version hold, links). Maintenance and Updates pages keep actions and status (no jump buttons).

- [x] **Added 2026-12-07 (owner): sorting.** "Sort by" menus (`Node::Sort`, Windows wording) on Startup apps (Name,
  Status, Source), Apps search (Best match, Name, Source) and installed (Name A-Z/Z-A, Updates first, Source), app updates
  (Name A-Z/Z-A), Disk space (Size, Name); choices saved in `settings.toml` (`sort_<list>`).

- [x] **Removed 2026-12-07 (owner): Home, Startup apps, Disk space** pages and their modules (`modules/home`, `startup`,
  `diskspace`; in git history before this change). Pages now: Claude Code, Maintenance, Updates, Apps, Settings. The admin
  token `startup.*` still parses (old windows) but the helper answers that Startup apps left App Hub. C5.0, C5.5 and C5.6
  below describe the removed pages.

- [x] **Removed 2026-12-07 (owner): App sets** (Apps tab, `sets.rs`, export job, `dialog::pick_json`, the CI import step
  and its fixture). The App sets parts of C5.4 below describe the removed feature.

- [x] **Removed 2026-12-07 (owner), each in its own commit:** Maintenance history list and last-run times, Run due steps /
  Test run buttons and due text on rows (one Run now), Windows Update history, jump-to-settings buttons, About's admin
  note / log path / always-shown repair button, release notes in the update section. Part C still describes some of
  them (run history, WU history, release notes).

- [x] **Review 2026-12-07 (6 reviewer agents, owner request), fixed:** elevated modes exit 66 when admin folders can't
  be trusted (owner + DACL, random aside names, `history` ensured); refusals use the "Run" mutex only; self-update holds
  "Run"; install waits for a self-update; random request ids; Stop checked on a timer; stale stop file deleted at claim;
  exclusion cap 500; result cleanup keeps live answers; 60 s start timeout. Process spawning: char-boundary trim (crash),
  `.bat`/`.cmd` and NUL refused, System32 working folder, no infinite wait, OEM decoding, line cap, winget
  `still_running`. UI: nav icons off by one, elastic edge rest value, scroll clamp after layout, capture loss, focus
  back from the text box, frame clock restart and backoff, wheel remainder, key repeat, pane-only hit testing, text box
  geometry only on change, legacy icon masks, local-only icon paths, segmented ripple corners, stacked row buttons,
  rounded page fade, progress keyed by step. Pages: stale-click index crash, Installed reload, settings file never
  overwritten after a failed read, quiet flag, −/+ at range ends, sort list pruning, Z-A ties, wording. Tooling:
  clean-stale safety, release cache key, ui-shots, unused code and features removed. Not done: modal-loop re-entrancy
  (latent), banners shared by page and Settings tab, Administrator Protection check of the task (ADR 0011).

- [x] **Logging 2026-12-07 (owner):** a refused elevated start (exit 66) writes a warning to the Windows Application
  log (source AppHub); the user log now records every admin answer (ok, error, timeout), settings file problems and failed
  saves, Apps search/list failures, Updates check failures and failed Settings/Store links (also shown as a banner); the
  admin log records failed writes of last-run times, the crash-check time, the run state (once), policy keys and the
  auto-run choice.

- [x] **Added 2026-12-09 (owner): Performance page** (ADR 0013, C5.10, `docs/claude/performance.md`). Usage of CPU,
  each GPU, memory and each disk, temperatures of GPUs and drives (no admin), CPU temperature on AMD Zen through the
  elevated sensors helper + PawnIO (offered as an Apps install when missing). Rows with flat bars (`Node::Meter`), nav
  icon `monitor_heart`. Exe 1,074,176 B at first (+58 KB incl. the 10.6 KB module): gate raised to 1.25 MB (owner).
  Page private RAM 7.3-7.6 MB in the first build (60 s measurement below). Owner installed PawnIO and the new build
  the same day (readings below); a side-by-side check with HWiNFO is still open. Intel CPU temperature and RAM
  temperature not done (ADR 0013).
  Same day (owner): page moved to second place (after Claude Code); temperature shown with the usage ("52 °C · 23%", temperature first since the same day);
  Memory row named after the modules (SMBIOS part number + brand) with the running speed; dedicated GPUs
  listed first; CPU row without a detail line (CCDs not shown), GPU detail "Memory 4.2 / 23.9 GB".
  Verified after installing PawnIO: Tctl 57-63 °C, CCD 1/2 40-55 / 36-45 °C on the 9950X. RAM: launcher start
  4.0-4.1 MB (unchanged), Performance 8.4-8.6 MB flat over 60 s, ~7.9 MB after leaving it (pdh.dll stays loaded).
  Review (5 agents, owner request): fixed a UAC prompt every 20 s when the admin task fails, a lost lease renewal,
  "didn't answer" flashes, PawnIO installed-but-not-running shown as missing, GPU "0%" without data, disk refresh on
  reused numbers, hard disks woken by temperature queries, JEDEC hex as RAM brand, sampling while minimized,
  bars gliding every second (~25 % of a core in repaints: now set at once), LGPL notices + source with each release (`THIRD-PARTY-NOTICES.md`); ADR 0013 amendment.

Not in this session (later, if wanted): WinGet Configuration export/apply (C5.4); measured startup impact per entry (C5.5);
screen reader support (C3.1); Authenticode signing (only if Smart App Control is turned on).

---

# Part C: reference

## C1. Goals and limits

1. One app, Start menu entry, dark UI like today's picker.
2. Modules: **Claude Code launcher**, **Maintenance**, **Updates** (block/unblock/pin/hide/defer), **Apps** (search/install/uninstall through winget, app sets for setting up a new PC), **Home**, **Startup**, **Disk space**, and future ones without touching the core.
3. Lightest possible: targets in C9 (exe < 1.25 MB since 2026-12-09, ADR 0013; was < 1 MB; window < 60 ms, < 5 MB private RAM for the launcher).
4. No PowerShell scripts left. External Windows tools are still called where Windows has no API for the job (C6).
5. Safety at least as strong as the reviewed `maintenance.ps1` (2026-11-15): elevated code never trusts anything a normal program can change.

## C2. What it replaces (read 2026-12-07)

- `%USERPROFILE%\.local\bin\claude-pick.ps1` (427 lines): tile picker for `C:\Works` folders + "General", Unity icons, opens Claude Code in Windows Terminal.
- `%LOCALAPPDATA%\Maintenance\maintenance.ps1` (1315 lines): restore point, drive health, crash check, volume, Windows Update, Store, winget, Defender scan, cleanup; 3 phases; hardened elevated environment.
- Start menu shortcuts "Claude Code" and "Maintenance", cache `%LOCALAPPDATA%\ClaudeCodePicker`, HKLM value `LastCrashCheck` (migrated, then removed).

This PC: Windows 11 **Home** 26H2 build 26300 (retail, not Insider), desktop (no battery), Fast Startup on, Smart App Control off,
winget 1.29 with pins already in use (Steam: Pinning; App Installer, Unity 2021/2022/2023/6000: Blocking), VS 18 with MSVC 14.52, .NET SDK 11,
Rust 1.100.1 (rustup 1.29.3, installed 2026-12-07 via winget).

## C3. Technology decisions (measured on this PC)

### C3.1 UI drawing: own small widget kit on **GDI + GDI+** (not Direct2D)

Same tile window with Thai labels, 3 runs, median, memory 2.5 s after showing:

| Drawing | Private RAM | Working set | Window | Thai |
|---|---|---|---|---|
| **GDI text (`DrawTextW`) + GDI+ shapes** | **2.2 MB** | 13.9 MB | 29 ms | correct shaping and word breaks |
| Direct2D + DirectWrite, software | 8.0 MB | 24.5 MB | 34 ms | correct |
| Direct2D + DirectWrite, GPU | 35.4 MB | 40.0 MB | 41 ms | correct |

Both GDI and DirectWrite broke a long Thai name at the same word boundary (ภาษา | ไทย) and placed tone marks correctly (screenshots checked).
GPU Direct2D costs ~33 MB for the graphics driver: not worth it for flat tiles and lists.
Immediate-mode toolkits (egui, Dear ImGui) are out: no complex-script shaping (Thai breaks).
Win32 common controls are out: no supported dark mode for buttons/checkboxes (only undocumented theme hacks).

Widget kit (retained, small): Window, Page, TileGrid, List (virtualized rows, checkbox, columns), Button, Toggle, ProgressBar,
Label, TextBox (Win32 EDIT inside, dark colors via `WM_CTLCOLOREDIT`), Menu (popup), in-window banner, ScrollView. Per-monitor DPI v2,
keyboard first (Tab/arrows/Enter/Esc), double-buffered painting. Accessibility (screen readers via UI Automation) is not in v1: known gap.

### C3.2 Language: **Rust** (windows crate), decided 2026-12-07

Measured window cost of plain Win32 code: C++ 101 KB exe / 2.8 MB private RAM; .NET Framework 4.8 23 MB; .NET 10 9.8 MB; .NET 10 Native AOT 18 MB exe (unsupported for WinForms); PowerShell today 89 MB.
**Rust measured 2026-12-07 (Step 0):** Rust 1.100.1, `windows-sys` 0.101, same GDI + GDI+ tile window
(13 tiles, Thai labels, dark title bar, per-monitor DPI v2, double-buffered): **exe 236 KB, private RAM 2.33 MB, working set 14.1 MB,
first paint 29 ms** (median of 3, warm-up discarded); `opt-level` "z" and "s" same size, "s" ~1 ms faster (noise level).
Thai shaping and leading-vowel skip checked on a screenshot. Bench source: `C:\Works\AppHub-bench` (throwaway, not in the repo).

Why Rust: the admin part parses untrusted text (winget/DISM output, file names), deletes files as admin and talks COM.
A memory bug there is a privilege-escalation bug. Rust removes that class; `cargo` gives workspaces, unit tests and dependency handling,
which matters for "scales with more features". Microsoft maintains the `windows` crate (Win32 + COM + WinRT).

Release profile: `opt-level = "s"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`,
static CRT (`+crt-static`). Use `windows-sys` for plain Win32 calls and `windows` only where COM/WinRT is needed (smaller, faster builds).

### C3.3 Process model: one exe, two privilege levels, no service

A normal window and an admin window cannot share a process; running everything as admin would make Claude Code admin too. A Windows service
would sit in memory all the time and widen the attack surface (pipe ACL races, confused deputy). So:

| Mode | Started by | Rights | Does |
|---|---|---|---|
| `AppHub.exe` | Start menu | user | Every page (one window, ADR 0011); sends admin actions |
| `AppHub.exe --admin <action token>` | on-demand scheduled task "AppHub Admin" run by the UI (**no UAC prompt**) | admin, no window | One action: maintenance run/stop/settings/auto-run, Updates hide/policies/exclusions, Startup machine-wide toggles, App Hub update |
| `AppHub.exe --auto` | Scheduled task "AppHub Auto-run" at sign-in | user (ADR 0012) | Main window on the Maintenance page; asks the admin helper (`run-auto`) for the due steps; "What changed" on the page |
| `AppHub.exe --install` / `--uninstall` | you, once (and at each deploy point) | admin | copy to Program Files, shortcut, tasks, uninstall entry |

- **Superseded 2026-12-07 by ADR 0011 (owner: one window, no prompts, no confirm):** the task runs one admin action
  without a window; answers come back through `%ProgramData%\AppHub\run`. Safeguard 1 below no longer holds (the
  accepted exposure is listed in ADR 0011); safeguards 3 and 4 still do (strict token allow-list, Program Files exe).
- **No-prompt admin, and how it stayed safe until ADR 0011:** "AppHub Admin" is a task with no trigger, run with highest privileges, only when you are signed in. The UI starts it through the Task Scheduler API (`IRegisteredTask::Run`) with one parameter: the page id. Any program running as you could also start that task, so:
  1. The task only **opens an admin window**; it never changes anything by itself. Every change (install, block, run maintenance, policy) needs your click inside that window.
  2. Windows' UI isolation (UIPI) stops normal-rights programs from sending clicks, keys or messages to an admin window, so they cannot click for you.
  3. The parameter is checked against a fixed list of page ids (`maintenance`, `updates`, `apps`, `startup`); anything else = window not opened, event logged. Install queues and set files are chosen inside the admin window (file dialog there), never passed in as arguments.
  4. The task's exe path is `C:\Program Files\AppHub\AppHub.exe` (admin-write only), so the task cannot be pointed at another file without admin rights.
  Recorded as an ADR (reverses the 2026-11-15 "UAC prompt stays" decision).
- One-shot admin actions: `AppHub.exe --admin <token>` with a strict allow-list parser (each action validates its own arguments; unknown = refuse), `crates/core/src/action.rs` (ADR 0011).
- **Install location `C:\Program Files\AppHub\` is required**, not `%LOCALAPPDATA%`: the elevated modes and the tasks run this exe, so only admins may be able to replace it (a task that runs a user-writable file gives every program you run free admin rights at the next sign-in).
- Admin-relevant settings (auto-run on/off, steps, cleanup rules) live in `HKLM\SOFTWARE\AppHub` (admin-write only). User settings (folders, look) in `%LOCALAPPDATA%\AppHub\settings.toml`. Elevated code never reads behavior from the user file.
- **Administrator Protection (D11, researched 2026-12-07):** available on Home since Oct 2026, off by default. When on, elevated processes run as a
  hidden System Managed Administrator Account (own SID, HKCU, profile) and no-prompt elevation is removed. AppHub reads `TypeOfAdminApprovalMode`
  (2 = on) and then uses `ShellExecuteExW` runas instead of the task; winget steps run from the user process (pins are per user).
- **Task details:** `AllowDemandStart=true` (false makes `Run` succeed silently and do nothing), action `--admin $(Arg0)`, interactive token,
  highest run level. Whether the normal token may `Run` it is checked at deploy point 1; fallback = task security descriptor granting the user
  SID read/execute only.
- **UIPI is a feature, not a boundary** (Project Zero 2026, UIAccess bypasses): every admin change also needs a confirm step; accepted residual
  risk recorded in ADR 0007.
- **Single instance:** user mode `Local\` mutex; admin/auto modes use a private namespace bounded by the Administrators SID, so a normal program
  cannot squat the name (Raymond Chen / Larry Osterman on mutex squatting).
- Elevated start rebuilds a safe environment like the script does: system paths from `GetSystemDirectoryW`, profile from the ProfileList key, private admin-only temp folder, child processes get a cleaned environment block.

### C3.4 Not chosen (and why)

WinUI 3 / WPF / Electron / Tauri: heavier runtimes. .NET: 4-10x the RAM. Windows service: always resident, bigger attack surface.
WinGet COM API for everything: installed 1.29 has search/upgrade (`FindPackages`, `UpgradePackageAsync`) but **no pin API** (checked in its winmd), and elevated use has reported crashes; used behind the same interface where useful.

## C4. Architecture (built to grow)

```
AppHub/                        cargo workspace (C:\Works\AppHub, git, not OneDrive)
  app/                       AppHub.exe: registers modules, main()
  crates/core/               app shell: modes, settings, logging, elevation, install, task registration
  crates/ui/                 widget kit (GDI/GDI+), theme, DPI, text (DrawTextW), icons
  crates/win/                safe wrappers: processes, registry, files (link-safe delete), COM init, WMI, event log, shell
  crates/engine/             step scheduler: phases, resource locks, progress, cancel, results, history
  crates/winget/             one winget adapter shared by apps, updates and maintenance (CLI + COM behind one interface)
  modules/launcher/          Claude Code launcher
  modules/maintenance/       maintenance steps (one file per step)
  modules/updates/           update sources + block/pin/hide UI
  modules/apps/              search/install/uninstall, rollback, app sets (new PC setup, incl. AppHub settings)
  tests/                     integration tests (dry-run engine, parsers, link-safety)
  tools/keygen/              Ed25519 key pair generator for release signing (writes outside the repo)
  docs/                      PLAN.md, decisions/ (ADRs), claude/ (area reference docs)
  .claude/rules/project-facts.md   always-loaded facts for Claude sessions
  .github/workflows/         ci.yml (build + tests + footprint gate), release.yml (build, sign manifest, publish)
```

### C4.1 Module contract (adding a feature = one new folder + one line in `app/`)

```
trait Module {
    fn id(&self) -> &'static str;            // "launcher", "maintenance", "updates"
    fn title(&self) -> String;  fn icon(&self) -> Icon;
    fn rights(&self) -> Rights;              // User | Admin | Mixed (view as user, change as admin)
    fn page(&mut self, ctx: &mut PageCtx) -> Page;    // builds widgets
    fn actions(&self) -> Vec<Action>;        // shown in menus / command palette / tray
    fn auto_steps(&self) -> Vec<Box<dyn Step>> { vec![] }   // joins the auto-run if the module wants
}
```

### C4.2 Step contract (maintenance and any future background job)

```
trait Step {
    fn id(&self) -> &'static str;   fn title(&self) -> String;
    fn needs(&self) -> Needs;              // admin, network
    fn locks(&self) -> &[Lock];            // CbsServicing, StoreInstall, MsiInstall, DeliveryOptCache, Audio...
    fn after(&self) -> &[&'static str];    // ordering: e.g. defender_scan after windows_update
    fn run(&self, ctx: &StepCtx) -> StepResult;   // ctx: progress(pct|unknown, text), cancel token, logger, dry_run, spawn()
    fn killable(&self) -> bool;            // false for installs and DISM: never killed, only left running
}
```

The engine replaces the hard-coded 3 phases with locks + `after` rules (same result as today, but a new step only declares what it touches):
restore point before any install; Windows Update and DISM both need `CbsServicing` (never together); Store and winget both touch app packages (never together);
Delivery Optimization cache cleanup never while Windows Update downloads; Defender scan after the signature update. Each step runs on its own thread;
child processes run hidden with stdin closed and output read asynchronously (as the script does today).

### C4.3 Update-source contract (Updates module)

```
trait UpdateSource {
    fn list(&self) -> Result<Vec<UpdateItem>>;            // id, name, current, available, kind, size, blocked state
    fn install(&self, items: &[ItemId], ctx: &StepCtx) -> StepResult;
    fn controls(&self, item: &UpdateItem) -> Vec<Control>; // what this source supports for this item
    fn apply(&self, item: &ItemId, c: Control) -> Result<()>;
    fn blocks(&self) -> Result<Vec<BlockEntry>>;           // everything currently blocked/pinned/hidden, for the "Blocked" tab
}
enum Control { Block, Unblock, Pin, PinVersion(String), Unpin, Hide, Unhide, IncludeOnce }
```

## C5. Modules

### C5.0 Home dashboard (first page), user rights

Cards: last maintenance run (time, result, open log), pending updates (count per source, link to Updates), drive health (worst disk, free space),
restart needed (reason + Restart now button), blocked/pinned count, auto-run state (on/off, next eligible run). Data is read lazily on a worker
thread; cards show "checking..." first, never block the window. Cheap reads only (no winget network call on every open: cached result from the last run/check, with its age).

### C5.1 Launcher (Claude Code), user rights

**Project roots are configurable** (Settings: one or more folders, default D3); tiles grouped by root when there is more than one, root missing = shown as a greyed header with "not found".
Everything `claude-pick.ps1` does, plus: per-monitor DPI, icons loaded on a background thread (window shows instantly with letter tiles),
single instance (second launch focuses the first), right-click: "Continue last session" (`claude --continue`), "Open folder".
Kept rules: `wt.exe -d "<dir>" "<claude.exe>"` through the shell (wt is an App Execution Alias), `;` escaped as `\;`, no trailing `\` before a quote
(`C:\` becomes `C:\.`), folder re-checked at click, fallback to a plain console without wt, `claude.exe` by full path.
Unity icon: project at depth 0/1, `m_BuildTargetIcons` GUID, `.meta` scan cached per project; PNG/JPG/BMP/GIF via GDI+, others fall back.
Thai letter tile skips leading vowels U+0E40-0E44 and keeps the whole grapheme cluster (already working in the Step 0 bench).

### C5.2 Maintenance, admin rights

One file per step. Native API where Windows has one, otherwise the documented tool:

| Step | How | Notes |
|---|---|---|
| Restore point | `SRSetRestorePointW` (srclient.dll) | Windows skips it if one exists from the last 24 h (default `SystemRestorePointCreationFrequency` 1440 min); System Protection off = skip with note |
| Drive health | WMI `ROOT\Microsoft\Windows\Storage`: `MSFT_PhysicalDisk` (HealthStatus), `MSFT_StorageReliabilityCounter` (Temperature, Wear %) + free space | read-only |
| Crash check | Event Log API (`EvtQuery`): Kernel-Power 41, EventLog 6008, BugCheck 1001, Application Error 1000/1002 since last check | last-check time in HKLM (admin-only) |
| Volume | Core Audio `IAudioEndpointVolume::SetMasterVolumeLevelScalar` on the default output | target % = D6 |
| Windows Update | WUA COM: `IUpdateSearcher` with `IsInstalled=0 and Type='Software' and IsHidden=0`, skip the Upgrades (feature update) category, skip BrowseOnly (optional/preview); download + install; `RebootRequired` | same rules as today |
| Store apps | `store` CLI (as today), fallback MDM WMI `UpdateScanMethod` | parsed like today |
| winget apps | `winget.exe upgrade` per package with exact id, source and version (never jumps a gating pin); pinned/blocked skipped; App Installer last | no JSON output exists: keep the proven table parser, covered by tests with real captured outputs |
| Defender | `MpCmdRun.exe` from the newest `ProgramData\Microsoft\Windows Defender\Platform\<version>` folder (fallback Program Files): `-SignatureUpdate`, then `-Scan -ScanType 1` | Defender off or replaced = skip with note |
| Cleanup | own link-safe delete (handles opened without following reparse points, final path checked inside the root, hard links skipped; port of the script's reviewed logic): Temp files older than 1 day, thumbnail cache (locked files skipped); Recycle Bin via `SHEmptyRecycleBinW`; Delivery Optimization cache via the documented `Delete-DeliveryOptimizationCache` (no other documented API); DISM `dism.exe /Online /Cleanup-Image /StartComponentCleanup` with progress (no public DISM API for it) | DISM never killed, time-limited wait |

**Per-step frequency** (admin settings): each step has its own interval (D2) and the auto-run only includes steps that are due.
"Run everything now" stays on the manual page. Due times stored as UTC in HKLM.

**No holding (decided 2026-12-07):** the auto-run starts right at sign-in (no task delay since 1.0.2, owner 2026-12-07) whatever you are doing (games, builds,
full-screen apps); it never waits. Metered connection (`INetworkCostManager::GetCost`, cost level masked from the flags; anything but
"unrestricted" = metered): the download steps are skipped and the offline steps run, shown as "skipped: metered" in What changed.

**No notifications (decided 2026-12-07).** After the run the Maintenance page (since ADR 0012; before, the auto-run window) shows a **"What changed"** summary:
apps updated (from -> to version), Windows updates installed, space freed per cleanup step, restore point made, drive health warnings,
new crashes found, steps skipped and why (metered, offline, not due), restart needed + reason with a Restart now button.
You close it. The same summary is kept in the run history (Home dashboard, Maintenance > History).

**Restart needed:** AppHub shows why (Windows Update `RebootRequired`, winget "restart to finish", pending file
renames, CBS reboot pending) and offers only *Restart now* (confirm dialog, warns to save work). No timed or scheduled restarts (decided 2026-12-07).
Never restarts without your choice.

Auto-run (`--auto`, from the scheduled task): runs the due steps (nothing due: the window still opens at every sign-in and says when the next run is, changed
2026-12-07 by the owner), waits up to ~3 min for internet
(offline: run the offline steps, mark the rest "skipped: offline"). Since ADR 0012 (2026-12-08) the task has normal rights and opens the main
window on the Maintenance page without stealing focus; the page asks the admin helper (`run-auto`) for the due steps and shows the
"What changed" summary. Never restarts the PC.
Task: At log on of this user, no delay (1.0.2), normal rights since ADR 0012 (was: highest privileges), only when you are signed in (window in your session),
no execution time limit (a limit would kill it mid-install), ignore a new instance if one runs. "At startup" triggers are not used:
they run before sign-in (no window) and do not fire after Shut down + power on with Fast Startup.
Registered through the Task Scheduler COM API by `--install`; the Settings page can turn it on/off (admin).

### C5.3 Updates (block, unblock, pin and more), view as user, changes as admin

One list of everything that can update, grouped by source, with a **Blocked** tab showing every active block in one place.

| Source | Supported controls | How | Limits found |
|---|---|---|---|
| winget apps | Pin (skip in `upgrade --all`), Block (no upgrade until removed), Pin to version range (`1.2.*`, gating), Unpin, Include once (`--include-pinned`) | `winget pin add/remove/list` (documented); upgrade honors pins | pins are per user; a pinned app can still update itself or via the Store |
| Windows Update (quality, .NET, Defender) | Hide / Unhide a specific update | WUA `IUpdate::put_IsHidden` (admin only) | mandatory updates cannot be hidden (documented error) |
| Drivers via Windows Update | Hide one driver update; "Never include drivers" switch | WUA hide (driver search `Type='Driver'`); policy `ExcludeWUDriversInQualityUpdate` (HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate) | one user report of a driver still arriving with the policy set: show what the policy is, verify on this PC |
| Feature updates (version jumps) | Stay on current version | policy `ProductVersion` + `TargetReleaseVersion` + `TargetReleaseVersionInfo` | **Home edition support not confirmed** (Microsoft's CSP page lists Pro/Enterprise/Education): tested in Step 8, else the control is hidden |
| Pause all Windows updates | Pause up to the Windows maximum | open Settings > Windows Update (no documented API); never edit undocumented `UX\Settings` values | show remaining pause time if readable |
| Microsoft Store apps | none per app | Windows 11 allows only pausing **all** Store updates (max 5 weeks) in the Store app; per-app blocks need MDM (not on Home) | show as "not possible per app" with a link to Store settings |

Also included: update **history** (WUA `QueryHistory`, winget/Store results from AppHub's own log), "what will the next run install"
preview, per-app exclusion from auto-run (AppHub's own list, admin-stored), release-notes link when winget has one.
Every block/unblock is logged (who/when/what) and reversible from the Blocked tab.

### C5.4 Apps (search, install, uninstall, new PC setup), view as user, installs in one elevated batch

Tabs: **Search** | **Installed** | **App sets**.

- **Search:** type a name, results list (name, id, version, source winget/msstore, publisher), details pane (description, homepage, license, release notes link when the manifest has them). Data from the WinGet COM API `FindPackagesAsync` in the normal-user process (structured, no text parsing); fallback `winget search` + the shared table parser. Search runs on a worker thread, results stream in, typing cancels the previous search.
- **Installed:** everything Windows lists, matched to winget ids where possible; columns: version, update available, pin state (from Updates), source. Actions: Uninstall, Pin/Block (jumps to Updates controls), Open install folder, **Roll back**.
- **Roll back:** pick an older version from `winget show <id> --versions`; AppHub uninstalls the current version, installs `--version <old>` and then pins it (Block or version range, your choice) so the next update does not undo it. Warns that settings/data of some apps may not survive a downgrade; restore point first. If the old version is no longer in the winget repo, the option is greyed out.
- **Install / uninstall:** you tick apps and press Install: they go into a **queue** that runs in the admin window (opened through the AppHub Admin task, no prompt; you confirm the queue there), one install at a time (Windows Installer runs one MSI at a time), progress per app, per-app result, retry button for failures. Command per app: `winget install --id <id> --exact --source <src> --silent --accept-package-agreements --accept-source-agreements` (+ `--version` when the set pins one, `--scope` when set). Uninstall: `winget uninstall --id <id> --exact` with a confirm dialog naming the app; never `--force`, never `--ignore-security-hash`.
- **App sets (new PC setup):** a set = list of apps (id, source, optional version or version range, optional scope, optional pin/block to apply after install). Make one from this PC in one click (from Installed, untick what you do not want), save to a file you choose (e.g. OneDrive or a USB stick), open it on the new PC, press Install all. Already installed = skipped (or upgraded if you tick that); unavailable = listed, not fatal; pins in the set are applied at the end (so Unity/App Installer blocks carry over).
  File format: the **winget export JSON** (documented schema), so the same file also works without AppHub via `winget import -i <file> --ignore-unavailable`; AppHub-only extras (pins, scope) in an extra top-level key that `winget import` ignores (verified in Step 9) or a side file.
- **App sets carry AppHub's settings too:** project roots, look, auto-run on/off, per-step frequencies, excluded apps, hotkey. On import, user settings apply directly; admin settings apply in the admin window (you confirm there). Each part can be unticked before applying. No secrets are ever stored in a set.
- **No default save location** (decided 2026-12-07): Save/Open always shows the file dialog (it starts in the last folder you used).
- **New PC bootstrap:** copy `AppHub.exe` to the new PC, run `AppHub.exe --install`, open Apps > App sets. If winget is missing or old on a fresh Windows, AppHub shows "update App Installer from the Microsoft Store" (winget ships inside App Installer) and re-checks.
- Later (not this session): export/apply a WinGet Configuration file (`winget configure`, YAML, DSC) for settings as well as apps; needs the Microsoft.WinGet.DSC module, heavier.

### C5.5 Startup apps, view as user, machine-wide changes as admin

One list of what starts with Windows: HKCU/HKLM `Run` keys, the user and all-users Startup folders, and logon-triggered scheduled tasks
(from the Task Scheduler COM API). Columns: name, publisher (file signature), path, where it comes from, on/off, startup impact.
- Logon tasks: on/off through the Task Scheduler API (documented).
- Run keys / Startup folder: on/off through the same `Explorer\StartupApproved\...` values that Task Manager and Settings use, so the state matches them. **That binary format is undocumented**: AppHub only flips the documented-by-behaviour enabled/disabled marker, never deletes the Run entry, verifies the result against Settings > Apps > Startup on this PC, and falls back to opening `ms-settings:startupapps` if the format ever changes.
- Impact: Task Manager's own rating is not exposed by an API; v1 shows "unknown" (measured delay per entry later, not this session).
- AppHub's own auto-run task is listed but protected (turned off only from AppHub's Settings).

### C5.6 Disk space finder, user rights (admin for system folders)

Scan a drive or folder on a worker thread (`FindFirstFileExW` with `FIND_FIRST_EX_LARGE_FETCH`, no following junctions/symlinks, cloud
placeholders counted by on-disk size, not logical size), show the biggest folders as a sorted, expandable list with sizes; open in Explorer.
Known rebuildable folders get a "can be cleared" tag with what it costs:
- Unity `Library`, `Temp`, `Logs`, `obj` in projects under the roots: Unity regenerates `Library` but re-imports every asset (minutes to much longer on big projects); only when the project is not open (Unity's own warning) and not used recently (shows last-opened date); moved to the Recycle Bin, never hard-deleted.
- Other well-known caches (shown, cleared only on request): package manager caches (npm, NuGet, pip), crash dumps, old Windows Update downloads (handled by Maintenance).
Scan results are cached with their date; a rescan is explicit.

### C5.7 Shell features (all modules) (not built: Step 11 skipped 2026-12-07)

- **Tray icon** (optional, D5): AppHub stays loaded (~3 MB private RAM measured for the base window) for instant open; menu: Open, Run maintenance, Updates, Exit. Re-added when Explorer restarts (`TaskbarCreated`). New icons go to the overflow on Windows 11 until you drag them out.
- **Global hotkey** (D4): `RegisterHotKey` with `MOD_NOREPEAT`; "already registered" (error 1409) = tell you and offer another.
- **Command box (Ctrl+K)**: one search across modules: project names (open Claude there), apps (install/uninstall/pin), actions ("run maintenance", "restart now", "open startup apps"). Each module contributes entries through `Module::actions()`; fuzzy match, Thai-aware (matches on the typed text, no transliteration).

### C5.8 Project docs and CI

- **Docs (from Step 1, per the global rules):** `.claude/rules/project-facts.md` (target OS/edition, toolchain versions, footprint budgets, install path, conventions; < 200 lines), ADRs in `docs/decisions/` indexed in `docs/decisions/README.md`: 0001 Rust (with the Step 0 measurements), 0002 GDI widget kit over Direct2D (with the measurements), 0003 one exe / two privilege levels / no service, 0004 install in Program Files + scheduled task, 0005 winget CLI vs COM split, 0006 undocumented StartupApproved format (risk accepted, fallback), 0007 admin through an on-demand task without UAC prompt (safeguards: open-window-only, UIPI, page-id allow-list, Program Files path), 0008 self-update from public GitHub Releases with an Ed25519-signed manifest, manual check only. A `CLAUDE.md` map per crate/module folder, gotchas in `docs/claude/<area>.md`.
- **GitHub CI** (public repo, so Actions minutes are free; release workflow signs the manifest with the key from encrypted secrets; secret scanning + push protection on): `windows-latest` runner, `cargo build --release` + `cargo test` + clippy (deny warnings) + `cargo fmt --check` + `cargo audit` (dependency advisories). Footprint gate: exe size strict (< 1 MB); startup and RAM measured on the runner but only flagged when > 30 % worse than the stored baseline (runner VMs are noisy); the hard RAM/startup limits are checked on this PC before the release. Release build artifact attached to each tagged version.
- **CI details (researched 2026-12-07):** `windows-latest` = Server 2025 + VS 2026 with an older Rust (~1.97), so `rust-toolchain.toml` pins 1.100.1
  (`dtolnay/rust-toolchain`, `Swatinem/rust-cache`); every action pinned to a full commit SHA with a version comment + Dependabot; `permissions:
  contents: read` by default, `contents: write` only in the release job; cargo-audit via `taiki-e/install-action` (fallback: audit job on ubuntu,
  it reads only Cargo.lock); GUI footprint check non-blocking until stable 3 runs; release = draft, upload, publish (immutable releases reject
  uploads to published ones); test tags never reused; `.gitattributes` LF; `Cargo.lock` committed; MSVC toolchain only (GNU builds draw more
  Defender `!ml` false positives).

### C5.10 Performance (added 2026-12-09, ADR 0013), user rights + elevated sensors helper

- Second page (after Claude Code; owner 2026-12-09); samples once a second only while shown (worker thread, PDH query per visit).
- Each row: temperature then usage on the right ("52 °C · 23%"). CPU: `% Processor Utility` + name; temperature from `run\sensors` (AMD Zen, helper renewed every 20 s, lease 45 s)
  or the hottest real ACPI thermal zone; else "not available (reason)".
- GPU (each hardware adapter, dedicated first): busiest-engine utilization, dedicated memory used / total ("Memory"), driver temperature.
- Memory: module name (SMBIOS part number + brand), in use / total, running speed (MT/s). Disk (each physical disk): active time, read/write speed, temperature (safe buses only).
- Details, units and gotchas: `docs/claude/performance.md`.

### C5.9 Self-update (decided 2026-12-07: public repo, manual check only)

- **Where:** GitHub Releases of `JiramatePoo/AppHub` (public; no token needed on any PC). Each release has `AppHub.exe` + `AppHub.manifest.json` (version, SHA-256 of the exe, minimum Windows build) + `AppHub.manifest.sig`.
- **When:** only when you press **Check for updates** in Settings > About (shows current version, latest version, release notes). Never checks by itself, never installs in the auto-run.
- **Update now:** (ADR 0011) you confirm in the main window; the elevated admin helper checks GitHub again itself, then downloads over HTTPS from the GitHub API (`Accept: application/octet-stream`, follow the redirect) into the private admin temp folder.
- **Verify before anything changes:** the manifest signature is checked with an **Ed25519 public key built into AppHub**; then the exe's SHA-256 must match the manifest, and the version must be newer than the installed one (an older version only through an explicit "Reinstall version..." with a second confirm). Any mismatch = nothing replaced, error shown. No Authenticode certificate needed (a self-signed one would not chain to a trusted root anyway); this can be added later if Smart App Control is turned on.
- **Crypto:** `ed25519-dalek` 2.x, `default-features = false` (verify only) in AppHub; signing in `tools/keygen` only; secret = hex of the 32-byte seed;
  size cost measured against the 1 MB budget.
- **Signing key:** private key never in the repo (public repo!) and never in AppHub. It lives in GitHub Actions encrypted secrets (the release workflow signs) and as an offline backup you keep (password manager / USB). Lost key = ship one release signed with the old key that carries the new public key.
- **Swap:** a running exe cannot be overwritten but can be renamed: `AppHub.exe` -> `AppHub.old.exe`, new file moved in, `AppHub.exe --post-update` runs one-time migrations (task definitions, settings schema), then "Restart App Hub" restarts the main window; `AppHub.old.exe` deleted on the next start. If the new version fails its start check, the old one is moved back and the error shown.
- **Also:** "Update from file..." in Settings > About (pick an `AppHub.exe` + its manifest, e.g. built on this PC): same signature and version checks.
- Tasks keep working: their path (`C:\Program Files\AppHub\AppHub.exe`) does not change.

## C6. External tools still called (no API exists)

`winget.exe`, `store`, `dism.exe`, `MpCmdRun.exe`, `wt.exe`, `claude.exe`, `Delete-DeliveryOptimizationCache` (documented cmdlet).
Each from a system path or admin-only package folder, never from PATH or user folders, in a cleaned environment, stdin closed, output read async.

## C7. Decisions log

2026-12-07: full rewrite, nothing kept; name **AppHub**; source `C:\Works\AppHub`; GitHub repo created through the browser, public (for self-update),
Secret Protection + push protection on; install Rust for the gate, **Rust chosen** (gate passed); auto-run window always stays open with "What changed",
no notifications; admin through an on-demand task, no UAC prompt (safeguards in C3.3); app sets have no default location (save/open dialog each time);
no timed restarts (Restart now only); no holding while busy; self-update manual check only; whole build in **one Claude session** (this runbook).

## C8. Edge cases

- **Rights/security:** `--install`/repair still uses UAC: cancelled (`ERROR_CANCELLED` 1223: quiet), timeout; admin task missing/disabled; admin page opened twice (single instance per mode); exe replaced while running (install stops running copies first); user-writable inputs never steer elevated code (env vars, user settings file, PATH, user Temp, OneDrive module folders); child processes get a cleaned environment; all task/process paths quoted; argument allow-list for `--admin-action`.
- **Launcher:** see C5.1 (folder names with `[ ] ; & ' %`, Thai, emoji, long names; missing `C:\Works`; deleted/junction folders; wt missing; claude.exe moved; 0/1/3/4/13+ tiles; DPI changes between monitors).
- **Maintenance:** offline at sign-in; several sign-ins a day; manual run during the auto run; shutdown mid-run (installs may resume, restore point exists); restart needed; step hangs (time-limited wait, never killing installs/DISM); System Protection off; Defender replaced; winget missing or its source failing ("not up to date" is not "no updates"); App Installer updating winget mid-run; Store CLI prompt (stdin closed); DISM pending-restart code 0x800F0806; locked files during cleanup; Recycle Bin on several drives.
- **Updates:** pin on an app that is not installed; app installed from two sources; Unknown versions; hide fails for mandatory update; policy key absent vs 0; Home edition ignoring a policy (detect and show); Windows feature update changing policy behavior (re-check after big updates); block list drift (app removed: offer cleanup).
- **Apps:** search with no results / offline / source agreement not yet accepted; same app in winget and msstore (show both, source chosen explicitly); installer that ignores `--silent` and shows its own window; installer needing a restart mid-set (pause the queue, resume after restart); app already installed with a different scope; hash mismatch (fail, never bypass); uninstall of an app winget cannot match (show "uninstall from Settings > Apps" link); uninstalling App Installer itself (refused); set file from an old PC with ids that no longer exist; set file edited by hand (validate, show errors); the same set opened twice (queue dedupes). **Windows Sandbox is not available on Windows 11 Home** (Microsoft's edition table: Pro/Enterprise/Education only), and Hyper-V is not either: a fresh-Windows test needs another PC or a third-party VM (VirtualBox/VMware + a Windows image), not part of this session.
- **New features:** metered flag wrong on some Wi-Fi (show what Windows reports, allow override); admin task started by another program (window opens, nothing changes without your click; unknown page id refused and logged); admin task deleted/disabled (UI offers to recreate, needs one UAC prompt); Restart now pressed while a Maintenance run is still going (button disabled until the run ends); rollback where the old version has a different installer type or the app holds files open; StartupApproved value missing (= enabled) or format changed (fallback to Settings); a startup entry pointing to a missing file (show, offer to turn off); disk scan of huge folders (cancelable, progress, no UI freeze), access-denied folders (count as "not readable"), OneDrive placeholders (on-disk size), junction loops; Unity project open while clearing `Library` (refused: detected via `Temp\UnityLockfile` / running Unity.exe with that project path); hotkey already taken; multiple roots that overlap (dedupe); settings from a set made with a newer AppHub version (unknown keys kept and reported).
- **Self-update:** offline or GitHub rate limit (60 unauthenticated API calls/hour per IP: show 'try later'); download cut off (hash mismatch, nothing replaced); tampered or unsigned file; older version offered; AppHub.old.exe still locked by a running copy (all AppHub windows closed first, retry on next start); update while the auto-run is running (Update now disabled until it ends); antivirus quarantines the new exe (old one restored); secrets accidentally committed to the public repo (push protection + never storing keys in the tree).
- **Auto-run:** task deleted/disabled by hand (Settings shows off); auto-logon accounts (reported case of logon tasks not firing); Fast Startup boots; clock changes (due times in UTC; clock going back never makes a step run twice in a day, clock going forward runs due steps once).
- **UI:** Thai shaping and line breaks (verified for GDI, and in the Rust bench); 100-200 % scaling; keyboard-only use; very long lists (virtualized rows); light system theme (app stays dark); screen readers (gap, v1).
- **Build/run:** OneDrive paths with Thai characters (source kept outside OneDrive); Smart App Control later turned on (unsigned exe would be blocked; signing needed then); antivirus false positive on a new unsigned exe (submit to Microsoft if it happens).
- **Added 2026-12-07:** Administrator Protection turned on later (D11 fallback); mutex squatting of admin/auto modes (private namespace);
  legacy `HKLM\SOFTWARE\MaintenanceRoutine\LastCrashCheck` is a local time with offset ("o" format): parse with offset, store UTC; commit email
  exposure on the public repo (D10); PATH stale after winget installs in the session (call gh/cargo by full path); GitHub immutable releases.
- **Single session:** context summaries mid-run (progress lives in Part B checkboxes + Status line, re-read after each summary); user away at a deploy point (Claude continues with the next step that needs no elevation and comes back); session crash (resume with `claude --continue`; every finished step is already committed); reboot tests end the session (Step 14 is last).

## C9. Tests and gates

- Footprint gate on every build: exe < 1.25 MB (raised from 1 MB on 2026-12-09 for the Performance page, ADR 0013), launcher window < 60 ms, private RAM < 5 MB (launcher), < 15 MB (Maintenance page with lists; Performance page too), GDI handle count flat after 100 open/close cycles.
- Unit tests: wt argument building, winget table parser (captured real outputs incl. Thai/odd names, "> 3.22" versions, second table, error lines), Unity GUID lookup, cache round trip, engine ordering/locks, per-step due check, settings parsing.
- Integration (dry run): every step on this PC, compared with the old script's dry run before cutover.
- Security tests: link-safe delete suite (junction swap race, hard links, redirected root), elevated env rebuild with poisoned TEMP/PATH, `--admin-action` with bad arguments.
- Manual (at the deploy points / Step 14): install UAC Yes/No, admin task opened by a test program (no change possible without a click), sign-out/in and Shut down + power on with the task, Home edition policy checks, screenshots at 100 % and 150 %.

## Sources

UI and runtime
- WinForms .NET 10 what's new (dark mode final) https://learn.microsoft.com/en-us/dotnet/desktop/winforms/whats-new/net100
- WinForms .NET 11 RC 1 https://learn.microsoft.com/en-us/dotnet/desktop/winforms/whats-new/net110
- .NET support policy https://dotnet.microsoft.com/en-us/platform/support/policy/dotnet-core
- DirectWrite overview (Thai, line breaking) https://learn.microsoft.com/en-us/windows/win32/directwrite/introducing-directwrite
- Thai line breaking needs a dictionary https://devblogs.microsoft.com/oldnewthing/20160307-00/?p=93122
- egui complex text gap (downstream tracking) https://github.com/aydiler/md-viewer/issues/108
- windows-rs https://github.com/microsoft/windows-rs ; windows-implement https://docs.rs/windows-implement ; windows-sys https://crates.io/crates/windows-sys
- Rust size flags https://github.com/johnthagen/min-sized-rust (mirror: https://github.com/Alsan/min-sized-rust)
- WIL https://github.com/microsoft/wil/wiki/RAII-resource-wrappers
- DWM attributes https://learn.microsoft.com/en-ca/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute
- High DPI https://learn.microsoft.com/en-us/dotnet/desktop/winforms/high-dpi-support-in-windows-forms

Process model and security
- Named pipe security https://learn.microsoft.com/en-ie/Windows/Win32/ipc/named-pipe-security-and-access-rights
- Named pipe attacks https://www.bleepingcomputer.com/news/security/named-pipes-under-attack-securing-windows-interprocess-communication/
- Writable scheduled-task targets https://docs.specterops.io/ghostpack-docs/SharpUp-mdx/checks/modifiablescheduledtask
- MITRE T1053 https://attack.mitre.org/techniques/T1053
- Task security context https://technet.microsoft.com/pt-BR/library/cc722152.aspx
- Logon trigger (C++) https://learn.microsoft.com/en-ie/Windows/Win32/taskschd/logon-trigger-example--c---
- LogonTrigger https://learn.microsoft.com/en-gb/windows/win32/taskschd/logontrigger
- Startup tasks and Fast Startup https://learn.microsoft.com/en-gb/answers/questions/1180993/scheduled-tasks-with-startup-trigger-not-firing
- Logon task and auto-logon https://learn.microsoft.com/en-us/answers/questions/1304236/task-does-not-trigger-on-logon-of-user-if-the-user
- Elevated startup apps https://www.wisecleaner.com/think-tank/839-How-to-Fix-Startup-Apps-Not-Launching-on-Startup-in-Windows-11.html
- Elevation error 1223 https://www.cyotek.com/blog/detecting-if-an-application-is-running-as-an-elevated-process-and-spawning-a-new-process-using-elevated-permissions
- Smart App Control https://support.microsoft.com/windows/smart-app-control-faq-285ea03d-fa88-4d56-882e-6698afdb7003
- Windows Sandbox editions (not on Home) https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-overview

Updates
- winget pinning https://learn.microsoft.com/en-us/windows/package-manager/winget/pinning
- winget no machine-readable list output https://github.com/microsoft/winget-cli/issues/3051
- WinGet COM API from C# (elevated crash note) https://github.com/marticliment/WinGet-API-from-CSharp
- WinGet COM pin API proposal (not in 1.29) https://github.com/microsoft/winget-cli/pull/6190
- WUA Search https://learn.microsoft.com/en-us/windows/win32/api/wuapi/nf-wuapi-iupdatesearcher-search
- WUA search/download/install https://learn.microsoft.com/en-us/windows/win32/wua_sdk/searching--downloading--and-installing-updates
- IUpdate::IsHidden https://learn.microsoft.com/en-us/previous-versions/windows/desktop/aa386895(v=vs.85) ; put_IsHidden https://learn.microsoft.com/en-us/windows/win32/api/wuapi/nf-wuapi-iupdate-put_ishidden
- Policy CSP Update (TargetReleaseVersion, drivers) https://learn.microsoft.com/windows/client-management/mdm/policy-csp-update
- Driver exclusion https://www.thewindowsclub.com/block-driver-updates-via-windows-quality-update-using-registry-or-group-policy-editor
- Pause updates https://support.microsoft.com/windows/manage-updates-in-windows-643e9ea7-3cf6-7da6-a25c-95d4f7f099fe
- Store app updates only pausable https://www.windowscentral.com/microsoft/windows-11/microsoft-quietly-removes-ability-to-permanently-stop-apps-from-automatically-updating-on-windows-11-just-like-system-updates
- Store per-app (MDM only) https://learn.microsoft.com/en-us/answers/questions/1920065/can-the-ms-store-app-be-individually-set-to-disabl
- AppInstallManager https://learn.microsoft.com/en-us/uwp/api/windows.applicationmodel.store.preview.installcontrol.appinstallmanager

Apps
- winget export https://learn.microsoft.com/windows/package-manager/winget/export ; import https://learn.microsoft.com/windows/package-manager/winget/import
- Export/import walkthrough https://techcommunity.microsoft.com/t5/itops-talk-blog/windows-package-manager-can-help-you-export-and-import-a/ba-p/2515328
- WinGet Configuration https://learn.microsoft.com/windows/package-manager/configuration ; blog (2026-02-04) https://developer.microsoft.com/blog/winget-configuration-set-up-your-dev-machine-in-one-command/
- winget troubleshooting / return codes https://learn.microsoft.com/en-us/windows/package-manager/winget/troubleshooting
- WinGet COM API spec https://github.com/microsoft/winget-cli/blob/master/doc/specs/%23888%20-%20Com%20Api.md

Added features
- INetworkCostManager::GetCost https://learn.microsoft.com/en-us/windows/win32/api/netlistmgr/nf-netlistmgr-inetworkcostmanager-getcost ; NLM_CONNECTION_COST https://learn.microsoft.com/en-us/windows/win32/api/netlistmgr/ne-netlistmgr-nlm_connection_cost
- Startup apps (Settings/Task Manager) https://support.microsoft.com/en-us/help/4558286 ; StartupApproved behaviour (community) https://learn.microsoft.com/en-us/answers/questions/2101343/autoruns-tool-can-i-get-autoruns-to-display-all-th
- winget install --version https://learn.microsoft.com/windows/package-manager/winget/install ; upgrade --uninstall-previous https://learn.microsoft.com/windows/package-manager/winget/upgrade
- Unity default directories (Library regenerates, close Unity first) https://docs.unity3d.com/Manual/default-directories.html ; deleting Library while open https://issuetracker.unity3d.com/issues/macos-library-folder-of-the-opened-project-can-be-deleted-which-leads-to-the-crash

Self-update
- Release assets REST API https://docs.github.com/en/rest/releases/assets
- Running exe can be renamed, not deleted (Qt IFW) https://bugreports-test.qt.io/browse/QTIFW-2625 ; rustup self-update notes https://github.com/rust-lang/rustup/issues/2441
- WinVerifyTrust https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-winverifytrust ; validate trust, not identity https://support.microsoft.com/help/5125813

Maintenance APIs
- SRSetRestorePointW https://learn.microsoft.com/windows/win32/api/srrestoreptapi/nf-srrestoreptapi-srsetrestorepointw ; calling it https://learn.microsoft.com/en-us/windows/win32/sr/calling-srsetrestorepoint
- Restore point frequency https://www.elevenforum.com/t/change-system-restore-point-creation-frequency-in-windows-11.3613/
- MSFT_StorageReliabilityCounter https://learn.microsoft.com/en-us/windows-hardware/drivers/storage/msft-storagereliabilitycounter
- MpCmdRun https://learn.microsoft.com/en-us/defender-endpoint/command-line-arguments-microsoft-defender-antivirus
- Delivery Optimization cache cmdlet https://learn.microsoft.com/windows/deployment/do/waas-delivery-optimization-monitor
- DISM API https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/dism/dismcleanupmountpoints-function?view=windows-11
- Windows Terminal arguments https://learn.microsoft.com/windows/terminal/command-line-arguments ; semicolons https://github.com/microsoft/terminal/issues/13264 ; trailing backslash https://github.com/microsoft/terminal/issues/4571
