//! Material 3 Expressive design tokens (ADR 0010). Sizes are dp (96-DPI pixels, scaled with `sc()`); the source of
//! every value is listed in `docs/claude/ui-design.md`.

// Shape: corner radius.
pub const CORNER_XS: i32 = 4;
pub const CORNER_S: i32 = 8;
pub const CORNER_L: i32 = 16;

// State layer opacities (content color over the container).
pub const HOVER: f32 = 0.08;
pub const FOCUS: f32 = 0.10;
pub const PRESS: f32 = 0.10;
pub const DISABLED_CONTENT: f32 = 0.38;
pub const DISABLED_CONTAINER: f32 = 0.12;

// Focus ring (Material Web): width, gap outside the shape.
pub const FOCUS_RING: i32 = 3;
pub const FOCUS_GAP: i32 = 2;

// Layout.
pub const PAGE_MARGIN: i32 = 24;
pub const PAGE_TOP: i32 = 20;
/// Wrapped text lines stop at about 60 characters (m3 breakpoints guidance: 40-60).
pub const TEXT_MAX: i32 = 640;
/// Client width (dp) below which the navigation rail collapses (Material "expanded" breakpoint).
pub const RAIL_EXPANDED_MIN: i32 = 840;
pub const RAIL_EXPANDED_W: i32 = 220;
pub const RAIL_COLLAPSED_W: i32 = 96;
pub const RAIL_ITEM_H: i32 = 48;
pub const RAIL_ITEM_GAP: i32 = 4;
pub const RAIL_TOP: i32 = 16;
pub const RAIL_INDICATOR_W: i32 = 56;
pub const RAIL_INDICATOR_H: i32 = 32;
pub const RAIL_COLLAPSED_ITEM_H: i32 = 64;

// Components.
pub const BUTTON_H: i32 = 40;
pub const BUTTON_PAD: i32 = 24;
pub const BUTTON_ICON: i32 = 20;
pub const SMALL_BUTTON_H: i32 = 32;
pub const SMALL_BUTTON_PAD: i32 = 14;
pub const ROW_PAD_X: i32 = 16;
pub const ROW_PAD_Y: i32 = 10;
pub const ROW_GAP: i32 = 2;
pub const ROW_OUTER: i32 = 16;
pub const ROW_INNER: i32 = 4;
pub const BANNER_PAD: i32 = 16;
pub const ICON: i32 = 24;
pub const PROGRESS_H: i32 = 4;
pub const PROGRESS_GAP: i32 = 4;
pub const WAVE_AMPLITUDE: f32 = 3.0;
pub const WAVE_LENGTH: f32 = 40.0;
pub const SEGMENT_H: i32 = 40;
pub const SEGMENT_GAP: i32 = 2;
pub const MENU_ITEM_H: i32 = 44;
pub const SCROLL_W: i32 = 4;
pub const TILE_W: i32 = 104;
pub const TILE_H: i32 = 116;
pub const TILE_GAP: i32 = 8;
pub const TILE_ICON: i32 = 60;
/// Icon plate corner as a share of its side (also used when composing tile images).
pub const ICON_CORNER_FRAC: f32 = 0.23;

/// Spring: damping ratio and stiffness (Compose `spring(dampingRatio, stiffness)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringSpec {
    pub damping: f32,
    pub stiffness: f32,
}

// M3 Expressive motion scheme (ExpressiveMotionTokens).
pub const SPATIAL_FAST: SpringSpec = SpringSpec {
    damping: 0.6,
    stiffness: 800.0,
};
pub const SPATIAL_DEFAULT: SpringSpec = SpringSpec {
    damping: 0.8,
    stiffness: 380.0,
};
pub const EFFECTS_FAST: SpringSpec = SpringSpec {
    damping: 1.0,
    stiffness: 3800.0,
};
pub const EFFECTS_DEFAULT: SpringSpec = SpringSpec {
    damping: 1.0,
    stiffness: 1600.0,
};
pub const EFFECTS_SLOW: SpringSpec = SpringSpec {
    damping: 1.0,
    stiffness: 800.0,
};
/// Wheel and keyboard scrolling: critically damped, settles in about 200 ms (smooth, never overshoots).
pub const SCROLL: SpringSpec = SpringSpec {
    damping: 1.0,
    stiffness: 900.0,
};
/// Edge bounce after scrolling past the top or bottom (Android 12+ stretch), slightly bouncy.
pub const OVERSCROLL: SpringSpec = SpringSpec {
    damping: 0.75,
    stiffness: 420.0,
};
/// Ripple growth from the press point (ripple fades with the press state).
pub const RIPPLE: SpringSpec = SpringSpec {
    damping: 1.0,
    stiffness: 260.0,
};
/// Determinate progress fill (Compose ProgressIndicatorDefaults.ProgressAnimationSpec).
pub const PROGRESS_FILL: SpringSpec = SpringSpec {
    damping: 1.0,
    stiffness: 50.0,
};
/// App icon (or letter plate) in front of an `Entry` row (dp).
pub const ENTRY_ICON: i32 = 32;
/// Most the content moves at an edge bounce (dp).
pub const OVERSCROLL_MAX: i32 = 48;
/// New page slides up this far while it fades in (dp).
pub const PAGE_SLIDE: i32 = 20;

/// Text roles of the M3 type scale, mapped to Segoe UI Variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Headline,
    TitleLarge,
    TitleMedium,
    TitleSmall,
    BodyLarge,
    BodyMedium,
    BodySmall,
    LabelLarge,
    LabelMedium,
}

/// Face of a type role (plain family names only: they are the ones font-linked to Thai fonts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Display,
    Text,
    Small,
}

impl Type {
    pub const ALL: [Type; 9] = [
        Type::Headline,
        Type::TitleLarge,
        Type::TitleMedium,
        Type::TitleSmall,
        Type::BodyLarge,
        Type::BodyMedium,
        Type::BodySmall,
        Type::LabelLarge,
        Type::LabelMedium,
    ];

    /// (face, size dp, line height dp, weight).
    pub const fn spec(self) -> (Face, i32, i32, i32) {
        match self {
            Type::Headline => (Face::Display, 24, 32, 400),
            Type::TitleLarge => (Face::Display, 22, 28, 400),
            Type::TitleMedium => (Face::Text, 16, 24, 600),
            Type::TitleSmall => (Face::Text, 14, 20, 600),
            Type::BodyLarge => (Face::Text, 16, 24, 400),
            Type::BodyMedium => (Face::Text, 14, 20, 400),
            Type::BodySmall => (Face::Small, 12, 16, 400),
            Type::LabelLarge => (Face::Text, 14, 20, 600),
            Type::LabelMedium => (Face::Small, 12, 16, 600),
        }
    }
}
