# crates/winget: winget adapter

ADR 0005 (+ amendment: CLI only in v1). Safe Rust only. Shared by Apps, Updates and Maintenance.

## Files
- `run.rs`: `winget()` (App Installer package via `apphub_win::package`, never PATH), `run()` (hidden, stdin null,
  stdout on a reader thread, time limit, kill only when allowed, 3 s grace after exit for inherited pipes; `still_running` when it gave up waiting on an install
  that may not be killed: never start the next install then).
- `args.rs`: argument builders (`upgrade_list`, `upgrade_list_including_pinned`, `upgrade_one`, `install`, `uninstall`,
  `pin_list`, `pin_add` (Pinning/Blocking/Gating range, `--force` = overwrite the existing pin, verified), `pin_remove`,
  `search`, `show_versions`); ids/versions/ranges validated; never `--force` on install/uninstall, never
  `--ignore-security-hash`. `pin list --id X` ignores the filter (lists all pins).
- `arp.rs`: app icons from the Uninstall registry (`read()`; `find()` by `ARP\...` key, exact name, or a unique
  entry starting with a name winget cut with `…`).
- `rows.rs`: typed parsers (`parse_upgrade` first table only + pinned count + last line, `parse_pins`,
  `parse_search`, `parse_versions`, `parse_list` (ARP/MSIX ids may contain spaces; `managed()`)), id shape/safety
  checks.
- `table.rs`: first table split by header label positions in display width; `None` when labels are missing
  (localized Windows) → `rows::token_rows` fallback for upgrades.
- `text.rs`: ANSI/spinner/progress clean-up, `char_width` (Thai marks 0, East Asian wide 2).
- `codes.rs`: exit code → `Outcome` (verified list in the file header). `UserScope` (0x8A15007D): per-user package
  while elevated; change it from the user window (ADR 0009).
- `tests/fixtures/`: real captures (winget 1.29.379) + one synthetic upgrade table (README explains).

## Invariants
- No rows + non-zero exit = "could not check", never "up to date" (keep `last_line` for the UI).
- New winget version: capture its outputs into `tests/fixtures/` before changing the parser.
- Pins are per user; under Administrator Protection the elevated account has its own (ADR 0007).

Last verified: 2026-12-07
