# modules/maintenance: maintenance steps

Docs/PLAN.md C5.2. One file per step, each an `apphub_engine::Step`; safe Rust only. Ported from the reviewed
`maintenance.ps1`; behaviour notes and gotchas: `docs/claude/maintenance.md`.

## Steps (id: locks / after)
- `restore_point.rs` (`restore_point`): installs run after it. Skips when a point exists from the last 24 h. Then keeps the
  newest `max_restore_points` (choices no limit/10/15/20/30, default 15, never below 10: ADR 0011 amendment) by creation time via `system::remove_restore_point`;
  nothing is deleted when no new point was made (failed / Windows skipped it), except after the 24 h skip.
- `drive_health.rs`, `crashes.rs` (HKLM `SOFTWARE\AppHub\LastCrashCheckUtc`, migrates the old value), `volume.rs` (Audio).
- `windows_update.rs` (CbsServicing + DeliveryOptCache / restore_point), never killed.
- `store.rs` (AppPackages / restore_point): store CLI, MDM scan fallback; `parse_store_output`.
- `winget_apps.rs` (AppPackages + MsiInstall / restore_point): App Installer last, excluded ids skipped,
  per-user apps (`UserScope`) listed as "installed for you only", not failed (ADR 0009).
- `defender.rs` (Defender / windows_update): MpCmdRun from the newest Platform folder; threats from WMI.
- `cleanup.rs` (Temp older than `temp_age_days`), `do_cache.rs` (DeliveryOptCache), `dism.rs` (CbsServicing / windows_update).
- `util.rs`: `Config` (volume 10 %, every step every 8 hours = owner default 2026-12-08; `interval(id)`, 0 = off), sizes, time parsing.
- `lib.rs`: `all_steps(cfg)`, `title_of`. `examples/dry_run.rs`: dry run of every step with a timeline.
- `runner.rs`: a run, elevated, no window (admin helper; `Kind::Auto` = token `run-auto` from the sign-in page): network check (auto waits 3 min) →
  `SkipStep` for offline/metered/not due → engine; side effects: admin log, HKLM `SOFTWARE\AppHub\LastRun\<id>`,
  history `%ProgramData%\AppHub\history`, restart reasons; `publish` per change; stop via `run\stop` or `Cancel`.
- `run_state.rs`: `RunState` (rows, records, restart, beat) + file format of `run\state`; `Liveness` (heartbeat on the
  reader's monotonic clock: 30 s without one = interrupted).
- `page.rs`: Maintenance page of the user window (ADR 0011): reads `run\state` and settings (owner 2026-12-07: one
  "Run now" button = every step that is on; rows show no due state, schedule or last run, only "Off"; no history list;
  history is still written for the summary and logs. Due-only and test runs remain for the sign-in run and tokens); buttons send action
  tokens (`Pending`); `signin()` (sign-in, ADR 0012) asks for `run-auto` (never gated on the state file) or says when the next run is;
  `auto_task_missing` is also true for an old elevated sign-in task (`tasks::runs_highest`). Options are not on the page:
  `settings_view()` is shown in Settings > Maintenance (auto-run, schedule, sound, cleanup, warnings, exclusions + Include).
- `settings.rs`: settings lists and `load_config`; elevated `apply(id, value)` / `reset` / `set_auto` (ids and values
  checked against the fixed lists; the user window sends absolute values).
- Main window opens on this page at every sign-in; nothing due = banner with `next_due`/`until_text` (no run started).
- Settings: per-step interval in HKLM `SOFTWARE\AppHub\ScheduleHours\<id>` (hours, 0 = off; the `Schedule\<id>` in days of 1.2.1 and earlier
  is still read until the step is set again, then deleted; hour choices never equal a day value, so an old window's `set` is refused), numbers (`TargetVolume`,
  `TempAgeDays`, `MinFreePercent`, `MaxDriveTempC`, `MaxWearPercent`, `MaxRestorePoints`; token ids `target_volume`, ...) in
  `SOFTWARE\AppHub`; − / + step through fixed choices (disabled at the ends: no no-op request), values clamped on
  load. `examples/settings_window.rs`.
- One run at a time: admin mutex "Run" (manual helper, sign-in run, and a self-update for its whole swap). A stale
  `run\stop` is deleted right after claiming it; the runner checks for Stop on a 500 ms timer (also while a step keeps
  printing). A failed write of a step's last-run time is logged (the step would be due again).

## Invariants
- Every file delete goes through `apphub_win::safe_delete`.
- A failed read is "unknown", never "off"/"none"/"up to date" (dry-run comparison found one such bug).
- Steps never panic (release aborts); non-killable steps: restore point, Windows Update, Store, winget, DISM.

Last verified: 2026-12-08
