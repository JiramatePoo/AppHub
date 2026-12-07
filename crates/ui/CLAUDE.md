# crates/ui: widget kit (GDI + GDI+), Material 3 Expressive look

ADR 0002 (drawing), ADR 0010 (design system). Design reference with every token and component spec:
`docs/claude/ui-design.md`; gotchas: `docs/claude/rust-win32.md`. One top-level window per mode; the app describes its page
as `Vec<Node>` and gets callbacks through `App`.

## Files
- `window.rs`: `run(app, RunOptions)` (window centered on the work area of the monitor under the mouse, size clamped),
  `State`, message loop, mouse/keyboard focus (Tab, Enter/Space, grid arrows, nav Up/Down, menu key, Esc closes),
  owner-drawn context menu (rounded via a CBT hook + DWM corner preference; `popup` shared with `Node::Sort` menus,
  which show a check on the current choice), theme-change messages (debounced into `WM_LOOK`, also re-read
  on `WM_ACTIVATE`), smooth scrolling (`scroll_to`: spring + elastic edge (`rubber_band`, pull released 120 ms after the last step), wheel/PgUp/PgDn/Home/End, thumb drag), press ripples, kept back buffer, `--measure`,
  `APPHUB_TEST_DPI` / `APPHUB_FRAME_STATS` (debug only).
- `paint.rs`: layout + painting per frame: nav rail (expanded >= 840 dp, else collapsed), rounded content pane, every
  `Node` component, state layers, focus rings, wavy progress, scrollbar.
- `color.rs`: HCT port of material-color-utilities (tested against its reference values) and `Scheme` (2025 TonalSpot).
- `math.rs`: own `ln/exp/pow/sin_cos/atan2` (the CRT versions cost ~45 KB of exe).
- `system.rs`: `Look` (light/dark DWORD, DWM accent, high contrast, animations, Remote Desktop), caption tint,
  `APPHUB_TEST_LOOK/ACCENT/MOTION` (debug only). `theme.rs`: runtime `Theme` + disabled/state-layer blends.
- `vsync.rs`: `FrameClock`, a thread posting `WM_FRAME` once per display refresh (compositor clock, else `DwmFlush`)
  while something moves; dropped when everything rests.
- `appicon.rs`: icons of `Node::Entry` rows by icon location (`DisplayIcon` format), one worker thread, cache of
  500 x 48 px, repaint on arrival; network paths never opened. `image::small_icon` extracts them.
- `tokens.rs`: shapes, spacing, type roles, springs, component sizes. `motion.rs`: `Spring`, `Anim<Key>`.
- `fonts.rs`: type-scale fonts (Segoe UI Variable, fallback Segoe UI) + icon fonts. `icons.rs`: `Icon` code points,
  embedded Material Symbols subsets (`assets/`, regenerate with `tools/icons/subset.py`).
- `image.rs`: `TileImage` composed on workers (plate NOT baked in: `plate` flag, drawn at paint time). `gfx.rs`: GDI+
  rounded shapes per corner, `fill_panel` (GDI rect + AA corners), polylines, GDI `fill_rect`.

## Invariants
- Text always through `DrawTextW` (Thai shaping); helpers return early on empty strings (empty Vec pointer crashed).
- Colors only from `Theme`/`Scheme` roles; never hard-coded. High contrast: system colors, no translucent layers.
- No per-frame GDI object without its delete; big areas via GDI fills, not antialiased GDI+ fills (ms per frame).
- A GDI+ `Graphics` restores the DC state on delete: set/clear DC clips around its lifetime (see `paint::paint`).
- Page content is cached (`State::nodes`); `dirty` is set after every app callback / text change, and the
  window invalidated with it (a dirty page without a repaint showed stale buttons).
- `State::follow(key, target, spec)` animates any value toward a new target (segmented selection, progress fill,
  text field focus); first sight shows the target at once; cleared on page change.
- Hit testing only inside the pane (`clip`, `pane_x`); the scroll target is clamped after each layout; text boxes get
  font/position only when they change (`edit_geo`) and hide outside the pane; the frame clock is replaced when its
  thread ended (`FrameClock::alive`).
- Long pages: rows outside `State::clip` are laid out but not painted; text measurements are cached (cleared when
  fonts are rebuilt). Stress check: `examples/long_list.rs` (400 app rows). Gotchas: `docs/claude/rust-win32.md`.
- Animated values are dp or 0..1, except `Key::Scroll`/`Overscroll` (pixels: cancelled on DPI change); reduced motion = `Anim::to(.., instant)`.
- Sizes are 96-DPI dp scaled with `sc()`. The process is per-monitor DPI v2 through `app/AppHub.manifest`
  (embedded by `app/build.rs`); without it Windows would stretch the window. `State` lives in `GWLP_USERDATA`, freed in `WM_NCDESTROY`.

Last verified: 2026-12-07
