# Rust + Win32 gotchas (AppHub)

Read before writing Win32/COM code. Add new gotchas here with the date seen.

## windows-sys / windows crates
- `windows-sys` 0.101: `BOOL` is not found under `Win32::Foundation` (Step 0, 2026-12-07). Use `i32` for BOOL parameters and results.
- docs.rs and web search show older versions (0.61): trust `cargo search windows-sys` / `cargo info` for the current version (0.101.0 on
  2026-12-07).
- Rust 2024 refuses `format!` (a reference) on a `static mut`: copy the value into a local first (`let fp = FIRST_PAINT_MS;`). Better: avoid
  `static mut`; keep window state in a struct reached through `GWLP_USERDATA`.
- Rust 2024: every unsafe call inside an `unsafe fn` needs its own `unsafe {}` block (`unsafe_op_in_unsafe_fn` is denied in the workspace).

## Build
- Static CRT through `.cargo/config.toml` (`+crt-static`): needed so the exe runs without the VC++ redistributable.
- `opt-level` "z" and "s" give the same exe size for the tile window; "s" is used (marginally faster).
- An empty `fn main` with std and static CRT is ~200 KB: std is most of the size budget's floor.
- MSVC target only: GNU-toolchain builds draw more Defender `!ml` false positives.

## Elevation and tasks (ADR 0003, 0007)
- `IRegisteredTask::Run` with `AllowDemandStart=false` returns success and does nothing; a disabled task returns `SCHED_E_TASK_DISABLED`.
  `params` fills `$(Arg0)` in the action arguments.
- Administrator Protection (`TypeOfAdminApprovalMode=2`): elevated code runs as another account (own HKCU/profile/TEMP); task-based no-prompt
  elevation is removed. Detect and fall back to `ShellExecuteExW` "runas".
- Named mutex squatting: a normal program can pre-create a fixed mutex name and block an elevated mode. Admin/auto modes use a private namespace
  bounded by the Administrators SID (`CreateBoundaryDescriptorW` + `AddSIDToBoundaryDescriptor` + `CreatePrivateNamespaceW`).
- UIPI is a feature, not a security boundary: every admin change needs an explicit confirm step.

## Environment of this dev PC
- wt.exe is an App Execution Alias living in `C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_*`; start it through the shell.
- claude.exe lives in `%USERPROFILE%\.local\bin\claude.exe`.
- Old maintenance state: `HKLM\SOFTWARE\MaintenanceRoutine\LastCrashCheck` = local time with offset (.NET round-trip "o" format). Parse
  with the offset, convert to UTC, then remove after migration (Step 13).

Last verified: 2026-12-07
