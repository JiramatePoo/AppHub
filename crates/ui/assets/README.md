# Icon fonts

`AppHubSymbols.ttf` (outlined, FILL 0) and `AppHubSymbolsFill.ttf` (filled, FILL 1) are subsets of
**Material Symbols Rounded** by Google, licensed under the Apache License 2.0 (`LICENSE-MaterialSymbols.txt`).
Changes from the original: static instances (wght 400, GRAD 0, opsz 24), only the icons in `tools/icons/icons.txt`,
layout tables and hinting removed, renamed to "AppHub Symbols" / "AppHub Symbols Fill".

Source: github.com/google/material-design-icons, `variablefont/MaterialSymbolsRounded[FILL,GRAD,opsz,wght].ttf`,
SHA-256 `7E74E36533CCEE12C2B81E75BFCF3CCF123D3BB7E7E46D65D94445F23DB0C97C` (downloaded 2026-12-07).
Regenerate with `tools/icons/subset.py` (fonttools 4.69.1); the output is byte-identical on re-runs.
