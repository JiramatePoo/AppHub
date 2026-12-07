# 0007. Admin pages through an on-demand task, without a UAC prompt

Date: 2026-12-07. Status: accepted; safeguard 1 (the task only opens a window, every change needs a click in it)
superseded by ADR 0011 (2026-12-07): the task now runs one admin action without a window. Safeguards 3 (strict argument
allow-list, now action tokens) and 4 (exe in Program Files) and the Administrator Protection fallback stay. Reverses the 2026-11-15 "UAC prompt stays" decision of the old maintenance script.

## Context
Opening the Maintenance, Updates, Apps or Startup admin pages several times a day with a UAC prompt each time is friction. The user's account
is a local admin with UAC in classic Admin Approval Mode (`TypeOfAdminApprovalMode=1`, checked 2026-12-07). Any program running as the user can
start a task the user can start, so the task itself must be harmless to start.

## Decision
Task "AppHub Admin": no trigger, highest run level, interactive token, `AllowDemandStart=true` (false makes `Run` succeed and do nothing),
action `"C:\Program Files\AppHub\AppHub.exe" --admin $(Arg0)`. The UI starts it with `IRegisteredTask::Run(page id)`. Safeguards:
1. The task only opens an admin window; it never changes anything by itself. Every change needs a click in that window plus a confirm step.
2. UIPI stops normal-rights programs from sending input or messages to the elevated window.
3. `$(Arg0)` is checked against a fixed list (`maintenance`, `updates`, `apps`, `startup`); anything else: no window, event logged.
   Install queues and set files are chosen inside the admin window, never passed as arguments.
4. The exe path is in Program Files (admin-write only; ADR 0004).

Whether the user's normal (filtered) token may `Run` the task under its default security descriptor is verified at deploy point 1. If not,
the task's security descriptor grants the user SID read + execute only (never write).

**Administrator Protection** (Windows 11, all editions incl. Home since the Oct 2026 update, off by default; Microsoft Learn, updated
2026-12-02): elevated processes then run as a hidden System Managed Administrator Account with its own SID, HKCU and profile, and no-prompt
elevation is removed. AppHub reads `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System\TypeOfAdminApprovalMode` at start
(2 = on). When on: admin pages open through a normal UAC prompt (`ShellExecuteExW` "runas") instead of the task, winget steps run from the
user process (pins are per user), and Home shows a banner explaining the mode.

## Consequences
- No prompt for admin pages in the normal case; one prompt per open when Administrator Protection is on.
- **Accepted residual risk:** UIPI is a security feature, not a security boundary (Project Zero 2026 found UIAccess bypasses, since fixed).
  Malware running as the user that already has a UIPI bypass could drive the admin window. Such malware can already wait for any UAC prompt the
  user accepts, so the added exposure is small.
- Elevated code must never rely on the caller's HKCU, `%LOCALAPPDATA%` or `%TEMP%` (it may be another account).
- Sources: https://learn.microsoft.com/en-us/windows/security/application-security/application-control/administrator-protection ;
  https://projectzero.google/2026/02/windows-administrator-protection.html ;
  https://learn.microsoft.com/en-us/windows/win32/api/taskschd/nf-taskschd-iregisteredtask-run
