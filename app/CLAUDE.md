# app: AppHub.exe

Entry point and mode dispatch (ADR 0003, 0011). Safe Rust only (`#![forbid(unsafe_code)]`).

## Files
- `main.rs`: parses the mode (`apphub_core::mode`), elevated vs user log places by `is_elevated()` (never by mode),
  `run_user` (single instance; restarts into the installed exe after a self-update, guard released first),
  `run_auto`, install/uninstall/post-update.
- `main_ui.rs`: the user window: pages Claude Code, Maintenance, Updates, Apps, Settings (`NAV` + `PAGE_*`; Home,
  Startup apps and Disk space were removed 2026-12-07). Settings = every option, tabs General (version, install folder;
  Install or repair only when not installed or the sign-in task is missing; App Hub updates) / Claude Code (folders) / Maintenance (`maint.settings_view()`) / Updates
  (`updates.settings_nodes()`); actions routed by tab. Sort choices: restored in `new`, saved by `sync_sorts` after every action.
- `admin_action.rs`: `--admin <token>` (elevated, no window): one action, answer in `run\result-<id>`, maintenance
  runs publish `run\state`, `wake_all(CLASS_MAIN)` after each write.
- `auto_ui.rs`: the sign-in auto-run window (claims "Run", runs `runner::run`, publishes the state too).
- `selftest.rs`: debug-only admin checks (`--selftest`).
- `AppHub.manifest` + `build.rs`: per-monitor DPI v2 manifest embedded by the MSVC linker (bins only).

## Invariants
- Elevated paths never read user-writable state (except the theme DWORD; ADR 0003 amendment).
- A refused command line exits 64; an elevated mode started without elevation exits 65.

Last verified: 2026-12-07
