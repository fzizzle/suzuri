//! Obsidian-style live preview for markdown buffers.
//!
//! When enabled, markdown syntax markers (`**`, `*`, `~~`, backticks, link
//! targets, list bullets) are hidden and rendered inline, and block elements
//! (headings, tables, images, mermaid diagrams, horizontal rules) are replaced
//! with rendered widgets. Raw markdown is revealed for editing per token: an
//! inline construct reveals when the selection touches it, and a block
//! reveals when the selection reaches its lines, mirroring Obsidian's Live
//! Preview mode. Tables, images, and frontmatter are the exception: they are
//! edited through their widgets and only reveal source via their `</>` button.

use std::{
    any::TypeId,
    borrow::Cow,
    cell::Cell,
    collections::BTreeMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use collections::{HashMap, HashSet};
#[cfg(test)]
use editor::HighlightKey;
#[cfg(test)]
use editor::display_map::{BlockId, BlockPlacement, BlockProperties, BlockStyle};
use editor::{
    Addon, Editor, EditorEvent, RowMotion,
    display_map::{Concealment, CustomBlockId},
};
#[cfg(test)]
use gpui::Action;
#[cfg(test)]
use gpui::HighlightStyle;
use gpui::{
    App, Context, ElementId, Empty, Entity, Focusable as _, Font, FontWeight, Hsla, IntoElement,
    MouseButton, MouseDownEvent, Resource, RetainAllImageCache, SharedString, StrikethroughStyle,
    Subscription, TextStyleRefinement, WeakEntity, Window, actions, rems,
};
#[cfg(test)]
use gpui::{AppContext as _, ClipboardItem, ImageSource};
#[cfg(test)]
use language::LanguageName;
use language::{Buffer, Capability};
#[cfg(test)]
use language::{LanguageRegistry, language_settings::SoftWrap};
#[cfg(test)]
use markdown::MarkdownFont;
use markdown::{Markdown, MarkdownElement, MarkdownStyle};
use math_render::MathStyle;
#[cfg(test)]
use multi_buffer::MultiBuffer;
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use project::{PathChange, Project};
use settings::{Settings, SettingsStore};
use text::Point;
use ui::prelude::*;
use util::ResultExt as _;

use aim::OnFormulaPress;
pub use ask_again::{AskMeLater, LineMark};
use before_edit::SourceForCommand;
pub use book_picture::only_picture;
#[cfg(test)]
use cell_text::{CellSegment, split_cell_math};
pub use display_lines::unclosed_dollars;
use field_source::return_keys_to_cursor;
use formula_ink::FormulaInk;
pub use formula_ink::LitPart;
pub use formula_text::{
    CachedFormula, FormulaSizes, FormulaText, TextPart, cached_display_formula, display_formula,
    formula_in_text, formula_sizes, set_layer_formulas,
};
pub use found_piece::{FoundPiece, Lights, PieceFormulas, PieceInk, drawn_line};
pub use frames_page::{ExportedPage, brackets_on_paper, words_on_paper};
use missing_links::MissingLinks;
use note_files::OpenIn;
pub use note_files::{LinkedFile, find_linked_file, find_picture_of};
pub use other_views::{NoteCovers, note_is_covered, note_path};
pub use page::{
    BookStep, FigureOnPage, FormulaOnPage, TextOnPage, Thing, ThingKind, TintedBox, book_step,
    bounds_of, drawn_end, drawn_in, evening_line, evening_line_as_drawn, evening_line_at,
    evening_line_bounds, figures_on_page, formulas_on_page, line_cut_at, page_in_sight,
    text_on_page, thing_at, thing_containing, thing_nearest, thing_of_attention, things_on_page,
    tinted_boxes,
};
pub use page_layer::{
    FootHeight, LayerElements, LayerOwner, LitFormula, PageLayer, RowLine, SheetToast, TextColumn,
    dismiss_page_layer, drawn_beside, drawn_column, empty_column, foot_below_line, formula_em,
    has_page_layer, hide_on_page, hint_words, is_note_partly_off_page, is_partly_off_page,
    is_wholly_off_page, layer_takes_click, light_formulas, note_editors, prepare_for_study,
    ranges_kept_from_view, set_page_layer, text_column, text_font,
};
/// For a picture of a note that another crate draws, so that the lamp lights it as on the page.
pub use pdf_viewer::lamp_pictures::{page_colors, paint_figure};
pub use question_strip::{Question, questions as note_questions};
pub use reading::{
    MeantBy, RowMeant, choose_row, chosen_row, is_page_on_its_way, let_go_of_row, row_meant,
    uncover, was_pressed_when_chosen,
};
use reading::{
    measures::{CODE_SCALE, Measures},
    page::Look,
};
pub use sections::without_block_ids;
pub use sheet::{
    CoveredFormula, came_from_elsewhere, cover_below, covered_formula, covered_from,
    is_laid as sheet_is_laid, is_text_from_elsewhere, keep_drawn_at_cursor, lay_sheet,
    lay_sheet_again, lift_sheet, put_sheet_aside, show_and_cover_below, uncover_below,
    uncover_next,
};

use block_edge::{
    Step, blocks_reached_by, delete_adjacent_citation, delete_adjacent_to_block, motion_head,
    return_keys_on, reveal_editable_blocks_toward, step_past_edge_widget_on, takes_no_writing,
};
use blocks::{
    AppliedBlock, apply_decorations, rows_intersect, selection_offset_ranges, selection_row_ranges,
};
use callout_block::{
    BodyMapping, CalloutBody, CalloutBodyCache, CalloutBodyEditor, CalloutParent, callout_parent,
    note_editor, range_in_callout_parent, range_in_note, refocus_main_editor, set_callout_parent,
    toggle_callout, unfold_callouts_around,
};
#[cfg(test)]
use callout_text::{
    CALLOUT_TITLE_ROWS, QuartoCallout, body_height_estimate, callout_height_estimate,
    parse_quarto_div_opener, quarto_attribute_spans, quote_height_estimate,
};
use callout_text::{
    CalloutKind, CalloutSyntax, callout_body, parse_callout_header, plain_quote_body,
    quarto_callout_body, quarto_heading_title, quote_line_prefix_len,
};
pub use cells::leave_note_field;
use cells::{
    ActiveTableCell, TableCellSelection, TableStructuralChange, TableUnitSelection,
    active_cell_editor, add_and_edit, apply_table_structural_change, clear_selected_table_cells,
    copy_selected_in_table, cut_selected_in_table, delete_selected_table_unit, fill_field,
    ignore_with_selected_cells, keys_away_from_cursor, start_cell_edit, table_cell_source,
    type_over_selected_cells, write_active_cell,
};
#[cfg(test)]
use embeds::embed_section;
use embeds::{
    EmbedCache, EmbedKey, EmbedState, MAX_EMBED_DEPTH, evict_embeds, heading_slug, heading_title,
    without_properties,
};
use extraction::{Extraction, QUARTO_EXTENSION, extract_markers, is_quarto_editor, push_children};
use folds::{footnote_name, hidden_placeholder, toggle_task_marker};
// A doc comment of `list_hang` points to it.
#[cfg(doc)]
use folds::marker_content_key;
#[cfg(test)]
use formulas::{INACTIVE_MATH_BYTES, INACTIVE_MATH_COUNT, finish_math_batch};
use formulas::{
    InlineMathLayout, MATH_LAYOUT_EM, MathCache, MathEntry, MathKey, at_editor_font_size,
    fit_display_math, render_math_entry, start_math_worker, update_math_requests,
};
#[cfg(test)]
use highlights::BOLD;
#[cfg(test)]
use highlights::{
    CITATION, CITATION_UNKNOWN, CODE, HEADING_STYLE_BASE, HIGHLIGHT, ITALIC, LINK, TAG,
};
use highlights::{apply_emphasis_highlights, apply_heading_line_styles, recolor_highlights};
pub use links::WikilinkTarget;
use links::{
    RENDERED_WIKILINK_SCHEME, buffer_base_directory, has_scheme, jump_to_heading, open_link,
    open_link_in, open_rendered_link, replace_wikilinks, resolve_embed_target, wikilink_link_text,
};
#[cfg(test)]
use links::{open_markdown_link, open_wikilink};
use markdown_block::{code_span_ranges, dedent_block_source, indent_bytes};
#[cfg(test)]
use markdown_block::{index_before_dedent, reveal_at_source_index};
use markers::{BlockMarker, BlockRenderKind, InlineKind, InlineMarker, LinkDestination, MarkerSet};
use note_style::{
    HeadingMetrics, apply_note_font, block_markdown_style, heading_metrics, heading_visual_rows,
    inline_code_font_family,
};
pub use note_style::{
    MarkdownHeadingStyle, MarkdownHeadingStyles, MarkdownLivePreviewSettings, note_font,
};
pub use pictures::picture_source;
#[cfg(test)]
use pictures::{
    EmptyDragPreview, image_width_range, local_image_path, move_image_to_row,
    resize_image_to_width, resolve_image_source,
};
use pictures::{IMAGE_BORDER, image_destination, is_image_extension};
#[cfg(test)]
use property_card::display_scalar_property;
use property_card::{
    ActivePropertyEdit, FrontmatterValue, PropertyEditTarget, parse_frontmatter_properties,
    resolve_property_value_span, start_property_edit, write_active_value,
};
use references::attach_citation_rendering;
#[cfg(test)]
use table_block::aligned;
#[cfg(test)]
use table_block::fit_table_column_widths;
use table_block::{
    CellPiece, TableCells, TableColumnMetrics, cell_widths, render_cell_pieces, unbreakable_runs,
    words,
};
#[cfg(test)]
use tables::split_table_row_text;
use tables::{
    CellAlignment, TableBoundary, TableCellPosition, TableStructure, TableUnit,
    bar_before_empty_cell, cell_math_ranges, exclude_math_pipes, fresh_table_at, parse_table_at,
    table_alignments, unescaped_table_pipes,
};

actions!(
    markdown,
    [
        /// Toggles Obsidian-style live preview rendering in the current markdown buffer.
        ToggleLivePreview,
        /// Covers the note below the cursor, or uncovers all of it. Moving down from the last line showing uncovers the next piece.
        ToggleSheet
    ]
);

/// Type tag used to scope this crate's folds so they can be added and removed
/// without disturbing user folds or other fold consumers.
struct LivePreviewFoldTag;

const MARKDOWN: &str = "Markdown";
const MARKDOWN_INLINE: &str = "Markdown-Inline";

pub use citations::{Bibliography, CitationCompletionProvider, CitationSemanticsProvider};
use quiet_letter::QuietLetters;
use sheet::{LastPiece, Sheet, UncoveredPiece};
use still_page::{LastDrawing, RevealSignature};

pub fn init(cx: &mut App) {
    cx.observe_new(register_editor).detach();
    held_space::init(cx);
    reading::init(cx);
}

fn register_editor(editor: &mut Editor, window: Option<&mut Window>, cx: &mut Context<Editor>) {
    let Some(window) = window else {
        return;
    };
    if !editor.mode().is_full() {
        return;
    }
    attach_live_preview(editor, None, window, cx);
}

fn attach_live_preview(
    editor: &mut Editor,
    callout: Option<CalloutParent>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    // A file blamed for the previous launch's panic opens with live preview
    // off, since this crate's rendering is the likeliest home of a
    // file-specific panic; `ToggleLivePreview` turns it back on for a retry.
    let quarantined = editor
        .buffer()
        .read(cx)
        .as_singleton()
        .and_then(|buffer| {
            let file = buffer.read(cx).file()?;
            Some(language::LocalFile::abs_path(file.as_local()?, cx))
        })
        .is_some_and(|path| suzuri_recovery::should_disable_live_preview(&path, cx));

    let mut subscriptions = Vec::new();
    if callout.is_none() {
        subscriptions.extend(reading::register_keys(editor, window, cx));
        subscriptions.extend(open_row::register(editor, cx));
        subscriptions.extend(cell_steps::register_note(editor, cx));
    }
    subscriptions.push(
        cx.subscribe_self(|editor, event: &EditorEvent, cx| match event {
            EditorEvent::Reparsed(_) => {
                if !quiet_letter::can_wait(editor, cx) {
                    recompute(editor, cx);
                }
            }
            EditorEvent::TransactionBegun { transaction_id } => {
                if editor.buffer().read(cx).last_transaction_id(cx) == Some(*transaction_id) {
                    cell_steps::remember(editor, Some(*transaction_id), cx);
                }
            }
            EditorEvent::TransactionUndone { .. } => return_keys_to_cursor(editor),
            // A step back or on can put another row where the selected one was.
            EditorEvent::Edited { transaction_id } => {
                // Undo in this editor can take a step while a different cell is open.
                let last = editor.buffer().read(cx).last_transaction_id(cx);
                if let Some(cell) = editor
                    .addon_mut::<LivePreviewAddon>()
                    .and_then(|addon| addon.active_cell.as_mut())
                {
                    cell.opened_after = last;
                }
                // Consecutive letters can have been joined to the first step.
                if editor
                    .addon::<LivePreviewAddon>()
                    .is_some_and(|addon| addon.own_steps.contains_key(transaction_id))
                    && last == Some(*transaction_id)
                {
                    cell_steps::remember(editor, Some(*transaction_id), cx);
                }
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                    && (addon.selected_cells.take().is_some()
                        | addon.selected_table_unit.take().is_some())
                {
                    cx.notify();
                }
            }
            EditorEvent::SelectionsChanged { .. } => {
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                    let resizing = addon
                        .last_resize_at
                        .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500));
                    if !resizing {
                        addon.selected_image = None;
                    }
                    addon.selected_cells = None;
                    addon.selected_table_unit = None;
                }
                return_keys_to_cursor(editor);
                let mouse_released = editor.selections.pending_anchor().is_none();
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                    && addon.focus_awaits_mouse_up
                    && mouse_released
                {
                    addon.focus_awaits_mouse_up = false;
                    addon.focused = true;
                }
                open_row::refresh(editor, cx);
                if still_page::selections_need_a_pass(editor, cx) {
                    apply_decorations(editor, cx);
                }
            }
            // The row is drawn as it is written at once, and not only when the note was read again.
            EditorEvent::BufferEdited => {
                // A rectangle is counted in rows and columns. Another writer can
                // put different cells there without moving the note's cursor.
                if let Some(selected) = editor
                    .addon::<LivePreviewAddon>()
                    .and_then(|addon| addon.selected_cells.as_ref())
                    && selected.edits != editor.buffer().read(cx).read(cx).edit_count()
                    && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                {
                    addon.selected_cells = None;
                    addon.cursor_left_behind = true;
                    cx.notify();
                }
                open_row::refresh(editor, cx);
            }
            // Transclusions resolve against the note's folder, which nothing
            // but a pass looks up again.
            EditorEvent::FileHandleChanged => {
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                    addon.last_reveal = None;
                }
            }
            EditorEvent::Focused | EditorEvent::Blurred => {
                let focused = matches!(event, EditorEvent::Focused);
                // A click focuses the editor with the button still down.
                // Revealing then would move the text out from under the
                // pointer, and the slightest drag would select up to wherever
                // it had moved, so the reveal waits for the button's release.
                let mouse_down = editor.selections.pending_anchor().is_some();
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                    && addon.reveal_requires_focus
                    && addon.callout.is_none()
                {
                    if focused && mouse_down {
                        addon.focus_awaits_mouse_up = true;
                    } else {
                        addon.focus_awaits_mouse_up = false;
                        if addon.focused != focused {
                            addon.focused = focused;
                            apply_decorations(editor, cx);
                        }
                    }
                }
            }
            _ => {}
        }),
    );
    subscriptions.push(cx.subscribe_in(
        &cx.entity(),
        window,
        |editor, _, event: &EditorEvent, window, cx| {
            if matches!(event, EditorEvent::SelectionsChanged { local: true, .. }) {
                before_edit::include_drawn_blocks(editor, window, cx);
            } else if matches!(event, EditorEvent::BufferEdited) {
                field_source::refresh(editor, window, cx);
            }
        },
    ));

    // The editor does not re-emit hunk expansion as an `EditorEvent`, so the
    // recompute that hides the preview while a diff is expanded (see
    // `extract_markers`) needs the multibuffer's own event.
    let multibuffer = editor.buffer().clone();
    subscriptions.push(cx.subscribe(
        &multibuffer,
        |editor, _, event: &multi_buffer::Event, cx| {
            if matches!(event, multi_buffer::Event::DiffHunksToggled) {
                recompute(editor, cx);
            }
        },
    ));

    subscriptions.push(cx.observe_global::<theme::GlobalTheme>(|editor, cx| {
        recolor_highlights(editor, cx);
    }));

    subscriptions.push(cx.observe_global::<SettingsStore>(|editor, cx| {
        recompute(editor, cx);
    }));

    let owner = cx.weak_entity();
    subscriptions.push(cx.on_release(move |editor, cx| {
        if let Some(addon) = editor.addon::<LivePreviewAddon>()
            && !addon.math_keys.is_empty()
            && cx.has_global::<MathCache>()
        {
            let cache = cx.global_mut::<MathCache>();
            for key in &addon.math_keys {
                cache.unsubscribe(key, &owner);
            }
        }
    }));

    let weak_editor = cx.weak_entity();
    subscriptions.push(
        editor.register_action::<ToggleLivePreview>(move |_, window, cx| {
            // A diagram in a callout can have the keys.
            note_editor(&weak_editor, cx)
                .update(cx, |editor, cx| {
                    // Source would show what the paper or the exam conceals.
                    if page_layer::is_partly_off_page(editor) && is_live_preview_enabled(editor, cx)
                    {
                        return;
                    }
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        let enabled = addon
                            .enabled_override
                            .unwrap_or_else(|| MarkdownLivePreviewSettings::get_global(cx).enabled);
                        addon.enabled_override = Some(!enabled);
                        if enabled && addon.sheet.is_some() {
                            editor.remember_sheet(None, window, cx);
                        }
                    }
                    recompute(editor, cx);
                })
                .log_err();
        }),
    );

    // Pasting an image saves it into the attachments folder and inserts an
    // embed link (Obsidian-style); text pastes pass through untouched.
    let weak_editor = cx.weak_entity();
    subscriptions.push(
        editor.register_action::<editor::actions::Paste>(move |_, window, cx| {
            let handled = weak_editor
                .update(cx, |editor, cx| {
                    // Nothing is written, and no picture is copied into the folder where no
                    // link to it can be.
                    if editor.read_only(cx) {
                        return true;
                    }
                    if keys_away_from_cursor(editor, cx) {
                        if copied_cells::paste_over_selected(editor, window, cx) {
                            return true;
                        }
                        let text = cx.read_from_clipboard().and_then(|item| item.text());
                        return type_over_selected_cells(editor, text.as_deref(), window, cx);
                    }
                    if let Some(room) = beside::room_at_cursor(editor, cx)
                        && let Some(copied) = cx.read_from_clipboard()
                        && !(room.is_below
                            && copied.text().is_some_and(|text| beside::goes_on(&text)))
                    {
                        room.make(editor, window, cx);
                    }
                    editor::items::paste_clipboard_image(editor, cx)
                })
                .unwrap_or(false);
            if !handled {
                cx.propagate();
            }
        }),
    );

    subscriptions.extend([
        ignore_with_selected_cells::<editor::actions::Newline>(editor, cx),
        ignore_with_selected_cells::<editor::actions::NewlineAbove>(editor, cx),
        ignore_with_selected_cells::<editor::actions::NewlineBelow>(editor, cx),
        ignore_with_selected_cells::<editor::actions::Tab>(editor, cx),
        ignore_with_selected_cells::<editor::actions::Backtab>(editor, cx),
        ignore_with_selected_cells::<editor::actions::DeleteLine>(editor, cx),
        deleting::guard_deletion(editor, false, Editor::delete_to_beginning_of_line, cx),
        deleting::guard_deletion(editor, true, Editor::delete_to_end_of_line, cx),
        deleting::guard_deletion(editor, false, Editor::delete_to_previous_word_start, cx),
        deleting::guard_deletion(editor, true, Editor::delete_to_next_word_end, cx),
        deleting::guard_deletion(editor, false, Editor::delete_to_previous_subword_start, cx),
        deleting::guard_deletion(editor, true, Editor::delete_to_next_subword_end, cx),
    ]);

    // Copy/Cut take a selected table row/column as text; cell editing and
    // source selection can't span cells, so this is the only way to copy one.
    let weak_editor = cx.weak_entity();
    subscriptions.push(
        editor.register_action::<editor::actions::Copy>(move |_, _window, cx| {
            if !copy_selected_in_table(&weak_editor, cx) {
                cx.propagate();
            }
        }),
    );
    let weak_editor = cx.weak_entity();
    subscriptions.push(
        editor.register_action::<editor::actions::Cut>(move |_, _window, cx| {
            if !cut_selected_in_table(&weak_editor, cx)
                && !weak_editor
                    .read_with(cx, keys_away_from_cursor)
                    .unwrap_or(false)
            {
                cx.propagate();
            }
        }),
    );

    let weak_editor = cx.weak_entity();
    subscriptions.push(
        editor.register_action::<editor::actions::Cancel>(move |_, _window, cx| {
            let cleared = weak_editor
                .update(cx, |editor, cx| {
                    let addon = editor.addon_mut::<LivePreviewAddon>()?;
                    let had_selection = addon.selected_cells.take().is_some()
                        | addon.selected_table_unit.take().is_some();
                    cx.notify();
                    had_selection.then_some(())
                })
                .ok()
                .flatten()
                .is_some();
            if !cleared {
                cx.propagate();
            }
        }),
    );

    // Backspace/Delete removes a selected table row/column (Obsidian-style)
    // instead of editing text; without a selection they pass through.
    let weak_editor = cx.weak_entity();
    subscriptions.push(editor.register_action::<editor::actions::Backspace>(
        move |action, window, cx| {
            // These write to the text itself, past what a read-only editor refuses.
            if takes_no_writing(&weak_editor, cx)
                || !clear_selected_table_cells(&weak_editor, cx)
                    && !delete_selected_table_unit(&weak_editor, cx)
                    && !deleting::handle_deletion(
                        &weak_editor,
                        false,
                        false,
                        window,
                        cx,
                        |editor, window, cx| editor.backspace(action, window, cx),
                    )
                    && !delete_adjacent_citation(&weak_editor, false, cx)
                    && !delete_adjacent_to_block(&weak_editor, false, cx)
            {
                cx.propagate();
            }
        },
    ));
    let weak_editor = cx.weak_entity();
    subscriptions.push(editor.register_action::<editor::actions::Delete>(
        move |action, window, cx| {
            // These write to the text itself, past what a read-only editor refuses.
            if takes_no_writing(&weak_editor, cx)
                || !clear_selected_table_cells(&weak_editor, cx)
                    && !delete_selected_table_unit(&weak_editor, cx)
                    && !deleting::handle_deletion(
                        &weak_editor,
                        true,
                        false,
                        window,
                        cx,
                        |editor, window, cx| editor.delete(action, window, cx),
                    )
                    && !delete_adjacent_citation(&weak_editor, true, cx)
                    && !delete_adjacent_to_block(&weak_editor, true, cx)
            {
                cx.propagate();
            }
        },
    ));

    // A vertical motion into a rendered quote must resolve against its source
    // rows, so the quote is revealed before the editor's own handler runs. These
    // listeners run ahead of the built-in ones and always pass the action on.
    // Intercepting here rather than inside `Editor::move_up` and friends keeps
    // `navigation.rs` identical to upstream.
    use editor::actions::{
        MoveDownByLines, MoveUpByLines, SelectDown, SelectDownByLines, SelectUp, SelectUpByLines,
    };
    use zed_actions::editor::{MoveDown, MoveUp};
    for row_delta in [-1, 1] {
        let weak_editor = cx.weak_entity();
        let reveal = move |cx: &mut App| {
            weak_editor
                .update(cx, |editor, cx| {
                    editor.prepare_vertical_navigation(row_delta, true, false, cx);
                })
                .log_err();
            cx.propagate();
        };
        if row_delta < 0 {
            let on_move = reveal.clone();
            subscriptions.push(editor.register_action::<MoveUp>(move |_, _, cx| on_move(cx)));
            subscriptions.push(editor.register_action::<SelectUp>(move |_, _, cx| reveal(cx)));
        } else {
            let on_move = reveal.clone();
            subscriptions.push(editor.register_action::<MoveDown>(move |_, _, cx| on_move(cx)));
            subscriptions.push(editor.register_action::<SelectDown>(move |_, _, cx| reveal(cx)));
        }
    }
    // The by-lines motions keep their line count private to the editor crate, so
    // the distance is unknown here: reveal every editable quote in the direction
    // of travel. They are bound in no default keymap, and the blocks a motion
    // does not land in are restored by the recompute its selection change triggers.
    for upward in [true, false] {
        let weak_editor = cx.weak_entity();
        let reveal = move |cx: &mut App| {
            weak_editor
                .update(cx, |editor, cx| {
                    reveal_editable_blocks_toward(editor, upward, cx);
                })
                .log_err();
            cx.propagate();
        };
        if upward {
            let on_move = reveal.clone();
            subscriptions
                .push(editor.register_action::<MoveUpByLines>(move |_, _, cx| on_move(cx)));
            subscriptions
                .push(editor.register_action::<SelectUpByLines>(move |_, _, cx| reveal(cx)));
        } else {
            let on_move = reveal.clone();
            subscriptions
                .push(editor.register_action::<MoveDownByLines>(move |_, _, cx| on_move(cx)));
            subscriptions
                .push(editor.register_action::<SelectDownByLines>(move |_, _, cx| reveal(cx)));
        }
    }

    use editor::actions::{MoveLeft, MoveRight, SelectLeft, SelectRight};
    subscriptions.extend([
        return_keys_on::<editor::actions::MoveToBeginningOfLine>(editor, cx),
        return_keys_on::<editor::actions::MoveToEndOfLine>(editor, cx),
        return_keys_on::<editor::actions::MoveToBeginning>(editor, cx),
        return_keys_on::<editor::actions::MoveToEnd>(editor, cx),
        step_past_edge_widget_on::<MoveRight>(Step::ONWARD, editor, cx),
        step_past_edge_widget_on::<MoveDown>(Step::ONWARD, editor, cx),
        step_past_edge_widget_on::<SelectRight>(Step::ONWARD.extending(), editor, cx),
        step_past_edge_widget_on::<SelectDown>(Step::ONWARD.extending(), editor, cx),
        step_past_edge_widget_on::<MoveLeft>(Step::BACK, editor, cx),
        step_past_edge_widget_on::<MoveUp>(Step::BACK, editor, cx),
        step_past_edge_widget_on::<SelectLeft>(Step::BACK.extending(), editor, cx),
        step_past_edge_widget_on::<SelectUp>(Step::BACK.extending(), editor, cx),
    ]);

    if callout.is_none() {
        subscriptions.extend(before_edit::register(editor, cx));
        subscriptions.push(page_layer::register(editor, cx));
        subscriptions.push(reading::register_edge(editor, cx));
        subscriptions.extend(ask_again::register(editor, cx));
        subscriptions.extend(sheet::register(editor, window, cx));
        subscriptions.extend(frames_page::register(editor, cx));
        subscriptions.extend(reading::register(editor, window, cx));
        subscriptions.extend(reading::register_page_keys(editor, cx));
        subscriptions.extend(reading::register_row(editor, cx));
    }

    // Local images are cached by path, so overwriting a file in place (say,
    // re-cropping a screenshot) would otherwise keep serving the bitmap
    // decoded on first render for the life of the process: gpui's app-level
    // asset cache is never evicted, and outlives the document. Owning the
    // cache lets a change on disk drop just that entry, and lets closing the
    // editor release every image it decoded.
    let image_cache = RetainAllImageCache::new(cx);
    let drawing_cache = suzuri_ink::DrawingCache::new(cx);
    if let Some(project) = editor.project().cloned() {
        let bibliography = Bibliography::global(cx);
        Bibliography::ensure_project(&bibliography, &project, cx);
        // Recompute when a `.bib` finishes parsing, so keys resolve (or stop
        // resolving) and the reference list re-renders without waiting for
        // the next edit.
        subscriptions.push(cx.observe(&bibliography, |editor, _, cx| {
            recompute(editor, cx);
        }));
        // A `.csl` file a note points at loads asynchronously; rendering
        // switches from APA to it the moment it arrives.
        let style_files = citations::StyleFiles::global(cx);
        subscriptions.push(cx.observe(&style_files, |editor, _, cx| {
            recompute(editor, cx);
        }));
        editor.set_completion_provider(Some(Rc::new(CitationCompletionProvider::new(
            project.clone(),
            cx,
        ))));
        // Hovering a resolved cite key shows the reference card; wrapping
        // (rather than replacing) keeps LSP hovers and the rest of the
        // semantics surface working.
        if let Some(semantics) = editor.semantics_provider() {
            editor.set_semantics_provider(Some(Rc::new(CitationSemanticsProvider::new(
                semantics, cx,
            ))));
        }
        subscriptions.push(cx.subscribe_in(&project, window, {
            let image_cache = image_cache.clone();
            let drawing_cache = drawing_cache.clone();
            let bibliography = bibliography.clone();
            move |editor, project, event, window, cx| {
                let project::Event::WorktreeUpdatedEntries(worktree_id, changes) = event else {
                    return;
                };
                let Some(worktree) = project.read(cx).worktree_for_id(*worktree_id, cx) else {
                    return;
                };
                pdf_page::files_changed(editor, &worktree, changes, cx);
                frames_page::files_changed(editor, changes, cx);
                let (
                    changed_images,
                    images_moved,
                    changed_notes,
                    note_created,
                    changed_bibs,
                    removed_bibs,
                    changed_styles,
                ) = {
                    let worktree = worktree.read(cx);
                    let mut images = Vec::new();
                    let mut images_moved = false;
                    let mut notes = Vec::new();
                    let mut created = false;
                    let mut bibs = Vec::new();
                    let mut removed_bibs = Vec::new();
                    let mut styles = Vec::new();
                    for (path, _, change) in changes.iter() {
                        // A style file edited or dropped in is read again
                        // on the next render.
                        if path.extension().is_some_and(|extension| extension == "csl")
                            && *change != PathChange::Loaded
                        {
                            styles.push(worktree.absolutize(path));
                            continue;
                        }
                        // Unlike images and notes below, `.bib` files do want
                        // the initial scan's `Loaded`: a worktree that
                        // finishes scanning after the editor opened is how its
                        // bibliography gets discovered at all, and reparsing
                        // one already indexed is idempotent.
                        if path.extension().is_some_and(|extension| extension == "bib") {
                            let absolute = worktree.absolutize(path);
                            if *change == PathChange::Removed {
                                removed_bibs.push(absolute);
                            } else {
                                bibs.push(absolute);
                            }
                            continue;
                        }
                        // `Loaded` is the initial scan reporting what was
                        // already there, not a change; acting on it would
                        // re-decode every image in the project on open.
                        if *change == PathChange::Loaded {
                            continue;
                        }
                        let Some(extension) = path.extension() else {
                            continue;
                        };
                        let absolute = worktree.absolutize(path);
                        if is_image_extension(extension) {
                            // Matches how `resolve_image_source` keys the
                            // cache. A just-deleted file cannot be
                            // canonicalized; fall back to the literal path so
                            // an exactly-spelled reference still evicts. Forget
                            // both spellings when they differ so an earlier
                            // failed load on the uncanonicalized path retries.
                            match std::fs::canonicalize(&absolute) {
                                Ok(canonical) => {
                                    if canonical != absolute {
                                        images.push(absolute);
                                    }
                                    images.push(canonical);
                                }
                                Err(_) => images.push(absolute),
                            }
                            images_moved |= *change != PathChange::Updated;
                        } else if is_note_extension(extension) {
                            created |=
                                matches!(change, PathChange::Added | PathChange::AddedOrUpdated);
                            notes.push(absolute);
                        }
                    }
                    (
                        images,
                        images_moved,
                        notes,
                        created,
                        bibs,
                        removed_bibs,
                        styles,
                    )
                };

                if !changed_bibs.is_empty() {
                    Bibliography::reload_paths(&bibliography, project, changed_bibs, cx);
                }
                if !changed_styles.is_empty() {
                    let style_files = citations::StyleFiles::global(cx);
                    for path in changed_styles {
                        citations::StyleFiles::forget(&style_files, &path, cx);
                    }
                }
                for path in removed_bibs {
                    Bibliography::remove_path(&bibliography, &path, cx);
                }

                if !changed_images.is_empty() {
                    image_cache.update(cx, |image_cache, cx| {
                        for path in &changed_images {
                            image_cache.remove(
                                &Resource::Path(Arc::from(path.as_path())),
                                window,
                                cx,
                            );
                        }
                    });
                    drawing_cache.update(cx, |drawing_cache, _| {
                        for path in &changed_images {
                            drawing_cache.forget(path);
                        }
                    });
                    if images_moved {
                        note_files::refresh(editor, cx);
                    }
                    // The widgets keep their blocks; they just need to redraw
                    // so the evicted images are fetched again.
                    cx.notify();
                }

                // A transclusion's content is baked into its block when the
                // block is inserted, so unlike an image it needs a recompute
                // rather than a repaint to pick a changed note up.
                // The cache is shared, so another editor may have evicted the
                // entry first. Any editor showing a transclusion recomputes.
                if !changed_notes.is_empty() {
                    evict_embeds(&changed_notes, note_created, cx);
                    let shows_embeds = editor
                        .addon::<LivePreviewAddon>()
                        .and_then(|addon| addon.markers.as_ref())
                        .is_some_and(|markers| {
                            markers
                                .blocks
                                .iter()
                                .any(|block| matches!(block.kind, BlockRenderKind::Embed { .. }))
                        });
                    if shows_embeds {
                        recompute(editor, cx);
                    }
                }
            }
        }));
    }

    let weak_editor = cx.weak_entity();
    subscriptions.push(cx.on_release(move |editor, cx| {
        let embedding_editor = editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.callout.as_ref())
            .map(|parent| parent.editor.clone());
        note_files::release(&weak_editor, embedding_editor, cx);
        if let Some(addon) = editor.addon::<LivePreviewAddon>()
            && !addon.embed_keys.is_empty()
            && cx.has_global::<EmbedCache>()
        {
            let cache = cx.global_mut::<EmbedCache>();
            for key in &addon.embed_keys {
                cache.release(key);
            }
        }
    }));
    if callout.is_none() {
        subscriptions.push(question_strip::attach(editor, cx));
        editor.set_wheel_stops_at_end(true);
    }
    if callout.is_none() {
        page_layer::remember_note_editor(cx.weak_entity(), cx);
    }
    subscriptions.push(cx.observe_global::<NoteCovers>(|editor, cx| {
        if let Some(addon) = editor.addon::<LivePreviewAddon>()
            && addon
                .applied_blocks
                .iter()
                .any(|block| block.embed.is_some())
        {
            apply_decorations(editor, cx);
        }
    }));
    let is_whole_note = callout.is_none();
    editor.register_addon(LivePreviewAddon {
        embed_keys: HashSet::default(),
        enabled_override: if callout.is_some() {
            // Drawn only where its note is in live preview.
            Some(true)
        } else {
            quarantined.then_some(false)
        },
        note_font_family: None,
        hidden_by_layer: Vec::new(),
        other_views: Default::default(),
        sheet: None,
        sheet_hint: None,
        sheet_aside: None,
        sheet_text: None,
        restoring_sheet: None,
        last_piece: None,
        uncovered_piece: None,
        concealments: Vec::new(),
        source_for_command: Default::default(),
        quiet_letters: Default::default(),
        image_cache,
        drawing_cache,
        image_files: Default::default(),
        missing_links: Default::default(),
        pdf_pages: pdf_page::PageStore::new(
            editor
                .project()
                .map(|project| project.read(cx).fs().clone()),
            cx,
        ),
        diagrams: frames_page::NoteDiagrams::new(
            editor
                .project()
                .map(|project| project.read(cx).fs().clone()),
            editor.buffer().read(cx).snapshot(cx).edit_count(),
            cx,
        ),
        markers: None,
        applied_blocks: Vec::new(),
        last_reveal: None,
        last_pass_at: cx.background_executor().now(),
        #[cfg(test)]
        decoration_passes: 0,
        #[cfg(test)]
        emphasis_passes: 0,
        #[cfg(test)]
        heading_passes: 0,
        #[cfg(test)]
        math_blocks_rendered: Rc::new(Cell::new(0)),
        markdown_blocks: HashMap::default(),
        callout_bodies: Vec::new(),
        heights: Default::default(),
        table_cells: Vec::new(),
        body_cache: Default::default(),
        selected_image: None,
        own_steps: HashMap::default(),
        active_cell: None,
        active_property: None,
        selected_table_unit: None,
        cursor_left_behind: false,
        after_field: None,
        selected_cells: None,
        cell_press: None,
        drag_source: None,
        drop_boundary: None,
        handle_press: None,
        source_revealed: None,
        last_resize_at: None,
        image_move: None,
        callout_collapse: Vec::new(),
        inline_math: Vec::new(),
        math_keys: HashSet::default(),
        math_line_styles: BTreeMap::new(),
        reveal_requires_focus: callout.is_some(),
        version_of: None,
        focused: false,
        focus_awaits_mouse_up: false,
        question_strip: Default::default(),
        ask_again: Default::default(),
        reading: reading::NoteReading::new(callout.is_none().then_some(window)),
        places: Default::default(),
        open_row: open_row::OpenRow::new(window),
        page_layer: Default::default(),
        covered_foot: Default::default(),
        layer_formulas: HashSet::default(),
        lit_formulas: Vec::new(),
        callout,
        _subscriptions: subscriptions,
    });

    if editor.mode().is_full() {
        if is_whole_note {
            other_views::take_covers(editor, window, cx);
        }
        sheet::restore(editor, window, cx);
    }

    // The buffer may already be parsed by the time this editor is created, in
    // which case no `Reparsed` event will arrive; compute an initial pass.
    let weak_editor = cx.weak_entity();
    window.defer(cx, move |_window, cx| {
        weak_editor
            .update(cx, |editor, cx| recompute(editor, cx))
            .ok();
    });
}

struct LivePreviewAddon {
    embed_keys: HashSet<EmbedKey>,
    /// Per-editor override set by the toggle action; falls back to the setting.
    enabled_override: Option<bool>,
    /// Cache backing every local image this editor renders, so a file changed
    /// on disk can be evicted from it. See `register_editor`.
    image_cache: Entity<RetainAllImageCache>,
    /// Cache backing every local SVG drawing this editor renders, adapting
    /// colours for the current page theme and lamp state.
    drawing_cache: Entity<suzuri_ink::DrawingCache>,
    image_files: note_files::ImageFiles,
    missing_links: MissingLinks,
    pdf_pages: Entity<pdf_page::PageStore>,
    diagrams: Entity<frames_page::NoteDiagrams>,
    markers: Option<Arc<MarkerSet>>,
    applied_blocks: Vec<AppliedBlock>,
    /// What the selections revealed in the last pass of `apply_decorations`
    /// over `markers`, or `None` when the next selection change needs a pass
    /// whatever it touches.
    last_reveal: Option<RevealSignature>,
    /// When that pass ran. See [`still_page::selections_need_a_pass`].
    last_pass_at: std::time::Instant,
    #[cfg(test)]
    decoration_passes: usize,
    #[cfg(test)]
    emphasis_passes: usize,
    #[cfg(test)]
    heading_passes: usize,
    #[cfg(test)]
    math_blocks_rendered: Rc<Cell<usize>>,
    markdown_blocks: HashMap<(usize, usize), (String, Entity<Markdown>, Subscription)>,
    callout_bodies: Vec<Arc<CalloutBody>>,
    /// The Markdown of the text in each table's cells, by where the table
    /// starts, then by the data row (`None` for the header), the column and
    /// the piece of the cell. Kept from one pass to the next, so that a table
    /// drawn again after an edit does not show its cells empty until they are
    /// parsed again.
    table_cells: Vec<(Anchor, TableCells)>,
    body_cache: Arc<parking_lot::Mutex<CalloutBodyCache>>,
    /// The image widget currently selected (Obsidian-style click state),
    /// identified by its marker range.
    selected_image: Option<Range<Anchor>>,
    own_steps: HashMap<text::TransactionId, usize>,
    /// The table cell currently being edited in place.
    active_cell: Option<ActiveTableCell>,
    /// The frontmatter property currently being edited in place through the
    /// Properties card.
    active_property: Option<ActivePropertyEdit>,
    selected_table_unit: Option<TableUnitSelection>,
    /// A control took the keys without moving the note's cursor. Wait for a new selection.
    cursor_left_behind: bool,
    /// The end of a drawing and the place just below it chosen on leaving a field.
    after_field: Option<[Anchor; 2]>,
    selected_cells: Option<TableCellSelection>,
    /// The table cell the left button went down on, so dragging out of it
    /// into another cell starts a cell selection. Cleared on mouse up.
    cell_press: Option<(Range<Anchor>, TableCellPosition)>,
    /// Unit being dragged (outlined in place, Obsidian-style) and the unit
    /// the pointer is currently over (gets the insertion line). Rendered
    /// only while a drag is active.
    drag_source: Option<TableUnitSelection>,
    /// Insertion point the pointer currently indicates, with half-cell
    /// precision: hovering the near half of a unit targets the boundary
    /// before it, the far half the boundary after it.
    drop_boundary: Option<(Range<Anchor>, TableBoundary)>,
    /// Position of the last mouse-down on a table handle. Selection commits
    /// on mouse-up only if the pointer barely moved; recording this must NOT
    /// notify — a re-render between press and move would drop gpui's
    /// per-frame drag-arming listeners and kill the drag gesture.
    handle_press: Option<gpui::Point<gpui::Pixels>>,
    /// Block explicitly revealed via its `</>` button. Tables and images
    /// only show source through this, never from cursor overlap alone.
    source_revealed: Option<Range<Anchor>>,
    /// When a resize drag last wrote a width, so selection isn't cleared by
    /// the selection refresh that buffer edits trigger mid-drag.
    last_resize_at: Option<std::time::Instant>,
    /// The image widget currently being dragged to a new position, with the
    /// row its line will land above (`None` while the pointer is outside the
    /// text area). Set from `on_drag_move`, consumed on mouse up.
    image_move: Option<(Range<Anchor>, Option<u32>)>,
    /// Callouts the reader has expanded or collapsed by clicking their title,
    /// overriding the `+`/`-` their syntax asks for. Anchored, so the state
    /// follows the callout as text above it changes.
    callout_collapse: Vec<(Range<Anchor>, bool)>,
    /// Inline formulas of this pass not replaced by a block widget, whose rows
    /// `apply_math_line_styles` grows to fit.
    inline_math: Vec<math_rows::InlineMath>,
    /// Includes table and display formulas, which need a repaint even when
    /// they cannot change an inline row height.
    math_keys: HashSet<MathKey>,
    /// Line styles `apply_math_line_styles` last applied, by key.
    math_line_styles: BTreeMap<usize, Vec<Range<Anchor>>>,
    /// Of what is not drawn yet.
    heights: heights::Heights,
    /// Set by [`reveal_source_only_while_focused`]: the selection reveals
    /// source only while `focused`, so the editor reads as a rendered
    /// document until it is clicked into.
    reveal_requires_focus: bool,
    /// The note that this editor shows an older version of. See [`show_version_of`].
    version_of: Option<PathBuf>,
    /// Tracked from the editor's focus events, and only while
    /// `reveal_requires_focus` is set.
    focused: bool,
    /// The editor took focus from a mouse press that has not been released,
    /// so `focused` is still to be set.
    focus_awaits_mouse_up: bool,
    question_strip: question_strip::QuestionStrip,
    ask_again: ask_again::AskAgain,
    reading: reading::NoteReading,
    open_row: open_row::OpenRow,
    /// Where the widgets are drawn. The body of a callout shares the note's.
    places: Arc<parking_lot::Mutex<page::Places>>,
    /// What other crates draw over the note. See [`set_page_layer`].
    page_layer: page_layer::PageLayers,
    /// See [`page_layer::covered_foot`].
    covered_foot: Rc<Cell<Pixels>>,
    /// The formulas those layers show, which the note keeps typeset for them,
    /// each under the owner that asked.
    layer_formulas: HashSet<(LayerOwner, MathKey)>,
    /// What one of them keeps off the page. See [`hide_on_page`].
    hidden_by_layer: Vec<Range<Anchor>>,
    /// What is off the page because another view of the note covers it.
    other_views: other_views::OtherViews,
    /// The formulas in the text that a layer has lit.
    lit_formulas: Vec<LitFormula>,
    /// Set on an editor that draws a callout's body: where its text really
    /// lives. See [`callout_body_editor`].
    callout: Option<CalloutParent>,
    /// The family `apply_note_font` last put on the editor, if any.
    note_font_family: Option<SharedString>,
    /// What covers the end of the note while it is being studied piece by
    /// piece. See [`sheet::lay_sheet`].
    sheet: Option<Sheet>,
    sheet_hint: Option<sheet::Hint>,
    /// The reader's sheet while another covers the note. See [`sheet::put_sheet_aside`].
    sheet_aside: Option<Sheet>,
    /// The text that the boundary of the sheet, laid or aside, was last found in.
    sheet_text: Option<MultiBufferSnapshot>,
    restoring_sheet: Option<(Anchor, Sheet)>,
    last_piece: Option<LastPiece>,
    uncovered_piece: Option<UncoveredPiece>,
    /// What the last pass concealed.
    concealments: Vec<Concealment>,
    source_for_command: SourceForCommand,
    quiet_letters: QuietLetters,
    _subscriptions: Vec<Subscription>,
}

impl LivePreviewAddon {
    /// Rendered prose blocks whose source can be edited in place: a motion that
    /// lands inside one must see its source rows, not the widget's.
    fn editable_replacement_blocks(&self) -> Vec<(Range<Anchor>, CustomBlockId)> {
        // The cursor opens nothing while a sheet is down or the note is read.
        if self.sheet.is_some() || self.reading.on {
            return Vec::new();
        }
        self.applied_blocks
            .iter()
            .filter(|block| {
                matches!(
                    block.kind,
                    BlockRenderKind::Markdown | BlockRenderKind::Quote
                ) && !block.below
            })
            .map(|block| (block.range.clone(), block.block_id))
            .collect()
    }
}

impl Addon for LivePreviewAddon {
    fn before_edit(&self) -> Option<editor::BeforeEdit> {
        (self.markers.is_some() && !self.reading.on)
            .then_some(before_edit::prepare_edit as editor::BeforeEdit)
    }

    fn before_selection(&self) -> Option<editor::BeforeSelection> {
        (self.markers.is_some() && !self.reading.on)
            .then_some(before_edit::prepare_selection as editor::BeforeSelection)
    }

    fn typed_text(&self) -> Option<editor::TypedText> {
        if self.cursor_left_behind
            || self.selected_cells.is_some()
            || self.selected_table_unit.is_some()
        {
            return Some(type_over_selected_cells);
        }
        if self.open_row.is_open() {
            return Some(open_row::type_in_row);
        }
        self.applied_blocks
            .iter()
            .any(|block| beside::has_ends_of_its_own(&block.kind))
            .then_some(beside::type_beside_widget as editor::TypedText)
    }

    fn blocks_to_reveal_before(
        &self,
        motion: &RowMotion,
        editor: &Editor,
        cx: &mut Context<Editor>,
    ) -> Vec<CustomBlockId> {
        before_edit::remember_motion(self, *motion, cx);
        let candidates = self.editable_replacement_blocks();
        blocks_reached_by(*motion, candidates, editor, cx)
    }

    fn extend_key_context(&self, context: &mut gpui::KeyContext, _: &App) {
        reading::extend_key_context(self, context);
    }

    fn cursor_in_block(&self) -> Option<gpui::Bounds<Pixels>> {
        self.open_row.cursor()
    }

    fn is_page(&self) -> bool {
        self.reading.on
    }

    fn shows_selected_blocks(&self) -> bool {
        self.markers.is_some()
    }

    fn copy_limit(&self, editor: &Editor, cx: &mut App) -> Option<Point> {
        self.sheet.as_ref()?;
        sheet::covered_from(editor, cx)
    }

    fn first_text_on_screen(&self) -> Option<editor::FirstTextOnScreen> {
        self.markers
            .is_some()
            .then_some(reading::first_text_on_screen as editor::FirstTextOnScreen)
    }

    fn settle_opened_place(&self) -> Option<editor::SettleOpenedPlace> {
        Some(reading::settle_opened_place)
    }

    fn context_menu(&self) -> Option<editor::AddonContextMenu> {
        Some(note_menu::build)
    }

    fn show_result(&self) -> Option<editor::ShowResult> {
        Some(reading::show_result)
    }

    fn selected_on_page(&self, editor: &Editor, cx: &mut App) -> Option<Range<Point>> {
        reading::selected_for_search(editor, cx)
    }

    fn link_at(
        &self,
        offset: MultiBufferOffset,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<editor::PageLink> {
        reading::link_at(self, offset, snapshot)
    }

    fn to_any(&self) -> &dyn std::any::Any {
        self
    }

    fn to_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

/// Whether live preview is currently rendering in this editor, considering
/// both the setting and the per-editor `ToggleLivePreview` override. The
/// quick action bar's source-mode button reflects and flips this.
pub fn is_live_preview_enabled(editor: &Editor, cx: &App) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| is_enabled(addon, cx))
}

/// Makes `editor` show its markdown fully rendered whenever it does not have
/// focus, and reveal source at the selection only while it does. Unfocused,
/// it also flows each paragraph as a renderer would, drawing a line break
/// inside one as a space; the buffer is never changed. A notebook markdown
/// cell uses this to show one editor as both its rendered and its editing
/// state.
///
/// Live preview attaches to an editor only after the editor's constructor has
/// returned, so this defers itself and may be called from that constructor.
/// It does nothing for an editor live preview is not attached to.
pub fn reveal_source_only_while_focused(
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
) {
    let editor = editor.downgrade();
    window.defer(cx, move |window, cx| {
        editor
            .update(cx, |editor, cx| {
                let focused = editor.focus_handle(cx).is_focused(window);
                let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
                    return;
                };
                addon.reveal_requires_focus = true;
                addon.focused = focused;
                column::refresh(editor, cx);
                apply_decorations(editor, cx);
            })
            .ok();
    });
}

/// Draws an older version of `note` as the note is drawn, in an editor that takes no writing.
/// Its pictures and links are those of the note, and no source opens at the cursor.
pub fn show_version_of(editor: &mut Editor, note: PathBuf, cx: &mut Context<Editor>) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.version_of = Some(note);
    }
    recompute(editor, cx);
}

fn is_enabled(addon: &LivePreviewAddon, cx: &App) -> bool {
    addon
        .enabled_override
        .unwrap_or_else(|| MarkdownLivePreviewSettings::get_global(cx).enabled)
}

fn recompute(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let enabled = is_enabled(addon, cx);
    // A callout's body is a read-only copy of part of the note, and drawing
    // it rendered is all it is for. A note whose file cannot be written is drawn as well, as
    // the copy of somebody else's note is not.
    let renders = addon.callout.is_some()
        || addon.version_of.is_some()
        || editor.capability(cx) != Capability::ReadOnly;
    let is_callout_body = addon.callout.is_some();
    let outer_definitions = addon
        .callout
        .as_ref()
        .map(|callout| callout.definitions.clone())
        .unwrap_or_default();

    let markers = if enabled && renders {
        extract_markers(editor, cx).map(|mut markers| {
            // Only a note has properties, though a body is parsed like one.
            if is_callout_body {
                markers
                    .blocks
                    .retain(|block| !matches!(block.kind, BlockRenderKind::Frontmatter));
            }
            if !outer_definitions.is_empty() {
                if !markers.definitions.is_empty() {
                    markers.definitions.push('\n');
                }
                markers.definitions.push_str(&outer_definitions);
            }
            frames_page::replace_pictures(&mut markers, editor, cx);
            attach_citation_rendering(&mut markers, editor, cx);
            still_page::keep_formulas(&mut markers, editor, cx);
            Arc::new(markers)
        })
    } else {
        None
    };

    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if !enabled || !renders {
        addon.cursor_left_behind = false;
        addon.after_field = None;
        addon.sheet = None;
        addon.restoring_sheet = None;
    }
    addon.markers = markers.clone();
    if !addon.embed_keys.is_empty()
        || markers.as_ref().is_some_and(|markers| {
            markers
                .blocks
                .iter()
                .any(|block| matches!(block.kind, BlockRenderKind::Embed { .. }))
        })
    {
        // Keep a note cached while its source is revealed, but do not retain
        // its text for the rest of the session after the last reader closes.
        let directory = buffer_base_directory(editor, cx);
        let keys = markers
            .iter()
            .flat_map(|markers| &markers.blocks)
            .filter_map(|block| match &block.kind {
                BlockRenderKind::Embed { target, section } if !target.is_empty() => {
                    Some(EmbedKey {
                        source_directory: directory.clone(),
                        target: target.clone(),
                        section: section.clone(),
                    })
                }
                _ => None,
            })
            .collect::<HashSet<_>>();
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            let cache = cx.default_global::<EmbedCache>();
            for key in addon.embed_keys.difference(&keys) {
                cache.release(key);
            }
            for key in keys.difference(&addon.embed_keys) {
                *cache.readers.entry(key.clone()).or_default() += 1;
            }
            addon.embed_keys = keys;
        }
    }
    reading::refresh(editor, cx);
    column::refresh(editor, cx);
    apply_note_font(editor, markers.is_some(), cx);
    editor.set_plain_spaces(markers.is_some(), cx);
    apply_emphasis_highlights(editor, markers.as_deref(), cx);
    if let Some(markers) = &markers {
        reading::page::mark_done_tasks(editor, markers, cx);
    }
    apply_heading_line_styles(editor, markers.as_deref(), cx);
    reading::page::set_room_above_title(editor, markers.as_deref(), cx);
    question_strip::refresh(editor, cx);
    sheet::finish_restore(editor, cx);
    apply_decorations(editor, cx);
    ask_again::refresh(editor, cx);
    reading::mark_matches(editor, cx);
    quiet_letter::note_was_read(editor, cx);
}

fn leave_formula_cursor(editor: &mut Editor, cx: &App) {
    if held_space::writes_in_formula(editor, cx)
        && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
    {
        addon.cursor_left_behind = true;
    }
}

/// How the page follows a cursor that a click has put into something drawn, whose source comes in
/// its place: not at all, unless that has moved the cursor out of the window.
fn clicked_in_sight() -> editor::SelectionEffects {
    editor::SelectionEffects::scroll(editor::scroll::Autoscroll::in_sight())
}

/// Click-to-reveal for a block widget: puts the cursor at the block's first
/// offset, which makes `recompute` drop the widget and show the raw markdown.
///
/// Clicks that a child button already claimed are skipped. `ButtonLike` calls
/// `window.prevent_default()` on left mouse down for exactly this reason, and
/// the editor's own `mouse_left_down` honors it — without the same check here,
/// pressing a rendered code block's copy button tore the widget down before
/// the mouse up could complete the click, so it revealed source instead of
/// copying.
fn reveal_source_on_mouse_down(
    editor: WeakEntity<Editor>,
    start: Anchor,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| {
        if window.default_prevented() {
            return;
        }
        if reading::is_read(&editor, cx) {
            return reading::press_widget(&editor, window, cx);
        }
        editor
            .update(cx, |editor, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let offset = start.to_offset(&snapshot);
                editor.change_selections(clicked_in_sight(), window, cx, |selections| {
                    selections.select_ranges([offset..offset]);
                });
            })
            .log_err();
    }
}

/// Extensions of the files that are notes: what wikilinks resolve to and
/// the note graph draws. Quarto documents are Markdown with extras.
pub fn is_note_extension(extension: &str) -> bool {
    extension == "md" || extension == QUARTO_EXTENSION
}

mod aim;
mod ask_again;
mod before_edit;
mod beside;
mod block_edge;
mod blocks;
mod book_picture;
mod callout_block;
mod callout_text;
mod callout_title;
mod cell_bars;
mod cell_steps;
mod cell_text;
mod cells;
mod column;
mod comments;
mod copied_cells;
mod deleting;
mod diagram_tab;
mod display_lines;
mod embeds;
mod empty_rows;
mod equation_numbers;
mod extraction;
mod field_source;
mod folds;
mod formula_ink;
mod formula_text;
mod formulas;
mod found_piece;
mod frames_page;
mod heights;
mod held_space;
mod highlights;
mod level_text;
mod line_break;
mod line_pictures;
mod links;
mod list_hang;
mod markdown_block;
mod markers;
mod math_rows;
mod missing_links;
mod note_files;
mod note_menu;
mod note_style;
mod number_check;
mod open_row;
mod other_views;
mod page;
mod page_layer;
mod pdf_page;
mod pictures;
mod property_card;
mod question_strip;
mod quiet_letter;
mod references;
mod table_block;
mod tables;
/// How the question strip reads a note, for others that look for its questions.
pub mod question_text {
    pub use crate::question_strip::{
        Question, asks, fence_marker, heading, is_question_heading, names_solution, part_name,
        questions, unquoted,
    };
}
pub mod reading;
mod sections;
mod sheet;
mod spaces;
mod still_page;
mod svg_block;
mod table_arrows;
mod table_scroll;
mod title_press;

#[cfg(test)]
mod tests;
