# UI design system (Material 3 Expressive on GDI)

ADR 0010. Code: `crates/ui/src/{tokens,color,system,theme,fonts,icons,motion,components}.rs`. Read this before changing
how anything looks. Values are in dp (96-DPI pixels, scaled with `sc()`).

## Sources (read 2026-12-07)
- AndroidX Compose M3 tokens, `compose/material3/material3/src/commonMain/kotlin/androidx/compose/material3/tokens/`
  (VERSION 41.1.19): ShapeTokens, TypeScaleTokens, ExpressiveMotionTokens, MeasurementTokens, Button*, NavigationRail*,
  ListTokens, LinearProgressIndicatorTokens, MenuTokens, ConnectedButtonGroupSmallTokens, Outlined/FilledTextField.
- material-color-utilities `color_spec_2021.ts`, `color_spec_2025.ts`, `dynamic_scheme.ts` (TonalSpot).
- Material Web `_md-comp-focus-ring.scss`; m3.material.io States, Breakpoints, Density pages.
- developer.android.com desktop guides (pointer, keyboard, cursors, desktop quality checklist).

## Color (2025 TonalSpot, seed = Windows accent)
Palettes from the seed hue: primary chroma 26 (dark) / 32 (light), secondary 16, tertiary 28 (hue rotated, MCU table),
neutral 5, neutral variant 8.5. Container surfaces multiply neutral chroma (low 1.25, container 1.4, high 1.5, highest 1.7).

| Role | Dark tone | Light tone |
|---|---|---|
| surface / surfaceDim | 4 | 98 |
| surfaceContainerLowest / Low / Container / High / Highest | 0 / 6 / 9 / 12 / 15 | 100 / 96 / 94 / 92 / 90 |
| surfaceBright | 18 | 98 |
| primary / onPrimary | 80 / 20 | 40 / 100 |
| primaryContainer / onPrimaryContainer | 30 / 90 | 90 / 10 |
| secondary / onSecondary | 80 / 20 | 40 / 100 |
| secondaryContainer / onSecondaryContainer | 25 / 90 | 90 / 10 |
| tertiaryContainer / onTertiaryContainer | 30 / 90 | 90 / 10 |
| error / errorContainer / onErrorContainer | 80 / 30 / 90 | 40 / 90 / 10 |
| onSurface / onSurfaceVariant | 90 / 80 | 10 / 30 |
| outline / outlineVariant | 60 / 30 | 50 / 80 |
| inverseSurface / inverseOnSurface | 90 / 20 | 20 / 95 |

Status colors (ok/warn) are tonal palettes of fixed hues (green 145, amber 85) at the same tones as error.
High contrast: roles map to `GetSysColor` (WINDOW, WINDOWTEXT, HIGHLIGHT, HIGHLIGHTTEXT, GRAYTEXT, BTNFACE); no
translucent state layers; the focus ring is always shown.

## Shape (corner radius)
none 0, extraSmall 4, small 8, medium 12, large 16, largeIncreased 20, extraLarge 28, extraLargeIncreased 32,
extraExtraLarge 48, full = height / 2.

## Type scale (Segoe UI Variable; size / line height, weight)
| Role | Size / line | Weight | Face |
|---|---|---|---|
| headline (page title) | 24 / 32 | 400 | Display |
| titleLarge | 22 / 28 | 400 | Display |
| titleMedium | 16 / 24 | 600 | Text |
| titleSmall | 14 / 20 | 600 | Text |
| bodyLarge | 16 / 24 | 400 | Text |
| bodyMedium | 14 / 20 | 400 | Text |
| bodySmall | 12 / 16 | 400 | Small |
| labelLarge | 14 / 20 | 600 | Text |
| labelMedium | 12 / 16 | 600 | Small |

M3 "Medium" (500) is drawn as Semibold (600). Measured 2026-12-07 (`fonts.rs`): `lfWeight` 600 on the plain family
("Segoe UI Variable Text") selects the Bold instance (w700); the weight-named family ("Segoe UI Variable Text Semibold",
names cut at 31 characters: "… Display Semib", "… Small Semibol") gives the real w600. Thai still renders in both:
only plain names are font-linked to Tahoma, but `DrawTextW`'s Uniscribe fallback covers Thai (at regular weight inside
Semibold faces). Without Segoe UI Variable: "Segoe UI" / "Segoe UI Semibold". The variable font costs ~0.65 MB private
RAM (3.9 vs 3.2 MB measured); kept because it is within the 5 MB budget.

## Spacing
2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 32, 36, 40, 48, 56, 64, 72. Page margin 24; text lines at most ~60 characters wide.

## States
State layer = content color at hover 8 %, focus 10 %, pressed 10 %, dragged 16 %. Disabled: content 38 %, container
12 %, no state layers, not focusable. One hover at a time; hover fades in/out. Focus ring (Material Web): 3 px,
2 px outside the shape, color secondary, follows the shape's corners; shown only after keyboard use.

## Motion (Expressive springs: damping ratio / stiffness)
| Spring | Fast | Default | Slow |
|---|---|---|---|
| Spatial (position, size, shape) | 0.6 / 800 | 0.8 / 380 | 0.8 / 200 |
| Effects (color, opacity) | 1.0 / 3800 | 1.0 / 1600 | 1.0 / 800 |

| Scroll (wheel, keys, reveal) | 1.0 / 900, critically damped |
| Elastic edge | wheel past the end adds to a pull; offset = rubber band (1 - 1/(x·0.55/48 + 1))·48 dp, followed on the scroll spring; 120 ms after the last step it springs back on 0.9 / 320; scrolling back lets go at once (each step used to jump the offset: stutter) |
| Ripple growth | 1.0 / 260, from the press point to the farthest corner, 14 % content color, fades with the press |
| Page fade-in | effects slow, 0 to 1, slides up 20 dp |

Frames follow the display refresh (`vsync.rs`: compositor clock, else `DwmFlush`), not a timer. Wheel distance uses the
Windows setting (lines per notch x 20 dp; "one screen" = 90 % of the view). Page Up/Down scroll 90 %, Home/End go to the
ends outside tile grids. The scrollbar thumb can be dragged (grab area 8 dp left of it) and grows 2 dp while dragged.

No motion when `SPI_GETCLIENTAREAANIMATION` is off or in a Remote Desktop session: values jump to their end.

## Components
| Component | Spec |
|---|---|
| Nav rail, expanded (client ≥ 840 dp, or no icon font) | 220 wide, items 32-48 tall (fit the window), 4 gap, full pill indicator secondaryContainer sliding on spatial default, icon 24 + labelLarge, active icon filled |
| Nav rail, collapsed (< 840 dp) | 96 wide, items 40-64 tall, indicator 56 x 32 pill, labelMedium under the icon when items >= 56 |
| Button | 40 tall, pill, padding 24 (16 before an icon), icon 20, labelLarge; pressed corners spring to 8; filled = primary, tonal = secondaryContainer; consecutive buttons share a row |
| Row button (XS) | 32 tall, pill, padding 14, tonal (secondaryContainer) |
| Segmented (connected group) | 40 tall, 2 dp gaps, outer corners full, inner 8 (pressed 4), selected = secondaryContainer + check, others surfaceContainerHighest. Selection animates on spatial fast (0.6 / 800): inner corners morph to the full pill, colors cross-fade, the check slides in; the pressed button widens 15 % and its neighbours give the room (Compose `ButtonGroupDefaults`) |
| App row (Entry) | as a list row, plus a 32 dp app icon (or letter plate: secondaryContainer, corner 8, titleMedium) 16 dp before the text; title labelLarge one line, detail bodyMedium one line in onSurfaceVariant, both with an ellipsis; short app name as title (`core::names`), full name in the detail |
| List row (Item, StepRow) | min 48 (density -2 for a desktop window), padding 16 x 10; buttons needing more than half the row go on their own line at its bottom; consecutive rows form a group: 2 dp gaps, outer corners 16, inner 4; container surfaceContainer; a row with empty text is just its buttons |
| Banner | tonal card, corner 16, icon 24 + bodyMedium |
| Text field | outlined, corner 4, 1 dp outline, 2 dp primary when focused (fades on effects fast), bodyLarge; optional filled button right after it on the same row, same height (Search) |
| Meter (`Node::Meter`, Performance) | list-row container and grouping; labelLarge title left, value (temperature, then usage: "52 °C · 23%") right, bodyMedium onSurfaceVariant detail under them, flat determinate progress set at once (no wave, no glide, no frame clock: values change every second) |
| Progress | value glides on a spring 1.0 / 50 (Compose ProgressAnimationSpec); 4 dp track + 4 dp gap + 4 dp stop dot; wavy (amplitude 3, wavelength 40) while running without a percentage |
| Tiles | plate corner 23 % of the icon, state layers, ≤ 2 dp spring lift on hover |
| Sort (`Node::Sort`) | "Sort by: <choice> ▾" row button (tonal, small) right-aligned above a list, with the list's other row buttons (Refresh) to its left on the same line; opens the menu under it, current choice checked (primary). Lists sort only their display order: row buttons keep the item's index |
| Menu | owner-drawn items 44 tall on surfaceContainer, labelLarge, hover layer; frame rounded with DWM's small radius (`DWMWCP_ROUNDSMALL` set on the `#32768` menu window from a thread CBT hook while `TrackPopupMenuEx` runs, and again on `WM_ENTERIDLE` for a reused menu window; Windows 10 stays square) |
| Scrollbar | 4 dp thumb (6 while dragged), outline color, fades in while scrolling or hovered and 1 s after; draggable |

## Layout and performance
- Everything a user can configure lives in Settings, on a tab per area (General, Claude Code, Maintenance, Updates)
  with one-word section headers (Microsoft app-settings guidance); feature pages keep actions and status, with no button
  that jumps to Settings (owner 2026-12-07). A settings change shows its new value in place: no "Saving…" line and no
  success banner above the options (they moved the page on every click); errors still show a banner.
- No usage hints on pages ("Click or Enter opens…", "Type a name and press Enter", what a setting does): owner's call
  2026-12-07, they read as clutter. Status text (loading, empty, results, errors) stays.
- Window background (caption tinted to match) = surfaceContainer; content pane = surface, corner 24, 8 dp from the right
  and bottom edges; page margin 24, top 20; content max 1000 dp wide.
- Measured 2026-12-07 (release, 920 x 600): first paint 44-47 ms (budget 60), private 3.9-4.2 MB (budget 5),
  debug frame 2.6 ms median at 100 %. An antialiased GDI+ fill of the whole window cost 1-5 ms per frame: big
  rectangles use GDI, rounded panels `fill_panel`.

## Icons
Material Symbols Rounded subset (`crates/ui/assets/`), outlined (FILL 0) and filled (FILL 1), wght 400, opsz 24.
Add one: put the name in `tools/icons/icons.txt`, re-run `tools/icons/subset.py` (venv with fonttools; source font and
hash in `crates/ui/assets/README.md`), add the variant it prints to `Icon`. Icon fonts use grayscale antialiasing
(ClearType put colour fringes on the glyphs).

Last verified: 2026-12-07
