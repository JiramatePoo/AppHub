# 0012. Sign-in opens the main window on the Maintenance page

Date: 2026-12-08. Status: accepted. Supersedes the sign-in window of ADR 0003 (`--auto` with admin rights) and the
"highest run level" of the "AppHub Auto-run" task in ADR 0004.

## Context
At sign-in the task "AppHub Auto-run" ran `AppHub.exe --auto` elevated, which ran the due maintenance steps in its own
window ("Maintenance after sign-in", then "What changed"). The owner wants the normal App Hub window on its
Maintenance page instead, with the due steps still run by themselves (2026-12-08). The main window must never run
elevated (it reads the user's settings and starts Claude Code), so the task cannot keep the highest run level.

## Decision
- "AppHub Auto-run" runs `AppHub.exe --auto` with **normal rights** (`LeastPrivilege`, interactive token, at sign-in of
  the user, no delay, ignore a new instance). `--auto` opens the main window on the Maintenance page without taking
  focus (not saved as the last page).
- The page asks the admin helper for the new action token `run-auto` (verb added, ADR 0011 grammar): the runner's
  sign-in run (due steps only, waits up to 3 minutes for the network). The page follows it through `run\state` and
  shows "What changed" like any run. Nothing due: the page says when the next run is; no run starts.
- A run already going is only followed. If the main window is already open, `--auto` asks for the run itself and
  leaves that window alone (it follows through the state file).
- `--auto` started elevated (a task registered by 1.0.x) is refused with exit 65; Install or repair and the self-update's
  `--post-update` register the task again.

## Consequences
- The separate sign-in window (`app/src/auto_ui.rs`, class `AppHubAuto`) is gone; install still closes an old one.
- Closing the window no longer interrupts anything: the run lives in the admin helper. The window no longer flashes its
  taskbar button when the run ends.
- Administrator Protection on: the sign-in run goes through a UAC prompt, like every admin action (ADR 0007).
- The sign-in path no longer has an elevated process with a window, which removes one elevated UI from ADR 0003's list.
