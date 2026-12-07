# modules/apps: Apps page

Docs/PLAN.md C5.4. Safe Rust only. `AppsPage` with the queue in both windows (user window = default; ADR 0009).

## Files
- `lib.rs`: tabs Search | Installed | App sets (`Node::Segmented`); worker jobs (search, `winget list`, versions, export, queue run);
  queue of `Action` (Install, Uninstall, Rollback = restore point + uninstall + install old version + blocking pin,
  Pin), shown only while not empty, one item at a time, per-item result, retry, pause when an installer needs a restart first; dedupe by action+id.
- Sort (`SORT_LISTS`): Search = Best match (winget order) / Name / Source; Installed = Name A-Z / Z-A / Updates first /
  Source. Display order only (buttons keep the row index).
- Search and Installed rows are `Node::Entry` (short name, icon from `winget::arp` read with each installed list).
- `sets.rs`: app set = winget export JSON + top-level `AppHub` key (`FormatVersion`, `Pins`); validated reader
  (problems listed, never fatal), `add_extras` for saving.
- `tests/fixtures/set_jq.json`: also used by the CI "fresh Windows" step.

## Invariants
- `winget import` ignores the `AppHub` key (verified 2026-12-07, winget 1.29): sets work without AppHub.
- Never `--force` / `--ignore-security-hash` on installs; App Installer cannot be uninstalled or rolled back here.
- Local-only apps (`ARP\...`, `MSIX\...`, no source) get "Uninstall in Settings" instead.
- Elevated winget refuses per-user packages (0x8A15007D, `Outcome::UserScope`): change them from the user window.
- "Update to X" queues `Action::Install` without a version (winget install upgrades an installed app).
- `examples/queue.rs`: unelevated round trip (jq rollback + pin, fd install/uninstall).
- The queue runs only in the user window (ADR 0009, 0011: there is no admin window); installers for all users show
  their own Windows prompt.

Last verified: 2026-12-07
