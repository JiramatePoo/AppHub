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
| headlineSmall | 24 / 32 | 400 | Display |
| titleLarge | 22 / 28 | 400 | Display |
| titleMedium | 16 / 24 | 600 | Text |
| titleSmall | 14 / 20 | 600 | Text |
| bodyLarge | 16 / 24 | 400 | Text |
| bodyMedium | 14 / 20 | 400 | Text |
| bodySmall | 12 / 16 | 400 | Small |
| labelLarge | 14 / 20 | 600 | Text |
| labelMedium | 12 / 16 | 600 | Small |

M3 "Medium" (500) is drawn as 600: Segoe UI Variable has no 500 named instance in GDI. Request the plain family name
plus `lfWeight`: only plain names are font-linked to Tahoma for Thai (`FontLink\SystemLink`); weight-named faces
("… Semibold") are not, and GDI cuts names at 31 characters.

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

No motion when `SPI_GETCLIENTAREAANIMATION` is off or in a Remote Desktop session: values jump to their end.

## Components
| Component | Spec |
|---|---|
| Nav rail, expanded (client ≥ 840 dp) | 220 wide, items 56 tall, full pill indicator secondaryContainer, icon 24 + labelLarge, active icon filled |
| Nav rail, collapsed (< 840 dp) | 96 wide, indicator 56 x 32 pill, labelMedium under the icon |
| Button | 40 tall, pill, padding 16, icon 20, labelLarge; pressed corners 8; filled = primary, tonal = secondaryContainer |
| Row button (XS) | 32 tall, pill, padding 12, outlined (outlineVariant 1 dp) or tonal |
| Segmented (connected group) | 40 tall, 2 dp gaps, outer corners full, inner 8 (pressed 4), selected = secondaryContainer + check |
| List row | min 56 (one line) / 72 (two lines); groups: 2 dp gaps, outer 16, inner 4; container surfaceContainer |
| Banner | tonal card, corner 16, icon 24 + bodyMedium |
| Text field | outlined, corner 4, 1 dp outline, 3 dp primary when focused, bodyLarge |
| Progress | 4 dp track + 4 dp gap + 4 dp stop dot; wavy (amplitude 3, wavelength 40) while running without a percentage |
| Tiles | plate corner 23 % of the icon, state layers, ≤ 2 dp spring lift on hover |
| Menu | surfaceContainer, corner 4, items 48 tall, labelLarge |
| Scrollbar | 4 dp thumb, outline color, fades in while scrolling and 1 s after |

## Icons
Material Symbols Rounded subset (`crates/ui/assets/`), outlined (FILL 0) and filled (FILL 1), wght 400, opsz 24.
Add one: put the name in `tools/icons/icons.txt`, re-run `tools/icons/subset.py`, add the variant to `Icon`.

Last verified: 2026-12-07
