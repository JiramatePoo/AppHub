# Third-party notices

App Hub's `AppHub.exe` contains these third-party parts. Each is used unchanged. This file is attached to every
GitHub release next to the exe (`.github/workflows/release.yml`), and Settings > General links to it.

## AMDFamily17 module of PawnIO.Modules 0.2.12

- What: the signed PawnIO module App Hub's sensors helper loads to read AMD processor temperatures (ADR 0013).
  Embedded as `modules/performance/assets/AMDFamily17.bin`, SHA-256
  `dae74615761b78bdf064dfb3e136252ddcc6fc727d88f14738d0e5800d427a91`.
- Copyright (C) 2025 namazso <admin@namazso.eu>.
- Licence: GNU Lesser General Public License 2.1 or (at your option) any later version. Full text:
  `modules/performance/assets/LICENSE-PawnIO-Modules.txt`.
- Source: the complete source of release 0.2.12 is attached to every App Hub release as
  `PawnIO.Modules-0.2.12-source.zip` and kept in this repository at
  `modules/performance/assets/PawnIO.Modules-0.2.12-source.zip` (SHA-256
  `7ef5858098c1ff117319037401662182c3cc16d17cac900ede5370ed62fb64c6`, GitHub's archive of tag 0.2.12 of
  github.com/namazso/PawnIO.Modules). The module is `AMDFamily17.p` in it.
- The PawnIO driver itself is not part of App Hub; users install it separately (winget `namazso.PawnIO`).

## Material Symbols Rounded (icon font subset)

- Copyright Google LLC. Licence: Apache License 2.0, `crates/ui/assets/LICENSE-MaterialSymbols.txt`.
- Changes: subset and static instance, see `crates/ui/assets/README.md`.

## Microsoft Fluent Emoji "Toolbox" (app icon)

- Copyright (c) Microsoft Corporation. Licence: MIT, text in `app/icon/README.md`.
