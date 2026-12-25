//! Adapting SVG drawings to the page they stand on.

mod cache;
mod color;
mod fit;
mod resolve;
mod style;

use gpui::{Hsla, Rgba, rgb};
use theme::hsla_to_oklch;

pub use cache::{DrawingCache, WrittenDrawing, made_for, set_keep_both};
pub use color::{contrast, readable, turned};
pub use fit::{Fitted, Ground, fit};
pub use resolve::resolve;

/// The colours of the page a drawing stands on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PageColors {
    /// Opaque: the page, with the lamp's card laid over it.
    pub ground: Hsla,
    /// Opaque: the page's text.
    pub ink: Hsla,
    /// Opacity the picture will be painted with, 1 without the lamp.
    pub strength: f32,
    pub is_print: bool,
}

impl PageColors {
    /// Whether the ground is darker than the ink.
    pub fn is_dark(&self) -> bool {
        hsla_to_oklch(self.ground).l < hsla_to_oklch(self.ink).l
    }

    /// Black ink on white paper, for printing and export.
    pub fn white_paper() -> Self {
        Self {
            ground: rgb(0xffffff).into(),
            ink: rgb(0x000000).into(),
            strength: 1.0,
            is_print: true,
        }
    }
}

pub(crate) fn hsla_to_rgb8(color: Hsla) -> (u8, u8, u8) {
    let rgba = Rgba::from(color);
    let r = (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    (r, g, b)
}

pub(crate) fn hsla_to_hex(color: Hsla) -> String {
    let (r, g, b) = hsla_to_rgb8(color);
    format!("#{r:02x}{g:02x}{b:02x}")
}
