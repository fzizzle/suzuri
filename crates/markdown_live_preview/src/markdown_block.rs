//! Blocks that are drawn as plain Markdown, and the line across the page.

use crate::{
    LivePreviewAddon,
    callout_block::range_in_note,
    clicked_in_sight, comments, diagram_tab,
    note_style::block_markdown_style,
    pictures::resolve_image_source,
    reading::{self, page::Look},
    reveal_source_on_mouse_down,
};
use editor::{Editor, display_map::RenderBlock};
use gpui::{App, Entity, MouseButton, RetainAllImageCache, SharedString, WeakEntity, Window};
use markdown::{Markdown, MarkdownElement};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _, ToPoint as _};
use pdf_viewer::lamp_pictures;
use std::{ops::Range, path::PathBuf, rc::Rc, sync::Arc};
use ui::prelude::*;
use util::ResultExt as _;

pub(super) fn render_markdown_block(
    markdown: Entity<Markdown>,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    base_directory: Option<PathBuf>,
    indent_columns: u32,
    image_cache: Entity<RetainAllImageCache>,
    drawing_cache: Entity<suzuri_ink::DrawingCache>,
    diagram: Option<SharedString>,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let look = Look::of_weak(&editor, block_cx.app);
        let style = block_markdown_style(look, block_cx.window, block_cx.app);
        if diagram.is_some() && crate::heights::is_measuring(&editor, block_cx.app) {
            use crate::heights::Status;
            let status = if markdown.read(block_cx.app).has_pending_render() {
                Status::Pending
            } else {
                // Markdown has finished laying out a diagram or its error text.
                Status::Ready
            };
            crate::heights::resource(&editor, status, block_cx.app);
        }
        let diagram_button = diagram.clone().map(|diagram| {
            let editor = editor.clone();
            let start = range.start;
            // Below the vendor renderer's copy button, which sits in the code
            // block's top-right corner beside its zoom readout.
            div()
                .absolute()
                .top(gpui::px(36.))
                .right_1()
                .debug_selector(|| "mdlp-open-diagram".into())
                // The block reveals its source on mouse down; a click on the
                // button must not tear the block down first.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    IconButton::new("mdlp-open-diagram", IconName::Maximize)
                        .icon_size(IconSize::Small)
                        .icon_color(Color::Muted)
                        .style(ButtonStyle::Filled)
                        .visible_on_hover("mdlp-diagram")
                        .tooltip(ui::Tooltip::text("Open Diagram in New Tab"))
                        .on_click(crate::let_go::on_a_click(move |_, window, cx| {
                            let (note, range) = range_in_note(&editor, start..start, cx);
                            let Some(line) = note
                                .read_with(cx, |note, cx| {
                                    let snapshot = note.buffer().read(cx).snapshot(cx);
                                    range.start.to_point(&snapshot).row + 1
                                })
                                .log_err()
                            else {
                                return;
                            };
                            diagram_tab::open_diagram_in_tab(
                                &note,
                                diagram.clone(),
                                line,
                                window,
                                cx,
                            );
                        })),
                )
        });
        let editor = editor.clone();
        let start = range.start;
        let range = range.clone();
        let base_directory = base_directory.clone();
        let image_cache = image_cache.clone();
        let drawing_cache = drawing_cache.clone();
        let gutter_width =
            block_cx.margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        let max_width = crate::column::prose_width(block_cx);
        let source_click_editor = editor.clone();
        let zoom_editor = editor.clone();
        div()
            .debug_selector(|| "mdlp-prose-block".into())
            .pl(gutter_width)
            .w(max_width)
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor, start),
            )
            .child(
                MarkdownElement::new(markdown.clone(), style)
                    .on_mermaid_zoom(move |_, cx| {
                        crate::callout_block::note_editor(&zoom_editor, cx)
                            .update(cx, |note, _| note.release_page())
                            .log_err();
                    })
                    .image_resolver(move |destination, _cx| {
                        resolve_image_source(
                            destination,
                            base_directory.as_deref(),
                            &image_cache,
                            &drawing_cache,
                        )
                    })
                    .paint_images_as(Rc::new(lamp_pictures::paint_figure))
                    // A click on the widget's own text never reaches the
                    // wrapper's mouse-down handler: `MarkdownElement` claims
                    // it for text selection and prevents default, which the
                    // wrapper honors (it must, for code block copy buttons).
                    // Claiming the click here instead reveals the source with
                    // the cursor at the clicked character, Obsidian-style.
                    .on_source_click(move |source_index, _click_count, window, cx| {
                        // A prevented default at this point is a button
                        // consuming the click (e.g. a code block's copy
                        // button); revealing would tear the button down
                        // before its mouse-up completes the click.
                        if window.default_prevented() {
                            return false;
                        }
                        reveal_at_source_index(
                            &source_click_editor,
                            &range,
                            source_index,
                            indent_columns,
                            window,
                            cx,
                        )
                    }),
            )
            .when_some(diagram_button, |block, button| {
                block.relative().group("mdlp-diagram").child(button)
            })
            .into_any_element()
    })
}

/// Bytes of leading whitespace that move `line` `columns` columns left,
/// stopping early at its first non-blank character.
pub(super) fn indent_bytes(line: &str, columns: u32) -> usize {
    let mut width = 0;
    let mut bytes = 0;
    for character in line.chars() {
        if width >= columns {
            break;
        }
        match character {
            ' ' => width += 1,
            '\t' => width += 4,
            _ => break,
        }
        bytes += character.len_utf8();
    }
    bytes
}

pub(super) fn dedent_block_source(source: &str, columns: u32) -> String {
    if columns == 0 {
        return source.to_string();
    }
    source
        .split_inclusive('\n')
        .map(|line| &line[indent_bytes(line, columns)..])
        .collect()
}

/// Maps an index into `dedent_block_source(original, columns)` back to the
/// same character in `original`.
pub(super) fn index_before_dedent(original: &str, columns: u32, dedented_index: usize) -> usize {
    let mut original_offset = 0;
    let mut dedented_offset = 0;
    for line in original.split_inclusive('\n') {
        let stripped = indent_bytes(line, columns);
        let kept = line.len() - stripped;
        if dedented_index < dedented_offset + kept {
            return original_offset + stripped + (dedented_index - dedented_offset);
        }
        original_offset += line.len();
        dedented_offset += kept;
    }
    original_offset + (dedented_index - dedented_offset)
}

/// Reveals a widget's source with the cursor at `source_index`, an index into
/// the markdown string the widget renders, which starts at the block's start
/// offset, without its comments and block ids and with up to `indent_columns`
/// of each line's indentation removed. Returns false when the editor is gone
/// so the widget can fall back to its own text selection.
pub(super) fn reveal_at_source_index(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    source_index: usize,
    indent_columns: u32,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if reading::is_read(editor, cx) {
        return false;
    }
    editor
        .update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let start = range.start.to_offset(&snapshot).0;
            let end = range.end.to_offset(&snapshot).0;
            let hidden = editor
                .addon::<LivePreviewAddon>()
                .and_then(|addon| addon.markers.as_ref())
                .map(|markers| markers.hidden_offsets(&snapshot))
                .unwrap_or_default();
            let source_index = if indent_columns == 0 {
                source_index
            } else {
                let original: String = snapshot
                    .text_for_range(MultiBufferOffset(start)..MultiBufferOffset(end))
                    .collect();
                let original = comments::without_ranges(&original, start, &hidden);
                index_before_dedent(&original, indent_columns, source_index)
            };
            let source_index = comments::index_before_hiding(source_index, start, &hidden);
            // The widget's mini-document can carry appended reference
            // definitions past the block's own text; clamp to the block.
            let offset = snapshot.clip_offset(
                MultiBufferOffset((start + source_index).min(end)),
                text::Bias::Left,
            );
            editor.change_selections(clicked_in_sight(), window, cx, |selections| {
                selections.select_ranges([offset..offset]);
            });
        })
        .is_ok()
}

pub(super) fn atx_heading_marker_offsets(source: &str, level: u8) -> (usize, usize) {
    let trimmed = source.trim_start_matches([' ', '\t']);
    let indent = source.len().saturating_sub(trimmed.len());
    let marker_end = (indent + level as usize).min(source.len());
    let after_marker = source.get(marker_end..).unwrap_or("");
    let content = after_marker.trim_start_matches([' ', '\t']);
    let content_start = source.len().saturating_sub(content.len());
    (marker_end, content_start)
}

/// next run of exactly N backticks closes it. An unclosed run opens nothing.
pub(super) fn code_span_ranges(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'`' {
            index += 1;
            continue;
        }
        let open_start = index;
        while index < bytes.len() && bytes[index] == b'`' {
            index += 1;
        }
        let run = index - open_start;
        let mut search = index;
        while let Some(next) = text[search..].find('`') {
            let close_start = search + next;
            let mut close_end = close_start;
            while close_end < bytes.len() && bytes[close_end] == b'`' {
                close_end += 1;
            }
            if close_end - close_start == run {
                spans.push(open_start..close_end);
                index = close_end;
                break;
            }
            search = close_end;
        }
    }
    spans
}

pub(super) fn render_rule_block(
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    indent_columns: u32,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let editor = editor.clone();
        let start = range.start;
        let look = Look::of_weak(&editor, block_cx.app);
        let height = match look {
            Look::Writing => block_cx.line_height,
            Look::Reading => gpui::px(1.),
        };
        // The colours of borders are too faint for a line that stands alone, and some themes and
        // settings hide them.
        let color = block_cx.app.theme().colors().text_muted.opacity(0.25);
        let gutter_width =
            block_cx.margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        div()
            .pl(gutter_width)
            .w(block_cx.max_width)
            .h(height)
            .flex()
            .items_center()
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor, start),
            )
            .child(
                div()
                    .debug_selector(|| "mdlp-rule".into())
                    .flex_1()
                    .h(gpui::px(1.))
                    .bg(color),
            )
            .into_any_element()
    })
}
