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

use std::{cell::Cell, collections::BTreeMap, ops::Range, path::PathBuf, rc::Rc, sync::Arc};

use before_edit::SourceForCommand;
use block_edge::{
    Step, blocks_reached_by, return_keys_on, reveal_editable_blocks_toward,
    step_past_edge_widget_on,
};
use blocks::{AppliedBlock, apply_decorations};
use callout_block::{CalloutBody, CalloutBodyCache, CalloutParent, note_editor};
use cells::{
    TableUnitSelection, copy_selected_in_table, cut_selected_in_table, type_over_selected_cells,
};
use collections::{HashMap, HashSet};
use editor::{
    Addon, Editor, EditorEvent, RowMotion,
    display_map::{Concealment, CustomBlockId},
};
use embeds::{EmbedCache, EmbedKey, embed_state, evict_embeds};
use extraction::extract_markers;
use formulas::{MathCache, MathKey};
use gpui::{
    App, Context, Entity, Focusable as _, Resource, RetainAllImageCache, SharedString,
    Subscription, Task, Window, actions,
};
use highlights::{apply_emphasis_highlights, apply_heading_line_styles, recolor_highlights};
use keys::KeysAt;
use language::Capability;
use links::buffer_base_directory;
use markdown::Markdown;
use markers::{BlockRenderKind, MarkerSet};
use missing_links::MissingLinks;
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot};
use note_style::apply_note_font;
use project::PathChange;
use quiet_letter::QuietLetters;
use references::attach_citation_rendering;
use settings::{Settings, SettingsStore};
use sheet::{LastPiece, Sheet};
use still_page::RevealSignature;
use suzuri_note_text::is_picture_ending;
use table_block::TableCells;
use tables::{TableBoundary, TableCellPosition};
use text::Point;
use ui::prelude::*;
use util::ResultExt as _;

// What other crates use.
pub use ask_again::{AskMeLater, LineMark};
#[cfg(any(test, feature = "test-support"))]
pub use awaited::awaited;
pub use book_picture::only_picture;
pub use callout_block::{Excerpt, PageExcerpt, folded_on_page, quote_inset};
pub use callout_text::{callout_bodies, in_both};
pub use cells::leave_note_field;
pub use citations::{Bibliography, CitationCompletionProvider, CitationSemanticsProvider};
pub use covered::{
    Cover, CoverOf, CoveredBy, CoveredPart, NoteCovers, covered_files, covered_in_any_view,
    covered_in_view, is_anything_covered, is_note_partly_off_page, is_partly_off_page, lay_cover,
    note_is_covered, note_is_dark, text_is_covered,
};
pub use display_lines::unclosed_dollars;
pub use field_source::{FieldKind, open_kind};
pub use formula_ink::LitPart;
pub use formula_text::{
    CachedFormula, FormulaSizes, FormulaText, TextPart, cached_display_formula, display_formula,
    display_key, formula_in_text, formula_sizes, set_layer_formulas,
};
pub use found_piece::{FoundPiece, Lights, PieceFormulas, PieceInk, drawn_line};
#[cfg(any(test, feature = "test-support"))]
pub use frame_wait::have_boxes_come_late;
pub use frames_page::{ExportedPage, brackets_on_paper, words_on_paper};
pub use let_go::{PageClick, is_a_click, on_a_click, on_a_click_in_window};
pub use links::wikilink_link_text;
pub use note_files::{
    LinkedFile, files_by_name, find_linked_file, find_picture_of, link_files, search_root,
    searched_folder,
};
pub use note_style::{
    MarkdownHeadingStyle, MarkdownHeadingStyles, MarkdownLivePreviewSettings, note_font,
};
pub use other_views::{NoteKey, is_same_note, note_path};
pub use page::{
    BookStep, FigureOnPage, FormulaOnPage, TextOnPage, Thing, ThingKind, TintedBox, book_step,
    bounds_of, drawn_end, drawn_in, evening_line, evening_line_as_drawn, evening_line_at,
    evening_line_bounds, figures_on_page, formulas_on_page, line_cut_at, page_in_sight,
    text_on_page, thing_at, thing_containing, thing_nearest, thing_of_attention, things_on_page,
    tinted_boxes, toggle_callout_at,
};
pub use page_layer::{
    FootHeight, LayerElements, LayerOwner, LitFormula, PageLayer, RowLine, SheetToast, TextColumn,
    bring_to_foot, card_column, dismiss_above, dismiss_page_layer, drawn_beside, drawn_column,
    empty_column, foot_below_line, formula_em, has_page_layer, hint_words, layer_at_foot,
    layer_takes_click, light_formulas, margin_below, note_editors, prepare_for_study,
    set_page_layer, text_column, text_font,
};
/// For a picture of a note that another crate draws, so that the lamp lights it as on the page.
pub use pdf_viewer::lamp_pictures::{page_colors, paint_figure};
pub use pictures::picture_source;
pub use question_strip::{Question, questions as note_questions};
pub use reading::{
    MeantBy, RowMeant, choose_row, chosen_row, is_page_on_its_way, let_go_of_row, row_meant,
    uncover, was_pressed_when_chosen,
};
pub use room::LentRoom;
pub use sections::without_block_ids;
pub use sheet::{
    CoveredFormula, came_from_elsewhere, cover_below, covered_formula, covered_from,
    is_laid as sheet_is_laid, is_text_from_elsewhere, keep_drawn_at_cursor, lay_sheet,
    lay_sheet_again, lift_sheet, put_sheet_aside, show_and_cover_below, uncover_below,
    uncover_next,
};
pub use suzuri_note_text::WikilinkTarget;
pub use suzuri_note_text::is_note_ending as is_note_extension;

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

pub fn init(cx: &mut App) {
    cx.observe_new(register_editor).detach();
    covered::init(cx);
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

    let is_whole_note = editor.mode().is_full();
    let mut subscriptions = Vec::new();
    if is_whole_note {
        subscriptions.extend(reading::register_keys(editor, window, cx));
        subscriptions.extend(open_row::register(editor, cx));
        subscriptions.extend(cell_steps::register_note(editor, cx));
    }
    subscriptions.push(
        cx.subscribe_self(|editor, event: &EditorEvent, cx| match event {
            EditorEvent::Reparsed(_) => {
                heights::reparsed(editor);
                if !quiet_letter::can_wait(editor, cx) {
                    recompute(editor, cx);
                }
            }
            EditorEvent::TransactionBegun { transaction_id } => {
                if editor.buffer().read(cx).last_transaction_id(cx) == Some(*transaction_id) {
                    cell_steps::remember(editor, *transaction_id, None, cx);
                }
            }
            EditorEvent::Edited { transaction_id } => {
                // Consecutive letters can have been joined to the first step.
                if editor
                    .addon::<LivePreviewAddon>()
                    .is_some_and(|addon| addon.own_steps.contains_key(transaction_id))
                    && editor.buffer().read(cx).last_transaction_id(cx) == Some(*transaction_id)
                {
                    cell_steps::remember(editor, *transaction_id, None, cx);
                }
                cells::text_changed(editor, true, cx);
            }
            EditorEvent::SelectionsChanged { .. } => {
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                    let resizing = addon
                        .last_resize_at
                        .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500));
                    if !resizing {
                        addon.selected_image = None;
                    }
                }
                keys::selection_changed(editor, cx);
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
                cells::text_changed(editor, false, cx);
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
                    if covered::is_partly_off_page(editor) && is_live_preview_enabled(editor, cx) {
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

    subscriptions.push(keys::own_command::<editor::actions::Paste>(
        editor,
        cx,
        |weak, window, cx| {
            weak.update(cx, |editor, cx| {
                if copied_cells::paste_over_selected(editor, window, cx) {
                    return true;
                }
                let text = cx.read_from_clipboard().and_then(|item| item.text());
                type_over_selected_cells(editor, text.as_deref(), window, cx)
            })
            .unwrap_or(false)
        },
        |weak, _, window, cx| {
            weak.update(cx, |editor, cx| {
                // Saving a picture is part of pasting it, so it too must wait for the gate. It comes
                // before the room beside a drawing: a paste that fails leaves the note alone.
                let saved = editor::items::save_clipboard_image(editor, cx);
                if matches!(saved, editor::items::ImagePaste::NothingSaved) {
                    return true;
                }
                if let Some(copied) = cx.read_from_clipboard()
                    && (copied.text().is_some_and(|text| !text.is_empty())
                        || copied.entries().iter().any(|entry| {
                            matches!(entry, gpui::ClipboardEntry::Image(image) if !image.bytes.is_empty())
                        }))
                    && let Some(room) = beside::room_at_cursor(editor, cx)
                    && !(room.is_below && copied.text().is_some_and(|text| beside::goes_on(&text)))
                {
                    room.make(editor, window, cx);
                }
                let editor::items::ImagePaste::Saved(link) = saved else {
                    return false;
                };
                editor::items::paste_markdown(editor, link, window, cx);
                // The picture gets its height after the paste: show_pasted_caret keeps the caret
                // in sight as it comes, where a plain request is used up before that.
                let caret = editor.selections.newest_anchor().head();
                crate::reading::show_pasted_caret(editor, caret, cx);
                true
            })
            .unwrap_or(false)
        },
    ));

    subscriptions.extend([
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
    subscriptions.push(keys::own_command::<editor::actions::Cut>(
        editor,
        cx,
        cut_selected_in_table,
        |_, _, _, _| false,
    ));

    let weak_editor = cx.weak_entity();
    subscriptions.push(
        editor.register_action::<editor::actions::Cancel>(move |_, window, cx| {
            let cleared = weak_editor
                .update(cx, |editor, cx| keys::clear_selection(editor, window, cx))
                .unwrap_or(false);
            if !cleared {
                cx.propagate();
            }
        }),
    );

    subscriptions.extend([
        deleting::delete_character(editor, false, Editor::backspace, cx),
        deleting::delete_character(editor, true, Editor::delete, cx),
    ]);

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

    if is_whole_note {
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
    let drawn = callout
        .is_none()
        .then(|| other_views::Drawn::elsewhere(editor, cx))
        .flatten();
    let (image_cache, drawing_cache) = match drawn {
        Some(drawn) => (drawn.images, drawn.drawings),
        None => (
            RetainAllImageCache::new(cx),
            suzuri_ink::DrawingCache::new(cx),
        ),
    };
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
                semantics, &project, cx,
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
                        if is_picture_ending(extension) {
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
                    heights::invalidate(editor, |block| {
                        matches!(&block.image_file, Some(note_files::Lookup::Found(path))
                            if changed_images.contains(path))
                    });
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
    if is_whole_note {
        subscriptions.push(question_strip::attach(editor, cx));
        editor.set_wheel_stops_at_end(true);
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
    editor.register_addon(LivePreviewAddon {
        embed_keys: HashSet::default(),
        enabled_override: (!is_whole_note)
            .then_some(true)
            .or(quarantined.then_some(false)),
        note_font_family: None,
        covers: covered::Covers::default(),
        other_views: Default::default(),
        sheet: None,
        sheet_hint: None,
        sheet_stopped: None,
        sheet_aside: None,
        sheet_text: None,
        restoring_sheet: None,
        last_piece: None,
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
        open: None,
        open_table_left: Rc::default(),
        keys: keys::Keys::default(),
        cell_press: None,
        drag_source: None,
        drop_boundary: None,
        handle_press: None,
        source_revealed: None,
        last_resize_at: None,
        image_press: None,
        image_move: None,
        image_resize: None,
        callout_collapse: Vec::new(),
        inline_math: Vec::new(),
        math_keys: HashSet::default(),
        math_line_styles: BTreeMap::new(),
        reveal_requires_focus: !is_whole_note,
        in_project: editor.project().is_some(),
        excerpt: None,
        version_of: None,
        focused: false,
        focus_awaits_mouse_up: false,
        question_strip: Default::default(),
        ask_again: Default::default(),
        reading: reading::NoteReading::new(is_whole_note.then_some(window)),
        places: Default::default(),
        open_row: open_row::OpenRow::new(window),
        page_layer: Default::default(),
        covered_foot: Default::default(),
        layer_formulas: HashSet::default(),
        lit_formulas: Vec::new(),
        callout,
        _subscriptions: subscriptions,
    });

    if is_whole_note {
        other_views::take_covers(editor, window, cx);
        sheet::restore(editor, window, cx);
    }

    // The buffer may already be parsed by the time this editor is created, in
    // which case no `Reparsed` event will arrive; compute an initial pass.
    let weak_editor = cx.weak_entity();
    window.defer(cx, move |_window, cx| {
        weak_editor.update(cx, recompute).ok();
    });
}

struct LivePreviewAddon {
    excerpt: Option<Excerpt>,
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
    own_steps: HashMap<text::TransactionId, cell_steps::OwnStep>,
    open: Option<field_source::OpenField>,
    /// Where the table with an open cell starts, and how far it is from the left of the text.
    open_table_left: Rc<Cell<Option<(Anchor, Pixels)>>>,
    keys: keys::Keys,
    /// Table, cell and any note cursor to return to until mouse up.
    cell_press: Option<(Anchor, TableCellPosition, Option<(Anchor, usize)>)>,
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
    handle_press: Option<(Anchor, tables::TableUnit, gpui::Point<gpui::Pixels>)>,
    /// Block explicitly revealed via its `</>` button. Tables and images
    /// only show source through this, never from cursor overlap alone.
    source_revealed: Option<Range<Anchor>>,
    /// Keep the picture selected when its new width or position reaches the note.
    last_resize_at: Option<std::time::Instant>,
    /// The selections before pressing the picture and the line the reader took hold of.
    image_press: Option<(Arc<[language::Selection<Anchor>]>, String, usize)>,
    /// The image widget currently being dragged to a new position, with the
    /// row its line will land above (`None` while the pointer is outside the
    /// text area). Set from `on_drag_move`, consumed on mouse up.
    image_move: Option<(Range<Anchor>, Option<u32>)>,
    /// Width to show until the handle is released or Escape cancels the drag.
    image_resize: Option<(Range<Anchor>, u32)>,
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
    in_project: bool,
    /// The source note for an excerpt or an older version. See [`show_version_of`].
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
    covers: covered::Covers,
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
    sheet_hint: Option<std::cell::Cell<gpui::Pixels>>,
    /// Where a jump stopped at the edge of the sheet. The hint under it says so while the cursor
    /// is there.
    sheet_stopped: Option<Anchor>,
    /// The reader's sheet while another covers the note. See [`sheet::put_sheet_aside`].
    sheet_aside: Option<Sheet>,
    /// The text that the boundary of the sheet, laid or aside, was last found in.
    sheet_text: Option<MultiBufferSnapshot>,
    restoring_sheet: Option<(Anchor, Sheet)>,
    last_piece: Option<LastPiece>,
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
    fn refuses_command(
        &self,
        editor: &Editor,
        command: &dyn gpui::Action,
        window: &Window,
        cx: &App,
    ) -> bool {
        keys::refuses_command(editor, command, window, cx)
    }

    fn before_edit(&self) -> Option<editor::BeforeEdit> {
        (self.markers.is_some() && !self.reading.on)
            .then_some(before_edit::prepare_edit as editor::BeforeEdit)
    }

    fn before_selection(&self) -> Option<editor::BeforeSelection> {
        (self.markers.is_some() && !self.reading.on)
            .then_some(before_edit::prepare_selection as editor::BeforeSelection)
    }

    fn typed_text(&self) -> Option<editor::TypedText> {
        if !self.keys.in_note() {
            return Some(type_over_selected_cells);
        }
        if self.open_row.is_open() {
            return Some(open_row::type_in_formula);
        }
        Some(|editor, text, window, cx| {
            folds::open_at_cursors(editor, None, cx);
            beside::type_beside_widget(editor, text, window, cx);
            open_row::type_in_formula(editor, text, window, cx)
        })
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

    fn first_text_on_screen(&self) -> Option<editor::FirstTextOnScreen> {
        self.markers
            .is_some()
            .then_some(reading::first_text_on_screen as editor::FirstTextOnScreen)
    }

    fn before_layout(&self) -> Option<editor::BeforeLayout> {
        self.markers
            .as_ref()
            .map(|_| heights::before_layout as editor::BeforeLayout)
    }

    fn opening_changed(&self) {
        self.heights.opening_changed();
    }

    fn after_layout(&self) -> Option<editor::AfterLayout> {
        // The body of a callout is laid out with its note.
        self.callout.is_none().then_some(|editor, window, cx| {
            reading::remember_top(editor, window, cx);
        })
    }

    fn measured_text(
        &self,
        editor: &Editor,
        text: Anchor,
        inside: Option<(gpui::EntityId, Anchor)>,
        map: &editor::display_map::DisplaySnapshot,
        height: Pixels,
        window: &Window,
        cx: &mut App,
    ) -> Option<Range<f64>> {
        reading::measured_text(editor, text, inside, map, height, window, cx)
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

    fn file_to_rename(
        &self,
        editor: &Editor,
        at: Anchor,
        cx: &mut App,
    ) -> Option<Task<anyhow::Result<editor::FileRename>>> {
        rename_key::file_to_rename(editor, at, cx)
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

/// Draws an excerpt or an older version of `note` in a read-only editor.
/// Its pictures and links are those of the note, and no source opens at the cursor.
pub fn show_version_of(editor: &mut Editor, note: PathBuf, cx: &mut Context<Editor>) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.version_of = Some(note);
    }
    recompute(editor, cx);
}

/// [`show_version_of`] for an older version of the whole note. While anything of the note is covered
/// it shows none of its words: no rule can say which of them would tell what is covered.
pub fn show_older_version(
    editor: &mut Editor,
    note: PathBuf,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    covered::remember_older_version(editor, &note, cx);
    show_version_of(editor, note, cx);
    other_views::follow(editor, window, cx);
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
    // A lock may have arrived with the last letter. Keep the field on screen
    // until its words reach the note or the writer gives them up.
    let renders = addon.open.is_some()
        || !editor.mode().is_full()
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
        // Keep a note cached while its source is revealed, and when its link is
        // gone: an undo brings that back, and the text below would jump while the
        // note is read again. Do not retain its text for the rest of the session
        // after the last reader closes.
        let directory = buffer_base_directory(editor, cx);
        let mut keys = markers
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
        // Read each of them while its source shows, or all below would jump when
        // it is drawn. Half of a name that is being typed is no note to read.
        if !editor.buffer().read(cx).read(cx).is_dirty() {
            for key in &keys {
                embed_state(key.clone(), editor.project().cloned(), cx.weak_entity(), cx);
            }
        }
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            let cache = cx.default_global::<EmbedCache>();
            if markers.is_some() {
                let read = |key: &&EmbedKey| cache.entries.contains_key(*key);
                keys.extend(addon.embed_keys.iter().filter(read).cloned());
            }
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
    covered::put_sheet(editor, cx);
    apply_decorations(editor, cx);
    ask_again::refresh(editor, cx);
    reading::mark_matches(editor, cx);
    quiet_letter::note_was_read(editor, cx);
}

fn leave_formula_cursor(editor: &mut Editor, cx: &mut Context<Editor>) {
    if held_space::writes_in_formula(editor, cx) {
        keys::set(editor, KeysAt::Nowhere, cx);
    }
}

/// How the page follows a cursor that a click has put into something drawn, whose source comes in
/// its place: not at all, unless that has moved the cursor out of the window.
fn clicked_in_sight() -> editor::SelectionEffects {
    editor::SelectionEffects::scroll(editor::scroll::Autoscroll::in_sight())
}

mod aim;
mod ask_again;
#[cfg(any(test, feature = "test-support"))]
mod awaited;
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
mod covered;
mod deleting;
mod diagram_tab;
mod display_lines;
mod embeds;
mod equation_numbers;
mod extraction;
mod field_source;
mod folds;
mod formula_ink;
mod formula_text;
mod formulas;
mod found_piece;
mod frame_wait;
mod frames_page;
mod heights;
mod held_space;
mod highlights;
mod keys;
mod let_go;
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
mod rename_key;
mod table_block;
mod tables;
/// How the question strip reads a note, for others that look for its questions.
pub mod question_text {
    pub use crate::question_strip::{
        Question, asks, fence_marker, heading, holds_answer, is_question_heading, names_solution,
        part_name, questions, unquoted,
    };
}
pub mod reading;
mod room;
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
