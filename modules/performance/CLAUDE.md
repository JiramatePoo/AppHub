# modules/performance: Performance page + sensors helper

ADR 0013. Safe Rust only (`#![forbid(unsafe_code)]`); Win32 in `crates/win` (`pdh`, `gpu`, `storage`, `cpu`, `pawnio`,
`system::memory`). Gotchas, units and constants: `docs/claude/performance.md` (read before changing).

## Files
- `lib.rs`: `PerformancePage` (`start(waker)` / `stop()` from `main_ui` on page select, `wake`, `nodes`,
  `wants_pawnio(id)`). Worker thread: 1 s loop while the page is shown; PDH query opened per visit; drives from PDH
  instances (details per drive, temperatures every 5 s and when the drive list changes); CPU temperature from `run\sensors` (helper) or ACPI zones.
  Renews the helper every 20 s with `admin::request_quiet(Action::Sensors)`.
- `sample.rs`: pure + tested: GPU busiest-engine aggregation, VRAM per luid, disk instances, Tctl/CCD decode,
  `ccd_registers` (copied from Linux k10temp), `tctl_offset`, `Sensors` file format, zone filter, formatting,
  SMBIOS memory slots (`memory_slots`, `memory_summary` = title + running speed, `brand_from_part`).
- `sensors.rs`: elevated helper for `--admin sensors.n<id>`: "Sensors" admin mutex (one sampler), "SensorsRenew"
  admin event (lease 45 s), PawnIO + embedded `assets/AMDFamily17.bin`, `Global\Access_PCI` around SMN reads.
- `examples/page_window.rs`: the page in a tall window (all rows visible) for layout/value checks.

## Invariants
- The helper reads nothing user-writable, takes no arguments, writes only `run\sensors`; renewals write no answer
  file and no log lines (`admin_action.rs` returns before both).
- Never bundle or download the PawnIO driver; missing → "Install PawnIO" queues winget `namazso.PawnIO` in Apps.
- Administrator Protection on → no helper requests (each would be a UAC prompt).

Last verified: 2026-12-09
