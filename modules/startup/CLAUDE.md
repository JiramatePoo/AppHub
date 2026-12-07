# modules/startup: Startup apps

Docs/PLAN.md C5.5, ADR 0006. Safe Rust only. `StartupPage(admin)`.

- `lib.rs`: `list()` (HKCU/HKLM Run, WOW6432Node Run, user/common Startup folders, logon tasks in all Task Scheduler
  folders), `approved_state` / `approved_bytes` (StartupApproved: first byte even = on, odd = off; 12 bytes; missing =
  on; too short = unknown), `set()` (writes the marker like Task Manager, or enables/disables the task).
- User window toggles per-user entries; admin window all. AppHub's auto-run task is shown but protected.
- Startup impact: not exposed by Windows (shown as unknown). Publisher (signature) not shown in v1.
- `examples/toggle.rs`: toggle one entry through `set` (verified against Settings 2026-12-07).

Last verified: 2026-12-07
