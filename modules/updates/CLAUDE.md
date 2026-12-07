# modules/updates: Updates page

Docs/PLAN.md C5.3, ADR 0011. Safe Rust only. `UpdatesPage` in the user window; loads lazily (first visit) on a worker
thread. Machine-wide changes are sent to the admin helper (`Pending`), which runs `admin.rs`.

## Files
- `lib.rs`: `UpdatesPage` (`start(waker)`, `wake`, `nodes`, `action`), worker jobs (load, winget pin command, WU hide by
  UpdateID), `Data` (upgrades incl. pinned, pins, pending WU updates + drivers, hidden updates, WU history, auto-run
  exclusions from HKLM `SOFTWARE\AppHub\ExcludedApps`).
- `settings_nodes()`: Settings > Updates (drivers, version hold, Windows Update / Store links); policy actions work
  before the page loaded (`set_waker`). Exclusions are listed in Settings > Maintenance.
- App updates sort Name A-Z / Z-A (`SORT_LISTS`, display order only).
- App update rows are `Node::Entry` (short name, icon from `winget::arp`, read with each check).
- `policy.rs`: drivers exclusion and feature-version hold under `HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate`;
  key removed again only when AppHub created it (`CreatedWuPolicyKey`); `policy_state()` reads WU's `PolicyState`;
  `FeatureHoldUnsupported` hides the hold control (set from the Step 8 Home test).

## Invariants
- winget pins are per user: changed only in the user window (correct under Administrator Protection too).
- WU hide/unhide, policies and exclusions: `admin.rs` in the elevated helper (re-checks ids; include only ids already in
  the HKLM list); every change is logged.
- After a full load in the user window, the counts go to Home's cache (`apphub_home::write_updates_cache`).
- Store apps: no per-app control exists on Home (link to Store downloads); pause all: link to Settings only.

Last verified: 2026-12-07
