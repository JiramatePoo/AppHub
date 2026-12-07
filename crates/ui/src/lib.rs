//! AppHub widget kit (ADR 0002, design system ADR 0010): one top-level window per mode, drawn with GDI text
//! (`DrawTextW`, correct Thai shaping) and GDI+ shapes, per-monitor DPI v2, keyboard first, Material 3 Expressive look
//! that follows the Windows theme and accent. The app describes its page as a list of [`Node`]s; the window lays them
//! out, keeps the hit-test rectangles and calls back into [`App`] on actions.

pub mod color;
mod fonts;
mod gfx;
mod icons;
pub mod image;
mod math;
mod motion;
mod paint;
mod system;
mod theme;
mod tokens;
mod window;

pub use icons::Icon;
pub use image::TileImage;
pub use window::{App, BannerKind, Ctx, Node, RowState, RunOptions, Show, Tile, Waker, run};

/// Copy-data id used by a second admin instance to hand its page id to the first.
pub const COPYDATA_PAGE: usize = 0x4150_4855; // "APHU"
