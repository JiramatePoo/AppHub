# crates/core: app shell

Safe Rust only (`#![forbid(unsafe_code)]`). Uses `apphub-win` for system calls.

## Files
- `mode.rs`: command line to `Mode`. Strict allow-list (exact forms only); `--admin <token>` → `Mode::AdminAction`.
  Refusals are logged with escaped text (exit 64). `--post-update` = the new exe's start check after a self-update.
- `action.rs`: admin action tokens (ADR 0011): grammar, `Request::parse` / `to_token` (round trip), id validators.
  Verbs are only ever added, never changed (old window + new helper after a self-update). `sensors` (ADR 0013) has no arguments.
- `lib.rs`: `VERSION` = `APPHUB_VERSION` at build time (release workflow, from the tag) or Cargo.toml.
- `mode.rs`: `--selftest` parses only in debug builds (`app/src/selftest.rs`, needs UAC; release refuses it).
- `install.rs`: `--install`/`--uninstall` (elevated). Order: refuse while auto-run runs, stop running copies (not the
  waiting parent), copy exe (rename-aside if locked), data folders, all-users shortcut "App Hub.lnk" (old "AppHub.lnk" removed), uninstall entry, HKLM key, tasks last (ADR 0012).
- `admin.rs`: `request(Action)` starts the task `AppHub Admin` with a token (UAC fallback under Administrator
  Protection or when the task fails); `Pending` (poll `run\result-<id>`, start/running timeouts), `Ticker` (1 s wakes
  while a window waits), `Outcome` (result file format), `request_background` (task only, never a UAC prompt, no success log line: the sensors lease).
- `task_xml.rs`: XML of both tasks (pure + tests; Admin = highest run level, Auto-run = normal rights, ADR 0012). The first install with HKLM `AutoRunConfigured` unset turns the
  auto-run on; later repairs keep the user's choice.
- `settings.rs`: user `settings.toml` (TOML subset: strings, string lists, comments, BOM). Known keys `roots`,
  `last_page`, `sort_<list>` (`Settings::sort`/`set_sort`: apps_search, apps_installed, updates_apps; others are dropped on save);
  a file that exists but can't be read sets `read_failed` and is never saved over; unknown keys kept verbatim; bad lines reported, never fatal; atomic save. User mode only.
- `json.rs`: small JSON reader/writer (self-update manifest and GitHub answers): strict, depth 32, 4 MB, keys kept in order, BOM allowed.
- `layout.rs`: fixed names (tasks, classes, keys) and folders (`run_dir()` = `%ProgramData%\AppHub\run`, `sensors_file()` = `run\sensors`).
- `install.rs`: `maintenance_running()` = admin mutex "Run" only (sign-in windows of 1.2.1 and earlier held "Auto" while merely open);
  `self_update_running()` ("SelfUpdate"); install and uninstall refuse while either is held. `ensure_data_dirs` also
  makes `history` trusted; elevated modes exit 66 when the admin folders can't be trusted.
- `log.rs`: line log (admin answers, settings problems, failed saves and elevated registry writes are logged); user `%LOCALAPPDATA%\AppHub\logs\apphub.log`, elevated `%ProgramData%\AppHub\logs\admin.log`.
- `time.rs`: UTC ISO timestamps.
- `names.rs`: `short_app_name` (drops trailing versions and architecture/language tags; never empty), `count(n, noun)`, `order_by(keys, reverse)` (the one sort every list uses; exe size)
  ("1 update" / "3 updates"; UI text never uses "(s)", `.claude/rules/ui-wording.md`).

## Invariants
- Exit codes of elevated install: `install::exit`.
- Admin action arguments are identifiers only; the elevated side re-checks them against fresh system data.

Last verified: 2026-12-09
