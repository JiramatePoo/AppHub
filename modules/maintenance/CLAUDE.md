# modules/maintenance: maintenance steps

Docs/PLAN.md C5.2. One file per step, each an `apphub_engine::Step`; safe Rust only. Ported from the reviewed
`maintenance.ps1`; behaviour notes and gotchas: `docs/claude/maintenance.md`.

## Steps (id: locks / after)
- `restore_point.rs` (`restore_point`): installs run after it. Skips when a point exists from the last 24 h.
- `drive_health.rs`, `crashes.rs` (HKLM `SOFTWARE\AppHub\LastCrashCheckUtc`, migrates the old value), `volume.rs` (Audio).
- `windows_update.rs` (CbsServicing + DeliveryOptCache / restore_point), never killed.
- `store.rs` (AppPackages / restore_point): store CLI, MDM scan fallback; `parse_store_output`.
- `winget_apps.rs` (AppPackages + MsiInstall / restore_point): App Installer last, excluded ids skipped,
  per-user apps (`UserScope`) listed as "installed for you only", not failed (ADR 0009).
- `defender.rs` (Defender / windows_update): MpCmdRun from the newest Platform folder; threats from WMI.
- `cleanup.rs` (Temp older than `temp_age_days`), `do_cache.rs` (DeliveryOptCache), `dism.rs` (CbsServicing / windows_update).
- `util.rs`: `Config` (volume 10 %, every step daily = owner defaults 2026-12-07; `interval(id)`, 0 = off), sizes, time parsing.
- `lib.rs`: `all_steps(cfg)`, `title_of`. `examples/dry_run.rs`: dry run of every step with a timeline.
- `page.rs`: Maintenance page for the admin and auto-run windows (run/stop, live rows, What changed, Restart now,
  auto-run toggle, history). Worker thread: network check (auto waits 3 min) → `SkipStep` for offline/metered/not due
  → engine. Last runs: HKLM `SOFTWARE\AppHub\LastRun\<id>`; history: `%ProgramData%\AppHub\history`.
- Auto-run window opens at every sign-in; nothing due = "Nothing due" + `next_due`/`until_text` (no run started).
- Settings (admin window only): per-step interval in HKLM `SOFTWARE\AppHub\Schedule\<id>` (days, 0 = off), numbers
  (`TargetVolume`, `TempAgeDays`, `MinFreePercent`, `MaxDriveTempC`, `MaxWearPercent`) in `SOFTWARE\AppHub`; − / + step
  through fixed choices, values clamped on load. `examples/settings_window.rs` shows the page in a plain window.

## Invariants
- Every file delete goes through `apphub_win::safe_delete`.
- A failed read is "unknown", never "off"/"none"/"up to date" (dry-run comparison found one such bug).
- Steps never panic (release aborts); non-killable steps: restore point, Windows Update, Store, winget, DISM.

Last verified: 2026-12-07
