//! The colors and sizes of letters that stay letters.

use crate::{
    LivePreviewAddon, cell_text,
    markers::{BlockRenderKind, MarkerSet},
    note_style::inline_code_font_family,
    page_layer, reading,
    reading::page::Look,
};
use citations::Bibliography;
use editor::{Editor, HighlightKey};
use gpui::{App, Context, FontWeight, HighlightStyle, Hsla, StrikethroughStyle, UnderlineStyle};
use multi_buffer::{Anchor, ToOffset as _};
use std::ops::Range;
use ui::prelude::*;

/// Namespaces within `HighlightKey::MarkdownLivePreview`, one per decoration
/// kind so each can be written and cleared independently of the others.
// Apply plain text first so overlapping preview styles can override it.
pub(super) const PLAIN: usize = 0;

pub(super) const STRIKE: usize = 1;

pub(super) const ITALIC: usize = 2;

pub(super) const BOLD: usize = 3;

pub(super) const LINK: usize = 4;

pub(super) const DEFINITION: usize = 5;

pub(super) const ORDERED_MARKER: usize = 6;

pub(super) const CITATION: usize = 7;

pub(super) const HIGHLIGHT: usize = 8;

pub(super) const TAG: usize = 9;

pub(super) const CITATION_UNKNOWN: usize = 10;

pub(super) const CODE: usize = 11;

/// 12 and 13 are [`reading::page::DONE`] and [`reading::book::REASON`].
pub(super) const HEADING_STYLE_BASE: usize = 100;

pub(super) const QUOTE_PARAGRAPH_GAP: usize = 199;

/// The colours the theme gives to what the preview marks in the text.
pub(super) struct HighlightColors {
    pub(super) text: Hsla,
    pub(super) muted: Hsla,
    pub(super) accent: Hsla,
    pub(super) error: Hsla,
    pub(super) citation_background: Hsla,
    pub(super) highlight_background: Hsla,
    pub(super) tag_background: Hsla,
    pub(super) code_background: Hsla,
    pub(super) headings: [Hsla; 6],
}

impl HighlightColors {
    pub(super) fn of(editor: &Editor, cx: &App) -> Self {
        let muted_text = editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.callout.as_ref())
            .is_some_and(|parent| parent.muted_text());
        let look = Look::of(editor);
        let colors = cx.theme().colors();
        let status = cx.theme().status();
        Self {
            text: if muted_text {
                colors.text_muted
            } else {
                colors.text
            },
            muted: colors.text_muted,
            accent: colors.text_accent,
            error: status.error,
            citation_background: colors.editor_document_highlight_read_background,
            // A highlighter mark reads as a wash of color behind the text rather than
            // a chip, so it is the one decoration that wants a warm, saturated
            // background; deriving it from the theme's warning hue keeps it legible
            // in both Suzuri Light and Dark instead of pinning a yellow that only
            // works in one.
            highlight_background: cell_text::mark_background(cx),
            tag_background: status.info_background,
            // Same pill the markdown preview draws for inline code.
            code_background: colors.editor_foreground.opacity(0.08),
            headings: [1, 2, 3, 4, 5, 6].map(|level| look.heading_color(level, cx)),
        }
    }

    /// Gives a mark of this kind its colours, and changes nothing else of it.
    pub(super) fn paint(&self, kind: usize, style: &mut HighlightStyle) {
        let (color, background) = match kind {
            PLAIN | ITALIC | BOLD | ORDERED_MARKER => (self.text, None),
            LINK => (self.accent, None),
            DEFINITION | reading::page::DONE | reading::book::REASON => (self.muted, None),
            CITATION => (self.accent, Some(self.citation_background)),
            CITATION_UNKNOWN => (self.error, Some(self.citation_background)),
            HIGHLIGHT => (self.text, Some(self.highlight_background)),
            TAG => (self.accent, Some(self.tag_background)),
            CODE => (self.text, Some(self.code_background)),
            _ => {
                let level = kind.checked_sub(HEADING_STYLE_BASE + 1);
                match level.and_then(|level| self.headings.get(level)) {
                    Some(color) => (*color, None),
                    None => return,
                }
            }
        };
        style.color = Some(color);
        style.background_color = background;
        if let Some(underline) = &mut style.underline
            && kind == CITATION_UNKNOWN
        {
            underline.color = Some(color);
        }
        if let Some(strikethrough) = &mut style.strikethrough {
            strikethrough.color = Some(color);
        }
    }
}

/// Gives the marks in the text the colours of the theme, and leaves alone where they stand. A
/// pass over the whole note would find them where they are, as no theme moves them.
pub(super) fn recolor_highlights(editor: &mut Editor, cx: &mut Context<Editor>) {
    let colors = HighlightColors::of(editor, cx);
    editor.recolor_text_highlights(
        |key, style| {
            if let HighlightKey::MarkdownLivePreview(kind) = key {
                colors.paint(kind, style);
            }
        },
        cx,
    );
}

/// Emphasis spans get preview-like typography: the plain text color with true
/// bold/italic styling, overriding the theme's source-mode markup colors
/// (e.g. blue non-slanted italics, orange bold), plus a real line-through for
/// strikethrough, which themes color but never strike.
pub(super) fn apply_emphasis_highlights(
    editor: &mut Editor,
    markers: Option<&MarkerSet>,
    cx: &mut Context<Editor>,
) {
    #[cfg(test)]
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.emphasis_passes += 1;
    }
    let look = Look::of(editor);
    let colors = HighlightColors::of(editor, cx);

    // A cite key that resolves to no `.bib` entry is the kind of silent error
    // a submitted paper pays for, so it gets diagnostic styling. Only once
    // the project has a bibliography with entries, though: someone writing
    // `[@handle]` in a vault with no `.bib` is not citing anything.
    let bibliography = Bibliography::global(cx);
    let mut resolved_citations = markers.map(|markers| markers.citations.clone());
    let mut unknown_citations = markers.map(|_| Vec::new());
    if let Some(markers) = markers
        && (!markers.citations.is_empty() || !markers.bare_citations.is_empty())
        && bibliography.read(cx).has_entries()
    {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let bibliography = bibliography.read(cx);
        let resolves = |range: &Range<Anchor>| {
            let text: String = snapshot.text_for_range(range.clone()).collect();
            let key = text.strip_prefix('@').unwrap_or(&text);
            bibliography.contains_key(key)
        };
        let mut known = Vec::with_capacity(markers.citations.len());
        let mut unknown = Vec::new();
        for range in &markers.citations {
            if resolves(range) {
                known.push(range.clone());
            } else {
                unknown.push(range.clone());
            }
        }
        for range in &markers.bare_citations {
            if resolves(range) {
                known.push(range.clone());
            } else {
                unknown.push(range.clone());
            }
        }
        resolved_citations = Some(known);
        unknown_citations = Some(unknown);
    }

    let sets = [
        (
            PLAIN,
            markers.map(|markers| markers.false_emphasis.clone()),
            HighlightStyle {
                font_style: Some(gpui::FontStyle::Normal),
                font_weight: Some(FontWeight::NORMAL),
                ..Default::default()
            },
        ),
        (
            STRIKE,
            markers.map(|markers| markers.strikethrough.clone()),
            HighlightStyle {
                strikethrough: Some(StrikethroughStyle {
                    thickness: gpui::px(1.),
                    color: None,
                }),
                ..Default::default()
            },
        ),
        (
            ITALIC,
            markers.map(|markers| markers.italic.clone()),
            HighlightStyle {
                font_style: Some(gpui::FontStyle::Italic),
                ..Default::default()
            },
        ),
        (
            BOLD,
            markers.map(|markers| markers.bold.clone()),
            HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            },
        ),
        (
            LINK,
            markers.map(|markers| {
                if look.is_reading() {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    reading::link_text(markers, &snapshot)
                } else {
                    markers.link_text.clone()
                }
            }),
            HighlightStyle {
                font_style: Some(gpui::FontStyle::Normal),
                underline: look.is_reading().then_some(UnderlineStyle {
                    thickness: gpui::px(1.),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ),
        (
            DEFINITION,
            markers.map(|markers| markers.definition_ranges.clone()),
            HighlightStyle {
                font_style: Some(gpui::FontStyle::Normal),
                ..Default::default()
            },
        ),
        (
            ORDERED_MARKER,
            markers.map(|markers| markers.ordered_markers.clone()),
            HighlightStyle::default(),
        ),
        (
            CITATION,
            resolved_citations,
            HighlightStyle {
                font_style: Some(gpui::FontStyle::Normal),
                ..Default::default()
            },
        ),
        (
            CITATION_UNKNOWN,
            unknown_citations,
            HighlightStyle {
                font_style: Some(gpui::FontStyle::Normal),
                underline: Some(UnderlineStyle {
                    thickness: gpui::px(1.),
                    color: None,
                    wavy: true,
                }),
                ..Default::default()
            },
        ),
        (
            HIGHLIGHT,
            markers.map(|markers| markers.highlights.clone()),
            HighlightStyle::default(),
        ),
        (
            TAG,
            markers.map(|markers| markers.tags.clone()),
            HighlightStyle {
                font_style: Some(gpui::FontStyle::Normal),
                ..Default::default()
            },
        ),
        (
            CODE,
            markers.map(|markers| markers.code.clone()),
            HighlightStyle {
                font_family: inline_code_font_family(look, cx),
                ..Default::default()
            },
        ),
    ];
    for (key, ranges, mut style) in sets {
        colors.paint(key, &mut style);
        match ranges {
            Some(ranges) if !ranges.is_empty() => {
                editor.highlight_text(HighlightKey::MarkdownLivePreview(key), ranges, style, cx);
            }
            _ => editor.clear_highlights(HighlightKey::MarkdownLivePreview(key), cx),
        }
    }
}

pub(super) fn apply_heading_line_styles(
    editor: &mut Editor,
    markers: Option<&MarkerSet>,
    cx: &mut Context<Editor>,
) {
    #[cfg(test)]
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.heading_passes += 1;
    }
    // Every covered row is drawn on the last one showing, which would take the
    // size of a covered heading.
    let sheet = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.sheet.clone());
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let off_page = page_layer::OffPage::new(editor, &snapshot);
    let look = Look::of(editor);
    let mut line_styles = Vec::new();
    let mut unused_keys = Vec::new();
    for level in 1..=6 {
        let key = HighlightKey::MarkdownLivePreview(HEADING_STYLE_BASE + level as usize);
        let ranges = markers
            .map(|markers| {
                markers
                    .blocks
                    .iter()
                    .filter(|marker| {
                        sheet
                            .as_ref()
                            .is_none_or(|sheet| !sheet.covers(&marker.range.start, &snapshot))
                            && !off_page.has(marker.range.start.to_offset(&snapshot).0)
                    })
                    .filter_map(|marker| {
                        matches!(marker.kind, BlockRenderKind::Heading { level: marker_level }
                            if marker_level == level)
                        .then(|| marker.range.clone())
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if ranges.is_empty() {
            unused_keys.push(key);
            continue;
        }
        let heading_style = look.heading(level, cx).text;
        editor.highlight_text(
            key,
            ranges.clone(),
            HighlightStyle {
                color: Some(look.heading_color(level, cx)),
                font_weight: Some(heading_style.font_weight),
                ..Default::default()
            },
            cx,
        );
        line_styles.push((
            key,
            ranges,
            editor::display_map::LineStyle {
                font_scale: heading_style.font_size,
                line_height: look.heading_rows(level, cx),
            },
        ));
    }
    // All levels at once: the headings of a level not yet handed over are
    // still where the last edit left their anchors, and wrapping one level
    // beside those would rewrap the whole note for a line that only moved.
    if !line_styles.is_empty() {
        editor.display_map.update(cx, |display_map, cx| {
            display_map.style_line_sets(line_styles, cx);
        });
        cx.notify();
    }
    for key in unused_keys {
        editor.clear_highlights(key, cx);
    }
    // Bold words and headings are wider than the plain text rows are measured in.
    let headings = (1..=6).map(|level| HEADING_STYLE_BASE + level);
    let faces = [ITALIC, BOLD]
        .into_iter()
        .chain(headings)
        .map(HighlightKey::MarkdownLivePreview)
        .collect::<Vec<_>>();
    editor.display_map.update(cx, |display_map, cx| {
        display_map.refresh_wrap_faces(&faces, cx);
    });
}
