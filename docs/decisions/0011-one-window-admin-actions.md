# 0011. One window: admin actions without a separate window or prompt

Date: 2026-12-07. Status: accepted. Supersedes safeguard 1 of ADR 0007 ("the task only opens a window; every change
needs a click in that window") and the "admin pages run their own window" part of ADR 0003.

## Context
The owner wants App Hub to be one window: Maintenance, Updates, Startup apps and App Hub's own update work from the main
window, with no separate admin window and no UAC prompt for App Hub's actions (UAC elsewhere on the PC is untouched).
The main window runs with normal rights (Claude Code must not start as admin), so admin work still needs an elevated
process. Before deciding, the owner was told that without the click-inside-the-admin-window rule any program running
as the user can start App Hub's admin actions, and chose "no confirm at all".

## Decision
- The task "AppHub Admin" keeps its action `AppHub.exe --admin $(Arg0)` (no re-registration). Arg0 is now an action
  token (`crates/core/src/action.rs`): segments `[a-z0-9-]+` joined by `.`, ≤ 512 chars, last segment the request id
  `n<16 hex>`, strings as lowercase hex of UTF-8. Strict allow-list parser; old page ids are refused. Verbs are only
  ever added, never changed (an old window may talk to a new helper after a self-update).
- The elevated helper runs one action without a window and exits (a maintenance run stays until done). Arguments are
  identifiers only; the helper re-derives everything from fresh system data: settings ids and values from fixed lists,
  winget ids by charset, exclusions only from the current HKLM list, Windows updates by id in a fresh WU search,
  startup entries by a hash of their name in a machine-only listing (never HKCU or the user's Startup folder), App Hub
  updates only after its own GitHub check (newest release, newer, same tag, signed).
- Answers: `%ProgramData%\AppHub\run\` (admins write, users read): `result-<id>` per action, `state` for maintenance
  runs (manual and sign-in), written atomically (POSIX-semantics rename, works while readers hold the file). After each
  write the helper posts the widget kit's wake-up to every `AppHubMain` window; the window also polls every second
  while it waits. Stop = the elevated `stop` action writes `run\stop`; the runner checks it every 500 ms.
- One run at a time: manual runs and the sign-in auto-run claim the admin mutex "Run"; install, uninstall and
  self-update refuse while it is held.
- Administrator Protection on: the same token through a UAC prompt, one prompt per action.
- "Update from folder" is removed (an elevated read of a user-chosen path; offline install stays through install /
  repair). Apps keeps its user-window queue (ADR 0009). "Restart now" stays in the user window.

## Consequences
- **Accepted exposure (owner, 2026-12-07):** a program running as the user can, without any prompt or visible window,
  hide Windows updates, turn driver updates off or set a version hold, exclude apps from the maintenance updates, turn
  maintenance steps or the auto-run off, turn all-users startup entries and logon tasks on or off, and start repeated
  maintenance runs. It cannot run its own code, pass paths or commands, or install an unsigned or older App Hub.
- **Amendment 2026-12-08 (owner):** "Restore points to keep" (no limit, 10, 15, 20, 30; default 15) widens this: such a
  program can lower it to 10 and start a run, deleting all System Restore points but the newest 10 (with Windows'
  one point per 24 h, about the last 10 days stay). The lowest choice is 10 for that reason (5 was offered first); the
  elevated side also clamps a stored value to at least 10.
- The admin window, its single-instance forwarding (WM_COPYDATA) and `CLASS_ADMIN` windows are gone (install still
  closes an old one).
- Elevated code still never reads user-writable state, except the theme DWORD (ADR 0003 amendment).
- The app now embeds a per-monitor DPI v2 manifest (`app/AppHub.manifest`) and opens every window centered on the
  monitor under the mouse (owner request, same change).

## Amendment 2026-12-07 (review)
- Startup apps were removed: the `startup.*` verb still parses (an older window may send it) and is answered with an
  error; the exposure list above no longer includes startup entries or logon tasks.
- Install, uninstall and self-update refuse only while the "Run" mutex (a run) or "SelfUpdate" is held; self-update
  also holds "Run" during the swap so no run starts halfway. A stale stop file is deleted right after claiming "Run".
- Request ids come from the system RNG; elevated modes exit (66) when the admin folders can't be made trustworthy
  (owner and DACL checked, untrusted folders moved aside under a random name); the exclusion list is capped at 500.
- Not verified: whether Task Scheduler still starts "AppHub Admin" elevated without a prompt while Administrator
  Protection is on (the window then uses runas instead). Check on a PC with it on.
