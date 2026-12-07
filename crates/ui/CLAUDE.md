# crates/ui: widget kit (GDI + GDI+)

ADR 0002. One top-level window per mode; the app describes its page as `Vec<Node>` and gets callbacks through `App`.

## Files
- `window.rs`: `run(app, RunOptions)`, message loop, layout + painting of `Node`s (incl. `Tiles` grids and `Header`),
  hit-testing, keyboard focus (Tab/Shift+Tab, Enter/Space, arrows/Home/End in grids via `grid_move`, Up/Down in the nav,
  menu key / Shift+F10, Esc closes), owner-drawn dark context menu, mouse wheel scroll + thin scroll indicator,
  `Waker` (worker threads → `App::wake`), DPI changes, WM_COPYDATA forwarding, `--measure` footprint output,
  `APPHUB_TEST_DPI` (debug builds only).
- `image.rs`: `TileImage` (premultiplied BGRA, `Send`), `tile_from_file` / `tile_from_exe` (worker-safe), composition
  rules (opaque = cover, transparent corners = inset on a plate), `start_gdiplus` for tools/tests.
- `gfx.rs`: GDI+ startup guard, rounded rectangle fill/stroke.
- `theme.rs`: colors (GDI COLORREF = 0x00BBGGRR, GDI+ = 0xAARRGGBB).

## Invariants
- Text always through `DrawTextW` (Uniscribe shaping: Thai correct). Font "Segoe UI" (Thai via font linking).
- Pages are rebuilt after every callback; callbacks must be quick (long work goes to worker threads, from Step 4).
- `State` lives in `GWLP_USERDATA`, freed in `WM_NCDESTROY`.
- Sizes are in 96-DPI pixels, scaled with `sc()`.
- `Node::TextBox` (child EDIT, dark via WM_CTLCOLOREDIT, subclassed so Enter → `App::action(id)`, changes →
  `App::text_changed`; boxes not on the current page are hidden, not destroyed).
- `Node::Item` (list row: wrapped text + small right-aligned buttons; use it for lists, not one `Button` per line).
- `Node::StepRow` (state mark, title, detail, progress bar), `Ctx::flash` (taskbar, no focus), `Ctx::confirm` (Yes/No).
- `App::can_close` is asked on close button, Alt+F4 and Esc (Esc posts WM_CLOSE): pages with work in progress say no.
- Text helpers return early on empty strings (an empty Vec's pointer crashed DrawTextW; `docs/claude/rust-win32.md`).
- GDI+ is started once and never shut down (workers may still be decoding). Screenshot tests: `docs/claude/launcher.md`.

Last verified: 2026-12-07
