# AppHub

Lightweight Windows 11 app (Rust, own GDI widget kit): Claude Code launcher, maintenance, updates, apps, self-update.
Facts and budgets: `.claude/rules/project-facts.md` (always loaded). Runbook and live status: `docs/PLAN.md`; read Part A + B at session start
and after every context summary.

## Map
- `app/`: `AppHub.exe` entry (`src/main.rs`), registers modules, picks the mode from the command line.
- `crates/`: `core` (shell, modes, settings, install), `ui` (widget kit), `win` (safe Win32 wrappers), `engine` (step scheduler),
  `winget` (winget adapter).
- `modules/`: one crate per feature page; adding a feature = one new folder + one line in `app/`.
- `tools/`: `keygen` (release signing), `icons` (Material Symbols subsets, `make-app-ico.ps1` app icon), `ui-shots.ps1` (page screenshots),
  `clean-stale.ps1` (deletes stale build output of our crates; run before the final build of each change).
- `THIRD-PARTY-NOTICES.md`: licences of embedded third-party parts (attached to every release; keep in step with assets).
- `docs/decisions/`: ADRs (index `README.md`). `docs/claude/`: area gotchas (`rust-win32.md` first).
- `.github/workflows/ci.yml`: build, clippy, fmt, tests, exe size gate, cargo-audit.

## Rules
- Unsafe Win32 code lives in `crates/win` and `crates/ui` behind safe functions; modules stay safe Rust.
- Elevated modes never read user-writable state (ADR 0003, 0007); only exception: the theme DWORD (ADR 0010).
- Every runbook step ends with the step check listed in the facts file.

Last verified: 2026-12-07
