//! AppHub widget kit (ADR 0002): one dark top-level window per mode, drawn with GDI text (`DrawTextW`, correct Thai
//! shaping) and GDI+ shapes, per-monitor DPI v2, keyboard first. The app describes its page as a list of [`Node`]s; the
//! window lays them out, keeps the hit-test rectangles and calls back into [`App`] on actions.

mod gfx;
pub mod image;
mod theme;
mod window;

pub use image::TileImage;
pub use theme::Theme;
pub use window::{App, BannerKind, Ctx, Node, RowState, RunOptions, Show, Tile, Waker, run};

/// Copy-data id used by a second admin instance to hand its page id to the first.
pub const COPYDATA_PAGE: usize = 0x4150_4855; // "APHU"
