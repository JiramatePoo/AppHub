# 0005. winget: CLI for changes and pins, COM for search

Date: 2026-12-07. Status: accepted.

## Context
winget 1.29 (installed) has no machine-readable list/upgrade output (winget-cli issue 3051). Its COM API offers search and upgrade
(`FindPackages`, `UpgradePackageAsync`) but no pin API (checked in its winmd; a proposal exists, PR 6190), and elevated COM use has reported
crashes. Pins are per user.

## Decision
One adapter, `crates/winget`, behind one interface:
- CLI (`winget.exe` resolved from the newest `Microsoft.DesktopAppInstaller_*_x64__8wekyb3d8bbwe` folder, never from PATH) for install,
  uninstall, upgrade per exact id/source/version, and `pin add/remove/list`. Output parsed by a table parser tested on real captured outputs
  (Thai and odd names, `> 3.22` versions, a second table, error lines, truncated columns).
- COM `FindPackagesAsync` in the normal-user process for search (structured data); CLI `winget search` as fallback.
- Never `--force`, never `--ignore-security-hash`; a hash mismatch fails the item.

## Consequences
- The parser is the risk point: every new winget version gets its outputs captured and added to the tests.
- Under Administrator Protection (ADR 0007) the elevated account has its own pins, so winget steps run from the user process there.
