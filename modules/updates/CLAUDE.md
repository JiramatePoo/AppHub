# modules/updates: Updates page

Docs/PLAN.md C5.3. Safe Rust only. One `UpdatesPage` used by the user window (`admin = false`) and the admin window
(`admin = true`); it loads lazily (first visit) on a worker thread.

## Files
- `lib.rs`: `UpdatesPage` (`start(waker)`, `wake`, `nodes`, `action`), worker jobs (load, winget pin command, WU hide by
  UpdateID), `Data` (upgrades incl. pinned, pins, pending WU updates + drivers, hidden updates, WU history, auto-run
  exclusions from HKLM `SOFTWARE\AppHub\ExcludedApps`).
- `policy.rs`: drivers exclusion and feature-version hold under `HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate`;
  key removed again only when AppHub created it (`CreatedWuPolicyKey`); `policy_state()` reads WU's `PolicyState`;
  `FeatureHoldUnsupported` hides the hold control (set from the Step 8 Home test).

## Invariants
- winget pins are per user: changed only in the user window (correct under Administrator Protection too).
- WU hide/unhide, policies and exclusions: admin window only; every change is logged.
- After a full load in the user window, the counts go to Home's cache (`apphub_home::write_updates_cache`).
- Store apps: no per-app control exists on Home (link to Store downloads); pause all: link to Settings only.

Last verified: 2026-12-07
