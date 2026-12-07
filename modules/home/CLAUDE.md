# modules/home: Home dashboard

Docs/PLAN.md C5.0. Safe Rust only. `HomePage::refresh()` when the page is shown; cheap reads only.

- Reads: last run (`%ProgramData%\AppHub\history`), restart reasons (`power::pending_reasons`) + Restart now (confirm),
  fixed drives, auto-run state (via `tasks::on_mta`) and due steps, updates counts from `updates-cache.txt`
  (written by the user window's Updates page; `write_updates_cache`, never from elevated code).
- `GO_UPDATES` / `GO_MAINTENANCE` are handled by the main window (navigation).
- `examples/home_probe.rs` (data), `examples/home_window.rs` (nodes in a bare window; found the empty-text crash).

Last verified: 2026-12-07
