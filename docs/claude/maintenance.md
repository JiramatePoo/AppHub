# Maintenance: verified behaviour and gotchas

## Dry-run comparison with the old script (2026-12-07, unelevated)
`maintenance.ps1 -DryRun -Snapshot <png>` vs `cargo run --release -p apphub-maintenance --example dry_run`: same
results for every step (restore point "unknown", disk health + free space, crash window, pending Defender update,
Store none, winget up to date with 1 pin, 619 MB temp). Found and fixed: `SPP\Clients` cannot even be opened
unelevated, and "cannot open" was read as "System Protection off" (`reg::key_missing` vs access denied).

## API facts
- `SRSetRestorePointW` returns TRUE with the PREVIOUS sequence number when Windows skips creation (point within 24 h,
  `SystemRestorePointCreationFrequency`). Detect by comparing with the newest `SystemRestore` WMI object before.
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
