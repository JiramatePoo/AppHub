---
paths:
  - "modules/**/*.rs"
  - "app/src/**/*.rs"
  - "crates/ui/**/*.rs"
---

# UI wording (every string a person reads)

Owner's call 2026-12-07: words in App Hub follow common Windows wording. **Before adding or changing any user-facing
text, search the web for the common wording of that term or message** (Windows 11 Settings first, then the Microsoft
Writing Style Guide and Windows app writing-style page; Material UX writing for app-neutral cases). Use what Windows
itself shows for the same thing. Note the source in the reply. Strings already on this page need no new search.

## Rules (Windows app writing style, checked 2026-12-07)
- Sentence case. No period on buttons, labels, headers, menu items; periods end full sentences in messages.
- Buttons: verb first, a couple of words ("Check for updates", "Turn off", "Open folder"). One verb per action across
  pages (Refresh = reload a list; Check for updates = updates; Retry = failed item).
- Ellipsis "…" (one character, never "...") only when a button opens a picker or dialog that needs more input
  ("Add folder…", "Scan a folder…"), and at the end of progress text ("Checking for updates…").
- Contractions (can't, couldn't, isn't, you're); "select", never "click"/"press"; "might", not "may".
- Never "(s)": use `apphub_core::names::count(n, "update")` → "1 update" / "3 updates".
- Messages say what happened and what to do next; never blame the user; no "Something went wrong"; no all caps,
  no exclamation marks. Show the cause in parentheses when known: "Couldn't restart (access denied)."
- No usage hints on pages (`docs/claude/ui-design.md`); status, empty and error text only.
- Fragments after a colon start lower case ("Queue paused: an installer needs a restart").

## House terms (match Windows)
| Use | Not |
|---|---|
| Check for updates, You're up to date, Restart required, Restart now | Check again, Up to date., restart needed |
| Installed apps, Startup apps, Uninstall | Programs, Remove (for apps) |
| Temporary files, Recycle Bin, File Explorer | Temp files, Explorer |
| Microsoft Defender, security intelligence | Defender, signatures |
| Microsoft Store, Store downloads | Store app, store |
| ID, PC, sign in | id, computer, log in |
| Test run (no changes) | Dry run |
| Install or repair | Install / repair |
| required (Windows updates that can't be hidden) | mandatory |
| Performance, Utilization, In use, Read / Write (Task Manager); GPU rows say "Memory" (owner 2026-12-09) | Usage page, Load, Used RAM, VRAM |

Last verified: 2026-12-07 (sources: learn.microsoft.com/windows/apps/design/style/writing-style,
learn.microsoft.com/windows/win32/uxguide/mess-error)
