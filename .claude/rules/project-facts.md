# AppHub project facts (always loaded)

- **What:** one lightweight Windows 11 app replacing a Claude Code project picker and an elevated maintenance script. Plan and runbook:
  `docs/PLAN.md` (Part A decisions, Part B steps with checkboxes, Part C reference). Decisions: `docs/decisions/README.md`.
- **Target:** Windows 11 Home 26H2 (build 26300), x64, desktop. Must also work on Pro. UAC classic Admin Approval Mode on the dev PC;
  Administrator Protection must be detected (ADR 0007).
- **Toolchain:** Rust 1.100.1 pinned in `rust-toolchain.toml`, edition 2024, MSVC target only, static CRT (`.cargo/config.toml`).
  `windows-sys` 0.101 for Win32; `windows` 0.101 only where COM/WinRT is needed. cargo is in `%USERPROFILE%\.cargo\bin` (prepend it to PATH
  in shells started before the install).
- **Budgets (docs/PLAN.md C9):** exe < 1.25 MB (CI hard gate; 1 MB until 2026-12-09, ADR 0013), launcher window < 60 ms, < 5 MB private RAM (launcher), < 15 MB (Maintenance page),
  GDI handles flat over 100 open/close cycles. Runtime limits are measured on the dev PC before a release.
- **Name:** shown as **App Hub** (windows, Start menu, Apps list, dialogs, release titles; 2026-12-07). Internal ids stay
  `AppHub`: exe, `C:\Program Files\AppHub`, task names, registry keys, mutexes, repo, manifest `name`.
- **Install:** `C:\Program Files\AppHub\AppHub.exe` only (tasks run it elevated; never a user-writable path). Admin settings
  `HKLM\SOFTWARE\AppHub`; user settings `%LOCALAPPDATA%\AppHub\settings.toml`. Elevated code never reads user-writable state (one exception: the light/dark theme DWORD, read as a bool; ADR 0003 amendment).
- **Layout:** `app/` (exe), `crates/{core,ui,win,engine,winget}`, `modules/{launcher,maintenance,updates,apps,performance,selfupdate}` (Home, Startup apps, Disk space removed 2026-12-07),
  `tools/keygen` (release signing, never shipped), `tools/icons` (icon font subsets), `tools/ui-shots.ps1` (screenshots), `tools/clean-stale.ps1` (stale build output), `docs/`. Each crate/module folder gets a `CLAUDE.md` map once it has real code; gotchas go to `docs/claude/<area>.md`.
- **Step check (every runbook step):** `cargo build --release`, `cargo test`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo fmt --check`, footprint gate, maps/docs updated, box ticked in `docs/PLAN.md`, commit + push, CI green.
- **Repo:** `JiramatePoo/AppHub`, public, `main`. Secret scanning + push protection on. Commits use the GitHub noreply email (repo-local
  config). Never commit keys; the release signing key lives only in Actions secrets + the owner's offline copy (ADR 0008).
- **CI:** `.github/workflows/ci.yml`, windows-latest (Server 2025 + VS 2026). Actions pinned to full commit SHAs with a version comment;
  `permissions: contents: read` unless a job needs more. cargo-audit job on ubuntu. `release.yml`: tag `vX.Y.Z[-pre]` →
  signed release (draft, upload, publish; `-pre` tags are pre-releases). Release = push, CI green (~1.5 min), tag only when the owner asks (finished changes are opened as a local build instead, PLAN A2 #9);
  the release job only builds (restore-only cache, `shared-key: windows-build` like CI's, refuses commits without green CI), ~1 min; watch it in the background.
- **Panics:** release builds use `panic = "abort"`: maintenance steps and worker threads return errors, never panic.
- **Text:** files are UTF-8 without BOM, LF (`.gitattributes`). Thai text in the UI goes through `DrawTextW` (GDI shaping).
- **Look:** Material 3 Expressive, follows the Windows theme/accent (ADR 0010); tokens and component specs in
  `docs/claude/ui-design.md` (read before changing how anything looks). Words: `.claude/rules/ui-wording.md` (Windows wording;
  search common wording before adding new text).
- **Rust/Win32 gotchas:** `docs/claude/rust-win32.md` (read before writing Win32 code).

Last verified: 2026-12-07
