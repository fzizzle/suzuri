//! How a table looks: the weight of its header cells and the lines of its grid.

use super::*;
use crate::reading::ToggleReadingMode;
use gpui::{
    Bounds, Font, FontId, FontMetrics, FontRun, FontWeight, GlyphId, LineLayout, NoopTextSystem,
    Pixels, PlatformTextSystem, RenderGlyphParams, Size, TextRenderingMode, px,
};
use std::{borrow::Cow, sync::Arc};

const NOTE: &str = "ˇTop\n\n| Name | Value |\n| --- | --- |\n| Name | 1 |\n\nEnd\n";

fn draw(cx: &mut EditorTestContext) {
    cx.executor().run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.executor().run_until_parked();
}

/// The fonts of the test text system differ in width by weight, so painted text shows its weight.
struct WeightTextSystem(NoopTextSystem);

impl PlatformTextSystem for WeightTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> anyhow::Result<()> {
        self.0.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.0.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> anyhow::Result<FontId> {
        Ok(FontId(match descriptor.weight {
            FontWeight::BOLD => 3,
            FontWeight::SEMIBOLD => 2,
            _ => 1,
        }))
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.0.font_metrics(font_id)
    }

    fn typographic_bounds(
        &self,
        font_id: FontId,
        glyph_id: GlyphId,
    ) -> anyhow::Result<Bounds<f32>> {
        self.0.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> anyhow::Result<Size<f32>> {
        self.0.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.0.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &RenderGlyphParams,
    ) -> anyhow::Result<Bounds<gpui::DevicePixels>> {
        self.0.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<gpui::DevicePixels>,
    ) -> anyhow::Result<(Size<gpui::DevicePixels>, Vec<u8>)> {
        self.0.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let mut layout = self.0.layout_line(text, font_size, runs);
        if let Some(run) = runs.first() {
            let scale = match run.font_id.0 {
                3 => 1.5,
                2 => 1.25,
                _ => 1.0,
            };
            layout.width = layout.width * scale;
        }
        layout
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.0.recommended_rendering_mode(font_id, font_size)
    }
}

fn cell_bounds(cx: &mut EditorTestContext) -> Vec<Bounds<Pixels>> {
    [
        "mdlp-cell-h-0",
        "mdlp-cell-h-1",
        "mdlp-cell-0-0",
        "mdlp-cell-0-1",
    ]
    .into_iter()
    .map(|selector| {
        cx.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    })
    .collect()
}

fn name_widths(cx: &mut EditorTestContext) -> Vec<f32> {
    let mut widths: Vec<f32> = cx.update(|window, _| {
        window
            .painted_text()
            .into_iter()
            .filter(|(_, text, _)| text.trim() == "Name")
            .map(|(bounds, _, _)| f32::from(bounds.size.width))
            .collect()
    });
    widths.sort_by(|a, b| a.partial_cmp(b).expect("finite widths"));
    widths
}

fn weight_ratio(widths: &[f32], when: &str) -> f32 {
    assert_eq!(widths.len(), 2, "{when}: {widths:?}");
    widths[1] / widths[0]
}

fn assert_same_cells(before: &[Bounds<Pixels>], after: &[Bounds<Pixels>], when: &str) {
    for (index, (before, after)) in before.iter().zip(after).enumerate() {
        let change = [
            f32::from(before.origin.x) - f32::from(after.origin.x),
            f32::from(before.origin.y) - f32::from(after.origin.y),
            f32::from(before.size.width) - f32::from(after.size.width),
            f32::from(before.size.height) - f32::from(after.size.height),
        ]
        .into_iter()
        .map(f32::abs)
        .fold(0., f32::max);
        assert!(
            change <= 0.5,
            "{when}, cell {index}: {before:?} then {after:?}"
        );
    }
}

#[gpui::test]
fn test_table_headers_keep_their_weight_open_and_closed(cx: &mut TestAppContext) {
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(WeightTextSystem(NoopTextSystem)),
    );
    let mut test_cx = cx.clone();
    cx.foreground_executor().clone().block_test(async move {
        let mut cx = markdown_test_context(&mut test_cx).await;
        cx.cx.simulate_resize(gpui::size(px(900.), px(700.)));
        cx.set_state(NOTE);
        draw(&mut cx);

        let closed = cell_bounds(&mut cx);
        let ratio = weight_ratio(&name_widths(&mut cx), "writing, closed");
        assert!((ratio - 1.5).abs() < 0.02, "writing, closed: {ratio}");
        let at = cx
            .cx
            .debug_bounds("mdlp-cell-h-0")
            .expect("the header cell is drawn")
            .center();
        cx.cx.simulate_click(at, Modifiers::none());
        draw(&mut cx);
        let ratio = weight_ratio(&name_widths(&mut cx), "writing, open");
        assert!((ratio - 1.5).abs() < 0.02, "writing, open: {ratio}");
        assert_same_cells(&closed, &cell_bounds(&mut cx), "writing, open");

        cx.dispatch_action(editor::actions::Cancel);
        draw(&mut cx);
        let ratio = weight_ratio(&name_widths(&mut cx), "writing, closed again");
        assert!((ratio - 1.5).abs() < 0.02, "writing, closed again: {ratio}");
        assert_same_cells(&closed, &cell_bounds(&mut cx), "writing, closed again");

        cx.dispatch_action(ToggleReadingMode);
        draw(&mut cx);
        let ratio = weight_ratio(&name_widths(&mut cx), "reading");
        assert!((ratio - 1.25).abs() < 0.02, "reading: {ratio}");
    });
}
