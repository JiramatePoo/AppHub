# modules/launcher: Claude Code launcher

Docs/PLAN.md C5.1. Port of the old `claude-pick.ps1` (parity rules are in the file comments). Safe Rust only.

## Files
- `lib.rs`: `Launcher` page: `new(roots)` scans folders (UI thread, fast), `start_icons(waker)` loads icons on a worker
  thread, `wake()` collects them, `nodes()` builds the page, `action(id)` launches / opens folder, `context_menu(id)`.
  Id ranges: tiles `TILE_BASE..`, continue `20_000..`, open folder `30_000..` (`Launcher::handles`).
- `items.rs`: General (Desktop) + visible subfolders of each root, sorted case-insensitively, deduplicated; missing
  roots kept as `found: false` (grey header).
- `letter.rs`: tile letter (Thai leading vowels skipped, grapheme kept whole).
- `wt.rs`: `wt.exe` arguments (`;` → `\;`, trailing `\` → `\.`), console fallback arguments.
- `unity.rs`: Unity project detection (depth 0/1), icon GUID from `ProjectSettings.asset`, texture lookup by `.meta`
  GUID (texture metas only), `IconCache` (TSV in `%LOCALAPPDATA%\AppHub\icon-cache.tsv`), newest Unity Editor exe.
- `examples/icon_probe.rs`: times each icon lookup stage for one folder.

## Invariants
- The folder is re-checked at click (deleted, dangling junction, OneDrive offline).
- No launch while AppHub itself runs elevated (Claude would inherit admin rights): the page shows a warning instead.
- After a successful launch the window closes (old picker behaviour).
- Gotchas: `docs/claude/launcher.md`.

Last verified: 2026-12-07
