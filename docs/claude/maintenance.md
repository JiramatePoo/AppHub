# Maintenance: verified behaviour and gotchas

## Dry-run comparison with the old script (2026-12-07, unelevated)
`maintenance.ps1 -DryRun -Snapshot <png>` vs `cargo run --release -p apphub-maintenance --example dry_run`: same
results for every step (restore point "unknown", disk health + free space, crash window, pending Defender update,
Store none, winget up to date with 1 pin, 619 MB temp). Found and fixed: `SPP\Clients` cannot even be opened
unelevated, and "cannot open" was read as "System Protection off" (`reg::key_missing` vs access denied).

## First real run (2026-12-07, deploy point 2, "Run everything now", 42 s)
All 11 steps ok; history file matches the admin log (4 changes, 530 MB freed). Windows Update installed KB2267602;
restore point skipped (one from 03:10 UTC); DISM finished in 1 s with exit 0 (dism.log: clean session, "Reboot
required=no": little to clean right after the update, not an error). Crash-check value migrated and the old one deleted.
Bug found: `SELECT ... FROM MSFT_StorageReliabilityCounter` returns nothing even elevated; counters come only through
`ASSOCIATORS OF {<disk __PATH>} WHERE ResultClass = MSFT_StorageReliabilityCounter` (fixed; verify at deploy point 3).
(Until ADR 0011 a normal-rights process could not `PrintWindow` the elevated admin window. Since ADR 0011 every page is in
the user window, so `tools/ui-shots.ps1` captures them; since ADR 0012 the sign-in view is the user window too.)

## API facts
- `SRSetRestorePointW` returns TRUE with the PREVIOUS sequence number when Windows skips creation (point within 24 h,
  `SystemRestorePointCreationFrequency`). Detect by comparing with the newest `SystemRestore` WMI object before.
- Windows has no restore-point count limit, only System Protection disk space (oldest dropped when full; Windows 11
  24H2 and later also drop points after 60 days, since the June 2025 update KB5060842). App Hub keeps the newest N itself with `SRRemoveRestorePoint(seq)` (SrClient.dll;
  Microsoft advises LoadLibrary + GetProcAddress, not a load-time import). `MaxShadowCopies` (VSS) was rejected: it
  caps every volume snapshot, not only restore points (2026-12-08). CI runners (Windows Server 2025) have no
  SrClient.dll (System Restore is client-only): the load fails with 126; tests must allow that (CI failed 2026-12-08). Sources: learn.microsoft.com
  `nf-srrestoreptapi-srremoverestorepoint`, `windows/configuration/point-in-time-restore`.
- `MpCmdRun -Scan` returns only 0 or 2; `-ReturnHR` gives the HRESULT. New threats: WMI `MSFT_MpThreatDetection`
  with `InitialDetectionTime >= <CIM datetime>`.
- Reliability counters (temperature, wear) need admin rights; matched to disks by `DeviceId`.
- `Delete-DeliveryOptimizationCache` has no API: Windows PowerShell by full path, `-NoProfile`, one marker line out.
- Store CLI with no updates prints `Checking for updates…` then `No updates found.` (exit 0). The update table format
  (box drawing) comes from the old script's notes; the fixture for it is synthetic.
- Old crash-check value: `HKLM\SOFTWARE\MaintenanceRoutine\LastCrashCheck`, .NET round-trip text with offset.
  Migrated to `SOFTWARE\AppHub\LastCrashCheckUtc` (Unix seconds) on the first real run, then deleted.

## Under Administrator Protection (not tested: off on the dev PC)
User Temp and thumbnails then belong to the hidden admin account's profile; winget pins differ (ADR 0007).

Last verified: 2026-12-07

## Deploy point 3 self-test (2026-12-07, `--selftest`)
- Drive health via the association: "Samsung SSD 990 PRO ... Healthy, 49 C, wear 0%" (counters work).
- Drivers policy and version hold: written and removed cleanly, policy key left as found. `PolicyState` showed no change after a
  WU search for either, so the drivers check is "registry written" only; the version hold is treated as unsupported on this
  Home PC (`HKLM\SOFTWARE\AppHub\FeatureHoldUnsupported=1`, control hidden).
- WU hide/unhide by UpdateID: pass (an optional driver update).
- winget per-user packages fail elevated with 0x8A15007D: the maintenance winget step reports them as "installed for you
  only" (ADR 0009). Unelevated queue round trip passed (`modules/apps/examples/queue.rs`).
- Startup: AMDNoiseSuppression off wrote `03`+FILETIME and Settings showed Off; on wrote `02`+zeros.

## Headless runs (ADR 0011, 2026-12-07)
- Manual and sign-in runs (token `run-auto`, ADR 0012) happen in the elevated `--admin <token>` helper (no window); it uses
  `runner::run` and publishes `%ProgramData%\AppHub\run\state` (progress throttled to 500 ms, heartbeat 5 s). The user
  window shows a run as interrupted after 30 s without a heartbeat (its own monotonic clock).
- Stop: the `stop` action writes `run\stop`; the runner checks it every 500 ms, also during the 3-minute network wait.
- Install, uninstall and self-update refuse while the "Run" admin mutex is held (1.2.1 and earlier also held "Auto") (`stop_running` would kill
  a windowless run in the middle of DISM or winget).

## Schedule and restore points (review 2026-12-08)
- Intervals are checked only at sign-in (and Run now): "every 8 hours" = the first sign-in at least 6 h after the last
  run (quarter tolerance). A last run more than max(interval, 24 h) in the future = wrong clock, due once.
- Downgrade is not supported for schedules: a step changed after 1.2.1 is in `ScheduleHours` and its days value is deleted,
  so 1.2.1 and earlier would show the default for it.
- `SRRemoveRestorePoint`: 0 = deleted, 13 (ERROR_INVALID_DATA) = no such point (Windows dropped it meanwhile: not a
  failure), 5 without admin. Points are ordered by creation time, then number; the point the run just made is never
  deleted; with no restore point list before creating, nothing is deleted. The loop stops between deletes on Stop.
- A run cut off by sign-out or power loss leaves `run\state` at `running` forever (only the runner
  rewrites it): never use the state file to decide whether to start a run; the "Run" mutex decides.
