//! SUZURI: One baseline for a row, whatever stands in it.
//!
//! A concealment or a widget cuts the text of a row into fragments, and each is shaped on its own.
//! Text is drawn in the middle of its line by its ascent and descent, which are those of the fonts
//! in the fragment. Faces of one family can differ in them: the bold of Crimson has 742 and 282
//! where its regular has 1130 and 427, so bold words between hidden marks stood an eighth of their
//! size higher than the words beside them. On Linux a character from a fallback font does the same.

use std::sync::Arc;

use gpui::{LineLayout, Pixels, ShapedLine, SharedString, TextStyle, Window};

/// The ascent and descent of the font a row's text is set in, which all of the row is drawn by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RowBaseline {
    ascent: Pixels,
    descent: Pixels,
}

impl RowBaseline {
    /// Asks the platform for a line of plain text, because that is what a row must stay level
    /// with. The metrics of the font do not say how each platform makes a line of them.
    pub(super) fn new(text_style: &TextStyle, font_size: Pixels, window: &Window) -> Self {
        let text = SharedString::new_static("x");
        let run = text_style.to_run(text.len());
        let line = window
            .text_system()
            .shape_line(text, font_size, &[run], None);
        Self::of(&line)
    }

    pub(super) fn of(line: &ShapedLine) -> Self {
        Self {
            ascent: line.ascent,
            descent: line.descent,
        }
    }

    /// Draws `line` on this baseline.
    pub(super) fn align(self, mut line: ShapedLine) -> ShapedLine {
        if line.ascent == self.ascent && line.descent == self.descent {
            return line;
        }
        let layout = LineLayout {
            font_size: line.font_size,
            width: line.width,
            ascent: self.ascent,
            descent: self.descent,
            runs: line.runs.clone(),
            len: line.len,
        };
        *line = Arc::new(layout);
        line
    }
}

#[cfg(test)]
mod tests {
    use std::{borrow::Cow, sync::Arc};

    use gpui::{
        AbsoluteLength, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, FontWeight,
        GlyphId, HighlightStyle, NoopTextSystem, PlatformTextSystem, RenderGlyphParams, Size,
        TestAppContext, TestDispatcher, TextRenderingMode, px,
    };

    use super::*;
    use crate::{
        ChunkReplacement, Editor, EditorMode, EditorStyle, MultiBuffer,
        display_map::HighlightedChunk,
        editor_tests::init_test,
        element::{LineFragment, LineWithInvisibles},
    };

    const REGULAR: FontId = FontId(1);
    const BOLD: FontId = FontId(2);

    /// Faces with the ascent and descent of Crimson, whose lines are made as macOS makes them.
    struct UnlikeFaces(NoopTextSystem);

    impl PlatformTextSystem for UnlikeFaces {
        fn font_id(&self, font: &Font) -> anyhow::Result<FontId> {
            Ok(if font.weight == FontWeight::BOLD {
                BOLD
            } else {
                REGULAR
            })
        }

        fn font_metrics(&self, font_id: FontId) -> FontMetrics {
            let (ascent, descent) = if font_id == BOLD {
                (742., -282.)
            } else {
                (1130., -427.)
            };
            FontMetrics {
                ascent,
                descent,
                ..self.0.font_metrics(font_id)
            }
        }

        fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
            let mut layout = self.0.layout_line(text, font_size, runs);
            layout.ascent = px(0.);
            layout.descent = px(0.);
            for run in runs {
                let metrics = self.font_metrics(run.font_id);
                layout.ascent = layout.ascent.max(metrics.ascent(font_size));
                layout.descent = layout.descent.max(-metrics.descent(font_size));
            }
            layout
        }

        fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> anyhow::Result<()> {
            self.0.add_fonts(fonts)
        }

        fn all_font_names(&self) -> Vec<String> {
            self.0.all_font_names()
        }

        fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> anyhow::Result<Bounds<f32>> {
            self.0.typographic_bounds(font, glyph)
        }

        fn advance(&self, font: FontId, glyph: GlyphId) -> anyhow::Result<Size<f32>> {
            self.0.advance(font, glyph)
        }

        fn glyph_for_char(&self, font: FontId, character: char) -> Option<GlyphId> {
            self.0.glyph_for_char(font, character)
        }

        fn glyph_raster_bounds(
            &self,
            params: &RenderGlyphParams,
        ) -> anyhow::Result<Bounds<DevicePixels>> {
            self.0.glyph_raster_bounds(params)
        }

        fn rasterize_glyph(
            &self,
            params: &RenderGlyphParams,
            bounds: Bounds<DevicePixels>,
        ) -> anyhow::Result<(Size<DevicePixels>, Vec<u8>)> {
            self.0.rasterize_glyph(params, bounds)
        }

        fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
            self.0.recommended_rendering_mode(font, size)
        }
    }

    /// A chunk with a replacement cuts the row, as a hidden mark does.
    fn chunk(text: &str, weight: FontWeight, is_cut: bool) -> HighlightedChunk<'_> {
        HighlightedChunk {
            text,
            style: Some(HighlightStyle {
                font_weight: Some(weight),
                ..Default::default()
            }),
            diagnostic_underline_severity: None,
            is_tab: false,
            is_inlay: false,
            replacement: is_cut.then(|| ChunkReplacement::Str(SharedString::new_static("|"))),
        }
    }

    #[test]
    fn test_a_row_of_several_fonts_has_one_baseline() {
        let mut cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(UnlikeFaces(NoopTextSystem)),
        );
        init_test(&mut cx, |_| {});
        let window = cx.add_window(|window, cx| {
            Editor::new(
                EditorMode::full(),
                MultiBuffer::build_simple("", cx),
                None,
                window,
                cx,
            )
        });
        window
            .update(&mut cx, |editor, window, cx| {
                let mut style: EditorStyle = editor.style(cx).clone();
                style.text.font_size = AbsoluteLength::Pixels(px(20.));
                style.text.font_weight = FontWeight::NORMAL;
                let mut baselines = |chunks: Vec<HighlightedChunk>| {
                    let rows = LineWithInvisibles::from_chunks(
                        chunks.into_iter(),
                        |_| Cow::Borrowed(&style),
                        1000,
                        1,
                        &EditorMode::full(),
                        px(500.),
                        |_| false,
                        &[],
                        window,
                        cx,
                    );
                    rows[0]
                        .fragments
                        .iter()
                        .filter_map(|fragment| match fragment {
                            // Where `ShapedLine::paint` puts it, from the middle of the row.
                            LineFragment::Text(line) => Some((line.ascent - line.descent) / 2.),
                            LineFragment::Element { .. } => None,
                        })
                        .collect::<Vec<_>>()
                };
                let (normal, bold) = (FontWeight::NORMAL, FontWeight::BOLD);
                let plain = px((22.6 - 8.54) / 2.);
                let rows = [
                    vec![chunk("plain", normal, false)],
                    vec![chunk("bold", bold, false)],
                    vec![
                        chunk("plain ", normal, false),
                        chunk("**", bold, true),
                        chunk("bold", bold, false),
                        chunk("**", bold, true),
                        chunk(".", normal, false),
                    ],
                ];
                for row in rows {
                    let baselines = baselines(row);
                    assert!(!baselines.is_empty());
                    for baseline in &baselines {
                        assert!(
                            (*baseline - plain).abs() < px(0.01),
                            "{baselines:?} instead of {plain:?}"
                        );
                    }
                }
            })
            .unwrap();
    }
}
