# modules/apps: Apps page

Docs/PLAN.md C5.4. Safe Rust only. `AppsPage` in the user window (view only) and the admin window (queue).

## Files
- `lib.rs`: tabs Search | Installed | App sets; worker jobs (search, `winget list`, versions, export, queue run);
  queue of `Action` (Install, Uninstall, Rollback = restore point + uninstall + install old version + blocking pin,
  Pin), one item at a time, per-item result, retry, pause when an installer needs a restart first; dedupe by action+id.
- `sets.rs`: app set = winget export JSON + top-level `AppHub` key (`FormatVersion`, `Pins`); validated reader
  (problems listed, never fatal), `add_extras` for saving.
- `tests/fixtures/set_jq.json`: also used by the CI "fresh Windows" step.

## Invariants
- `winget import` ignores the `AppHub` key (verified 2026-12-07, winget 1.29): sets work without AppHub.
- Never `--force` / `--ignore-security-hash` on installs; App Installer cannot be uninstalled or rolled back here.
- Local-only apps (`ARP\...`, `MSIX\...`, no source) get "Uninstall in Settings" instead.
- Under Administrator Protection, per-user installs from the admin window land in the hidden admin profile (ADR 0007).

Last verified: 2026-12-07
