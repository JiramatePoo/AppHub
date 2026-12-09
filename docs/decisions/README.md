# Architecture decision records

Nygard format (context, decision, consequences). Supersede, never delete: a replaced ADR gets "Status: superseded by NNNN".

| # | Decision | Status |
|---|---|---|
| [0001](0001-rust.md) | Rust, windows-sys, size-first release profile | accepted |
| [0002](0002-gdi-widget-kit.md) | Own widget kit on GDI + GDI+ | accepted |
| [0003](0003-one-exe-two-privilege-levels.md) (amended 2026-12-07, 2026-12-08) | One exe, two privilege levels, no service | accepted |
| [0004](0004-program-files-and-scheduled-tasks.md) | Program Files install, scheduled tasks | accepted; auto-run run level superseded by 0012 |
| [0005](0005-winget-cli-and-com.md) | winget CLI for changes and pins, COM for search | accepted |
| [0006](0006-startupapproved-format.md) | Undocumented StartupApproved format (risk accepted) | obsolete (Startup apps removed) |
| [0007](0007-admin-task-without-uac-prompt.md) | Admin pages through an on-demand task, Administrator Protection fallback | accepted; safeguard 1 superseded by 0011 |
| [0008](0008-self-update-signed-manifest.md) (amended 2026-12-07) | Self-update with an Ed25519-signed manifest, manual check | accepted |
| [0009](0009-apps-queue-in-user-window.md) | Apps queue in the user window (winget refuses per-user packages elevated) | accepted |
| [0010](0010-material-3-expressive-design-system.md) | Material 3 Expressive design system (follows Windows theme and accent) | accepted |
| [0011](0011-one-window-admin-actions.md) (amended 2026-12-08) | One window: admin actions through the task without a window or prompt | accepted |
| [0012](0012-sign-in-opens-main-window.md) | Sign-in opens the main window on Maintenance (normal-rights task, `run-auto` token) | accepted |
| [0013](0013-performance-page-and-sensors-helper.md) | Performance page; CPU temperature through an elevated sensors helper and PawnIO; exe gate 1.25 MB | accepted |
