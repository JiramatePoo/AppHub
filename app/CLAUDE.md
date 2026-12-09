# app: AppHub.exe

Entry point and mode dispatch (ADR 0003, 0011). Safe Rust only (`#![forbid(unsafe_code)]`).

## Files
- `main.rs`: parses the mode (`apphub_core::mode`), elevated vs user log places by `is_elevated()` (never by mode),
  `run_user` (single instance; restarts into the installed exe after a self-update, guard released first),
  `run_auto` (`--auto`, normal rights: `run_user` with `signin` = Maintenance page, no focus; elevated = refused, ADR 0012),
  install/uninstall/post-update. Any elevated start whose admin folders can't be trusted exits 66 (reason in
  the Windows Application log, source AppHub).
- `main_ui.rs`: the user window: pages Claude Code, Performance, Maintenance, Updates, Apps, Settings (`NAV` + `PAGE_*`;
  Performance samples only while selected and not minimized (`perf.start/stop` in `ensure_updates` and
  `App::visible`); its "Install PawnIO" queues the driver in Apps, switches there with an info banner; About links to
  `THIRD-PARTY-NOTICES.md`; Home,
  Startup apps and Disk space were removed 2026-12-07). Settings = every option, tabs General (version, install folder;
  Install or repair only when not installed or the sign-in task is missing; App Hub updates) / Claude Code (folders) / Maintenance (`maint.settings_view()`) / Updates
  (`updates.settings_nodes()`); actions routed by tab. `signin`: opens on Maintenance, calls `maint.signin()` at the first wake (after the window shows), flashes once when that run ends. Sort choices: restored in `new`, saved by `sync_sorts` after every action.
- `admin_action.rs`: `--admin <token>` (elevated, no window): `sensors` goes straight to `apphub_performance::sensors::run`
  (no answer file, no log line per renewal); other actions: one action, answer in `run\result-<id>`, maintenance
  runs publish `run\state`, `wake_all(CLASS_MAIN)` after each write. Old answers and temp files are cleaned at start
  (a `running` answer is kept a day); self-update holds both "SelfUpdate" and "Run".
- `selftest.rs`: debug-only admin checks (`--selftest`).
- `AppHub.manifest` + `build.rs`: per-monitor DPI v2 manifest embedded by the MSVC linker (bins only); `AppHub.rc` embeds
  `AppHub.ico` as icon resource 1 (`embed-resource`, build fails without it). Icon source + MIT notice: `icon/README.md`;
  rebuild the .ico with `tools/icons/make-app-ico.ps1`.

## Invariants
- Elevated paths never read user-writable state (except the theme DWORD; ADR 0003 amendment).
- A refused command line exits 64; a mode started with the wrong rights exits 65 (also `--auto` elevated).

Last verified: 2026-12-09
