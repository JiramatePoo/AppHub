# 0002. Own widget kit on GDI + GDI+ (not Direct2D, not common controls)

Date: 2026-12-07. Status: accepted.

## Context
AppHub needs a dark UI with Thai text (correct shaping and line breaks) at a very small memory cost. Measured on the target PC with the same
tile window, 3 runs, median, memory 2.5 s after showing:

| Drawing | Private RAM | Working set | Window | Thai |
|---|---|---|---|---|
| GDI text (`DrawTextW`) + GDI+ shapes | 2.2 MB | 13.9 MB | 29 ms | correct |
| Direct2D + DirectWrite, software | 8.0 MB | 24.5 MB | 34 ms | correct |
| Direct2D + DirectWrite, GPU | 35.4 MB | 40.0 MB | 41 ms | correct |

Immediate-mode toolkits (egui, Dear ImGui) have no complex-script shaping. Win32 common controls have no supported dark mode for buttons and
checkboxes.

## Decision
A small retained widget kit in `crates/ui` drawn with GDI text and GDI+ shapes: Window, Page, TileGrid, List (virtualized), Button, Toggle,
ProgressBar, Label, TextBox (Win32 EDIT inside, dark colors via `WM_CTLCOLOREDIT`), Menu, banner, ScrollView. Per-monitor DPI v2,
keyboard first, double-buffered painting.

## Consequences
- Lowest RAM of the measured options; Thai handled by Uniscribe through `DrawTextW`.
- We own focus, keyboard and accessibility. Screen reader support (UI Automation) is a known v1 gap.
- GDI handle leaks are a risk: the footprint gate checks the handle count stays flat over 100 open/close cycles.
