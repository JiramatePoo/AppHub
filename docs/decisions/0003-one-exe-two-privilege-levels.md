# 0003. One exe, two privilege levels, no service

Date: 2026-12-07. Status: accepted.

## Context
Some features need admin rights (maintenance, update blocks, installs); the launcher must not, or Claude Code would run as admin. A normal and
an elevated window cannot share a process. A Windows service would stay resident and widen the attack surface (pipe ACL races, confused deputy).

## Decision
One `AppHub.exe` with modes:

| Mode | Started by | Rights |
|---|---|---|
| `AppHub.exe` | Start menu | user |
| `AppHub.exe --admin <page>` | on-demand task "AppHub Admin" (ADR 0007) | admin |
| `AppHub.exe --auto` | task "AppHub Auto-run" at sign-in | admin (user since ADR 0012) |
| `AppHub.exe --install` / `--uninstall` | the user, through UAC | admin |

- Admin pages run in their own elevated window; no IPC in v1.
- Admin-relevant settings live in `HKLM\SOFTWARE\AppHub` (admin-write only); user settings in `%LOCALAPPDATA%\AppHub\settings.toml`.
  Elevated code never reads behaviour from user-writable places (user settings, HKCU, user TEMP, PATH).
- Elevated start rebuilds a safe environment: system paths from `GetSystemDirectoryW`, profile from the ProfileList key, private admin-only temp
  folder, cleaned environment block for child processes.
- Single instance per mode. User mode: `Local\` named mutex. Admin and auto modes: a private object namespace bounded by the Administrators SID,
  so a normal-rights program cannot create the name first and block them (mutex squatting).

## Amendment 2026-12-07 (ADR 0010): theme value
Elevated windows read one user-writable value: `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`
`AppsUseLightTheme` (DWORD), only to pick light or dark colors. It is read as a bool (1 = light, missing = light,
anything else = dark), never as a path, command, size or text, and it changes no behaviour beyond colors. A hostile value
can at worst pick the other color scheme.

## Amendment 2026-12-07 (ADR 0011): no admin window
`--admin <page>` is replaced by `--admin <action token>`: one elevated action without a window, answered through
`%ProgramData%\AppHub\run`. The user window hosts every page. `--auto` keeps its sign-in window.

## Amendment 2026-12-08 (ADR 0012): sign-in window gone
`--auto` runs with normal rights: the main window on the Maintenance page, which asks the admin helper (`run-auto`)
for the due steps. An elevated `--auto` is refused (exit 65).

## Consequences
- No resident process; nothing listens for requests.
- Every admin action must not trust its caller (ADR 0011: action tokens, strict allow-list, identifiers only).
