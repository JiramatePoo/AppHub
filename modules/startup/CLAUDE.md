# modules/startup: Startup apps

Docs/PLAN.md C5.5, ADR 0006, ADR 0011. Safe Rust only. `StartupPage`.

- `lib.rs`: `list()` (HKCU/HKLM Run, WOW6432Node Run, user/common Startup folders, logon tasks in all Task Scheduler
  folders), `approved_state` / `approved_bytes` (StartupApproved: first byte even = on, odd = off; 12 bytes; missing =
  on; too short = unknown), `set()` (writes the marker like Task Manager, or enables/disables the task).
- Per-user entries are toggled by the user window; machine-wide ones by the admin helper (`admin_set`): key =
  `machine_key(name)` (SHA-256 prefix), found again in `list_machine()` (never HKCU / the user's Startup folder).
  App Hub's own tasks are shown but protected.
- Sort: Name / Status (on, off, unknown) / Source (`sort_key`, saved by the window as `sort_startup`).
- Rows are `Node::Entry`: `display_name` (task leaf, no `.lnk`, short name), icon from `exe_of(command)` (absolute
  `.exe`/`.ico` only; no `%VAR%`, shortcuts or network paths).
- Startup impact: not exposed by Windows (shown as unknown). Publisher (signature) not shown in v1.
- `examples/toggle.rs`: toggle one entry through `set` (verified against Settings 2026-12-07).

Last verified: 2026-12-07
