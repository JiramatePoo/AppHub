# crates/ui: widget kit (GDI + GDI+)

ADR 0002. One top-level window per mode; the app describes its page as `Vec<Node>` and gets callbacks through `App`.

## Files
- `window.rs`: `run(app, RunOptions)`, message loop, layout + painting of `Node`s, hit-testing, keyboard focus
  (Tab/Shift+Tab, Enter/Space, Up/Down in the nav, Esc closes), mouse wheel scroll, DPI changes, WM_COPYDATA forwarding,
  `--measure` footprint output.
- `gfx.rs`: GDI+ startup guard, rounded rectangle fill/stroke.
- `theme.rs`: colors (GDI COLORREF = 0x00BBGGRR, GDI+ = 0xAARRGGBB).

## Invariants
- Text always through `DrawTextW` (Uniscribe shaping: Thai correct). Font "Segoe UI" (Thai via font linking).
- Pages are rebuilt after every callback; callbacks must be quick (long work goes to worker threads, from Step 4).
- `State` lives in `GWLP_USERDATA`, freed in `WM_NCDESTROY`.
- Sizes are in 96-DPI pixels, scaled with `sc()`.

Last verified: 2026-12-07
