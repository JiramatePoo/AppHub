# modules/apps: Apps page

Docs/PLAN.md C5.4. Safe Rust only. `AppsPage` with the queue in both windows (user window = default; ADR 0009).

## Files
- `lib.rs`: tabs Search | Installed (`Node::Segmented`; App sets removed 2026-12-07); worker jobs (search, `winget list`, versions,
  queue run);
  queue of `Action` (Install, Uninstall, Rollback = restore point + uninstall + install old version + blocking pin,
  Pin), shown only while not empty, one item at a time, per-item result, retry, pause when an installer needs a restart first; dedupe by action+id.
- Sort (`SORT_LISTS`): Search = Best match (winget order) / Name / Source; Installed = Name A-Z / Z-A / Updates first /
  Source. Display order only (buttons keep the row index).
- Search and Installed rows are `Node::Entry` (short name, icon from `winget::arp` read with each installed list).
  Search button sits on the text box row (`Node::TextBox { button }`); Refresh shares the Sort row once the list loaded;
  the Installed tab reloads by itself when nothing else runs. A winget run given up on (`still_running`) is reported,
  never followed by the next install.

## Invariants
- Never `--force` / `--ignore-security-hash` on installs; App Installer cannot be uninstalled or rolled back here.
- Local-only apps (`ARP\...`, `MSIX\...`, no source) get "Uninstall in Settings" instead.
- Elevated winget refuses per-user packages (0x8A15007D, `Outcome::UserScope`): change them from the user window.
- "Update to X" queues `Action::Install` without a version (winget install upgrades an installed app).
- `queue_install(name, id)`: another page adds a winget install (Performance: PawnIO); the user runs the queue as usual.
- `examples/queue.rs`: unelevated round trip (jq rollback + pin, fd install/uninstall).
- The queue runs only in the user window (ADR 0009, 0011: there is no admin window); installers for all users show
  their own Windows prompt.

Last verified: 2026-12-09
