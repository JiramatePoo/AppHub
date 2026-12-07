# 0004. Install in Program Files, admin work through scheduled tasks

Date: 2026-12-07. Status: accepted.

## Context
The elevated modes and tasks run `AppHub.exe`. A task that runs a user-writable file gives every program the user runs admin rights at the
next sign-in (writable scheduled-task targets, MITRE T1053).

## Decision
- `AppHub.exe --install` copies the exe to `C:\Program Files\AppHub\` (admin-write only), creates the Start menu shortcut and the uninstall
  entry, and registers both tasks through the Task Scheduler COM API.
- "AppHub Auto-run": At log on of this user, 2 min delay (none since 1.0.2), highest run level (normal rights since ADR 0012), interactive token (only when signed in), no execution time limit,
  ignore a new instance. "At startup" triggers are not used: they run before sign-in and do not fire after Shut down + power on with Fast Startup.
- All task and process paths are quoted; the install stops running copies first.

## Consequences
- Every deploy of a new build needs one UAC prompt (`--install`).
- A task deleted or disabled by hand shows as off in Settings, with a repair that needs one UAC prompt.
- Auto-logon accounts have reported logon tasks not firing: noted, not handled in v1.
