# Rust + Win32 gotchas (AppHub)

Read before writing Win32/COM code. Add new gotchas here with the date seen.

## windows-sys / windows crates
- `windows-sys` 0.101: `BOOL` is not found under `Win32::Foundation` (Step 0, 2026-12-07). Use `i32` for BOOL parameters and results.
- docs.rs and web search show older versions (0.61): trust `cargo search windows-sys` / `cargo info` for the current version (0.101.0 on
  2026-12-07).
- Rust 2024 refuses `format!` (a reference) on a `static mut`: copy the value into a local first (`let fp = FIRST_PAINT_MS;`). Better: avoid
  `static mut`; keep window state in a struct reached through `GWLP_USERDATA`.
- Rust 2024: every unsafe call inside an `unsafe fn` needs its own `unsafe {}` block (`unsafe_op_in_unsafe_fn` is denied in the workspace).

- `windows` 0.101: `VARIANT` and every Task Scheduler method taking one need the `Win32_System_Ole` feature as well as
  `Win32_System_Variant` (methods silently missing otherwise: "no method named `RegisterTask`"). `VARIANT::from(&str)`
  and `VARIANT::default()` (empty) exist; `IRegisteredTask::Enabled()` returns `Result<VARIANT_BOOL>` (Step 2).
- `WM_MOUSELEAVE` (0x02A3) is not exported by the `UI_WindowsAndMessaging` module: a `match` arm named after it
  silently becomes a catch-all binding. Define a local const (Step 2).
- Public functions taking `HWND` (a raw pointer in windows-sys) trip clippy `not_unsafe_ptr_arg_deref`: take `isize`.
- Check the API surface in the local source when unsure: `%USERPROFILE%\.cargo\registry\src\*\windows-0.101.0\src\Windows\...`.

- **Crash (Step 10):** `DrawTextW` with an empty `Vec<u16>` (dangling pointer, count 0) crashed in USER32
  (0xC000041D inside the window procedure). Never pass an empty Vec's pointer to Win32, whatever the length: return
  early (the ui text helpers do).
- **Real-path checks vs 8.3 names:** `GetFinalPathNameByHandleW` returns long names; a root given with short components
  (`C:\Users\RUNNER~1\...` in CI's `%TEMP%`, long user names) never matched, so safe_delete skipped everything and CI was
  red from Step 7 to Step 10 unnoticed. Expand with `GetLongPathNameW` first. Always `gh run watch` after each push.
- COM from window callbacks: call through `tasks::on_mta` (short MTA thread + join). An STA call can pump messages
  and re-enter the window procedure while its state is borrowed. Never call COM while painting.
- Incident 2026-12-08 (v1.3.0): reordering `install_with` moved the `Com` guard below the Start menu shortcut, which
  then failed with 0x800401F0 (CO_E_NOTINITIALIZED); the self-update's start check rolled every update back. No test
  covers the elevated install, so: wrappers that need COM make their own guard (`Com::init` is a no-op on a thread
  that has one; `shortcut::create` does), with a test on a fresh thread; before tagging an install/self-update change,
  run `--install` from the local build once (one UAC prompt).

## Drawing and fonts (Material restyle, 2026-12-07)
- **A GDI+ `Graphics` made from an HDC restores that DC's state when deleted.** A clip set with `IntersectClipRect` and
  cleared with `SelectClipRgn(hdc, NULL)` *before* the Graphics was dropped came back on the drop; the next frame's
  first fill was clipped to the content pane and the nav rail never repainted (the indicator looked "stuck"). Set the DC
  clip after creating the Graphics and clear it after dropping it.
- An antialiased GDI+ fill of the whole client area costs 1-5 ms per frame (release): fill big rectangles with GDI
  `FillRect`; rounded panels with `gfx::fill_panel` (GDI rect + four AA quarter circles).
- f64 `powf/exp/ln/atan2/sin/cos` link the static CRT's math with its tables: ~45 KB of exe (seen in a `/MAP`
  build). `crates/ui/src/math.rs` replaces them. Find size growth with `cargo rustc --release -p apphub --bin AppHub --
  -C link-arg=/MAP:<file>` (a `RUSTFLAGS` `/MAP` breaks build scripts).
- Segoe UI Variable in GDI: `lfWeight` 600 on "Segoe UI Variable Text" picks the Bold instance (w700); use the
  weight-named family "Segoe UI Variable Text Semibold" (names are cut at 31 characters). Only the plain family names
  are font-linked to Tahoma, but `DrawTextW` still renders Thai in the weight-named faces (Uniscribe fallback, regular
  weight). The variable font costs ~0.65 MB private RAM.
- `AddFontMemResourceEx`: windows-sys declares the font-count out parameter `*const u32`; pass
  `(&mut n as *mut u32).cast_const()` and check `n == 1`. Large icon glyphs need `ANTIALIASED_QUALITY` (ClearType
  shows colour fringes).
- Screenshots: `tools/ui-shots.ps1` (PrintWindow per nav page, debug env overrides for look/DPI).
- **No manifest = DPI-unaware** (found 2026-12-07): the exe had none, so `GetDpiForWindow` was always 96 and Windows
  stretched the window on scaled displays. `app/AppHub.manifest` (PerMonitorV2) is embedded by `app/build.rs` with
  `/MANIFEST:EMBED /MANIFESTINPUT` (`rustc-link-arg-bins`: a plain `rustc-link-arg` would also hit build scripts).
  Check: `GetProcessDpiAwareness` of the running exe = 2.
- `MoveFileExW` REPLACE fails while any reader holds the target, even with delete sharing; `SetFileInformationByHandle`
  with `FileRenameInfoEx` + POSIX semantics (flags 1|2, not in windows-sys) replaces it (`files::write_atomic`, tested).
- (Historical, Startup apps removed 2026-12-07) elevated code listing startup entries must never read HKCU or the
  user's Startup folder.
- `Anim::value` + a held offset: the elastic edge keeps its held value in `State::overscroll_rest` (a finished spring is
  dropped). Lost mouse capture: handle `WM_CAPTURECHANGED` (no button-up comes). Text box ids stay below 65536
  (WM_COMMAND carries 16 bits). Known, not fixed: modal loops (`TrackPopupMenuEx`, `MessageBoxW` in `Ctx::confirm`)
  dispatch window messages while `&mut State` is held; nothing destroys the window there today.
- Animation frames: `SetTimer(16)` gives ~60 fps at best (15.6 ms tick, `WM_TIMER` lowest priority) and looked choppy
  at 120 Hz. `vsync.rs` waits on `DCompositionWaitForCompositorClock` (runtime lookup, System32 only; Windows 11) or
  `DwmFlush`; both return at once with the monitor asleep or nothing composed, so a short wait sleeps one period.
  `DWM_TIMING_INFO.qpcRefreshPeriod` has been seen absurd (Chromium): use `rateRefresh`, sanity-checked. Only one frame
  message in the queue at a time (`pending` flag), so slow paints drop frames instead of piling up.
- Springs on pixel values (scroll): past ~16,000 px an f32 cannot step by 0.001, so an absolute rest tolerance never
  ended the animation and frames ran at full CPU forever (v1.1.2, long winget list). `Spring::done` scales its
  tolerance with the value and a stalled step counts as arrived; test `large_pixel_values_settle`.
- `Anim::value(key, rest)`: a finished spring is dropped and `rest` is returned, so `rest` must be the state the value
  rests in now (scrollbar: shown until its hide time). A fixed 0 made the thumb blink on every wheel notch (v1.1.5).
- Long pages: every frame lays out the whole page. Rows outside `State::clip` are measured, not painted (and load no
  icons); `text_width`/`text_height` are cached (`paint::MEASURES`, cleared with the fonts). 400 app rows: 13.6 ms ->
  3.8 ms per frame. Icon arrivals repaint at most every 100 ms. Stress check: `crates/ui/examples/long_list.rs`.
- Exe size: each `sort_by_cached_key` call with its own key type compiles its own copy of the sort (~5 KB each;
  2026-12-07, ten list sorts took the exe from 1,017 KB to 1,070 KB, over the gate). Sort lists through
  `apphub_core::names::order_by(keys, reverse)` with string keys (compound keys joined by `\u{1}`).
- Exe size: `std::process::Command` (spawn path, env map, PATH search) cost ~59 KB; replaced by `win::spawn`
  (2026-12-07: 1,050,112 -> 990,720 B). Find the next big item with the link map (`cargo rustc --release -p apphub
  --bin AppHub -- -C link-arg=/MAP:<file>`, sort symbols by size). Small ones: `OnceLock`, iterator chains,
  `Duration::from_secs_f64` cost hundreds of bytes each in hot UI code.

- Exe size / start cost: windows-sys 0.101 links every function through raw-dylib, so any direct call makes its DLL a
  load-time import of AppHub.exe. DLLs only one page needs (pdh.dll) are loaded with `LoadLibraryExW(System32)` +
  `GetProcAddress` like srclient.dll (2026-12-09); `/DELAYLOAD` with windows-link has crash reports (windows-rs #5442).

## Build
- Cargo never deletes old test executables: each change leaves `target\<profile>\build\<crate>\<hash>\out\*.exe` + pdb
  (~10 GB in one day, 2026-12-07). `tools/clean-stale.ps1` runs `cargo clean -p` for our crates only (deps stay; next
  release build ~7 s). No stable Cargo GC for target dirs yet (cargo #17843 closed as duplicate of #17453).
- Static CRT through `.cargo/config.toml` (`+crt-static`): needed so the exe runs without the VC++ redistributable.
- `opt-level` "z" and "s" give the same exe size for the tile window; "s" is used (marginally faster).
- An empty `fn main` with std and static CRT is ~200 KB: std is most of the size budget's floor.
- MSVC target only: GNU-toolchain builds draw more Defender `!ml` false positives.

## Elevation and tasks (ADR 0003, 0007)
- `IRegisteredTask::Run` with `AllowDemandStart=false` returns success and does nothing; a disabled task returns `SCHED_E_TASK_DISABLED`.
  `params` fills `$(Arg0)` in the action arguments.
- Administrator Protection (`TypeOfAdminApprovalMode=2`): elevated code runs as another account (own HKCU/profile/TEMP); task-based no-prompt
  elevation is removed. Detect and fall back to `ShellExecuteExW` "runas".
- Named mutex squatting: a normal program can pre-create a fixed mutex name and block an elevated mode. Admin modes use a private namespace
  bounded by the Administrators SID (`CreateBoundaryDescriptorW` + `AddSIDToBoundaryDescriptor` + `CreatePrivateNamespaceW`).
- UIPI is a feature, not a security boundary: every admin change needs an explicit confirm step.
- Task XML `<Priority>` defaults to 7 (below normal): AppHub sets 5 (admin) / 6 (auto-run, normal rights since ADR 0012) so windows stay responsive.
- An elevated process started through UAC reports the requesting process as its parent: `install` skips its parent
  when stopping running copies (the waiting non-elevated copy restarts the UI afterwards).
- **Incident (deploy point 1, 2026-12-07):** an elevated process with refused arguments picked its log by mode and wrote
  into the user's `%LOCALAPPDATA%` log (an elevated write into a user-controlled file = link attack). Rule: choose
  admin vs user places by `is_elevated()`, never by the parsed mode.
- Verified on the dev PC (Home 26H2, classic UAC): a medium process can `IRegisteredTask::Run` the HighestAvailable
  interactive task registered by `--install` (no security descriptor change needed); UIPI rejects PostMessage/SendMessage
  from medium to the admin window with error 5; a medium process cannot terminate it.
- `ProgramData` lets normal users create folders: `%ProgramData%\AppHub` is trusted only when owned by Administrators or
  SYSTEM and not a reparse point (`secure_dir`).

## Environment of this dev PC
- wt.exe is an App Execution Alias living in `C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_*`; start it through the shell.
- claude.exe lives in `%USERPROFILE%\.local\bin\claude.exe`.
- Old maintenance state: `HKLM\SOFTWARE\MaintenanceRoutine\LastCrashCheck` = local time with offset (.NET round-trip "o" format). Parse
  with the offset, convert to UTC, then remove after migration (Step 13).

Last verified: 2026-12-07
