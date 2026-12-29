//! How a table looks: the weight of its header cells and the lines of its grid.

use super::*;
use crate::reading::{ToggleReadingMode, callout_fill, page::LINE_CONTRAST};
use gpui::{
    Bounds, Font, FontId, FontMetrics, FontRun, FontWeight, GlyphId, Hsla, LineLayout,
    NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Size, TextRenderingMode, px,
};
use std::{borrow::Cow, sync::Arc};
use ui::utils::calculate_contrast_ratio;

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

async fn all_themes_context(cx: &mut TestAppContext) -> EditorTestContext {
    cx.update(|cx| {
        zlog::init_test();
        let settings = SettingsStore::test(cx);
        cx.set_global(settings);
        theme_settings::init(theme::LoadThemes::All(Box::new(assets::Assets)), cx);
        editor::init(cx);
        crate::init(cx);
    });
    super::markdown_editor(cx).await
}

fn set_theme(cx: &mut EditorTestContext, name: &str) {
    cx.update(|_, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.theme = Some(settings::ThemeSelection::Static(settings::ThemeName(
                    name.into(),
                )));
                settings.theme.experimental_theme_overrides = None;
            });
        });
    });
    cx.executor().run_until_parked();
    cx.update(|_, cx| theme_settings::reload_theme(cx));
    cx.executor().run_until_parked();
}

fn set_overrides(
    cx: &mut EditorTestContext,
    background: &str,
    border: &str,
    border_variant: &str,
    text_muted: &str,
) {
    cx.update(|_, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.experimental_theme_overrides = Some(settings::ThemeStyleContent {
                    colors: settings::ThemeColorsContent {
                        border: Some(border.into()),
                        border_variant: Some(border_variant.into()),
                        text_muted: Some(text_muted.into()),
                        editor_background: Some(background.into()),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            });
        });
    });
    cx.executor().run_until_parked();
    cx.update(|_, cx| theme_settings::reload_theme(cx));
    cx.executor().run_until_parked();
}

fn table_line(cx: &mut EditorTestContext) -> Hsla {
    let cell = cx
        .cx
        .debug_bounds("mdlp-cell-h-0")
        .expect("the header cell is drawn");
    let (quads, scale) = cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
    let cell = cell.scale(scale);
    let near = |a: f32, b: f32| (a - b).abs() <= 2.;
    let quad = quads
        .iter()
        .find(|quad| {
            let mask = quad.content_mask.bounds;
            let sliver = scale.max(1.) + 0.5;
            near(quad.bounds.origin.x.0, cell.origin.x.0)
                && near(quad.bounds.origin.y.0, cell.origin.y.0)
                && near(quad.bounds.size.width.0, cell.size.width.0)
                && near(quad.bounds.size.height.0, cell.size.height.0)
                && ((mask.right() == quad.bounds.right()
                    && mask.size.width.0 > 0.
                    && mask.size.width.0 <= sliver)
                    || (mask.bottom() == quad.bounds.bottom()
                        && mask.size.height.0 > 0.
                        && mask.size.height.0 <= sliver))
        })
        .expect("the header cell's grid line is painted");
    quad.border_color
}

/// Whether a line of this colour can be told from the page under it.
fn seen(line: Hsla, page: Hsla) -> bool {
    calculate_contrast_ratio(page.blend(line), page) >= LINE_CONTRAST
}

#[gpui::test]
async fn test_table_lines_are_seen_in_builtin_themes(cx: &mut TestAppContext) {
    let mut cx = all_themes_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(900.), px(700.)));
    cx.set_state(NOTE);
    draw(&mut cx);
    let names = cx.update(|_, cx| theme::ThemeRegistry::global(cx).list_names());
    assert!(names.len() >= 2, "only {} built-in themes", names.len());
    for name in names {
        set_theme(&mut cx, &name);
        let (page, border, variant, muted) = cx.update(|_, cx| {
            let colors = cx.theme().colors();
            (
                colors.editor_background,
                colors.border,
                colors.border_variant,
                colors.text_muted,
            )
        });
        assert!(
            seen(muted.opacity(0.25), page),
            "{name}: the fallback line is not seen"
        );

        draw(&mut cx);
        let line = table_line(&mut cx);
        assert!(seen(line, page), "{name}, writing line is faint");
        if seen(variant, page) {
            assert_eq!(line, variant, "{name}, writing did not take its own line");
        }

        cx.dispatch_action(ToggleReadingMode);
        draw(&mut cx);
        let line = table_line(&mut cx);
        assert!(seen(line, page), "{name}, reading line is faint");
        if seen(border, page) {
            assert_eq!(line, border, "{name}, reading did not take its own line");
        }
        cx.dispatch_action(ToggleReadingMode);
        draw(&mut cx);
    }
}

const BOX_NOTE: &str =
    "ˇTop\n\n> [!note] Box\n> | Name | Value |\n> | --- | --- |\n> | Name | 1 |\n\nEnd\n";

/// A box has a fill in the reading view and none in the writing view, where the page shows.
#[gpui::test]
async fn test_table_lines_in_a_box_are_seen_in_builtin_themes(cx: &mut TestAppContext) {
    let mut cx = all_themes_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(900.), px(700.)));
    cx.set_state(BOX_NOTE);
    draw(&mut cx);
    let names = cx.update(|_, cx| theme::ThemeRegistry::global(cx).list_names());
    for name in names {
        set_theme(&mut cx, &name);
        draw(&mut cx);
        let (page, fill) = cx.update(|_, cx| {
            (
                cx.theme().colors().editor_background,
                callout_fill("note", cx),
            )
        });
        for reading_view in [false, true] {
            if reading_view {
                cx.dispatch_action(ToggleReadingMode);
            }
            draw(&mut cx);
            let under = if reading_view { page.blend(fill) } else { page };
            let line = table_line(&mut cx);
            let view = if reading_view { "reading" } else { "writing" };
            assert!(
                seen(line, under),
                "{name}, {view}: a line in a box is faint"
            );
            if reading_view {
                cx.dispatch_action(ToggleReadingMode);
            }
        }
        draw(&mut cx);
    }
}

const EMBED_NOTE: &str = "ˇTop\n\n![[Other]]\n\nEnd\n";

/// The frame of an embed is seen on the page in both views, and it is the theme's border where
/// that is seen.
#[gpui::test]
async fn test_embed_frames_are_seen_in_builtin_themes(cx: &mut TestAppContext) {
    let mut cx = all_themes_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(900.), px(700.)));
    cx.set_state(EMBED_NOTE);
    draw(&mut cx);
    let names = cx.update(|_, cx| theme::ThemeRegistry::global(cx).list_names());
    for name in names {
        set_theme(&mut cx, &name);
        let (page, border) = cx.update(|_, cx| {
            let colors = cx.theme().colors();
            (colors.editor_background, colors.border)
        });
        for reading_view in [false, true] {
            if reading_view {
                cx.dispatch_action(ToggleReadingMode);
            }
            draw(&mut cx);
            let frame = embed_frame(&mut cx);
            let view = if reading_view { "reading" } else { "writing" };
            assert!(seen(frame, page), "{name}, {view}: an embed frame is faint");
            if seen(border, page) {
                assert_eq!(frame, border, "{name}, {view}: the frame is not the border");
            }
            if reading_view {
                cx.dispatch_action(ToggleReadingMode);
            }
        }
        draw(&mut cx);
    }
}

/// The colour of the frame around the embed's header: the painted quad that holds it.
fn embed_frame(cx: &mut EditorTestContext) -> Hsla {
    let header = cx
        .cx
        .debug_bounds("mdlp-embed-header-Other")
        .expect("the embed header is drawn");
    let (quads, scale) = cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
    let header = header.scale(scale);
    quads
        .iter()
        .find(|quad| {
            quad.border_widths.top > gpui::ScaledPixels(0.)
                && quad.bounds.origin.x <= header.origin.x
                && quad.bounds.origin.y <= header.origin.y
                && quad.bounds.right() >= header.right()
                && quad.bounds.bottom() >= header.bottom()
        })
        .expect("the embed's frame is painted")
        .border_color
}

#[derive(Clone, Copy)]
enum Line {
    Border,
    Variant,
    Fallback,
}

fn chosen(line: Line, border: Hsla, variant: Hsla, muted: Hsla) -> Hsla {
    match line {
        Line::Border => border,
        Line::Variant => variant,
        Line::Fallback => muted.opacity(0.25),
    }
}

#[gpui::test]
async fn test_table_lines_follow_the_page_they_lie_on(cx: &mut TestAppContext) {
    let mut cx = all_themes_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(900.), px(700.)));
    cx.set_state(NOTE);
    draw(&mut cx);
    for (case, background, border, variant, muted, writing, reading) in [
        (
            "dark picture",
            "#1c1d28ff",
            "#00000000",
            "#2a2b38ff",
            "#b1b3b5ff",
            Line::Fallback,
            Line::Fallback,
        ),
        (
            "light picture",
            "#eeeff8ff",
            "#cdcedbff",
            "#d7d8e5ff",
            "#5c5f77ff",
            Line::Variant,
            Line::Border,
        ),
        (
            "faint variant",
            "#1c1d28ff",
            "#464b57ff",
            "#2a2b38ff",
            "#b1b3b5ff",
            Line::Border,
            Line::Border,
        ),
        // Contrast 1.222 with the page: too faint to be seen, so the clear border is taken.
        (
            "variant at 1.222",
            "#1c1d28ff",
            "#464b57ff",
            "#1c256dff",
            "#b1b3b5ff",
            Line::Border,
            Line::Border,
        ),
        // Contrast 1.235 with the page: the variant is seen, so it is taken in writing.
        (
            "variant at 1.235",
            "#1c1d28ff",
            "#464b57ff",
            "#1f2374ff",
            "#b1b3b5ff",
            Line::Variant,
            Line::Border,
        ),
    ] {
        set_overrides(&mut cx, background, border, variant, muted);
        let (page, border, variant, muted) = cx.update(|_, cx| {
            let colors = cx.theme().colors();
            (
                colors.editor_background,
                colors.border,
                colors.border_variant,
                colors.text_muted,
            )
        });
        if case == "dark picture" {
            assert!(calculate_contrast_ratio(page.blend(variant), page) < LINE_CONTRAST);
        }
        if case == "light picture" {
            assert!(calculate_contrast_ratio(page.blend(border), page) >= LINE_CONTRAST);
            assert!(calculate_contrast_ratio(page.blend(variant), page) >= LINE_CONTRAST);
        }
        for (reading_view, choice) in [(false, writing), (true, reading)] {
            if reading_view {
                cx.dispatch_action(ToggleReadingMode);
            }
            draw(&mut cx);
            let line = table_line(&mut cx);
            let view = if reading_view { "reading" } else { "writing" };
            assert_eq!(
                line,
                chosen(choice, border, variant, muted),
                "{case}, {view} did not pick the expected line"
            );
            assert!(
                calculate_contrast_ratio(page.blend(line), page) >= LINE_CONTRAST,
                "{case}, {view} line is faint"
            );
            if reading_view {
                cx.dispatch_action(ToggleReadingMode);
            }
        }
        draw(&mut cx);
    }
}
