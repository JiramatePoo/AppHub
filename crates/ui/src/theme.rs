//! Runtime theme: the color scheme for the current Windows look (ADR 0010). Rebuilt when the look changes.

use crate::color::{self, Argb, Scheme};
use crate::system::{self, Look};
use crate::tokens;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Theme {
    pub s: Scheme,
    /// High contrast: system colors, no translucent layers, outlines on containers, focus always shown.
    pub hc: bool,
    pub reduce_motion: bool,
    gray: Argb,
}

impl Theme {
    pub fn new(look: &Look) -> Theme {
        Theme {
            s: look.scheme(),
            hc: look.high_contrast,
            reduce_motion: look.reduce_motion,
            gray: if look.high_contrast { system::gray_text() } else { 0 },
        }
    }

    /// Disabled content drawn over `container` (38 %; GDI text has no alpha, so it is blended).
    pub fn disabled(&self, container: Argb) -> Argb {
        if self.hc {
            self.gray
        } else {
            color::blend(container, self.s.on_surface, tokens::DISABLED_CONTENT)
        }
    }

    /// Disabled container (12 % of onSurface over the page).
    pub fn disabled_container(&self, page: Argb) -> Argb {
        if self.hc {
            page
        } else {
            color::blend(page, self.s.on_surface, tokens::DISABLED_CONTAINER)
        }
    }

    /// A state layer: `content` over `container` at `amount` (0..1 of the full state opacity already applied).
    pub fn layer(&self, container: Argb, content: Argb, amount: f32) -> Argb {
        if self.hc || amount <= 0.0 {
            container
        } else {
            color::blend(container, content, amount)
        }
    }
}
