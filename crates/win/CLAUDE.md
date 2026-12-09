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
- `secure_dir.rs`: admin-owned folders under ProgramData: owner must be Administrators/SYSTEM and the DACL is set again
  when it differs; untrusted (wrong owner, junction) folders are moved aside under a random name.
- `env.rs`: clean environment for elevated modes (`clean_vars` pure + tests, `gather`, `apply`).
- `process.rs`: UAC relaunch (`run_elevated_and_wait`, `start_elevated`), `spawn`, `shell_open` (ShellExecute: App
  Execution Aliases like `wt.exe`, folders), find/stop running copies (skips own parent), `quote_arg`.
- `dialog.rs`: folder picker.
- `package.rs`: files inside MSIX packages by family (`winget_exe()`), newest version, only under WindowsApps.
- `safe_delete.rs`: link-safe delete (handle-based real-path check, root 8.3 names expanded first, no reparse points, no hard links, `\\?\` paths) +
  security tests (junction swap race, redirected root, hard links, read-only, locked, >260 chars).
- `spawn.rs`: `spawn(exe, args, hidden, stdout)` -> `Child` (CreateProcessW, stdin/stderr NUL, stdout pipe, only the
  child's own handles inherited via `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`; `try_wait`/`wait_ms`/`kill`; children start
  in System32; `.bat`/`.cmd` and NUL in arguments refused). Replaces `std::process::Command` in shipped code (that cost
  ~59 KB of exe). All process creation goes through it (its pipe ends are briefly inheritable).
- `child.rs`: hidden system tools, stdout streamed by line (`\r` too; UTF-8 else OEM code page; 64 KB per piece, 1 MB
  kept, cut on a char boundary), time limit, kill only when allowed (also after the output ended early).
- `wmi.rs` (query, call method), `wua.rs` (Windows Update Agent: search, install, hide/unhide by UpdateID), `events.rs` (EvtQuery XPath; `report_warning` to the Application log, source AppHub: only for the refused elevated start), `system.rs`
  (Recycle Bin, fixed drives, System Protection, restore point create / `remove_restore_point` (SrClient.dll loaded
  from System32 on demand, no load-time import), volume).
- `net.rs` (internet + metered via Network List Manager), `power.rs` (pending-restart reasons, `restart_now`).
- `reg.rs` also: `enum_keys`, `get_multi`/`set_multi`, `key_missing` (not found) vs `key_exists` (openable).
- COM on worker threads: `tasks::Com::init_mta()`. COM from window callbacks: `tasks::on_mta(|| ...)` (never
  call COM on the UI thread inside a callback or while painting: re-entrancy).
- `files.rs`: replace/move, delete-on-reboot, `write_atomic` (temp + POSIX-semantics rename: works while readers hold
  the old file with delete sharing; else MoveFileEx with retries).
- `tasks.rs`: Task Scheduler COM (root folder): register from XML, run with `$(Arg0)`, enable, `runs_highest`, delete. `Com` guard.
- `shortcut.rs`: `.lnk` via IShellLinkW (makes its own COM guard; test on a fresh thread).
- Hardware (Performance page, ADR 0013): `pdh.rs` (PDH query; pdh.dll loaded from System32 at first use, English
  counter paths, wildcard arrays), `gpu.rs` (D3DKMT adapters: name, dedicated memory, deci-°C temperature; handles closed every
  call; `order` = dedicated GPUs first), `storage.rs` (physical drives with access-0 handles: model, bus, SSD, temperature only on safe buses and
  powered-on disks, NVMe health-log fallback), `cpu.rs` (CPUID vendor/family/model), `pawnio.rs` (PawnIO driver
  IOCTLs, `PciLock` = `Global\Access_PCI`; elevated helper only), `system::memory`, `system::smbios` (raw table). Units: `docs/claude/performance.md`.
- `instance.rs` also: `AdminEvent` (auto-reset event in the admin namespace; sensors lease renewal).
- `window.rs`: focus another instance, `wake_all(class)` (posts the widget kit's wake-up; elevated → user window is
  allowed by UIPI), message box.

## Invariants
- Elevated code reads behaviour only from HKLM and admin-owned folders; never HKCU, `%LOCALAPPDATA%`, `%TEMP%`, PATH.
- COM calls need a `tasks::Com` guard on the calling thread.
- Public functions take window handles as `isize`, not raw pointers (clippy `not_unsafe_ptr_arg_deref`).
- `http.rs`: HTTPS GET via WinHTTP (system proxy, HTTPS-only redirects, size cap, `HttpError` text for 403/429 limits);
  `hash.rs`: SHA-256 via CNG; `random.rs`: system RNG (keygen, admin request ids, aside names).

Last verified: 2026-12-09
