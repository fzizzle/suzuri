//! The settings, fonts and colors in which a note is drawn.

use crate::{
    LivePreviewAddon, reading,
    reading::{
        measures::CODE_SCALE,
        page::{Look, Typesetting},
    },
};
use collections::HashSet;
use editor::Editor;
use gpui::{App, Context, Font, FontWeight, Hsla, SharedString, TextStyleRefinement, Window};
use markdown::{HeadingLevelStyles, MarkdownFont, MarkdownStyle};
use settings::{IntoGpui as _, RegisterSetting, Settings};
use std::sync::LazyLock;
use ui::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkdownHeadingStyle {
    pub font_size: f32,
    pub font_weight: FontWeight,
}

impl MarkdownHeadingStyle {
    pub(super) fn with_content(
        self,
        content: Option<settings::MarkdownHeadingStyleSettingsContent>,
    ) -> Self {
        let Some(content) = content else {
            return self;
        };
        Self {
            font_size: content
                .font_size
                .filter(|size| size.is_finite() && *size > 0.0)
                .unwrap_or(self.font_size),
            font_weight: content
                .font_weight
                .map(|weight| weight.into_gpui())
                .unwrap_or(self.font_weight),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkdownHeadingStyles {
    pub h1: MarkdownHeadingStyle,
    pub h2: MarkdownHeadingStyle,
    pub h3: MarkdownHeadingStyle,
    pub h4: MarkdownHeadingStyle,
    pub h5: MarkdownHeadingStyle,
    pub h6: MarkdownHeadingStyle,
}

impl Default for MarkdownHeadingStyles {
    fn default() -> Self {
        Self {
            h1: MarkdownHeadingStyle {
                font_size: 1.75,
                font_weight: FontWeight::SEMIBOLD,
            },
            h2: MarkdownHeadingStyle {
                font_size: 1.4,
                font_weight: FontWeight::SEMIBOLD,
            },
            h3: MarkdownHeadingStyle {
                font_size: 1.2,
                font_weight: FontWeight::SEMIBOLD,
            },
            h4: MarkdownHeadingStyle {
                font_size: 1.0,
                font_weight: FontWeight::SEMIBOLD,
            },
            h5: MarkdownHeadingStyle {
                font_size: 0.875,
                font_weight: FontWeight::SEMIBOLD,
            },
            h6: MarkdownHeadingStyle {
                font_size: 0.85,
                font_weight: FontWeight::SEMIBOLD,
            },
        }
    }
}

impl MarkdownHeadingStyles {
    pub(super) fn for_level(self, level: u8) -> MarkdownHeadingStyle {
        match level {
            1 => self.h1,
            2 => self.h2,
            3 => self.h3,
            4 => self.h4,
            5 => self.h5,
            _ => self.h6,
        }
    }
}

pub(super) const HEADING_LINE_HEIGHT_MULTIPLIER: f32 = 1.25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct HeadingMetrics {
    pub(super) text: MarkdownHeadingStyle,
    pub(super) font_size: gpui::Pixels,
    pub(super) content_line_height: gpui::Pixels,
}

pub(super) fn heading_metrics(level: Option<u8>, cx: &App) -> HeadingMetrics {
    let theme = theme_settings::ThemeSettings::get_global(cx);
    let text = level.map_or(
        MarkdownHeadingStyle {
            font_size: 1.0,
            font_weight: theme.buffer_font.weight,
        },
        |level| {
            MarkdownLivePreviewSettings::get_global(cx)
                .heading_styles
                .for_level(level)
        },
    );
    let base_font_size = theme.buffer_font_size(cx);
    let font_size = base_font_size * text.font_size;
    let content_line_height = level.map_or_else(
        || (base_font_size * theme.line_height()).round(),
        |_| {
            let text_system = cx.text_system();
            let mut font = note_font(cx);
            font.weight = text.font_weight;
            let font_id = text_system.resolve_font(&font);
            let glyph_height = text_system.ascent(font_id, font_size)
                + text_system.descent(font_id, font_size).abs();
            glyph_height * HEADING_LINE_HEIGHT_MULTIPLIER
        },
    );
    HeadingMetrics {
        text,
        font_size,
        content_line_height,
    }
}

pub(super) fn heading_visual_rows(level: Option<u8>, cx: &App) -> f32 {
    let base = heading_metrics(None, cx).content_line_height;
    let heading = heading_metrics(level, cx).content_line_height;
    (heading / base).max(1.0)
}

#[derive(Clone, Debug, Default, PartialEq, RegisterSetting)]

pub struct MarkdownLivePreviewSettings {
    pub enabled: bool,
    pub font_family: Option<SharedString>,
    pub heading_styles: MarkdownHeadingStyles,
    pub block_quote_border_color: settings::MarkdownQuoteBorderColor,
    pub block_quote_border_width: Option<f32>,
    pub block_quote_gap: Option<f32>,
    pub block_quote_paragraph_spacing: Option<f32>,
    pub pinned_question: bool,
    pub number_check: bool,
    /// Whether a formula is edited where it is drawn, one row at a time.
    pub open_row: bool,
    /// Whether a note stands in the column of reading mode while it is written.
    pub column: bool,
    pub reading: reading::ReadingSettings,
    pub diagram_speed: f32,
}

impl Settings for MarkdownLivePreviewSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        // Notes share Zed's markdown preview font. Unlike the preview pane,
        // an unset font keeps the buffer font rather than the UI font, so a
        // note looks like the rest of the editor unless a font is chosen.
        let font_family = content
            .markdown_preview
            .as_ref()
            .and_then(|preview| preview.font_family.as_ref())
            .map(|family| SharedString::from(family.0.to_string()));
        let content = content.markdown_live_preview.clone().unwrap_or_default();
        let heading_content = content.heading_styles.unwrap_or_default();
        let defaults = MarkdownHeadingStyles::default();
        Self {
            enabled: content.enabled.unwrap_or(true),
            font_family,
            block_quote_border_color: content.block_quote_border_color.unwrap_or_default(),
            block_quote_border_width: content
                .block_quote_border_width
                .filter(|value| value.is_finite() && *value >= 0.0),
            block_quote_gap: content
                .block_quote_gap
                .filter(|value| value.is_finite() && *value >= 0.0),
            block_quote_paragraph_spacing: content
                .block_quote_paragraph_spacing
                .filter(|value| value.is_finite() && *value >= 0.0),
            pinned_question: content.pinned_question.unwrap_or(false),
            number_check: content.number_check.unwrap_or(false),
            open_row: content.open_row.unwrap_or(true),
            column: content.column.unwrap_or(true),
            reading: reading::ReadingSettings::new(content.reading),
            diagram_speed: content.diagram_speed.unwrap_or(1.),
            heading_styles: MarkdownHeadingStyles {
                h1: defaults.h1.with_content(heading_content.h1),
                h2: defaults.h2.with_content(heading_content.h2),
                h3: defaults.h3.with_content(heading_content.h3),
                h4: defaults.h4.with_content(heading_content.h4),
                h5: defaults.h5.with_content(heading_content.h5),
                h6: defaults.h6.with_content(heading_content.h6),
            },
        }
    }
}

/// The font a rendered note is drawn in: the buffer font, with its family
/// replaced when `markdown_preview.font_family` names one.
pub fn note_font(cx: &App) -> Font {
    let mut font = theme_settings::ThemeSettings::get_global(cx)
        .buffer_font
        .clone();
    if let Some(family) = &MarkdownLivePreviewSettings::get_global(cx).font_family {
        font.family = family.clone();
    }
    font
}

/// The family inline code is drawn in, when it differs from the note's own:
/// `markdown_preview.code_font_family`, or the buffer font when that is unset.
pub(super) fn inline_code_font_family(look: Look, cx: &App) -> Option<&'static str> {
    // A highlight style is `Copy`, so it names its font with a static string.
    // Only the families someone picks in settings are ever kept.
    static FAMILIES: LazyLock<parking_lot::Mutex<HashSet<&'static str>>> =
        LazyLock::new(Default::default);

    let family = theme_settings::ThemeSettings::get_global(cx).markdown_preview_code_font_family();
    if *family == look.font(cx).family {
        return None;
    }
    let mut families = FAMILIES.lock();
    if let Some(family) = families.get(family.as_ref()) {
        return Some(*family);
    }
    let family: &'static str = Box::leak(family.to_string().into_boxed_str());
    families.insert(family);
    Some(family)
}

/// Puts the editor in the note font while live preview renders it, and back
/// in the buffer font when it shows source (preview off, a non-markdown
/// buffer, an expanded diff).
pub(super) fn apply_note_font(editor: &mut Editor, rendering: bool, cx: &mut Context<Editor>) {
    let was_reading = match reading::page::set_text(editor, cx) {
        Typesetting::Reading => return,
        Typesetting::Ended => true,
        Typesetting::Unchanged => false,
    };
    let family = if rendering {
        MarkdownLivePreviewSettings::get_global(cx)
            .font_family
            .clone()
    } else {
        None
    };
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    // A callout's body has its whole text style set where it is drawn.
    if addon.callout.is_some() {
        return;
    }
    // Every full editor gets this addon, so leave alone the refinement of
    // one this font never touched.
    if addon.note_font_family == family && !was_reading {
        return;
    }
    addon.note_font_family = family.clone();
    editor.set_text_style_refinement(TextStyleRefinement {
        font_family: family,
        ..Default::default()
    });
    cx.notify();
}

pub(super) fn block_quote_border_color(cx: &App) -> Hsla {
    let colors = cx.theme().colors();
    match MarkdownLivePreviewSettings::get_global(cx).block_quote_border_color {
        settings::MarkdownQuoteBorderColor::Accent => colors.text_accent,
        settings::MarkdownQuoteBorderColor::Text => colors.editor_foreground,
        settings::MarkdownQuoteBorderColor::MutedText => colors.text_muted,
        settings::MarkdownQuoteBorderColor::LineNumber => colors.editor_line_number,
    }
}

pub(super) fn block_markdown_style(look: Look, window: &Window, cx: &App) -> MarkdownStyle {
    let mut style = MarkdownStyle::themed(MarkdownFont::Editor, window, cx);
    style.centered_diagrams = true;
    // A quote marker needs foreground contrast; theme borders can blend into the editor background.
    let quote_settings = MarkdownLivePreviewSettings::get_global(cx);
    style.block_quote_border_width = quote_settings.block_quote_border_width.map(gpui::px);
    style.block_quote_gap = quote_settings.block_quote_gap.map(gpui::px);
    style.block_quote_border_color = block_quote_border_color(cx);
    let settings = theme_settings::ThemeSettings::get_global(cx);
    let font = look.font(cx);
    let font_family = font.family.clone();
    let line_height = gpui::relative(match look {
        Look::Writing => settings.buffer_line_height.value(),
        Look::Reading => look.line_height(cx),
    });
    // Rendered prose must retain the source editor's metrics rather than the
    // UI typography that MarkdownFont::Editor uses for general Markdown views.
    let typography = TextStyleRefinement {
        font_family: Some(font_family.clone()),
        font_features: Some(font.features),
        font_fallbacks: font.fallbacks.clone(),
        font_size: Some(look.text_size(cx).into()),
        font_weight: Some(font.weight),
        line_height: Some(line_height),
        ..Default::default()
    };
    style.base_text_style.refine(&typography);
    style.base_text_style.font_fallbacks = font.fallbacks;
    style.container_style.text = typography;
    style.paragraph_line_height = line_height;
    style.heading.text.font_family = Some(font_family.clone());
    let code_font_family = settings.markdown_preview_code_font_family().clone();
    style.inline_code.font_family = Some(code_font_family.clone());
    style.code_block.text.font_family = Some(code_font_family);
    if look.is_reading() {
        let text_size = look.text_size(cx);
        style.inline_code.font_size = Some(text_size.into());
        style.code_block.text.font_size = Some((text_size * CODE_SCALE).into());
        style.code_block.text.line_height = Some(line_height);
    }

    let heading = |level| {
        let metrics = look.heading(level, cx);
        Some(TextStyleRefinement {
            font_family: Some(font_family.clone()),
            font_size: Some(metrics.font_size.into()),
            font_weight: Some(metrics.text.font_weight),
            color: (level == 6 || look.is_reading()).then(|| look.heading_color(level, cx)),
            line_height: Some(metrics.content_line_height.into()),
            ..Default::default()
        })
    };
    style.heading_level_styles = Some(HeadingLevelStyles {
        h1: heading(1),
        h2: heading(2),
        h3: heading(3),
        h4: heading(4),
        h5: heading(5),
        h6: heading(6),
    });
    style
}
