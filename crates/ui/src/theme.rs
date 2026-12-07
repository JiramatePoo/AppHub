//! Colors (GDI COLORREF is 0x00BBGGRR; GDI+ ARGB is 0xAARRGGBB). The app stays dark under a light system theme.

/// Dark theme colors.
#[derive(Debug, Clone, Copy)]
pub struct Theme;

impl Theme {
    pub const BG: u32 = 0x0020_1C1C;
    pub const NAV_BG: u32 = 0x0017_1414;
    pub const TEXT: u32 = 0x00EE_EEEE;
    pub const MUTED: u32 = 0x00A0_9A9A;
    pub const ACCENT: u32 = 0x00F0_B070;
    pub const TITLE: u32 = 0x00FF_FFFF;
    // GDI+ ARGB.
    pub const PANEL_ARGB: u32 = 0xFF33_2D2D;
    pub const BUTTON_ARGB: u32 = 0xFF3A_3A42;
    pub const BUTTON_HOVER_ARGB: u32 = 0xFF4A_4A55;
    pub const PRIMARY_ARGB: u32 = 0xFF2F_6FB5;
    pub const PRIMARY_HOVER_ARGB: u32 = 0xFF3B_80C8;
    pub const NAV_SEL_ARGB: u32 = 0xFF2D_2D36;
    pub const FOCUS_ARGB: u32 = 0xFF70_B0F0;
    pub const INFO_ARGB: u32 = 0xFF23_3A55;
    pub const WARN_ARGB: u32 = 0xFF55_4523;
    pub const ERROR_ARGB: u32 = 0xFF55_2323;
    pub const OK_ARGB: u32 = 0xFF23_4A2E;
    pub const DISABLED_TEXT: u32 = 0x0070_6A6A;
    pub const MENU_BG: u32 = 0x0030_2B2B;
    pub const MENU_HOT: u32 = 0x0055_4A3A;
    // Tiles (old picker colors).
    pub const PLATE_ARGB: u32 = 0xFF3E_3E42;
    pub const TILE_SEL_ARGB: u32 = 0xFF3A_5880;
    pub const TILE_HOVER_ARGB: u32 = 0xFF30_3030;
    pub const SCROLL_ARGB: u32 = 0xFF6E_6E6E;
    pub const BAR_BG_ARGB: u32 = 0xFF3A_3A42;
    pub const EDIT_BG: u32 = 0x0033_2B2B;
    pub const EDIT_BG_ARGB: u32 = 0xFF2B_2B33;
    // Status colors (COLORREF), from the old maintenance window.
    pub const OK: u32 = 0x0078_C86E;
    pub const WARN: u32 = 0x005A_BEE6;
    pub const ERR: u32 = 0x0064_6EEB;
    pub const RUN: u32 = 0x00D2_8C56;
}
