# crates/win: safe Win32 wrappers

All system-call `unsafe` of AppHub lives here or in `crates/ui`. Callers stay safe Rust (`#![forbid(unsafe_code)]`).
Gotchas: `docs/claude/rust-win32.md`. Decisions: ADR 0003 (privilege levels), 0004 (install), 0007 (admin task).

## Files
- `lib.rs`: `WinError` (Win32 code or HRESULT as u32), `Result`.
- `wide.rs`: UTF-16 helpers (`wz` = NUL-terminated).
- `reg.rs`: registry get/set/delete, 64-bit view.
- `paths.rs`: OS folders from Known Folder IDs / system calls, never from env vars. `user_*` = user-writable places
  (`user_desktop`, `user_profile`, `user_local_appdata`, `user_programs`).
- `token.rs`: elevation, user SID, `session_user()` (signed-in person, also under Administrator Protection), `admin_protection_on()`.
- `instance.rs`: single instance. User mode `Local\AppHub.<name>`; admin modes in a private namespace bounded by Administrators.
- `secure_dir.rs`: admin-owned folders under ProgramData; untrusted (wrong owner, junction) folders are moved aside.
- `env.rs`: clean environment for elevated modes (`clean_vars` pure + tests, `gather`, `apply`).
- `process.rs`: UAC relaunch (`run_elevated_and_wait`, `start_elevated`), `spawn`, `shell_open` (ShellExecute: App
  Execution Aliases like `wt.exe`, folders), find/stop running copies (skips own parent), `quote_arg`.
- `dialog.rs`: folder picker, JSON open/save dialogs (`pick_json`).
- `package.rs`: files inside MSIX packages by family (`winget_exe()`), newest version, only under WindowsApps.
- `safe_delete.rs`: link-safe delete (handle-based real-path check, root 8.3 names expanded first, no reparse points, no hard links, `\\?\` paths) +
  security tests (junction swap race, redirected root, hard links, read-only, locked, >260 chars).
- `spawn.rs`: `spawn(exe, args, hidden, stdout)` -> `Child` (CreateProcessW, stdin/stderr NUL, stdout pipe, only the
  child's own handles inherited via `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`; `try_wait`/`wait_ms`/`kill`). Replaces
  `std::process::Command` in shipped code (that cost ~59 KB of exe).
- `child.rs`: hidden system tools, stdout streamed by line (`\r` too), time limit, kill only when allowed.
- `wmi.rs` (query, call method), `wua.rs` (Windows Update Agent: search, install, hide/unhide by UpdateID, history), `events.rs` (EvtQuery XPath), `system.rs`
  (Recycle Bin, fixed drives, System Protection, restore point, volume).
- `net.rs` (internet + metered via Network List Manager), `power.rs` (pending-restart reasons, `restart_now`).
- `reg.rs` also: `enum_keys`, `get_multi`/`set_multi`, `key_missing` (not found) vs `key_exists` (openable).
- COM on worker threads: `tasks::Com::init_mta()`. COM from window callbacks: `tasks::on_mta(|| ...)` (never
  call COM on the UI thread inside a callback or while painting: re-entrancy). `tasks::logon_tasks()` lists logon tasks.
- `reg.rs` also `enum_values`, `get_binary`/`set_binary`, `data_to_string`; `files.rs` also `on_disk_size`
  (placeholders, never opened), `recycle` (Recycle Bin only); `paths.rs` also Startup folders.
- `files.rs`: replace/move, delete-on-reboot, `write_atomic` (temp + POSIX-semantics rename: works while readers hold
  the old file with delete sharing; else MoveFileEx with retries).
- `tasks.rs`: Task Scheduler COM (root folder): register from XML, run with `$(Arg0)`, enable, delete. `Com` guard.
- `shortcut.rs`: `.lnk` via IShellLinkW.
- `window.rs`: focus another instance, `wake_all(class)` (posts the widget kit's wake-up; elevated → user window is
  allowed by UIPI), message box.

## Invariants
- Elevated code reads behaviour only from HKLM and admin-owned folders; never HKCU, `%LOCALAPPDATA%`, `%TEMP%`, PATH.
- COM calls need a `tasks::Com` guard on the calling thread.
- Public functions take window handles as `isize`, not raw pointers (clippy `not_unsafe_ptr_arg_deref`).
- `http.rs`: HTTPS GET via WinHTTP (system proxy, HTTPS-only redirects, size cap, `HttpError` text for 403/429 limits);
  `hash.rs`: SHA-256 via CNG; `random.rs`: system RNG (keygen only).

Last verified: 2026-12-07
