//! The measures of a page being read, taken from Obsidian. All of them follow the size of the
//! text, and no other place holds a number of its own.

use gpui::{App, FontWeight, Pixels, SharedString, px};
use settings::Settings as _;
use theme_settings::ThemeSettings;

use super::ReadingSettings;

/// The text size the lengths below were measured at.
const MEASURED_AT: f32 = 16.0;

pub const HEADING_WEIGHT: FontWeight = FontWeight::BOLD;
pub const CALLOUT_TITLE_WEIGHT: FontWeight = FontWeight::SEMIBOLD;
/// How much of its kind's colour fills a callout.
pub const CALLOUT_FILL: f32 = 0.1;
/// The size of a formula beside the text around it, in place of `MATH_FONT_SCALE`. The capitals
/// are as high as those of the text at this size.
pub const FORMULA_SCALE: f32 = 1.0;

/// The family notes are read in.
pub fn font_family(cx: &App) -> SharedString {
    super::settings(cx)
        .font_family
        .clone()
        .unwrap_or_else(|| ThemeSettings::get_global(cx).ui_font.family.clone())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measures {
    text_size: Pixels,
    line_height: f32,
    column_width: f32,
}

impl Measures {
    /// The size from the settings, larger or smaller by as much as the text of the editor has
    /// been zoomed.
    pub fn new(cx: &App) -> Self {
        let theme = ThemeSettings::get_global(cx);
        let zoom = theme.buffer_font_size(cx) / theme.buffer_font_size_settings();
        Self::at_zoom(super::settings(cx), zoom)
    }

    fn at_zoom(settings: &ReadingSettings, zoom: f32) -> Self {
        Self {
            text_size: px(settings.font_size * zoom),
            line_height: settings.line_height,
            column_width: settings.column_width,
        }
    }

    /// A length measured at 16 points of text.
    fn scaled(&self, length: f32) -> Pixels {
        self.text_size * (length / MEASURED_AT)
    }

    pub fn text_size(&self) -> Pixels {
        self.text_size
    }

    /// The setting, for a text style.
    pub fn relative_line_height(&self) -> f32 {
        self.line_height
    }

    /// The height of a line, and of one row of the editor, which rounds it to whole points.
    pub fn line_height(&self) -> Pixels {
        (self.text_size * self.line_height).round()
    }

    /// A length in rows, as `LineStyle::line_height` and `RowSpace` take it.
    pub fn in_rows(&self, length: Pixels) -> f32 {
        length / self.line_height()
    }

    pub fn column_width(&self) -> Pixels {
        self.text_size * self.column_width
    }

    /// What stays free on each side of the column in a narrow pane.
    pub fn least_side_margin(&self) -> Pixels {
        self.scaled(24.0)
    }

    pub fn above_first_line(&self) -> Pixels {
        self.scaled(32.0)
    }

    pub fn between_paragraphs(&self) -> Pixels {
        self.scaled(16.0)
    }

    /// The size of a heading's text, as a multiple of the text size.
    pub fn heading_scale(level: u8) -> f32 {
        match level {
            1 => 1.618,
            2 => 1.462,
            3 => 1.318,
            4 => 1.188,
            5 => 1.076,
            _ => 1.0,
        }
    }

    /// The height of a heading's line. A large one is set tighter than the text.
    pub fn heading_line_height(&self, level: u8) -> Pixels {
        let relative = match level {
            1 | 2 => 1.2,
            3 => 1.3,
            4 => 1.4,
            _ => 1.5,
        };
        self.text_size * Self::heading_scale(level) * relative
    }

    /// Above a heading that follows something.
    pub fn above_heading(&self) -> Pixels {
        self.scaled(40.0)
    }

    pub fn below_heading(&self) -> Pixels {
        self.scaled(16.0)
    }

    /// Above and below a formula on its own.
    pub fn around_formula(&self) -> Pixels {
        self.scaled(16.0)
    }

    pub fn callout_corner(&self) -> Pixels {
        self.scaled(4.0)
    }

    /// From the left and right edge of a callout to its text.
    pub fn callout_inset(&self) -> Pixels {
        self.scaled(24.0)
    }

    /// How far the text of a list item stands in.
    pub fn list_indent(&self) -> Pixels {
        self.scaled(28.0)
    }

    pub fn between_list_items(&self) -> Pixels {
        self.scaled(4.0)
    }

    pub fn task_box(&self) -> Pixels {
        self.scaled(16.0)
    }

    pub fn task_box_corner(&self) -> Pixels {
        self.scaled(4.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_the_measures_follow_the_text() {
        let settings = ReadingSettings::default();
        let measures = Measures::at_zoom(&settings, 1.0);
        assert_eq!(measures.line_height(), px(24.0));
        assert_eq!(measures.column_width(), px(700.0));
        assert_eq!(measures.in_rows(measures.between_paragraphs()), 16.0 / 24.0);

        let larger = Measures::at_zoom(&settings, 2.0);
        assert_eq!(larger.line_height(), px(48.0));
        assert_eq!(larger.column_width(), px(1400.0));
        assert_eq!(larger.above_heading(), px(80.0));
        assert_eq!(larger.in_rows(larger.between_paragraphs()), 16.0 / 24.0);
    }
}
