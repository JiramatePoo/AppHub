# modules/diskspace: Disk space finder

Docs/PLAN.md C5.6. Safe Rust only. `DiskPage` (user window).

- Sort: the 60 biggest subfolders, by Size (default) or Name (`sort_disk` in user settings).
- `lib.rs`: `scan(root, cancel, progress)` (worker thread; reparse points never followed or counted; placeholders /
  offline files counted by on-disk size via `GetCompressedFileSizeW`, never opened; unreadable folders counted),
  tree with sizes rolled up, `unity_rebuildable` (Library/Temp/Logs/obj inside a Unity project) → Recycle Bin only,
  refused while `Temp\UnityLockfile` exists; `known_cache` notes (npm, NuGet, pip, crash dumps: never cleared here).
- Results stay in memory with their scan time; rescanning is explicit.

Last verified: 2026-12-07
