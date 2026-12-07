# crates/core: app shell

Safe Rust only (`#![forbid(unsafe_code)]`). Uses `apphub-win` for system calls.

## Files
- `mode.rs`: command line to `Mode`. Strict allow-list (exact forms only; `--admin <page>` with ids `maintenance`,
  `updates`, `apps`, `startup`). Refusals are logged with escaped text. Tests cover smuggled arguments.
- `mode.rs`: page `update` (self-update, ADR 0008); `--post-update` = the new exe's start check after a self-update.
- `lib.rs`: `VERSION` = `APPHUB_VERSION` at build time (release workflow, from the tag) or Cargo.toml.
- `mode.rs`: `--selftest` parses only in debug builds (`app/src/selftest.rs`, needs UAC; release refuses it).
- `install.rs`: `--install`/`--uninstall` (elevated). Order: refuse while auto-run runs, stop running copies (not the
  waiting parent), copy exe (rename-aside if locked), data folders, tasks, all-users shortcut "App Hub.lnk" (old "AppHub.lnk" removed), uninstall entry, HKLM key.
- `admin.rs`: open an admin page: task `AppHub Admin` (no prompt) or UAC fallback (Administrator Protection on, task fails).
- `task_xml.rs`: XML of both tasks (pure + tests). The first install with HKLM `AutoRunConfigured` unset turns the
  auto-run on; later repairs keep the user's choice.
- `settings.rs`: user `settings.toml` (TOML subset: strings, string lists, comments, BOM). Known keys `roots`,
  `last_page`; unknown keys kept verbatim; bad lines reported, never fatal; atomic save. User mode only.
- `json.rs`: small JSON reader/writer (app sets): strict, depth 32, 4 MB, keys kept in order, BOM allowed.
- `layout.rs`: fixed names (tasks, classes, keys) and folders.
- `log.rs`: line log; user `%LOCALAPPDATA%\AppHub\logs\apphub.log`, elevated `%ProgramData%\AppHub\logs\admin.log`.
- `time.rs`: UTC ISO timestamps.

## Invariants
- Exit codes of elevated install: `install::exit`.
- Admin page ids are validated again wherever they arrive (task argument, WM_COPYDATA forward).

Last verified: 2026-12-07
