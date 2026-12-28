//! Which blocks are drawn instead of lines, and when one is drawn anew.

use crate::{
    LivePreviewAddon, LivePreviewFoldTag, before_edit,
    beside::Beside,
    callout_block::{
        BodyMapping, CalloutBody, CalloutBodyEditor, CalloutBodyState, CalloutParent,
        render_callout_block, render_quote_block, set_callout_parent,
    },
    callout_text::{
        CalloutSyntax, TITLED_BLOCK_ROWS, body_height_estimate, callout_body,
        callout_height_estimate, plain_heading_text, plain_quote_body, quarto_callout_body,
        quote_height_estimate,
    },
    callout_title::CalloutTitle,
    cell_text::{self, CellSegment, split_cell_math},
    comments, diagram_tab,
    embeds::{
        EmbedKey, EmbedState, MAX_EMBED_DEPTH, embed_ancestors, embed_state, render_embed_block,
    },
    extraction::{is_quarto_editor, is_quarto_path},
    folds::{
        SOFT_BREAK_CONTENT_KEY, fold_placeholder, hidden_placeholder, marker_content_key,
        remove_stale_restored_folds, soft_break_placeholder,
    },
    formulas::{
        MathKey, apply_math_line_styles, render_math_block, request_math_for_frame,
        update_math_requests,
    },
    frame_wait, frames_page, heights,
    highlights::QUOTE_PARAGRAPH_GAP,
    line_break, line_pictures,
    links::{buffer_base_directory, wikilink_link_text},
    list_hang,
    markdown_block::{
        atx_heading_marker_offsets, dedent_block_source, render_markdown_block, render_rule_block,
    },
    markers::{BlockMarker, BlockRenderKind, InlineKind, InlineMarker},
    math_rows, note_files,
    note_style::MarkdownLivePreviewSettings,
    open_row,
    other_views::{self, note_is_covered},
    page_layer, pdf_page,
    pictures::{image_destination, render_image_block},
    property_card::render_frontmatter_block,
    reading::{self, page::Look},
    references::render_references_block,
    sections,
    still_page::{self, reveal_signature},
    svg_block,
    table_block::{CellPiece, RemovedTable, TableCells, render_table_block},
    title_press::DrawnTitle,
};
use collections::{HashMap, HashSet};
use editor::{
    Editor, HighlightKey, display_map::BlockId, display_map::BlockPlacement,
    display_map::BlockProperties, display_map::BlockStyle, display_map::Concealment,
    display_map::CustomBlockId, display_map::RenderBlock,
};
use gpui::{App, AppContext as _, Context, ElementId, SharedString, WeakEntity, Window};
use markdown::Markdown;
use math_render::MathStyle;
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use settings::Settings as _;
use std::{
    any::TypeId,
    borrow::Cow,
    cell::RefCell,
    ops::{Deref, Range},
    path::PathBuf,
    sync::Arc,
};
use text::Point;
use ui::prelude::*;

/// Everything a widget is made from. It is made anew when one of these changes and never otherwise, so
/// how high it is follows from them, from the page it is on (`heights::Setting`), and from what it
/// waits for: a file, an embedded note, formulas.
pub(super) struct BlockInputs {
    pub(super) kind: BlockRenderKind,
    /// With what is drawn from elsewhere in the note, such as the definitions of links.
    pub(super) source: String,
    /// What is drawn for a formula that is not drawn as it is written: the sheet hides its last rows,
    /// or it is a step of a derivation.
    pub(super) drawn_math: Option<SharedString>,
    /// Whether that is the sheet.
    pub(super) is_covered: bool,
    pub(super) embed: Option<Box<EmbedState>>,
    /// Where an image's or a PDF's file was found, so that drawing it reads no folder.
    pub(super) image_file: Option<note_files::Lookup>,
    /// The folder that the pictures in a table or in a piece of Markdown are looked for in, which is
    /// done as they are drawn. What else needs a folder is told of a new one by itself.
    pub(super) picture_folder: Option<PathBuf>,
    /// Of a picture with text beside it.
    pub(super) place: Option<line_pictures::Place>,
    /// True when the widget is placed below its source lines instead of
    /// replacing them — display math while its source is revealed.
    pub(super) below: bool,
    /// Always false for what is no callout.
    pub(super) collapsed: bool,
    /// See `BlockMarker::held`.
    pub(super) held: bool,
    /// A formula with an open row, or a box that has one.
    pub(super) is_open: bool,
    pub(super) height_estimate: u32,
    pub(super) indent_columns: u32,
}

impl BlockInputs {
    /// Whether the widget made from the one is the widget of the other.
    pub(super) fn is_same_widget(&self, other: &Self, snapshot: &MultiBufferSnapshot) -> bool {
        // Taken apart by name, so that nobody adds an input and forgets it here.
        let Self {
            kind,
            source,
            drawn_math,
            is_covered,
            embed,
            image_file,
            picture_folder,
            place,
            below,
            collapsed,
            held,
            // The open row is drawn over a widget that stays.
            is_open: _,
            height_estimate,
            indent_columns,
        } = self;
        let is_same_embed = match (embed.as_deref(), other.embed.as_deref()) {
            // The body of the card follows the note by itself.
            (Some(EmbedState::OwnSection { .. }), Some(EmbedState::OwnSection { .. })) => true,
            (embed, other) => embed == other,
        };
        let is_same_place = match (place, &other.place) {
            (Some(place), Some(other)) => place.is_same(other, snapshot),
            (None, None) => true,
            _ => false,
        };
        *source == other.source
            && *drawn_math == other.drawn_math
            && *is_covered == other.is_covered
            && is_same_embed
            && *image_file == other.image_file
            && *picture_folder == other.picture_folder
            && is_same_place
            && *below == other.below
            && *collapsed == other.collapsed
            && *held == other.held
            && *height_estimate == other.height_estimate
            && *indent_columns == other.indent_columns
            && *kind == other.kind
    }
}

/// A widget on the page.
pub(super) struct AppliedBlock {
    pub(super) inputs: BlockInputs,
    /// Reused blocks skip construction, but still need their render results.
    pub(super) math_keys: Vec<MathKey>,
    pub(super) range: Range<Anchor>,
    pub(super) block_id: CustomBlockId,
    /// To put it back as it was. See [`before_edit::put_widgets_back`].
    pub(super) properties: BlockProperties<Anchor>,
    /// Of a callout, as it was drawn last.
    pub(super) title: RefCell<DrawnTitle>,
}

impl Deref for AppliedBlock {
    type Target = BlockInputs;

    fn deref(&self) -> &BlockInputs {
        &self.inputs
    }
}

pub(super) fn apply_decorations(editor: &mut Editor, cx: &mut Context<Editor>) {
    before_edit::put_widgets_back(editor, cx);
    open_row::refresh(editor, cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let markers = addon.markers.clone();
    #[cfg(test)]
    {
        addon.decoration_passes += 1;
    }
    let image_cache = addon.image_cache.clone();
    let drawing_cache = addon.drawing_cache.clone();
    let pdf_pages = addon.pdf_pages.clone();
    let diagrams = addon.diagrams.clone();
    let places = addon.places.clone();
    let mut image_files = std::mem::take(&mut addon.image_files);
    let mut missing_links = std::mem::take(&mut addon.missing_links);
    let callout_collapse = addon.callout_collapse.clone();
    let applied_blocks = std::mem::take(&mut addon.applied_blocks);
    let mut markdown_blocks = std::mem::take(&mut addon.markdown_blocks);
    let callout_bodies = std::mem::take(&mut addon.callout_bodies);
    let table_cells = std::mem::take(&mut addon.table_cells);
    let body_cache = addon.body_cache.clone();
    let sheet = addon.sheet.clone();

    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(markers) = markers else {
        clear_decorations(editor, applied_blocks, cx);
        crate::cells::page_drawn(editor, cx);
        return;
    };

    let markdown_ranges = markers
        .blocks
        .iter()
        .filter_map(|marker| {
            matches!(marker.kind, BlockRenderKind::Markdown).then(|| {
                (
                    marker.range.start.to_offset(&snapshot).0,
                    marker.range.end.to_offset(&snapshot).0,
                )
            })
        })
        .collect::<HashSet<_>>();
    // Until the end of the pass: a block that only went elsewhere takes over its diagram.
    let _gone = markdown_blocks
        .extract_if(|range, _| !markdown_ranges.contains(range))
        .collect::<Vec<_>>();

    let callout_starts = markers
        .blocks
        .iter()
        .filter(|marker| {
            matches!(
                marker.kind,
                BlockRenderKind::Callout { .. }
                    | BlockRenderKind::Quote
                    | BlockRenderKind::Embed { .. }
            )
        })
        .map(|marker| marker.range.start.to_offset(&snapshot))
        .collect::<HashSet<_>>();
    let mut callout_bodies = callout_bodies
        .into_iter()
        .map(|body| {
            let start = body.state.lock().parent.range.start.to_offset(&snapshot);
            (start, body)
        })
        .filter(|(start, _)| callout_starts.contains(start))
        .collect::<HashMap<_, _>>();

    // The cells of a table that is still there, drawn again or not.
    let table_starts = markers
        .blocks
        .iter()
        .filter(|marker| matches!(marker.kind, BlockRenderKind::Table(_)))
        .map(|marker| marker.range.start.to_offset(&snapshot))
        .collect::<HashSet<_>>();
    let mut table_cells = table_cells
        .into_iter()
        .map(|(start, cells)| (start.to_offset(&snapshot), cells))
        .filter(|(start, _)| table_starts.contains(start))
        .collect::<HashMap<_, _>>();

    // Session restore can resurrect concealments saved as folds by older
    // builds as plain `⋯` folds this addon does not own; heal them whenever
    // decorations refresh.
    remove_stale_restored_folds(editor, cx);

    let reveals_source = still_page::reveals_source(editor);
    // An editor standing in for a rendered document flows a paragraph the
    // way a renderer does, so a hard-wrapped one fills the width instead of
    // keeping its source's short lines. Nothing in the buffer changes, and
    // the lines come back the moment the editor is focused for editing. The
    // body of a callout, a quote or an embed is part of a page, and keeps its
    // lines as the paragraphs beside it do.
    let joins_lines = !reveals_source
        && editor
            .addon::<LivePreviewAddon>()
            .is_some_and(|addon| addon.callout.is_none());
    let selection_rows = if still_page::selections_open_source(editor) {
        selection_row_ranges(editor, &snapshot)
    } else {
        Vec::new()
    };
    let source_revealed = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.source_revealed.clone())
        .filter(|revealed| {
            let start = revealed.start.to_point(&snapshot).row;
            let end = revealed.end.to_point(&snapshot).row;
            rows_intersect(&selection_rows, start, end)
        });
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.source_revealed = source_revealed.clone();
    }
    let reveal = reveal_signature(editor, &markers, &snapshot);
    let base_directory = buffer_base_directory(editor, cx);
    let project = editor.project().cloned();
    let ancestors = embed_ancestors(editor, cx);
    let parent_source_note = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
        .and_then(|parent| parent.source_note.clone());
    let is_body = editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.callout.is_some());
    let ancestor_sections = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
        .map(|parent| parent.embed_sections.clone())
        .unwrap_or_default();
    let look = Look::of(editor);
    let is_reading = look.is_reading();
    let in_callout = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
        .is_some_and(CalloutParent::is_callout);

    // --- Inline concealments ---

    let weak_editor = cx.weak_entity();
    reading::book::update(editor, &markers, cx);
    let empty_book = reading::book::Book::default();
    let off_page = page_layer::OffPage::new(editor, &snapshot);
    let page_plan = is_reading.then(|| {
        let book = editor
            .addon::<LivePreviewAddon>()
            .map_or(&empty_book, |addon| &addon.reading.book);
        reading::page::Plan::new(
            &markers,
            book,
            sheet.as_ref(),
            &off_page,
            is_body,
            joins_lines,
            &snapshot,
            cx,
        )
    });
    let mut concealments = Vec::new();
    let mut inline_math = Vec::new();
    if let Some(page_plan) = &page_plan {
        page_plan.conceal(&mut concealments, &weak_editor, cx);
    } else {
        list_hang::conceal(&markers, &snapshot, &mut concealments);
    }
    let highlight_ranges: Vec<Range<usize>> = markers
        .highlights
        .iter()
        .map(|range| range.start.to_offset(&snapshot).0..range.end.to_offset(&snapshot).0)
        .collect();
    let done_ranges = if is_reading {
        reading::page::done_tasks(&markers, &snapshot)
    } else {
        Vec::new()
    };
    missing_links.begin_pass(base_directory.clone());
    for (index, marker) in markers.inline.iter().enumerate() {
        let start = marker.range.start.to_point(&snapshot);
        let end = marker.range.end.to_point(&snapshot);
        if start >= end {
            continue;
        }
        if reveal.reveals_inline(index) {
            concealments.extend(line_break::shown(marker, look));
            inline_math.extend(math_rows::InlineMath::shown_as_source(marker));
            continue;
        }
        // The plan of the page draws these.
        if is_reading
            && matches!(
                marker.kind,
                InlineKind::Bullet | InlineKind::Checkbox { .. }
            )
        {
            continue;
        }
        if let InlineKind::Math { source, style } = &marker.kind {
            let key = MathKey {
                source: source.clone(),
                style: *style,
            };
            inline_math.push(math_rows::InlineMath {
                range: marker.range.clone(),
                key,
                shows_source: false,
            });
        }
        if !is_reading
            && matches!(
                marker.kind,
                InlineKind::Hide {
                    reading_only: true,
                    ..
                }
            )
        {
            continue;
        }
        // Where a footnote starts, the file shows as it is while it is written.
        if !is_reading
            && matches!(
                marker.kind,
                InlineKind::Footnote {
                    is_definition: true,
                    ..
                }
            )
        {
            continue;
        }
        let is_marked = matches!(marker.kind, InlineKind::Math { .. }) && {
            let offset = marker.range.start.to_offset(&snapshot).0;
            highlight_ranges
                .iter()
                .any(|range| range.start <= offset && offset < range.end)
        };
        let is_struck = done_ranges.iter().any(|done| {
            done.start.cmp(&marker.range.start, &snapshot).is_le()
                && marker.range.end.cmp(&done.end, &snapshot).is_le()
        });
        let is_missing = matches!(&marker.kind, InlineKind::Link { destination, .. }
            if missing_links.is_missing(destination, project.as_ref(), &weak_editor, cx));
        let mut content_key = marker_content_key(&marker.kind);
        if is_missing {
            content_key ^= 0x2545_f491_4f6c_dd1d;
        }
        if is_marked {
            content_key ^= 0x9e37_79b9_7f4a_7c15;
        }
        if is_struck {
            content_key ^= 0x51ed_270b_0a1f_39c1;
        }
        concealments.push(Concealment {
            range: marker.range.clone(),
            placeholder: fold_placeholder(
                marker,
                look,
                is_marked,
                is_struck,
                is_missing,
                weak_editor.clone(),
            ),
            content_key: look.content_key(content_key),
        });
    }
    for (index, block) in markers.blocks.iter().enumerate() {
        let BlockRenderKind::Heading { level } = block.kind else {
            continue;
        };
        let start = block.range.start.to_offset(&snapshot).0;
        let end = block.range.end.to_offset(&snapshot).0;
        let source: String = snapshot
            .text_for_range(MultiBufferOffset(start)..MultiBufferOffset(end))
            .collect();
        let (_, content_start) = atx_heading_marker_offsets(&source, level);
        if content_start == 0 {
            continue;
        }
        if reveal.reveals_block(index) {
            continue;
        }
        let marker_range = snapshot.anchor_before(MultiBufferOffset(start))
            ..snapshot.anchor_after(MultiBufferOffset(start + content_start));
        let marker = InlineMarker {
            range: marker_range,
            kind: InlineKind::Hide {
                reading_only: false,
                reveal_span: block.range.clone(),
            },
        };
        concealments.push(Concealment {
            range: marker.range.clone(),
            placeholder: fold_placeholder(&marker, look, false, false, false, weak_editor.clone()),
            content_key: 0,
        });
    }
    let mut joined_rows = HashMap::default();
    if joins_lines {
        let mut taken: Vec<Range<usize>> = concealments
            .iter()
            .map(|concealment| {
                concealment.range.start.to_offset(&snapshot).0
                    ..concealment.range.end.to_offset(&snapshot).0
            })
            .collect();
        taken.sort_by_key(|range| range.start);
        // A paragraph can hold lines a widget stands in for (display math
        // written without blank lines around it, an image on its own line),
        // and those keep their rows.
        let block_rows: Vec<Range<u32>> = markers
            .blocks
            .iter()
            .map(|block| {
                block.range.start.to_point(&snapshot).row..block.range.end.to_point(&snapshot).row
            })
            .collect();
        for soft_break in &markers.soft_breaks {
            let start = soft_break.start.to_offset(&snapshot).0;
            let end = soft_break.end.to_offset(&snapshot).0;
            let index = taken.partition_point(|range| range.end <= start);
            if start >= end || taken.get(index).is_some_and(|range| range.start < end) {
                continue;
            }
            let start_row = soft_break.start.to_point(&snapshot).row;
            let end_row = soft_break.end.to_point(&snapshot).row;
            if rows_intersect(&block_rows, start_row, end_row) {
                continue;
            }
            joined_rows.insert(start_row, end_row);
            concealments.push(Concealment {
                range: soft_break.clone(),
                placeholder: soft_break_placeholder(look),
                content_key: look.content_key(SOFT_BREAK_CONTENT_KEY),
            });
        }
    }
    if page_plan.is_none() {
        list_hang::conceal_continuations(
            &markers,
            &reveal,
            &joined_rows,
            &snapshot,
            cx,
            &mut concealments,
        );
    }
    let is_plain_quote = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
        .is_some_and(|parent| matches!(parent.mapping, BodyMapping::PlainQuote { .. }));
    let mut quote_gap_ranges = Vec::new();
    let mut quote_gap_spacing = 0.0f32;
    if is_plain_quote && !reveals_source && !is_reading {
        quote_gap_spacing = MarkdownLivePreviewSettings::get_global(cx)
            .block_quote_paragraph_spacing
            .unwrap_or(8.0);
        let max_row = snapshot.max_point().row;
        let block_rows: Vec<Range<u32>> = markers
            .blocks
            .iter()
            .map(|block| {
                block.range.start.to_point(&snapshot).row..block.range.end.to_point(&snapshot).row
            })
            .collect();
        let mut row = 0u32;
        while row <= max_row {
            let line_len = snapshot.line_len(MultiBufferRow(row));
            let line: String = snapshot
                .text_for_range(Point::new(row, 0)..Point::new(row, line_len))
                .collect();
            if !line.trim().is_empty() {
                row += 1;
                continue;
            }
            let run_start = row;
            while row <= max_row {
                let len = snapshot.line_len(MultiBufferRow(row));
                let text: String = snapshot
                    .text_for_range(Point::new(row, 0)..Point::new(row, len))
                    .collect();
                if !text.trim().is_empty() {
                    break;
                }
                row += 1;
            }
            let run_end = row;
            if run_start == 0 || run_end > max_row {
                continue;
            }
            if rows_intersect(&block_rows, run_start, run_end - 1) {
                continue;
            }
            // Never fold a blank line into the first row of a block widget.
            let next_is_block = rows_intersect(&block_rows, run_end, run_end);
            let hide_start = if quote_gap_spacing <= 0.0 && !next_is_block {
                run_start
            } else {
                if quote_gap_spacing > 0.0 {
                    quote_gap_ranges.push(
                        snapshot.anchor_before(Point::new(run_start, 0))
                            ..snapshot.anchor_after(Point::new(run_start, 0)),
                    );
                }
                run_start + 1
            };
            let hide_end = if next_is_block {
                run_end.saturating_sub(1)
            } else {
                run_end
            };
            if hide_start < hide_end {
                concealments.push(Concealment {
                    range: snapshot.anchor_before(Point::new(hide_start, 0))
                        ..snapshot.anchor_after(Point::new(hide_end, 0)),
                    placeholder: hidden_placeholder(),
                    content_key: 0,
                });
            }
        }
    }
    if let Some(sheet) = &sheet {
        sheet.cover(&mut concealments, &mut inline_math, &snapshot);
    }
    off_page.conceal(&markers, &mut concealments, &mut inline_math, &snapshot);
    editor.set_concealments(TypeId::of::<LivePreviewFoldTag>(), concealments.clone(), cx);
    if !quote_gap_ranges.is_empty() {
        let theme_settings = theme_settings::ThemeSettings::get_global(cx);
        let base_line_height = (theme_settings.buffer_font_size(cx)
            * theme_settings.buffer_line_height.value())
        .round()
        .max(gpui::px(1.));
        editor.style_lines(
            HighlightKey::MarkdownLivePreview(QUOTE_PARAGRAPH_GAP),
            quote_gap_ranges,
            editor::display_map::LineStyle {
                font_scale: 1.0,
                line_height: quote_gap_spacing / f32::from(base_line_height),
            },
            cx,
        );
    } else if is_plain_quote {
        editor.clear_highlights(HighlightKey::MarkdownLivePreview(QUOTE_PARAGRAPH_GAP), cx);
    }
    // --- Block widgets ---

    image_files.begin_pass(base_directory.clone());
    let hidden = markers.hidden_offsets(&snapshot);
    let mut desired_blocks: HashMap<(usize, usize), (&BlockMarker, BlockInputs)> =
        HashMap::default();
    let picture_places = line_pictures::places(&markers.pictures, &joined_rows, &snapshot);
    let pictures = markers
        .pictures
        .iter()
        .zip(picture_places)
        .map(|(marker, place)| (marker, Some(place), false, false));
    let blocks = markers.blocks.iter().enumerate().map(|(index, marker)| {
        let is_open = reveal.open_block() == Some(index);
        (marker, None, reveal.reveals_block(index), is_open)
    });
    for (marker, place, is_revealed, is_open) in blocks.chain(pictures) {
        if matches!(marker.kind, BlockRenderKind::Heading { .. })
            || sheet
                .as_ref()
                .is_some_and(|sheet| sheet.covers_block(&marker.range, &snapshot))
        {
            continue;
        }
        let start = marker.range.start.to_point(&snapshot);
        let end = marker.range.end.to_point(&snapshot);
        if start > end {
            continue;
        }
        let mut below = place.is_some();
        if marker.held && !is_revealed {
            continue;
        }
        if is_revealed && !is_open {
            // Those that stay drawn reveal source only through their explicit controls.
            let explicitly_revealed = source_revealed.as_ref().is_some_and(|revealed| {
                let revealed_start = revealed.start.to_point(&snapshot).row;
                let revealed_end = revealed.end.to_point(&snapshot).row;
                revealed_start <= end.row && start.row <= revealed_end
            });
            if matches!(
                marker.kind,
                BlockRenderKind::Math { .. }
                    | BlockRenderKind::PdfPage { .. }
                    | BlockRenderKind::SliderPage(_)
            ) {
                // Editing display math keeps the rendering on screen: the
                // widget moves below the revealed source and live-updates
                // as the formula is typed, following Obsidian. A PDF page and
                // a diagram do too: collapsing one would move a screenful of
                // text.
                below = true;
            } else if !marker.kind.stays_drawn_when_selected()
                || explicitly_revealed
                || matches!(marker.kind, BlockRenderKind::Image { .. })
            {
                continue;
            }
        }
        let start_offset = marker.range.start.to_offset(&snapshot);
        let end_offset = marker.range.end.to_offset(&snapshot);
        let mut source: String = snapshot.text_for_range(start_offset..end_offset).collect();
        // A callout can hold a question together with its answer.
        source = off_page.remove_from(source, start_offset.0);
        if source.trim().is_empty() {
            continue;
        }
        if !hidden.is_empty()
            && matches!(
                marker.kind,
                BlockRenderKind::Markdown | BlockRenderKind::Image { .. }
            )
        {
            source = comments::without_ranges(&source, start_offset.0, &hidden).into_owned();
        }
        // The widget renders its slice as a document of its own, where a
        // list item's indentation reads differently: four columns turn a
        // nested fenced code block into an indented one, fences and all.
        // The widget is already drawn at the block's indent, so drop it.
        if matches!(marker.kind, BlockRenderKind::Markdown) {
            source = dedent_block_source(&source, marker.indent_columns);
        }
        // Reference links/images inside a widget resolve against the whole
        // document's definitions, which live outside the widget's slice.
        if matches!(
            marker.kind,
            BlockRenderKind::Markdown | BlockRenderKind::Image { .. }
        ) && !markers.definitions.is_empty()
        {
            source.push_str("\n\n");
            source.push_str(&markers.definitions);
        }
        // The reuse check below compares sources, so the rendered entries
        // ride along: a newly cited work or a style change re-renders.
        if let BlockRenderKind::References { items, note } = &marker.kind {
            for (_, text) in items {
                source.push('\n');
                source.push_str(text);
            }
            if let Some(note) = note {
                source.push('\n');
                source.push_str(&note.text);
                source.push('\n');
                source.push_str(&note.url);
            }
        }
        let covered_math = sheet
            .as_ref()
            .and_then(|sheet| sheet.covered_math(marker, &snapshot, cx));
        let is_covered = covered_math.is_some();
        let drawn_math = covered_math.or_else(|| {
            let book = &editor.addon::<LivePreviewAddon>()?.reading.book;
            let drawn = book.drawn(&marker.range.start, &snapshot)?;
            Some(drawn.source.clone())
        });
        let embed = match &marker.kind {
            BlockRenderKind::Embed { target, section } if target.is_empty() => {
                Some(sections::own_section_state(
                    section
                        .as_ref()
                        .and_then(|section| markers.own_sections.get(section)),
                    (!is_body).then_some(start_offset.0),
                    &ancestors,
                    &ancestor_sections,
                ))
            }
            BlockRenderKind::Embed { target, section } => {
                let state = embed_state(
                    EmbedKey {
                        source_directory: base_directory.clone(),
                        target: target.clone(),
                        section: section.clone(),
                    },
                    project.clone(),
                    weak_editor.clone(),
                    cx,
                );
                let state = match state {
                    EmbedState::Ready { absolute, .. }
                        if ancestors.contains(&absolute) || ancestors.len() >= MAX_EMBED_DEPTH =>
                    {
                        EmbedState::Recursive {
                            absolute: Some(absolute),
                        }
                    }
                    other => other,
                };
                Some(state)
            }
            _ => None,
        };
        let embed = match embed {
            Some(EmbedState::Ready { absolute, .. })
                if other_views::path_is_covered(&absolute, project.as_ref(), cx) =>
            {
                Some(EmbedState::Covered {
                    absolute: Some(absolute),
                })
            }
            Some(EmbedState::OwnSection { .. }) if note_is_covered(editor, cx) => {
                Some(EmbedState::Covered { absolute: None })
            }
            state => state,
        };
        let image_file = match &marker.kind {
            BlockRenderKind::Image { destination, .. } => {
                image_destination(destination.as_deref(), &source).and_then(|destination| {
                    image_files.find(&destination, project.as_ref(), weak_editor.clone(), cx)
                })
            }
            BlockRenderKind::PdfPage { target, .. } => {
                image_files.find(target, project.as_ref(), weak_editor.clone(), cx)
            }
            BlockRenderKind::SliderPage(line) => {
                line.find_file(&mut image_files, project.as_ref(), weak_editor.clone(), cx)
            }
            _ => None,
        };
        let picture_folder = match &marker.kind {
            BlockRenderKind::Table(_) | BlockRenderKind::Markdown => base_directory.clone(),
            _ => None,
        };
        // What the reader last asked for wins over what the `+`/`-` in the
        // syntax asked for.
        let collapsed = match &marker.kind {
            BlockRenderKind::Callout { collapse, .. } => callout_collapse
                .iter()
                .find(|(range, _)| range.start.to_offset(&snapshot) == start_offset)
                .map_or(collapse.unwrap_or(false), |(_, collapsed)| *collapsed),
            _ => false,
        };
        desired_blocks.insert(
            (start_offset.0, end_offset.0),
            (
                marker,
                BlockInputs {
                    kind: marker.kind.clone(),
                    source,
                    drawn_math,
                    is_covered,
                    embed: embed.map(Box::new),
                    image_file,
                    picture_folder,
                    place,
                    below,
                    collapsed,
                    held: marker.held,
                    is_open,
                    height_estimate: marker.height_estimate,
                    indent_columns: marker.indent_columns,
                },
            ),
        );
    }
    let mut block_autoscroll = None;

    let mounted_block_ids = applied_blocks
        .iter()
        .filter_map(|block| {
            editor
                .row_for_block(block.block_id, cx)
                .is_some()
                .then_some(block.block_id)
        })
        .collect::<HashSet<_>>();
    let mut new_applied_blocks = Vec::new();
    let mut block_ids_to_remove = HashSet::default();
    // What a table that is drawn again was on the page, for the new one to
    // start at, so that nothing below it moves for a frame.
    let mut removed_tables = HashMap::default();
    let mut display_snapshot = None;
    for mut applied in applied_blocks {
        let start = applied.range.start.to_offset(&snapshot).0;
        let end = applied.range.end.to_offset(&snapshot).0;
        let key = (start, end);
        // A widget that was made for a sheet shows the first rows alone, and cannot stay once
        // the sheet is gone, open row or not.
        let shows_covered_rows = matches!(
            &applied.kind,
            BlockRenderKind::Math { source }
                if applied.math_keys.iter().any(|key| key.source.as_ref() != source.as_str())
        );
        let is_open = desired_blocks.get(&key).is_some_and(|(_, desired)| {
            desired.is_open
                && !shows_covered_rows
                && !applied.below
                && matches!(
                    applied.kind,
                    BlockRenderKind::Math { .. }
                        | BlockRenderKind::Callout { .. }
                        | BlockRenderKind::Quote
                )
        });
        let keep = mounted_block_ids.contains(&applied.block_id)
            && desired_blocks
                .get(&key)
                .is_some_and(|(_, desired)| is_open || desired.is_same_widget(&applied, &snapshot));
        if keep {
            if let Some((_, desired)) = desired_blocks.remove(&key) {
                applied.inputs.embed = desired.embed;
                applied.inputs.is_open = desired.is_open;
            }
            new_applied_blocks.push(applied);
            continue;
        }

        if let BlockRenderKind::Table(structure) = &applied.kind {
            let display_snapshot =
                display_snapshot.get_or_insert_with(|| editor.display_snapshot(cx));
            let measured = display_snapshot
                .block_for_id(BlockId::Custom(applied.block_id))
                .map(|block| block.height())
                .filter(|height| *height > 0);
            if let Some(measured) = measured {
                removed_tables.insert(
                    start,
                    RemovedTable {
                        rows: structure.rows.len(),
                        measured,
                        estimate: applied.height_estimate,
                    },
                );
            }
        }
        block_ids_to_remove.insert(applied.block_id);
    }

    let definitions = SharedString::from(markers.definitions.clone());
    let quarto = is_quarto_editor(editor, cx);
    let mut blocks_to_insert = Vec::new();
    let mut pending_applied = Vec::new();
    // The language registry lets rendered code blocks (and code spans in
    // tables/quotes) get syntax highlighting.
    let singleton = editor.buffer().read(cx).as_singleton();
    let language_registry = singleton
        .as_ref()
        .and_then(|buffer| buffer.read(cx).language_registry());
    let language = singleton.and_then(|buffer| buffer.read(cx).language().cloned());
    for (marker, inputs) in desired_blocks.into_values() {
        let BlockInputs {
            source,
            drawn_math,
            image_file,
            picture_folder,
            place,
            ..
        } = &inputs;
        let embed = inputs.embed.as_deref();
        let (below, collapsed) = (inputs.below, inputs.collapsed);
        let height = match &marker.kind {
            BlockRenderKind::Callout { syntax, .. } => {
                callout_height_estimate(source, *syntax, collapsed).min(marker.height_estimate)
            }
            BlockRenderKind::Quote => {
                quote_height_estimate(source, marker.indent_columns).min(marker.height_estimate)
            }
            BlockRenderKind::Embed { .. } => match embed {
                Some(EmbedState::Ready { body, absolute, .. }) => {
                    TITLED_BLOCK_ROWS + body_height_estimate(body, is_quarto_path(absolute))
                }
                Some(EmbedState::OwnSection { body }) => {
                    TITLED_BLOCK_ROWS + body_height_estimate(body, quarto)
                }
                _ => TITLED_BLOCK_ROWS,
            },
            // A line of text. Shrinking a picture's worth of rows for each of
            // many missing images would outlast the editor's layout passes.
            BlockRenderKind::Image { .. }
                if matches!(
                    image_file,
                    Some(note_files::Lookup::Missing | note_files::Lookup::Searching)
                ) =>
            {
                1
            }
            BlockRenderKind::PdfPage { .. } => {
                let page = pdf_page::PageBlock::new(
                    &marker.kind,
                    image_file.as_ref(),
                    marker.indent_columns,
                );
                pdf_pages.read(cx).rows(&weak_editor, page.as_ref())
            }
            BlockRenderKind::SliderPage(_) => {
                let page = frames_page::PageBlock::new(
                    &marker.kind,
                    image_file.as_ref(),
                    below,
                    marker.indent_columns,
                );
                diagrams.update(cx, |diagrams, cx| {
                    diagrams.rows(&weak_editor, page.as_ref(), cx)
                })
            }
            BlockRenderKind::Table(structure) => {
                let start = marker.range.start.to_offset(&snapshot).0;
                match removed_tables.get(&start) {
                    Some(old) if old.rows == structure.rows.len() => old.measured,
                    // Rows came or went, which the estimate knows the size of.
                    Some(old) => {
                        (old.measured + marker.height_estimate).saturating_sub(old.estimate)
                    }
                    None => marker.height_estimate,
                }
            }
            _ => marker.height_estimate,
        };
        let mut block_math = Vec::new();
        let note_text_for = |source: &str| {
            if sections::embeds_own_section(source) {
                markers.note_text.clone()
            } else {
                SharedString::default()
            }
        };
        let mut body_editor = |source: SharedString, parent: CalloutParent| {
            let start = parent.range.start.to_offset(&snapshot);
            let body = callout_bodies
                .get(&start)
                .filter(|body| {
                    let state = body.state.lock();
                    state.source == source
                        && state.parent.mapping == parent.mapping
                        && state.parent.source_note == parent.source_note
                        && state.parent.note_text == parent.note_text
                        && state.parent.starts_in_comment == parent.starts_in_comment
                })
                .cloned()
                .unwrap_or_else(|| {
                    Arc::new(CalloutBody {
                        state: parking_lot::Mutex::new(CalloutBodyState {
                            source,
                            parent,
                            editor: None,
                        }),
                    })
                });
            callout_bodies.insert(start, body.clone());
            CalloutBodyEditor {
                body,
                cache: body_cache.clone(),
                language: language.clone(),
                language_registry: language_registry.clone(),
                project: project.clone(),
                image_cache: image_cache.clone(),
                drawing_cache: drawing_cache.clone(),
                pdf_pages: pdf_pages.clone(),
                diagrams: diagrams.clone(),
                places: places.clone(),
            }
        };
        let render = match &marker.kind {
            BlockRenderKind::Heading { .. } => {
                debug_assert!(false, "headings use native line typography");
                continue;
            }
            BlockRenderKind::Markdown => {
                let key = (
                    marker.range.start.to_offset(&snapshot).0,
                    marker.range.end.to_offset(&snapshot).0,
                );
                if !markdown_blocks
                    .get(&key)
                    .is_some_and(|(cached_source, _, _)| cached_source == source)
                {
                    let markdown = frame_wait::wait(cx, |time, cx| {
                        cx.new(|cx| {
                            Markdown::new_with_options(
                                SharedString::from(source.clone()),
                                language_registry.clone(),
                                None,
                                markdown::MarkdownOptions {
                                    parse_html: true,
                                    render_mermaid_diagrams: true,
                                    first_parse_timeout: Some(time),
                                    ..Default::default()
                                },
                                cx,
                            )
                        })
                    });
                    let subscription = cx.observe(&markdown, |editor, _, cx| {
                        apply_decorations(editor, cx);
                    });
                    markdown_blocks.insert(key, (source.clone(), markdown, subscription));
                }
                let Some((_, markdown, _)) = markdown_blocks.get(&key) else {
                    continue;
                };
                // A fresh Markdown entity is empty until its background parse
                // finishes. Keep source visible rather than collapsing the block
                // for a frame, and retain parsed content while editing its source.
                if markdown.read(cx).is_parsing() {
                    continue;
                }
                let markdown = markdown.clone();
                render_markdown_block(
                    markdown,
                    weak_editor.clone(),
                    marker.range.clone(),
                    picture_folder.clone(),
                    marker.indent_columns,
                    image_cache.clone(),
                    drawing_cache.clone(),
                    diagram_tab::mermaid_diagram_source(source),
                )
            }
            BlockRenderKind::Quote => {
                let (first_row_offset, body_source) =
                    plain_quote_body(source, marker.indent_columns);
                // It would be drawn inside itself without end.
                if body_source.len() >= source.len() {
                    continue;
                }
                let mapping = BodyMapping::PlainQuote {
                    first_row_offset,
                    indent_columns: marker.indent_columns,
                };
                let body = (!body_source.trim().is_empty()).then(|| {
                    let note_text = note_text_for(&body_source);
                    body_editor(
                        body_source.into(),
                        CalloutParent {
                            editor: weak_editor.clone(),
                            range: marker.range.clone(),
                            base_directory: base_directory.clone(),
                            definitions: definitions.clone(),
                            mapping,
                            source_note: parent_source_note.clone(),
                            embed_ancestors: ancestors.clone(),
                            embed_sections: ancestor_sections.clone(),
                            note_text,
                            quarto,
                            starts_in_comment: false,
                            reading: is_reading,
                            kind: None,
                        },
                    )
                });
                render_quote_block(
                    body,
                    weak_editor.clone(),
                    marker.range.clone(),
                    marker.indent_columns,
                )
            }
            BlockRenderKind::Table(structure) => {
                let table_start = marker.range.start.to_offset(&snapshot);
                let mut kept_cells = table_cells.remove(&table_start).unwrap_or_default();
                let mut used_cells = TableCells::default();
                // A cell keeps its Markdown through an edit: a new one is empty
                // until it is parsed, which would show the cell blank for a
                // frame. Reset to other text, the old parse stays in view
                // until the new one is ready.
                let mut cell_markdown =
                    |text: &str, key: (Option<usize>, usize, usize), cx: &mut Context<Editor>| {
                        let markdown = match kept_cells.remove(&key) {
                            Some(markdown) => {
                                markdown.update(cx, |markdown, cx| {
                                    markdown.reset(SharedString::from(text.to_string()), cx)
                                });
                                markdown
                            }
                            None => frame_wait::wait(cx, |time, cx| {
                                cx.new(|cx| {
                                    // A pipe table row cannot contain a newline, so `<br>`
                                    // is the only way to break a line inside a cell; that
                                    // needs the HTML parser other blocks already enable.
                                    Markdown::new_with_options(
                                        SharedString::from(text.to_string()),
                                        language_registry.clone(),
                                        None,
                                        markdown::MarkdownOptions {
                                            parse_html: true,
                                            first_parse_timeout: Some(time),
                                            ..Default::default()
                                        },
                                        cx,
                                    )
                                })
                            }),
                        };
                        used_cells.insert(key, markdown.clone());
                        markdown
                    };
                let mut cell_pieces =
                    |range: &Range<Anchor>,
                     row: Option<usize>,
                     column: usize,
                     cx: &mut Context<Editor>| {
                        let start = range.start.to_offset(&snapshot);
                        let end = range.end.to_offset(&snapshot);
                        let text: String = snapshot.text_for_range(start..end).collect();
                        let text = text.replace(r"\|", "|");
                        let text = comments::without_comments(text.trim());
                        let text = wikilink_link_text(text.trim());
                        let text = cell_text::marks_as_html(&text);
                        split_cell_math(&text)
                            .into_iter()
                            .enumerate()
                            .map(|(index, piece)| match piece {
                                CellSegment::Text {
                                    text,
                                    space_before,
                                    space_after,
                                } => CellPiece::Text {
                                    is_only_signs: cell_text::is_only_signs(&text),
                                    markdown: cell_markdown(
                                        &cell_text::as_cell_text(&text),
                                        (row, column, index),
                                        cx,
                                    ),
                                    space_before,
                                    space_after,
                                },
                                CellSegment::Break => CellPiece::Break,
                                CellSegment::Math {
                                    source,
                                    link,
                                    marked,
                                } => {
                                    let key = MathKey {
                                        source: SharedString::from(source.to_string()),
                                        style: MathStyle::Inline,
                                    };
                                    block_math.push(key.clone());
                                    CellPiece::Math { key, link, marked }
                                }
                            })
                            .collect::<Vec<_>>()
                    };
                let header_markdown: Vec<Vec<CellPiece>> = structure
                    .header
                    .iter()
                    .enumerate()
                    .map(|(column, range)| cell_pieces(range, None, column, cx))
                    .collect();
                let rows_markdown: Vec<Vec<Vec<CellPiece>>> = structure
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(row, cells)| {
                        cells
                            .iter()
                            .enumerate()
                            .map(|(column, range)| cell_pieces(range, Some(row), column, cx))
                            .collect()
                    })
                    .collect();
                table_cells.insert(table_start, used_cells);
                render_table_block(
                    structure.clone(),
                    header_markdown,
                    rows_markdown,
                    weak_editor.clone(),
                    marker.range.clone(),
                    marker.indent_columns,
                    picture_folder.clone(),
                    image_cache.clone(),
                    drawing_cache.clone(),
                )
            }
            BlockRenderKind::Svg => render_image_block(
                cx.new(|cx| Markdown::new(SharedString::default(), None, None, cx)),
                weak_editor.clone(),
                marker.range.clone(),
                None,
                marker.indent_columns,
                None,
                Some("Drawing".to_string()),
                "A drawing that cannot be read".into(),
                Some(svg_block::written_drawing(source)),
                false,
                place.is_none(),
                image_cache.clone(),
                drawing_cache.clone(),
            ),
            BlockRenderKind::Image {
                wish,
                destination,
                alt,
            } => {
                let markdown = cx.new(|cx| {
                    Markdown::new_with_options(
                        SharedString::from(source.clone()),
                        language_registry.clone(),
                        None,
                        markdown::MarkdownOptions {
                            parse_html: true,
                            render_mermaid_diagrams: true,
                            ..Default::default()
                        },
                        cx,
                    )
                });
                let render = render_image_block(
                    markdown,
                    weak_editor.clone(),
                    marker.range.clone(),
                    image_file.clone(),
                    marker.indent_columns,
                    wish.width,
                    image_destination(destination.as_deref(), source).map(Cow::into_owned),
                    SharedString::from(alt.clone()),
                    None,
                    // Its line is moved with it.
                    place.is_none(),
                    place.is_none(),
                    image_cache.clone(),
                    drawing_cache.clone(),
                );
                frames_page::look_beside_picture(
                    render,
                    image_file.as_ref(),
                    &diagrams,
                    weak_editor.clone(),
                )
            }
            BlockRenderKind::PdfPage { target, .. } => pdf_page::render_page_block(
                pdf_pages.clone(),
                pdf_page::PageBlock::new(&marker.kind, image_file.as_ref(), marker.indent_columns),
                SharedString::from(target.clone()),
                *image_file == Some(note_files::Lookup::Missing),
                weak_editor.clone(),
                marker.range.clone(),
                marker.indent_columns,
            ),
            BlockRenderKind::SliderPage(line) => frames_page::render_page_block(
                diagrams.clone(),
                line,
                frames_page::PageBlock::new(
                    &marker.kind,
                    image_file.as_ref(),
                    below,
                    marker.indent_columns,
                ),
                *image_file == Some(note_files::Lookup::Missing),
                weak_editor.clone(),
                marker.range.clone(),
                marker.indent_columns,
            ),
            BlockRenderKind::Rule => render_rule_block(
                weak_editor.clone(),
                marker.range.clone(),
                marker.indent_columns,
            ),
            BlockRenderKind::References { items, note } => render_references_block(
                weak_editor.clone(),
                marker.range.clone(),
                plain_heading_text(source.lines().next().unwrap_or_default()),
                items.clone(),
                note.clone(),
                marker.indent_columns,
            ),
            BlockRenderKind::Frontmatter => {
                render_frontmatter_block(weak_editor.clone(), marker.range.clone(), source.clone())
            }
            BlockRenderKind::Embed { target, section } => {
                let state = embed.cloned().unwrap_or(EmbedState::Missing);
                let start = marker.range.start.to_offset(&snapshot);
                let body = match &state {
                    EmbedState::Ready {
                        body,
                        note_text,
                        absolute,
                        ..
                    } if !body.trim().is_empty() => {
                        let mut child_ancestors = ancestors.clone();
                        child_ancestors.push(absolute.clone());
                        Some(body_editor(
                            body.clone(),
                            CalloutParent {
                                editor: weak_editor.clone(),
                                range: marker.range.clone(),
                                base_directory: state
                                    .image_base_directory(base_directory.as_deref()),
                                definitions: SharedString::default(),
                                mapping: BodyMapping::Embed,
                                source_note: Some(absolute.clone()),
                                embed_ancestors: child_ancestors,
                                embed_sections: ancestor_sections.clone(),
                                note_text: note_text.clone(),
                                quarto: is_quarto_path(absolute),
                                starts_in_comment: false,
                                reading: is_reading,
                                kind: None,
                            },
                        ))
                    }
                    EmbedState::OwnSection { body } if !body.trim().is_empty() => {
                        let mut embed_sections = ancestor_sections.clone();
                        embed_sections.push(body.clone());
                        Some(body_editor(
                            body.clone(),
                            CalloutParent {
                                editor: weak_editor.clone(),
                                range: marker.range.clone(),
                                base_directory: base_directory.clone(),
                                definitions: definitions.clone(),
                                mapping: BodyMapping::Embed,
                                source_note: parent_source_note.clone(),
                                embed_ancestors: ancestors.clone(),
                                embed_sections,
                                note_text: note_text_for(body),
                                quarto,
                                starts_in_comment: false,
                                reading: is_reading,
                                kind: None,
                            },
                        ))
                    }
                    _ => {
                        callout_bodies.remove(&start);
                        None
                    }
                };
                let label = match section {
                    Some(section) if target.is_empty() => section.clone(),
                    Some(section) => format!("{target} › {section}"),
                    None => target.clone(),
                };
                render_embed_block(
                    state,
                    SharedString::from(label),
                    body,
                    weak_editor.clone(),
                    marker.range.clone(),
                    marker.indent_columns,
                )
            }
            BlockRenderKind::Callout {
                kind,
                title,
                collapse,
                syntax,
            } => {
                let body = (!collapsed)
                    .then(|| {
                        let (body_source, mapping) = match syntax {
                            CalloutSyntax::Quote => {
                                (callout_body(source), BodyMapping::CalloutQuote)
                            }
                            CalloutSyntax::QuartoDiv { title_from_heading } => {
                                let (first_row_offset, body_source) =
                                    quarto_callout_body(source, *title_from_heading);
                                (body_source, BodyMapping::Quarto { first_row_offset })
                            }
                        };
                        let title_rows = match mapping {
                            BodyMapping::Quarto { first_row_offset } => first_row_offset as usize,
                            _ => 1,
                        };
                        let starts_in_comment =
                            comments::leave_comment_open(source.lines().take(title_rows));
                        (!body_source.trim().is_empty()).then(|| {
                            let note_text = note_text_for(&body_source);
                            body_editor(
                                body_source.into(),
                                CalloutParent {
                                    editor: weak_editor.clone(),
                                    range: marker.range.clone(),
                                    base_directory: base_directory.clone(),
                                    definitions: definitions.clone(),
                                    mapping,
                                    source_note: parent_source_note.clone(),
                                    embed_ancestors: ancestors.clone(),
                                    embed_sections: ancestor_sections.clone(),
                                    note_text,
                                    quarto,
                                    starts_in_comment,
                                    reading: is_reading,
                                    kind: Some(*kind),
                                },
                            )
                        })
                    })
                    .flatten();
                render_callout_block(
                    *kind,
                    CalloutTitle::new(title, collapsed, marker.range.clone(), &mut block_math),
                    body,
                    weak_editor.clone(),
                    marker.range.clone(),
                    marker.indent_columns,
                    collapse.is_some(),
                    collapsed,
                    in_callout || kind.has_side_line(),
                )
            }
            BlockRenderKind::Math { source } => {
                let source = drawn_math
                    .clone()
                    .unwrap_or_else(|| SharedString::from(source.clone()));
                // Only a held formula can be empty, and that is no error.
                if !source.trim().is_empty() {
                    block_math.push(MathKey {
                        source: source.clone(),
                        style: MathStyle::Display,
                    });
                }
                render_math_block(
                    weak_editor.clone(),
                    marker.range.clone(),
                    source,
                    below,
                    marker.indent_columns,
                    marker.last_drawing.clone(),
                    marker.held,
                    inputs.is_covered,
                )
            }
        };
        let placement = match place {
            Some(place) => BlockPlacement::Below(place.under),
            None if below => BlockPlacement::Below(marker.range.end),
            None => BlockPlacement::Replace(marker.range.start..=marker.range.end),
        };
        blocks_to_insert.push(BlockProperties {
            placement,
            height: Some(height),
            style: BlockStyle::Flex,
            render: clip_block_to_text_area(render, marker.indent_columns, weak_editor.clone()),
            priority: place.as_ref().map_or(0, |place| place.order),
        });
        pending_applied.push((inputs, block_math, marker.range.clone()));
    }

    if !block_ids_to_remove.is_empty() {
        let autoscroll = if blocks_to_insert.is_empty() {
            block_autoscroll.take()
        } else {
            None
        };
        editor.remove_blocks(block_ids_to_remove, autoscroll, cx);
    }
    if !blocks_to_insert.is_empty() {
        let block_ids = editor.insert_blocks(blocks_to_insert.clone(), block_autoscroll.take(), cx);
        for (((inputs, math_keys, range), block_id), properties) in pending_applied
            .into_iter()
            .zip(block_ids)
            .zip(blocks_to_insert)
        {
            new_applied_blocks.push(AppliedBlock {
                inputs,
                math_keys,
                range,
                block_id,
                properties,
                title: RefCell::default(),
            });
        }
    }

    // A body outlives edits around its callout, which can move the callout,
    // change the definitions it uses, or give the note a folder. The body of
    // an embedded section of this note outlives edits to that section too.
    for marker in &markers.blocks {
        if !matches!(
            marker.kind,
            BlockRenderKind::Callout { .. }
                | BlockRenderKind::Quote
                | BlockRenderKind::Embed { .. }
        ) {
            continue;
        }
        let start = marker.range.start.to_offset(&snapshot);
        let Some(cached) = callout_bodies.get(&start) else {
            continue;
        };
        let mut state = cached.state.lock();
        state.parent.range = marker.range.clone();
        let mut source_changed = false;
        let (draws_own_section, own_section) = match &marker.kind {
            BlockRenderKind::Embed { target, section } if target.is_empty() => (
                true,
                section
                    .as_ref()
                    .and_then(|section| markers.own_sections.get(section)),
            ),
            _ => (false, None),
        };
        if draws_own_section || !matches!(state.parent.mapping, BodyMapping::Embed) {
            state.parent.base_directory.clone_from(&base_directory);
            state.parent.definitions = definitions.clone();
            state.parent.source_note.clone_from(&parent_source_note);
            state.parent.embed_ancestors.clone_from(&ancestors);
            state.parent.quarto = quarto;
            state.parent.embed_sections.clone_from(&ancestor_sections);
            if let Some(section) = own_section {
                source_changed = state.source != section.body;
                state.source = section.body.clone();
                state.parent.embed_sections.push(section.body.clone());
            }
            state.parent.note_text = if sections::embeds_own_section(&state.source) {
                markers.note_text.clone()
            } else {
                SharedString::default()
            };
        }
        if let Some(body) = state.editor.clone() {
            let parent = state.parent.clone();
            let source = state.source.clone();
            drop(state);
            body.update(cx, |body, cx| {
                if source_changed {
                    sections::update_body_text(body, &source, cx);
                }
                set_callout_parent(body, parent, cx);
            });
        }
    }

    // Every source row a widget replaces maps to the widget's first row, so a
    // formula behind one would grow that row and leave a gap below the widget.
    let mut replaced = new_applied_blocks
        .iter()
        .filter(|block| !block.below)
        .map(|block| block.range.start.to_offset(&snapshot)..block.range.end.to_offset(&snapshot))
        .collect::<Vec<_>>();
    replaced.sort_by_key(|range| range.start);
    inline_math.retain(|formula| {
        let start = formula.range.start.to_offset(&snapshot);
        replaced
            .partition_point(|block| block.start <= start)
            .checked_sub(1)
            .and_then(|index| replaced.get(index))
            .is_none_or(|block| start >= block.end)
    });

    // A table or body editor requests its own math. Requesting it from
    // the host too would typeset even the contents of collapsed callouts.
    let mut math_keys = inline_math
        .iter()
        .map(|formula| &formula.key)
        .chain(new_applied_blocks.iter().flat_map(|block| &block.math_keys))
        .chain(
            editor
                .addon::<LivePreviewAddon>()
                .into_iter()
                .flat_map(|addon| {
                    addon
                        .question_strip
                        .math_keys()
                        .chain(addon.layer_formulas.iter().map(|(_, key)| key))
                        .chain(addon.reading.book.math_keys())
                }),
        )
        .cloned()
        .collect::<HashSet<_>>();
    // Formulas under the sheet stay requested. The cache would soon drop those
    // of a long note, and they would come back as LaTeX until typeset again.
    if sheet.is_some()
        && let Some(addon) = editor.addon::<LivePreviewAddon>()
    {
        math_keys.extend(addon.math_keys.iter().cloned());
    }
    let has_new_formulas = request_math_for_frame(editor, math_keys, cx);

    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.image_files = image_files;
        addon.missing_links = missing_links;
        addon.inline_math = inline_math;
        addon.concealments = concealments;
        addon.applied_blocks = new_applied_blocks;
        addon.last_reveal = Some(reveal);
        addon.last_pass_at = cx.background_executor().now();
        addon.markdown_blocks = markdown_blocks;
        addon.callout_bodies = callout_bodies.into_values().collect();
        addon.table_cells = table_cells
            .into_iter()
            .map(|(start, cells)| (snapshot.anchor_before(start), cells))
            .collect();
    }
    crate::cells::page_drawn(editor, cx);
    if let Some(page_plan) = page_plan {
        page_plan.apply(editor, cx);
    }
    reading::book::apply(editor, cx);
    apply_math_line_styles(editor, cx);
    if has_new_formulas {
        heights::refresh_page(editor, cx);
    } else {
        heights::refresh(editor, cx);
    }
}

/// `Flex` blocks span the gutter and scroll horizontally with the text, and
/// the editor paints them after the line numbers without the text area's
/// clip. Content scrolled left would cover the gutter (#149), so clip each
/// block where the editor clips its text lines.
fn clip_block_to_text_area(
    render: RenderBlock,
    indent_columns: u32,
    editor: WeakEntity<Editor>,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let child = reading::page::draw_block(&render, &editor, indent_columns, block_cx);
        let gutter_width = block_cx.margins.gutter.width;
        let text_left = editor.upgrade().and_then(|editor| {
            editor
                .read(block_cx.app)
                .last_bounds()
                .map(|bounds| bounds.left() + gutter_width)
        });
        match text_left {
            Some(text_left) => ClipLeft {
                text_left,
                beside: Beside::new(&editor, indent_columns, block_cx),
                child,
            }
            .into_any_element(),
            None => child,
        }
    })
}

struct ClipLeft {
    text_left: gpui::Pixels,
    beside: Option<Beside>,
    child: gpui::AnyElement,
}

impl ClipLeft {
    fn mask(&self, window: &Window) -> gpui::ContentMask<gpui::Pixels> {
        let mut bounds = window.content_mask().bounds;
        let right = bounds.right();
        bounds.origin.x = bounds.origin.x.max(self.text_left);
        bounds.size.width = (right - bounds.origin.x).max(gpui::Pixels::ZERO);
        gpui::ContentMask { bounds }
    }
}

impl gpui::Element for ClipLeft {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    // The mask also applies here so the clipped part's hitboxes leave
    // clicks on the gutter to the gutter.
    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let mask = self.mask(window);
        window.with_content_mask(Some(mask), |window| {
            let hitbox = self.beside.as_ref().map(|beside| {
                let bottom = beside.foot.unwrap_or(bounds.bottom());
                let line = gpui::Bounds::from_corners(
                    gpui::point(self.text_left, bounds.top()),
                    gpui::point(beside.right, bottom.max(bounds.bottom())),
                );
                window.insert_hitbox(line, gpui::HitboxBehavior::Normal)
            });
            self.child.prepaint(window, cx);
            hitbox
        })
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some((beside, hitbox)) = self.beside.take().zip(hitbox.take()) {
            beside.listen(hitbox, window);
        }
        let mask = self.mask(window);
        window.with_content_mask(Some(mask), |window| self.child.paint(window, cx));
    }
}

fn clear_decorations(
    editor: &mut Editor,
    applied_blocks: Vec<AppliedBlock>,
    cx: &mut Context<Editor>,
) {
    let mut cover = Vec::new();
    if let Some(sheet) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.sheet.as_ref())
    {
        let text = editor.buffer().read(cx).snapshot(cx);
        sheet.cover(&mut cover, &mut Vec::new(), &text);
    }
    if let Some(addon) = editor.addon::<LivePreviewAddon>() {
        cover.extend(addon.other_views.hidden().iter().map(|range| Concealment {
            range: range.clone(),
            placeholder: hidden_placeholder(),
            content_key: 0,
        }));
    }
    editor.set_concealments(TypeId::of::<LivePreviewFoldTag>(), cover, cx);
    editor.clear_highlights(HighlightKey::MarkdownLivePreview(QUOTE_PARAGRAPH_GAP), cx);
    let mut math_keys = HashSet::default();
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        math_keys.extend(addon.layer_formulas.iter().map(|(_, key)| key.clone()));
        addon.inline_math.clear();
        addon.concealments.clear();
        addon.last_piece = None;
        addon.uncovered_piece = None;
    }
    update_math_requests(editor, math_keys, cx);
    apply_math_line_styles(editor, cx);
    if !applied_blocks.is_empty() {
        let block_ids = applied_blocks
            .into_iter()
            .map(|block| block.block_id)
            .collect();
        editor.remove_blocks(block_ids, None, cx);
    }
}

/// Inclusive row ranges covered by the current selections.
pub(super) fn selection_row_ranges(
    editor: &Editor,
    snapshot: &MultiBufferSnapshot,
) -> Vec<Range<u32>> {
    let mut rows = Vec::new();
    for selection in editor.selections.disjoint_anchors().iter() {
        let range = selection.range();
        rows.push(range.start.to_point(snapshot).row..range.end.to_point(snapshot).row);
    }
    if let Some(pending) = editor.selections.pending_anchor() {
        let range = pending.range();
        rows.push(range.start.to_point(snapshot).row..range.end.to_point(snapshot).row);
    }
    rows
}

/// Selection ranges as offsets, including the pending mouse selection.
pub(super) fn selection_offset_ranges(
    editor: &Editor,
    snapshot: &MultiBufferSnapshot,
) -> Vec<Range<usize>> {
    let mut offsets = Vec::new();
    for selection in editor.selections.disjoint_anchors().iter() {
        let range = selection.range();
        offsets.push(range.start.to_offset(snapshot).0..range.end.to_offset(snapshot).0);
    }
    if let Some(pending) = editor.selections.pending_anchor() {
        let range = pending.range();
        offsets.push(range.start.to_offset(snapshot).0..range.end.to_offset(snapshot).0);
    }
    offsets
}

pub(super) fn rows_intersect(selection_rows: &[Range<u32>], start_row: u32, end_row: u32) -> bool {
    selection_rows
        .iter()
        .any(|rows| rows.start <= end_row && start_row <= rows.end)
}
