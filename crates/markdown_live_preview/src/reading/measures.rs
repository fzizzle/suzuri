//! The measures of a page being read, taken from Obsidian. All of them follow the size of the
//! text, and no other place holds a number of its own.

use editor::PageColumn;
use gpui::{App, Font, FontWeight, Pixels, SharedString, px};
use settings::Settings as _;
use theme_settings::ThemeSettings;

use super::ReadingSettings;

/// The text size the lengths below were measured at.
const MEASURED_AT: f32 = 16.0;

pub const HEADING_WEIGHT: FontWeight = FontWeight::BOLD;
pub const TABLE_HEADER_WEIGHT: FontWeight = FontWeight::SEMIBOLD;
pub const CALLOUT_TITLE_WEIGHT: FontWeight = FontWeight::SEMIBOLD;
/// How much of its kind's colour fills a callout.
pub const CALLOUT_FILL: f32 = 0.1;
/// The heights of the capitals and of the small letters in formulas, as multiples of their size.
/// The figures are a little lower than the capitals.
const FORMULA_CAPITALS: f32 = 0.683;
const FORMULA_SMALL_LETTERS: f32 = 0.431;

/// The size of a block of code beside the text around it.
pub const CODE_SCALE: f32 = 0.875;

/// The family notes are read in.
pub fn font_family(cx: &App) -> SharedString {
    super::settings(cx)
        .font_family
        .clone()
        .unwrap_or_else(|| ThemeSettings::get_global(cx).ui_font.family.clone())
}

/// The size of a formula beside text in `font`: that of the text, or as much smaller as it takes
/// for its letters and figures to be no higher than those of the text.
pub fn formula_scale(font: &Font, cx: &App) -> f32 {
    let text_system = cx.text_system();
    let font_id = text_system.resolve_font(font);
    let one = px(1.0);
    [
        text_system.cap_height(font_id, one) / one / FORMULA_CAPITALS,
        text_system.x_height(font_id, one) / one / FORMULA_SMALL_LETTERS,
    ]
    .into_iter()
    // Old fonts do not say.
    .filter(|scale| *scale > 0.5)
    .fold(1.0, f32::min)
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

    /// With text of `text_size`, as an editor draws it.
    pub fn at_size(text_size: Pixels, cx: &App) -> Self {
        Self {
            text_size,
            ..Self::new(cx)
        }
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

    /// The column in the middle of its pane, with what stays free beside it in a narrow one.
    pub fn column(&self) -> PageColumn {
        PageColumn {
            width: self.column_width(),
            margin_share: 0.08,
            least_margin: px(24.0),
            most_margin: px(64.0),
        }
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

    /// Between two steps of a derivation that have their reasons beside them.
    pub fn between_steps(&self) -> Pixels {
        self.scaled(12.0)
    }

    /// Between the reason of a step and the formula, where one is above the other.
    pub fn below_reason(&self) -> Pixels {
        self.scaled(6.0)
    }

    /// What the line a formula stands on is taller by, above and below the formula.
    pub fn beside_formula(&self) -> (Pixels, Pixels) {
        (self.scaled(5.6), self.scaled(5.2))
    }

    /// Above and below a line across the page.
    pub fn around_rule(&self) -> Pixels {
        self.scaled(32.0)
    }

    /// Above and below a table, beyond the room its neighbours have.
    pub fn beside_table(&self) -> Pixels {
        self.scaled(16.0)
    }

    pub fn callout_corner(&self) -> Pixels {
        self.scaled(4.0)
    }

    /// From the left and right edge of a callout to its text.
    pub fn callout_inset(&self) -> Pixels {
        self.scaled(24.0)
    }

    /// From the top edge of a callout to its title, and from its text to the bottom edge.
    pub fn callout_edge(&self) -> Pixels {
        self.scaled(12.0)
    }

    pub fn callout_icon(&self) -> Pixels {
        self.scaled(16.0)
    }

    pub fn callout_icon_to_title(&self) -> Pixels {
        self.scaled(4.0)
    }

    /// The height of a line in a callout's title and in a table, as a multiple of the text size.
    pub fn tight_line_height(&self) -> f32 {
        1.3
    }

    /// How far the text of a list item stands in that is in `depth` items, counting itself.
    pub fn list_indent(&self, depth: usize) -> Pixels {
        self.scaled(30.0) + self.scaled(36.0) * depth.saturating_sub(1) as f32
    }

    pub fn between_list_items(&self) -> Pixels {
        self.scaled(2.5)
    }

    /// Across.
    pub fn bullet(&self) -> Pixels {
        self.scaled(4.8)
    }

    pub fn bullet_to_text(&self) -> Pixels {
        self.scaled(11.3)
    }

    pub fn task_box_to_text(&self) -> Pixels {
        self.scaled(9.3)
    }

    /// Between the lines of a table and what is in its cells, from the side and from above.
    pub fn cell_padding(&self) -> (Pixels, Pixels) {
        (self.scaled(8.0), self.scaled(4.0))
    }

    /// Of a column of a table, with its padding.
    pub fn least_table_column(&self) -> Pixels {
        self.scaled(54.0)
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
