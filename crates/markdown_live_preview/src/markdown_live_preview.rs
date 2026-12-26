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
    sync::{Arc, LazyLock},
};

use collections::{HashMap, HashSet};
use editor::{
    Addon, Editor, EditorEvent, EditorMode, FoldPlaceholder, HighlightKey, RowHighlightOptions,
    RowMotion,
    display_map::{
        BlockId, BlockPlacement, BlockProperties, BlockStyle, Concealment, CustomBlockId,
        RenderBlock,
    },
};
use gpui::{
    Action, App, AppContext as _, ClipboardItem, Context, Edges, ElementId, Empty, Entity,
    Focusable as _, Font, FontWeight, HighlightStyle, Hsla, ImageSource, IntoElement, MouseButton,
    MouseDownEvent, Resource, RetainAllImageCache, SharedString, SharedUri, StrikethroughStyle,
    Subscription, TextStyleRefinement, UnderlineStyle, WeakEntity, Window, actions, rems,
};
use language::{
    Buffer, Capability, Language, LanguageName, LanguageRegistry, Selection, SelectionGoal,
    language_settings::SoftWrap,
};
use markdown::{HeadingLevelStyles, Markdown, MarkdownElement, MarkdownFont, MarkdownStyle};
use math_render::{MathStyle, MathTheme, NumbersPlace, RowPlace};
use multi_buffer::{
    Anchor, MultiBuffer, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _,
    ToPoint as _,
};
use pdf_viewer::lamp_pictures;
use project::{PathChange, Project, ProjectPath};
use sections::OwnSection;
use settings::{IntoGpui as _, RegisterSetting, Settings, SettingsStore};
use text::Point;
use ui::{Checkbox, ContextMenu, ContextMenuEntry, ToggleState, prelude::*};
use util::ResultExt as _;

use aim::{DrawnFormula, OnFormulaPress, PressedSign};
pub use ask_again::{AskMeLater, LineMark};
use before_edit::SourceForCommand;
use beside::Beside;
pub use book_picture::only_picture;
use callout_title::CalloutTitle;
use cell_text::{CellSegment, split_cell_math};
use column::TextRoom;
pub use display_lines::unclosed_dollars;
use display_lines::{DisplayLine, display_line, is_list_marks, pair_signs};
use formula_ink::FormulaInk;
pub use formula_ink::LitPart;
pub use formula_text::{
    CachedFormula, FormulaSizes, FormulaText, TextPart, cached_display_formula, display_formula,
    formula_in_text, formula_sizes, set_layer_formulas,
};
pub use found_piece::{FoundPiece, Lights, PieceFormulas, PieceInk, drawn_line};
pub use frames_page::{ExportedPage, brackets_on_paper, words_on_paper};
use missing_links::{MissingLinks, say_missing};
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
    measures::{CODE_SCALE, Measures, TABLE_HEADER_WEIGHT},
    page::{Look, Typesetting},
};
pub use sections::without_block_ids;
pub use sheet::{
    CoveredFormula, came_from_elsewhere, cover_below, covered_formula, covered_from,
    is_laid as sheet_is_laid, is_text_from_elsewhere, keep_drawn_at_cursor, lay_sheet,
    lay_sheet_again, lift_sheet, put_sheet_aside, show_and_cover_below, uncover_below,
    uncover_next,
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
use still_page::{FormulaDrawing, LastDrawing, RevealSignature, reveal_signature};
use title_press::DrawnTitle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkdownHeadingStyle {
    pub font_size: f32,
    pub font_weight: FontWeight,
}

impl MarkdownHeadingStyle {
    fn with_content(self, content: Option<settings::MarkdownHeadingStyleSettingsContent>) -> Self {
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
    fn for_level(self, level: u8) -> MarkdownHeadingStyle {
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
const HEADING_LINE_HEIGHT_MULTIPLIER: f32 = 1.25;

#[derive(Clone, Copy, Debug, PartialEq)]
struct HeadingMetrics {
    text: MarkdownHeadingStyle,
    font_size: gpui::Pixels,
    content_line_height: gpui::Pixels,
}

fn heading_metrics(level: Option<u8>, cx: &App) -> HeadingMetrics {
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

fn heading_visual_rows(level: Option<u8>, cx: &App) -> f32 {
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

pub fn init(cx: &mut App) {
    cx.observe_new(register_editor).detach();
    held_space::init(cx);
    reading::init(cx);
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
fn inline_code_font_family(look: Look, cx: &App) -> Option<&'static str> {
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
fn apply_note_font(editor: &mut Editor, rendering: bool, cx: &mut Context<Editor>) {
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
                    addon.cursor_left_behind = false;
                }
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

fn reveal_editable_blocks_toward(editor: &mut Editor, upward: bool, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let candidates = addon.editable_replacement_blocks();
    if candidates.is_empty() {
        return;
    }
    let snapshot = editor.display_snapshot(cx);
    let head_rows = editor
        .selections
        .all::<Point>(&snapshot)
        .into_iter()
        .map(|selection| selection.head().row)
        .collect::<Vec<_>>();
    let reveal = candidates
        .into_iter()
        .filter_map(|(range, id)| {
            let start = range.start.to_point(&snapshot).row;
            let end = range.end.to_point(&snapshot).row;
            head_rows
                .iter()
                .any(|head| if upward { start <= *head } else { end >= *head })
                .then_some(id)
        })
        .collect::<HashSet<_>>();
    if !reveal.is_empty() {
        editor.remove_blocks(reveal, None, cx);
    }
}

/// A step of the cursor by a letter or a line.
#[derive(Clone, Copy)]
struct Step {
    onward: bool,
    extends_selection: bool,
}

impl Step {
    const ONWARD: Self = Self {
        onward: true,
        extends_selection: false,
    };
    const BACK: Self = Self {
        onward: false,
        extends_selection: false,
    };

    fn extending(self) -> Self {
        Self {
            extends_selection: true,
            ..self
        }
    }
}

/// At an edge a motion can return to the cursor without changing the selection.
fn return_keys_to_cursor(editor: &mut Editor) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.cursor_left_behind = false;
    }
}

fn return_keys_on<A: Action>(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak = cx.weak_entity();
    editor.register_action::<A>(move |_, _, cx| {
        weak.update(cx, |editor, _| return_keys_to_cursor(editor))
            .log_err();
        cx.propagate();
    })
}

fn step_past_edge_widget_on<A: Action>(
    step: Step,
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<A>(move |_, window, cx| {
        let is_vertical = [
            TypeId::of::<zed_actions::editor::MoveUp>(),
            TypeId::of::<zed_actions::editor::MoveDown>(),
            TypeId::of::<editor::actions::SelectUp>(),
            TypeId::of::<editor::actions::SelectDown>(),
        ]
        .contains(&TypeId::of::<A>());
        let mut cell = None;
        let is_done = weak_editor
            .update(cx, |editor, cx| {
                return_keys_to_cursor(editor);
                if let Some(table) = table_reached(step, is_vertical, editor, cx) {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    if step.extends_selection {
                        // Shift selects the drawing, leaving the keys in the note.
                        let mut selection = editor
                            .selections
                            .newest_anchor()
                            .map(|anchor| anchor.to_offset(&snapshot));
                        let end = if step.onward { table.end } else { table.start };
                        selection.set_head(end.to_offset(&snapshot), language::SelectionGoal::None);
                        editor.change_selections(Default::default(), window, cx, |s| {
                            s.select(vec![selection])
                        });
                        return true;
                    }
                    cell = cell_to_enter(table.start, step.onward, &snapshot);
                }
                cell.is_some() || step_past_edge_widget(step, editor, window, cx)
            })
            .unwrap_or(false);
        if let Some(cell) = cell {
            table_arrows::enter(&weak_editor, cell, step.onward, window, cx);
        } else if !is_done {
            cx.propagate();
        }
    })
}

/// To the editor a widget is one place, and a step from it goes to the row
/// beside it. One that stays drawn with the cursor on it has no such row at an
/// end of the note, so there the step is to the other end of its source.
///
/// Returns false if that is not where all the selections are.
fn step_past_edge_widget(
    step: Step,
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return false;
    };
    // What the sheet covers is on the last row, and only the reader lifts it.
    // In a notebook a step with nowhere left to go is for the next cell.
    if addon.sheet.is_some() || addon.reveal_requires_focus {
        return false;
    }
    let widgets = addon
        .applied_blocks
        .iter()
        .filter(|block| !block.below && block.kind.stays_drawn_when_selected())
        .map(|block| (block.range.clone(), block.block_id))
        .collect::<Vec<_>>();
    if widgets.is_empty() {
        return false;
    }
    let display_snapshot = editor.display_snapshot(cx);
    let snapshot = display_snapshot.buffer_snapshot();
    let last_row = display_snapshot.max_point().row().0;
    let mut edge_widgets = Vec::new();
    for (range, id) in widgets {
        let Some(row) = editor.row_for_block(id, cx) else {
            continue;
        };
        let Some(block) = display_snapshot.block_for_id(BlockId::Custom(id)) else {
            continue;
        };
        let is_first = row.0 == 0;
        let is_last = row.0.saturating_add(block.height()) > last_row;
        let is_on_edge = if step.onward { is_last } else { is_first };
        // From the last one there is a row to go back to, but a step that
        // extends the selection first gives back the widget it took in.
        let only_gives_back = !is_on_edge && is_last && step.extends_selection;
        if is_on_edge || only_gives_back {
            let end_row = range.end.to_point(snapshot).row;
            let end = Point::new(end_row, snapshot.line_len(MultiBufferRow(end_row)));
            edge_widgets.push((
                range.start.to_offset(snapshot)..end.to_offset(snapshot),
                only_gives_back,
            ));
        }
    }
    if edge_widgets.is_empty() {
        return false;
    }

    let mut selections = editor
        .selections
        .disjoint_anchors()
        .iter()
        .chain(editor.selections.pending_anchor())
        .map(|selection| selection.map(|anchor| anchor.to_offset(snapshot)))
        .collect::<Vec<_>>();
    let mut is_moved = false;
    for selection in &mut selections {
        let from = if step.extends_selection {
            selection.head()
        } else if step.onward {
            selection.end
        } else {
            selection.start
        };
        let Some((widget, _)) = edge_widgets.iter().find(|(widget, only_gives_back)| {
            let has_taken_in = from > widget.start && !selection.reversed && !selection.is_empty();
            widget.start <= from && from <= widget.end && (!only_gives_back || has_taken_in)
        }) else {
            return false;
        };
        let to = if step.onward {
            widget.end
        } else {
            widget.start
        };
        is_moved |= from != to || (!step.extends_selection && !selection.is_empty());
        if step.extends_selection {
            selection.set_head(to, SelectionGoal::None);
        } else {
            selection.collapse_to(to, SelectionGoal::None);
        }
    }
    if is_moved {
        editor.change_selections(Default::default(), window, cx, |selected| {
            selected.select(selections);
        });
    }
    // The far end is the near one to the editor, so it would lead back there.
    // Only a step back from the start of the note is left to whatever is next.
    is_moved || step.onward || step.extends_selection
}

/// The near end of a table, when the next step reaches it.
fn table_reached(
    step: Step,
    is_vertical: bool,
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> Option<Range<Anchor>> {
    use editor::{DisplayPoint, RowExt as _, display_map::ToDisplayPoint as _, movement};

    if editor.selections.count() != 1 {
        return None;
    }
    let addon = editor.addon::<LivePreviewAddon>()?;
    // As in `step_past_edge_widget`.
    if addon.sheet.is_some()
        || addon.reveal_requires_focus
        || addon.reading.on
        || editor.read_only(cx)
    {
        return None;
    }
    let tables = addon
        .applied_blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockRenderKind::Table(_)))
        .map(|block| block.range.clone())
        .collect::<Vec<_>>();
    if tables.is_empty() {
        return None;
    }
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    let selection = editor.selections.newest_anchor();
    let cursor = selection.head().to_point(snapshot);
    if selection.tail().to_point(snapshot) != cursor
        && (!step.extends_selection || step.onward == selection.reversed)
    {
        return None;
    }
    // Leaving the outermost cell at an end of the note parks the cursor
    // on that end of the table itself. A step back has no row to cross.
    let edge = if step.onward {
        Point::zero()
    } else {
        snapshot.max_point()
    };
    let table = if cursor == edge {
        tables.iter().find(|table| {
            let at = if step.onward { table.start } else { table.end };
            at.to_point(snapshot) == edge
        })
    } else {
        None
    }
    .or_else(|| {
        let from = cursor.to_display_point(&map);
        let to = match (is_vertical, step.onward) {
            (true, true) => DisplayPoint::new(from.row().next_row(), 0),
            (true, false) => DisplayPoint::new(from.row().previous_row(), 0),
            (false, true) => movement::right(&map, from),
            (false, false) => movement::left(&map, from),
        };
        if to.row() == from.row() || to.row() > map.max_point().row() {
            return None;
        }
        let reached = map.display_point_to_point(to, text::Bias::Left);
        tables.iter().find(|table| {
            let rows = table.start.to_point(snapshot).row..=table.end.to_point(snapshot).row;
            rows.contains(&reached.row) && !rows.contains(&cursor.row)
        })
    })?;
    Some(table.clone())
}

fn cell_to_enter(
    start: Anchor,
    onward: bool,
    snapshot: &MultiBufferSnapshot,
) -> Option<Range<Anchor>> {
    let (_, structure) = parse_table_at(snapshot, start.to_offset(snapshot))?;
    let mut cells = structure
        .cells_in_order()
        .into_iter()
        .filter(|cell| *cell != (Anchor::Min..Anchor::Min));
    if onward {
        cells.next()
    } else {
        cells.next_back()
    }
}

/// Where a motion of `selection` starts. In Vim's visual mode that is on the
/// last character selected and not after it.
fn motion_head(
    selection: &Selection<Point>,
    is_inclusive: bool,
    snapshot: &MultiBufferSnapshot,
) -> Point {
    let head = selection.head();
    if !is_inclusive || selection.reversed || selection.is_empty() {
        head
    } else if head.column > 0 {
        snapshot.clip_point(Point::new(head.row, head.column - 1), text::Bias::Left)
    } else {
        let row = head.row.saturating_sub(1);
        Point::new(row, snapshot.line_len(MultiBufferRow(row)))
    }
}

/// Which of `candidates` a motion from the selections lands in.
fn blocks_reached_by(
    motion: RowMotion,
    candidates: Vec<(Range<Anchor>, CustomBlockId)>,
    editor: &Editor,
    cx: &mut Context<Editor>,
) -> Vec<CustomBlockId> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let snapshot = editor.display_snapshot(cx);
    // Where the selections are in the source. To the editor one that ends where
    // a widget starts takes in all of it.
    let selections = editor
        .selections
        .disjoint_anchors()
        .iter()
        .chain(editor.selections.pending_anchor())
        .map(|selection| selection.map(|anchor| anchor.to_point(snapshot.buffer_snapshot())))
        .collect::<Vec<_>>();
    match motion {
        RowMotion::Vertical {
            row_delta,
            display_lines,
            inclusive_selection,
        } => {
            if row_delta == 0 {
                return Vec::new();
            }
            let fold_row = |point: Point, bias: text::Bias| {
                snapshot
                    .fold_snapshot()
                    .to_fold_point(snapshot.inlay_snapshot().to_inlay_point(point), bias)
                    .row()
            };
            let targets = selections
                .into_iter()
                .map(|selection| {
                    let head =
                        motion_head(&selection, inclusive_selection, snapshot.buffer_snapshot());
                    let (row, max_row) = if display_lines {
                        (
                            snapshot
                                .point_to_display_point(head, text::Bias::Left)
                                .row()
                                .0,
                            snapshot.max_point().row().0,
                        )
                    } else {
                        (
                            fold_row(head, text::Bias::Left),
                            snapshot.fold_snapshot().max_point().row(),
                        )
                    };
                    i64::from(row)
                        .saturating_add(row_delta)
                        .clamp(0, i64::from(max_row)) as u32
                })
                .collect::<Vec<_>>();
            candidates
                .into_iter()
                .filter_map(|(range, id)| {
                    let lands_inside = if display_lines {
                        let row = editor.row_for_block(id, cx)?;
                        let block = snapshot.block_for_id(BlockId::Custom(id))?;
                        let end = row.0.saturating_add(block.height());
                        targets
                            .iter()
                            .any(|target| *target >= row.0 && *target < end)
                    } else {
                        let start = fold_row(range.start.to_point(&snapshot), text::Bias::Left);
                        let end = fold_row(range.end.to_point(&snapshot), text::Bias::Right);
                        targets
                            .iter()
                            .any(|target| *target >= start && *target <= end)
                    };
                    lands_inside.then_some(id)
                })
                .collect()
        }
        RowMotion::Linewise { rows } => {
            let ranges = selections
                .into_iter()
                .map(|selection| {
                    let end_row = if !selection.is_empty() && selection.end.column == 0 {
                        selection.end.row.saturating_sub(1)
                    } else {
                        selection.end.row
                    };
                    selection.start.row..=end_row.saturating_add(rows)
                })
                .collect::<Vec<_>>();
            candidates
                .into_iter()
                .filter_map(|(range, id)| {
                    let start = range.start.to_point(&snapshot).row;
                    let end = range.end.to_point(&snapshot).row;
                    ranges
                        .iter()
                        .any(|range| start <= *range.end() && end >= *range.start())
                        .then_some(id)
                })
                .collect()
        }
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

struct MarkerSet {
    /// The note as it was read around its empty table rows, if there are any.
    read_again: Option<empty_rows::ReadAgain>,
    inline: Vec<InlineMarker>,
    blocks: Vec<BlockMarker>,
    /// Those with text beside them, which is not replaced: they are drawn under it. In the order
    /// of the note.
    pictures: Vec<BlockMarker>,
    /// The heading block that names the reference list, when the note has
    /// one; `attach_references_block` turns it into the rendered list.
    references_heading: Option<Range<Anchor>>,
    /// Ranges that get an always-on strikethrough text decoration: themes
    /// color `~~struck~~` spans but do not apply the actual line-through, and
    /// with the delimiters hidden there would otherwise be no visual cue.
    strikethrough: Vec<Range<Anchor>>,
    /// Emphasis content, restyled preview-like (plain text color, true
    /// italic/bold) instead of source-mode syntax-highlight colors.
    italic: Vec<Range<Anchor>>,
    bold: Vec<Range<Anchor>>,
    false_emphasis: Vec<Range<Anchor>>,
    /// Link text, restyled to upright accent color so links read as
    /// clickable color while italics remain the only slanted text.
    link_text: Vec<Range<Anchor>>,
    /// All `[label]: url` reference definitions in the document, appended to
    /// each widget's mini-document so reference links and images resolve.
    definitions: String,
    /// Definition lines are muted: the preview hides them entirely, but
    /// invisible text is confusing in an editor, so they recede instead.
    definition_ranges: Vec<Range<Anchor>>,
    /// Ordered-list markers, restyled to the plain text color for
    /// consistency with bullet glyphs.
    ordered_markers: Vec<Range<Anchor>>,
    /// In the order of the note, each before the items in it.
    list_items: Vec<reading::page::ListItem>,
    /// Code that is one by the spaces before it, without a fence.
    indented_code: Vec<Range<Anchor>>,
    /// Pandoc-style citation keys (`@key` including the `@`), styled as
    /// reference chips once the surrounding brackets are concealed.
    citations: Vec<Range<Anchor>>,
    /// Whole bracketed citation groups (`[...]` inclusive). A citation is
    /// inserted as one token through completion, so backspacing at a group's
    /// end (or forward-deleting at its start) removes the whole group.
    citation_groups: Vec<Range<Anchor>>,
    /// Bare in-text citation keys (`@key` outside any brackets). Pandoc
    /// treats these as citations exactly like bracketed ones, and so does
    /// the styling: chip when the key resolves, red flag when it does not.
    /// The flagging only starts once the vault has a bibliography with
    /// entries, which is what keeps `@handles` in bib-less prose unflagged.
    bare_citations: Vec<Range<Anchor>>,
    /// Bodies of Obsidian `==highlight==` marks, painted with a highlighter
    /// background once the `==` delimiters are concealed.
    highlights: Vec<Range<Anchor>>,
    /// Obsidian tags (`#tag`, `#area/topic`), styled as chips. Unlike the
    /// other inline constructs a tag has no syntax to hide: the `#` is part
    /// of the tag's name, so it is styled in place rather than concealed.
    tags: Vec<Range<Anchor>>,
    /// Inline code content (between the backticks), styled like the
    /// preview's pill: plain text color on a faint background.
    code: Vec<Range<Anchor>>,
    /// Line breaks inside a paragraph that markdown reads as a space, each
    /// with the indentation that follows it. Joined for display only where
    /// the editor stands in for a rendered document; see
    /// [`reveal_source_only_while_focused`].
    soft_breaks: Vec<Range<Anchor>>,
    /// The whole note, which a body holding part of it needs to draw a
    /// section of it. Empty unless something here embeds one.
    note_text: SharedString,
    /// The sections of the note that `![[#Heading]]` embeds here name, by
    /// what follows the `#`.
    own_sections: HashMap<String, OwnSection>,
    /// The comments and block ids, sorted, each with the newline that goes
    /// with it. A widget drawn from its source leaves them out.
    hidden: Vec<Range<Anchor>>,
}

#[derive(Clone)]
struct InlineMarker {
    range: Range<Anchor>,
    kind: InlineKind,
}

impl InlineMarker {
    /// The text that shows the marker's source while the selection touches it:
    /// the enclosing construct, or for list markers the marker itself, leaving
    /// the rest of the line rendered.
    fn reveal_span(&self) -> &Range<Anchor> {
        match &self.kind {
            InlineKind::Hide { reveal_span, .. } | InlineKind::LineBreak { reveal_span, .. } => {
                reveal_span
            }
            // Math reveals when the selection touches the formula, so putting
            // the cursor in it hands back the LaTeX to edit.
            InlineKind::Bullet
            | InlineKind::Checkbox { .. }
            | InlineKind::Footnote { .. }
            | InlineKind::Link { .. }
            | InlineKind::Citation { .. }
            | InlineKind::Math { .. } => &self.range,
        }
    }
}

#[derive(Clone)]
enum InlineKind {
    /// Pure syntax to hide: emphasis delimiters, backticks, link brackets and
    /// destinations, etc. Reveals when the selection touches the enclosing
    /// construct (per-token reveal), not the whole line.
    Hide {
        /// The whole construct (e.g. `**bold**` including delimiters); the
        /// marker reveals when the selection touches this span.
        reveal_span: Range<Anchor>,
        /// Leave escapes visible while writing, including unmatched math delimiters.
        reading_only: bool,
    },
    /// `<br>` and the space after it, which ends its row. See `line_break`.
    LineBreak {
        /// The line of the file: the mark shows while that one is edited.
        reveal_span: Range<Anchor>,
        /// Its `>`, which ends the row where the mark shows.
        close: Range<Anchor>,
        /// Not where the line of the file ends right after it anyway.
        breaks: bool,
    },
    /// An unordered list marker, rendered as a bullet glyph.
    Bullet,
    /// A task list marker (`- [ ]` / `- [x]`), rendered as a clickable checkbox.
    Checkbox {
        checked: bool,
        /// The range of the `[ ]`/`[x]` marker itself, edited on toggle.
        marker_range: Range<Anchor>,
    },
    /// A footnote reference (`[^label]`), rendered as a raised chip carrying
    /// the label, the way a preview renders a superscript marker.
    Footnote {
        label: SharedString,
        is_definition: bool,
    },
    /// A link rendered as its display text, opening its target on a plain
    /// click the way Obsidian's live preview does. The whole construct is
    /// concealed rather than just its syntax so the text can own the click;
    /// putting the cursor next to it hands back the raw markdown to edit.
    Link {
        destination: LinkDestination,
        label: SharedString,
    },
    /// A citation group (`[@key, p. 3; @other]` or a bare `@key`) rendered as
    /// the note's CSL style's in-text form, `(Vaswani et al., 2017, p. 3)` or
    /// `[1]`. The whole group is concealed; touching it hands back the
    /// source with its key chips.
    Citation { rendered: SharedString },
    /// A LaTeX formula (`$x$` or `$$x$$`), rendered as a typeset image.
    ///
    /// Rendering is asynchronous, so the placeholder reads whatever the shared
    /// [`MathCache`] holds for `source`; until that resolves it falls back to
    /// the LaTeX source, which is also what a formula that fails to parse keeps
    /// showing.
    Math {
        source: SharedString,
        style: MathStyle,
    },
}

/// Where a clickable link leads.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum LinkDestination {
    /// What follows `[[` up to the alias pipe: a note name, with its
    /// `#heading` part if any, resolved against the whole project.
    Wikilink(SharedString),
    /// A markdown link's destination: a URL, or a path relative to the note.
    Markdown(SharedString),
}

struct BlockMarker {
    range: Range<Anchor>,
    height_estimate: u32,
    kind: BlockRenderKind,
    /// Leading-whitespace columns of the first line, so nested widgets (e.g.
    /// a code block inside a list item) keep their indentation.
    indent_columns: u32,
    /// What a display formula last drew. Handed from marker to marker as the
    /// source is edited, see [`still_page::keep_formulas`].
    last_drawing: LastDrawing,
    /// A display formula whose source does not read as one for the moment. It
    /// is drawn only under its source, never in place of it.
    held: bool,
}

/// The warning under a References list, with a link to what fixes it.
#[derive(Clone, PartialEq)]
struct ReferencesNote {
    text: SharedString,
    link_label: SharedString,
    url: SharedString,
}

#[derive(Clone, PartialEq)]
enum BlockRenderKind {
    /// Rendered through `MarkdownElement`.
    Markdown,
    /// A plain block quote (`> text`), rendered with a body editor so formulas,
    /// tables, and nested callouts work inside it.
    Quote,
    /// An ATX heading. It stays rendered when selected, showing its raw
    /// source inside the styled block so keyboard navigation does not collapse
    /// the heading back to an ordinary editor line.
    Heading { level: u8 },
    /// A horizontal rule, rendered as a plain divider: a lone `---` fed to
    /// the markdown parser would be misread as a frontmatter opener.
    Rule,
    /// YAML/TOML frontmatter, rendered as a compact properties card instead
    /// of the markdown crate's oversized metadata table.
    Frontmatter,
    /// A pipe table rendered as an editable grid: clicking a cell mounts a
    /// single-line editor over it, and structural buttons add rows/columns.
    Table(TableStructure),
    /// A standalone image, width-capped and honoring Obsidian's
    /// `![alt|640](path)` size syntax. When the destination is known the
    /// widget renders a bare image element (which the selection border hugs
    /// exactly), as it does for a reference-style image once its label is
    /// looked up; one with an undefined label falls back to the markdown
    /// renderer.
    Image {
        wish: frames_page::PageWish,
        destination: Option<String>,
        alt: String,
    },
    /// A drawing that is written in the note, `<svg>…</svg>`.
    Svg,
    /// A page of a PDF, counted from 0 (`![[sheet.pdf#page=3|400]]`).
    PdfPage {
        target: String,
        page_index: usize,
        whole_file: bool,
        display_width: Option<f32>,
    },
    /// A page of drawings with a slider, or the line that stands for a page
    /// without them.
    SliderPage(frames_page::PageLine),
    /// An Obsidian note transclusion (`![[Note]]`, `![[Note#Heading]]`),
    /// rendered as a card holding the target note's markdown. The body is
    /// loaded asynchronously and reaches the widget through [`EmbedCache`].
    /// An empty target is the note itself, whose text is already at hand.
    Embed {
        target: String,
        section: Option<String>,
    },
    /// An Obsidian callout (`> [!note] Title`), rendered as a title line with
    /// its body under it. `collapse` carries what the `+`/`-` suffix asked
    /// for: `None` when the callout is not collapsible at all.
    Callout {
        kind: CalloutKind,
        title: String,
        collapse: Option<bool>,
        syntax: CalloutSyntax,
    },
    /// A `References` (or `Bibliography`) heading, rendered together with the
    /// reference-list entries for every work the note cites, formatted in
    /// the note's CSL style. Each item is `(key, rendered text)`.
    References {
        items: Vec<(SharedString, SharedString)>,
        /// A line under the list, e.g. that the frontmatter names a style
        /// that is not bundled and APA is showing instead.
        note: Option<ReferencesNote>,
    },
    /// Display math (`$$...$$` alone on its lines), rendered as a centered
    /// typeset formula. Unlike other blocks, revealing its source does not
    /// remove the widget: the rendering stays below the source lines and
    /// live-updates while the formula is edited, following Obsidian.
    Math {
        /// The LaTeX between the delimiters.
        source: String,
    },
}

impl BlockRenderKind {
    /// Whether the widget stays when the selection reaches its lines. These
    /// are edited in place, and show their source only on request.
    fn stays_drawn_when_selected(&self) -> bool {
        matches!(
            self,
            Self::Table(_) | Self::Image { .. } | Self::Svg | Self::Frontmatter
        )
    }
}

/// Obsidian's callout types, collapsed onto the handful of visual treatments
/// they actually have. Its full alias list maps many names onto one look —
/// `tip`, `hint`, and `important` are the same callout — so this models the
/// looks and resolves aliases into them.
///
/// An unrecognized type deliberately renders as `Note` rather than falling
/// back to a plain quote: a vault full of `[!recipe]` callouts should still
/// read as callouts.
/// How a callout is written, which decides how its body is cut out of its
/// source.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CalloutSyntax {
    /// Obsidian's `> [!type] Title` block quote.
    Quote,
    /// Quarto's fenced div, `::: {.callout-type}` … `:::`. Quarto takes the
    /// title from a leading heading in the body when no `title=` is given,
    /// and that heading then leaves the body.
    QuartoDiv { title_from_heading: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CalloutKind {
    Note,
    Info,
    Abstract,
    Todo,
    Tip,
    Success,
    Question,
    Warning,
    Failure,
    Bug,
    Danger,
    Example,
    Quote,
}

impl CalloutKind {
    fn from_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "abstract" | "summary" | "tldr" => Self::Abstract,
            "todo" => Self::Todo,
            "tip" | "hint" | "important" => Self::Tip,
            "success" | "check" | "done" => Self::Success,
            "question" | "help" | "faq" => Self::Question,
            "warning" | "caution" | "attention" => Self::Warning,
            "failure" | "fail" | "missing" => Self::Failure,
            "bug" => Self::Bug,
            "info" => Self::Info,
            "danger" | "error" => Self::Danger,
            "example" => Self::Example,
            "quote" | "cite" => Self::Quote,
            _ => Self::Note,
        }
    }

    /// Quarto's five callout types. They share names with Obsidian's but
    /// not looks: Quarto draws `important` red, where Obsidian treats it as
    /// a tip, and `caution` orange like a warning.
    fn from_quarto_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "important" => Self::Danger,
            "caution" => Self::Warning,
            other => Self::from_name(other),
        }
    }

    /// Whether the callout keeps its color and weight when folded, so that a
    /// warning is not passed over in a page of quiet titles.
    fn is_alert(self) -> bool {
        matches!(
            self,
            Self::Warning | Self::Failure | Self::Bug | Self::Danger
        )
    }

    fn title_color(self, collapsed: bool, cx: &App) -> Hsla {
        match self {
            Self::Warning => cx.theme().status().warning,
            Self::Failure | Self::Bug | Self::Danger => cx.theme().status().error,
            _ if collapsed => cx.theme().colors().text_muted,
            _ => cx.theme().colors().editor_foreground,
        }
    }

    /// Formula summaries are written as abstracts, and are set apart from the
    /// argument around them even at the top level.
    fn has_side_line(self) -> bool {
        matches!(self, Self::Abstract)
    }

    /// What Obsidian titles an untitled callout: the type's own name.
    fn default_title(self) -> &'static str {
        match self {
            Self::Note | Self::Info => "Note",
            Self::Abstract => "Abstract",
            Self::Todo => "Todo",
            Self::Tip => "Tip",
            Self::Success => "Success",
            Self::Question => "Question",
            Self::Warning => "Warning",
            Self::Failure | Self::Bug => "Failure",
            Self::Danger => "Danger",
            Self::Example => "Example",
            Self::Quote => "Quote",
        }
    }
}

#[derive(Clone, PartialEq)]
struct TableStructure {
    header: Vec<Range<Anchor>>,
    alignments: Vec<CellAlignment>,
    rows: Vec<Vec<Range<Anchor>>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CellAlignment {
    None,
    Left,
    Center,
    Right,
}

impl CellAlignment {
    fn side(self) -> gpui::TextAlign {
        match self {
            Self::Center => gpui::TextAlign::Center,
            Self::Right => gpui::TextAlign::Right,
            Self::Left | Self::None => gpui::TextAlign::Left,
        }
    }
}

impl TableStructure {
    /// All cell ranges in reading order, for Tab navigation.
    fn cells_in_order(&self) -> Vec<Range<Anchor>> {
        self.header
            .iter()
            .chain(self.rows.iter().flatten())
            .cloned()
            .collect()
    }
}

/// Payload for dragging a row handle to reorder rows within one table.
/// Table identity is an anchor resolved at drop time: the payload and the
/// drop target are captured on different frames, so raw offsets diverge as
/// soon as anything edits the buffer.
struct TableRowDrag {
    table_start: Anchor,
    row: usize,
}

/// Payload for dragging a column handle to reorder columns within one table.
struct TableColumnDrag {
    table_start: Anchor,
    column: usize,
}

/// An insertion point between rows or columns: `Row(i)`/`Column(i)` means
/// "insert before index i", with i == count meaning after the last.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TableBoundary {
    Row(usize),
    Column(usize),
}

/// A whole row or column selected via its hover handle, Obsidian-style.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TableUnit {
    /// Data row index (the header is not selectable).
    Row(usize),
    Column(usize),
}

struct TableUnitSelection {
    table_range: Range<Anchor>,
    unit: TableUnit,
}

/// A cell as (grid row, column), where grid row 0 is the header and grid row
/// `i + 1` is data row `i`.
type TableCellPosition = (usize, usize);

/// A rectangle of cells selected by dragging across them, Notion-style.
struct TableCellSelection {
    edits: usize,
    table_range: Range<Anchor>,
    anchor: TableCellPosition,
    head: TableCellPosition,
}

impl TableCellSelection {
    fn grid_rows(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.0.min(self.head.0)..=self.anchor.0.max(self.head.0)
    }

    fn columns(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.1.min(self.head.1)..=self.anchor.1.max(self.head.1)
    }
}

impl TableStructure {
    fn cell_at(&self, (grid_row, column): TableCellPosition) -> Option<&Range<Anchor>> {
        match grid_row.checked_sub(1) {
            None => self.header.get(column),
            Some(row) => self.rows.get(row)?.get(column),
        }
    }
}

/// The single-line editor mounted over a table cell.
struct ActiveTableCell {
    bars: cell_bars::OriginalBars,
    cell_range: Range<Anchor>,
    editor: Entity<Editor>,
    source: field_source::FieldSource,
    checked_at: usize,
    /// The last step when the cell opened or its own editor took a step in the note.
    opened_after: Option<text::TransactionId>,
    /// The step that added this cell with Tab, and the cell the key was pressed in.
    came_from: Option<(text::TransactionId, Range<Anchor>)>,
    _subscriptions: Vec<Subscription>,
}

struct ActivePropertyEdit {
    frontmatter_range: Range<Anchor>,
    target: PropertyEditTarget,
    editor: Entity<Editor>,
    source: field_source::FieldSource,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, PartialEq)]
enum PropertyEditTarget {
    /// Rewrites the value of the existing property line whose key this is.
    Value { key: String },
    /// The "Add property" key editor; committing inserts a `<key>: ` line
    /// before the closing delimiter.
    NewKey,
}

/// One `key: value` entry parsed from frontmatter for the Properties card.
struct FrontmatterProperty {
    key: String,
    /// Byte range of the raw value within the frontmatter source, starting
    /// right after the `:`/`=` separator so a rewrite replaces the padding
    /// too (mirroring how table cells rewrite between their pipes).
    value_span: Range<usize>,
    value: FrontmatterValue,
}

enum FrontmatterValue {
    /// Display text with surrounding quotes stripped.
    Scalar(String),
    /// A YAML block list or inline `[a, b]` array, rendered as pills.
    List(Vec<String>),
    /// A nested YAML mapping, summarized by its direct children as
    /// `key: value` pills (`key: …` when a child nests further). Edited only
    /// through the source view, since an in-place rewrite of the parent line
    /// would leave the children orphaned.
    Mapping(Vec<String>),
}

struct AppliedBlock {
    // Compare the resolved path and shared content directly. Formatting the
    // full target into the source key would copy it on every selection move.
    embed: Option<Box<EmbedState>>,
    /// Where an image's or a PDF's file was found, so that drawing it reads no folder.
    image_file: Option<note_files::Lookup>,
    /// Reused blocks skip construction, but still need their render results.
    math_keys: Vec<MathKey>,
    range: Range<Anchor>,
    source: String,
    kind: BlockRenderKind,
    height_estimate: u32,
    indent_columns: u32,
    /// True when the widget is placed below its source lines instead of
    /// replacing them — display math while its source is revealed.
    below: bool,
    /// A collapsed callout draws different content over identical source, so
    /// this has to take part in the reuse check or toggling one redraws
    /// nothing. Always false for every other block kind.
    collapsed: bool,
    /// See `BlockMarker::held`.
    held: bool,
    block_id: CustomBlockId,
    /// To put it back as it was. See [`before_edit::put_widgets_back`].
    properties: BlockProperties<Anchor>,
}

struct CalloutBody {
    // Render closures outlive edits around the block. Remounts need the
    // current anchors and link definitions even if no editor was resident.
    state: parking_lot::Mutex<CalloutBodyState>,
}

struct CalloutBodyState {
    source: SharedString,
    parent: CalloutParent,
    editor: Option<Entity<Editor>>,
}

// Keep recent bodies for small reversals while scrolling. The block itself
// stays mounted with its measured height, even after its editor is released.
const WARM_CALLOUT_BODIES: usize = 16;

#[derive(Default)]
struct CalloutBodyCache {
    drawn: HashMap<gpui::EntityId, std::sync::Weak<CalloutBody>>,
    /// Laid out only to know how high they are. See `heights`.
    measured: Vec<std::sync::Weak<CalloutBody>>,
    recent: std::collections::VecDeque<(gpui::EntityId, std::sync::Weak<CalloutBody>)>,
}

impl CalloutBodyCache {
    fn finish_frame(&mut self, window: &Window, cx: &App) {
        self.recent
            .retain(|(id, body)| body.strong_count() > 0 && !self.drawn.contains_key(id));
        while self.recent.len() > WARM_CALLOUT_BODIES {
            let Some((_, body)) = self.recent.pop_front() else {
                break;
            };
            if let Some(body) = body.upgrade() {
                let mut state = body.state.lock();
                if let Some(editor) = &state.editor
                    && !Self::has_reader_state(editor, window, cx)
                {
                    state.editor = None;
                }
            }
        }
        self.recent.extend(self.drawn.drain());
        for body in std::mem::take(&mut self.measured) {
            let Some(body) = body.upgrade() else {
                continue;
            };
            let mut state = body.state.lock();
            if let Some(editor) = &state.editor
                && !self.recent.iter().any(|(id, _)| *id == editor.entity_id())
                && !Self::has_reader_state(editor, window, cx)
                // Those are measured once more.
                && !editor
                    .read(cx)
                    .addon::<LivePreviewAddon>()
                    .is_some_and(|addon| awaits_formulas(addon, cx))
            {
                state.editor = None;
            }
        }
    }

    // A nested toggle is anchored in a particular read-only buffer. Keep
    // that branch intact until the enclosing source changes.
    fn has_reader_state(editor: &Entity<Editor>, window: &Window, cx: &App) -> bool {
        let editor = editor.read(cx);
        editor.is_focused(window)
            || editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
                !addon.callout_collapse.is_empty()
                    || addon.callout_bodies.iter().any(|body| {
                        body.state
                            .lock()
                            .editor
                            .as_ref()
                            .is_some_and(|child| Self::has_reader_state(child, window, cx))
                    })
            })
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

/// Namespaces within `HighlightKey::MarkdownLivePreview`, one per decoration
/// kind so each can be written and cleared independently of the others.
// Apply plain text first so overlapping preview styles can override it.
const PLAIN: usize = 0;
const STRIKE: usize = 1;
const ITALIC: usize = 2;
const BOLD: usize = 3;
const LINK: usize = 4;
const DEFINITION: usize = 5;
const ORDERED_MARKER: usize = 6;
const CITATION: usize = 7;
const HIGHLIGHT: usize = 8;
const TAG: usize = 9;
const CITATION_UNKNOWN: usize = 10;
const CODE: usize = 11;
/// 12 and 13 are [`reading::page::DONE`] and [`reading::book::REASON`].
const HEADING_STYLE_BASE: usize = 100;
const QUOTE_PARAGRAPH_GAP: usize = 199;

/// The colours the theme gives to what the preview marks in the text.
struct HighlightColors {
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
    error: Hsla,
    citation_background: Hsla,
    highlight_background: Hsla,
    tag_background: Hsla,
    code_background: Hsla,
    headings: [Hsla; 6],
}

impl HighlightColors {
    fn of(editor: &Editor, cx: &App) -> Self {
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
    fn paint(&self, kind: usize, style: &mut HighlightStyle) {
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
fn recolor_highlights(editor: &mut Editor, cx: &mut Context<Editor>) {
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
fn apply_emphasis_highlights(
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

fn apply_heading_line_styles(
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

/// Key range for the line styles of rows holding tall inline math, one key per
/// row height. `LineStyleMap` gives a row shared by several keys the style of
/// the lowest, so the key counts down from the end of the range as the height
/// grows: the tallest formula on a row decides its height. The range sits
/// above the heading keys, so a heading keeps its own line style.
const MATH_LINE_STYLE_START: usize = 200;
const MATH_LINE_STYLE_END: usize = 1000;
const MATH_LINE_MAX_STEPS: usize = MATH_LINE_STYLE_END - MATH_LINE_STYLE_START;
/// Row heights are rounded up to this fraction of a row, which bounds the
/// number of keys.
const MATH_LINE_STEPS_PER_ROW: f32 = 8.0;
/// Space a formula keeps from the rows around it, split above and below, in
/// ems of the buffer font.
/// Without it, a `\frac` just shorter than the line fits by the measure and
/// still paints edge to edge against its neighbours. Kept below what grows a
/// row for a plain subscript such as `x_{ij}`, so prose keeps an even pitch.
const MATH_ROW_CLEARANCE_EM: f32 = 0.1;

/// Grows each row holding an inline formula that, with its clearance, is
/// taller than the line, such as a fraction or a matrix, so the formula does
/// not paint over or against the rows around it.
fn apply_math_line_styles(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let look = Look::of(editor);
    // Every term of the ratio scales with the font size, so the settings'
    // size serves the minimap too, which shares this display map.
    let font_size = look.text_size(cx);
    let line_height = font_size * look.line_height(cx);
    let clearance = match look {
        Look::Writing => font_size * MATH_ROW_CLEARANCE_EM,
        // A fraction that fits a line leaves the lines of a page even.
        Look::Reading => gpui::px(0.),
    };
    let mut desired: BTreeMap<usize, Vec<Range<Anchor>>> = BTreeMap::new();
    if let Some(cache) = cx.try_global::<MathCache>() {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        for formula in &addon.inline_math {
            let Some(MathEntry::Ready {
                baseline_fraction,
                width_em,
                height_em,
                ..
            }) = cache.entries.get(&formula.key)
            else {
                if let Some(key) = formula.style_while_typed(&addon.math_line_styles, &snapshot) {
                    desired.entry(key).or_default().push(formula.range.clone());
                }
                continue;
            };
            let layout = InlineMathLayout::new(
                *baseline_fraction,
                *width_em,
                *height_em,
                font_size,
                look,
                cx,
            );
            let rows = (layout.typeset_height() + clearance) / line_height;
            if !rows.is_finite() || rows <= 1.0 {
                continue;
            }
            let steps = ((rows * MATH_LINE_STEPS_PER_ROW).ceil() as usize).min(MATH_LINE_MAX_STEPS);
            desired
                .entry(MATH_LINE_STYLE_END - steps)
                .or_default()
                .push(formula.range.clone());
        }
    }
    if desired == addon.math_line_styles {
        return;
    }
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let previous = std::mem::replace(&mut addon.math_line_styles, desired.clone());
    for key in previous.keys() {
        if !desired.contains_key(key) {
            editor.clear_highlights(HighlightKey::MarkdownLivePreview(*key), cx);
        }
    }
    for (key, ranges) in desired {
        let steps = MATH_LINE_STYLE_END - key;
        editor.style_lines(
            HighlightKey::MarkdownLivePreview(key),
            ranges,
            editor::display_map::LineStyle {
                font_scale: 1.0,
                line_height: steps as f32 / MATH_LINE_STEPS_PER_ROW,
            },
            cx,
        );
    }
}

/// A block widget `apply_decorations` wants on screen this pass, paired with
/// everything the reuse check compares against the block already applied
/// there.
struct DesiredBlock<'a> {
    marker: &'a BlockMarker,
    source: String,
    below: bool,
    /// Of a picture with text beside it.
    place: Option<line_pictures::Place>,
    collapsed: bool,
    /// What the cache held for an embed this pass. Not on `AppliedBlock`,
    /// because `source` already stands in for it in the reuse check.
    embed: Option<EmbedState>,
    image_file: Option<note_files::Lookup>,
    /// What is drawn this pass for a formula that is not drawn as it is written: the sheet hides
    /// its last rows, or it is a step of a derivation. Part of `source` too, for the reuse check.
    drawn_math: Option<SharedString>,
    /// Whether that is the sheet.
    is_covered: bool,
    /// A formula with an open row. Its widget stays while it is edited, and only draws otherwise.
    is_open: bool,
}

fn apply_decorations(editor: &mut Editor, cx: &mut Context<Editor>) {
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
    markdown_blocks.retain(|range, _| markdown_ranges.contains(range));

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
    let mut desired_blocks: HashMap<(usize, usize), DesiredBlock<'_>> = HashMap::default();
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
        if let Some(drawn_math) = &drawn_math {
            source.push('\n');
            source.push_str(drawn_math);
        }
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
            DesiredBlock {
                marker,
                source,
                below,
                place,
                collapsed,
                embed,
                image_file,
                drawn_math,
                is_covered,
                is_open,
            },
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
        let is_open = desired_blocks.get(&key).is_some_and(|desired| {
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
            && desired_blocks.get(&key).is_some_and(|desired| {
                is_open
                    || desired.source == applied.source
                        && desired.image_file == applied.image_file
                        && match (desired.embed.as_ref(), applied.embed.as_deref()) {
                            // The body of the card follows the note by itself.
                            (
                                Some(EmbedState::OwnSection { .. }),
                                Some(EmbedState::OwnSection { .. }),
                            ) => true,
                            (desired, applied) => desired == applied,
                        }
                        && desired.below == applied.below
                        && desired
                            .place
                            .as_ref()
                            .is_none_or(|place| place.is_of(&applied, &snapshot))
                        && desired.collapsed == applied.collapsed
                        && desired.marker.kind == applied.kind
                        && desired.marker.height_estimate == applied.height_estimate
                        && desired.marker.indent_columns == applied.indent_columns
                        && desired.marker.held == applied.held
            });
        if keep {
            if let Some(desired) = desired_blocks.remove(&key) {
                applied.embed = desired.embed.map(Box::new);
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
    for DesiredBlock {
        marker,
        source,
        below,
        place,
        collapsed,
        embed,
        image_file,
        drawn_math,
        is_covered,
        is_open: _,
    } in desired_blocks.into_values()
    {
        let height = match &marker.kind {
            BlockRenderKind::Callout { syntax, .. } => {
                callout_height_estimate(&source, *syntax, collapsed).min(marker.height_estimate)
            }
            BlockRenderKind::Quote => {
                quote_height_estimate(&source, marker.indent_columns).min(marker.height_estimate)
            }
            BlockRenderKind::Embed { .. } => match &embed {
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
                    .is_some_and(|(cached_source, _, _)| cached_source == &source)
                {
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
                    base_directory.clone(),
                    marker.indent_columns,
                    image_cache.clone(),
                    drawing_cache.clone(),
                    diagram_tab::mermaid_diagram_source(&source),
                )
            }
            BlockRenderKind::Quote => {
                let (first_row_offset, body_source) =
                    plain_quote_body(&source, marker.indent_columns);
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
                            None => cx.new(|cx| {
                                // A pipe table row cannot contain a newline, so `<br>`
                                // is the only way to break a line inside a cell; that
                                // needs the HTML parser other blocks already enable.
                                Markdown::new_with_options(
                                    SharedString::from(text.to_string()),
                                    language_registry.clone(),
                                    None,
                                    markdown::MarkdownOptions {
                                        parse_html: true,
                                        ..Default::default()
                                    },
                                    cx,
                                )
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
                    base_directory.clone(),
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
                Some(svg_block::written_drawing(&source)),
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
                    image_destination(destination.as_deref(), &source).map(Cow::into_owned),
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
                image_file == Some(note_files::Lookup::Missing),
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
                image_file == Some(note_files::Lookup::Missing),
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
                let state = embed.clone().unwrap_or(EmbedState::Missing);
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
                                (callout_body(&source), BodyMapping::CalloutQuote)
                            }
                            CalloutSyntax::QuartoDiv { title_from_heading } => {
                                let (first_row_offset, body_source) =
                                    quarto_callout_body(&source, *title_from_heading);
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
                let source = drawn_math.unwrap_or_else(|| SharedString::from(source.clone()));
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
                    is_covered,
                )
            }
        };
        let placement = match &place {
            Some(place) => BlockPlacement::Below(place.under),
            None if below => BlockPlacement::Below(marker.range.end),
            None => BlockPlacement::Replace(marker.range.start..=marker.range.end),
        };
        blocks_to_insert.push(BlockProperties {
            placement,
            height: Some(height),
            style: BlockStyle::Flex,
            render: clip_block_to_text_area(render, marker.indent_columns, weak_editor.clone()),
            priority: place.map_or(0, |place| place.order),
        });
        pending_applied.push((
            embed.map(Box::new),
            image_file,
            block_math,
            marker.held,
            marker.range.clone(),
            source,
            below,
            collapsed,
            marker.kind.clone(),
            marker.height_estimate,
            marker.indent_columns,
        ));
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
        for (
            (
                (
                    embed,
                    image_file,
                    math_keys,
                    held,
                    range,
                    source,
                    below,
                    collapsed,
                    kind,
                    height_estimate,
                    indent_columns,
                ),
                block_id,
            ),
            properties,
        ) in pending_applied
            .into_iter()
            .zip(block_ids)
            .zip(blocks_to_insert)
        {
            new_applied_blocks.push(AppliedBlock {
                embed,
                image_file,
                math_keys,
                range,
                source,
                kind,
                height_estimate,
                indent_columns,
                below,
                collapsed,
                held,
                block_id,
                properties,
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
    update_math_requests(editor, math_keys, cx);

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
    if let Some(page_plan) = page_plan {
        page_plan.apply(editor, cx);
    }
    reading::book::apply(editor, cx);
    apply_math_line_styles(editor, cx);
    heights::refresh(editor, cx);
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
        bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some((beside, hitbox)) = self.beside.take().zip(hitbox.take()) {
            beside.listen(hitbox, bounds.bottom(), window);
        }
        let mask = self.mask(window);
        window.with_content_mask(Some(mask), |window| self.child.paint(window, cx));
    }
}

/// Sessions saved before concealment folds were excluded from persistence
/// restore them as plain `⋯` folds this addon does not own; remove any
/// untagged fold that sits exactly on a marker range.
fn remove_stale_restored_folds(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(markers) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.markers.clone())
    else {
        return;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let marker_offsets: HashSet<(usize, usize)> = markers
        .inline
        .iter()
        .map(|marker| {
            (
                marker.range.start.to_offset(&snapshot).0,
                marker.range.end.to_offset(&snapshot).0,
            )
        })
        .collect();

    let display_snapshot = editor.display_snapshot(cx);
    let stale: Vec<Range<MultiBufferOffset>> = display_snapshot
        .folds_in_range(MultiBufferOffset(0)..snapshot.len())
        .filter(|fold| fold.placeholder.type_tag.is_none())
        .filter_map(|fold| {
            let start = fold.range.start.to_offset(&snapshot);
            let end = fold.range.end.to_offset(&snapshot);
            marker_offsets
                .contains(&(start.0, end.0))
                .then_some(start..end)
        })
        .collect();
    if !stale.is_empty() {
        editor.unfold_ranges(&stale, false, false, cx);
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
fn selection_row_ranges(editor: &Editor, snapshot: &MultiBufferSnapshot) -> Vec<Range<u32>> {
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
fn selection_offset_ranges(editor: &Editor, snapshot: &MultiBufferSnapshot) -> Vec<Range<usize>> {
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

fn rows_intersect(selection_rows: &[Range<u32>], start_row: u32, end_row: u32) -> bool {
    selection_rows
        .iter()
        .any(|rows| rows.start <= end_row && start_row <= rows.end)
}

/// Identity of a rendered formula. Two formulas that agree on every field
/// rasterize identically, so the cache is shared across editors: the same
/// equation in two panes is typeset once.
/// Drops the cached transclusions a set of changed notes invalidates, and
/// reports whether anything was dropped. Creating a note also drops every
/// `Missing` entry: that creation may be exactly what an unresolved target
/// was waiting for.
fn evict_embeds(changed: &[PathBuf], note_created: bool, cx: &mut App) -> bool {
    let cache = cx.default_global::<EmbedCache>();
    let before = cache.entries.len();
    cache.entries.retain(|_, entry| match entry {
        EmbedEntry::Ready { absolute, .. } | EmbedEntry::Unreadable { absolute } => {
            !changed.contains(absolute)
        }
        EmbedEntry::Missing => !note_created,
        EmbedEntry::Pending(_) => true,
    });
    cache.entries.len() != before
}

/// Identifies one note transclusion's content. The embedding note's folder
/// takes part in the key so that two vaults open at once, each with their own
/// `Index.md`, do not share an entry.
#[derive(Clone, PartialEq, Eq, Hash)]
struct EmbedKey {
    source_directory: Option<PathBuf>,
    target: String,
    section: Option<String>,
}

enum EmbedEntry {
    /// Holds every editor showing the embed, since all of them have to redraw
    /// when the load lands, not just the one that started it.
    Pending(Vec<WeakEntity<Editor>>),
    /// The target resolved and loaded. `absolute` is kept so a change on disk
    /// can evict exactly this entry, and so the card's header can open the
    /// note it is showing.
    Ready {
        body: SharedString,
        /// The whole note, when `body` embeds a section of it.
        note_text: SharedString,
        absolute: PathBuf,
    },
    /// The target resolved, but could not be read or has no such heading.
    Unreadable { absolute: PathBuf },
    /// No note in the project answers to this target.
    Missing,
}

/// Loaded transclusions, shared across editors: the same note embedded from
/// two places is read once. Entries are evicted when their file changes on
/// disk, and every `Missing` entry is dropped whenever a markdown file is
/// created, since that creation may be what the target was waiting for.
#[derive(Default)]
struct EmbedCache {
    entries: HashMap<EmbedKey, EmbedEntry>,
    readers: HashMap<EmbedKey, usize>,
}

impl EmbedCache {
    fn release(&mut self, key: &EmbedKey) {
        if let Some(count) = self.readers.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                self.readers.remove(key);
                // Keep one in-flight request if the note is reopened immediately.
                if !matches!(self.entries.get(key), Some(EmbedEntry::Pending(_))) {
                    self.entries.remove(key);
                }
            }
        }
    }
}

impl gpui::Global for EmbedCache {}

/// Cap on nested transclusions so non-cyclic chains cannot nest editors
/// arbitrarily deep.
const MAX_EMBED_DEPTH: usize = 6;

/// What `apply_decorations` found in the cache for one embed, carried to the
/// render closure. Distinct from [`EmbedEntry`] because the widget needs an
/// owned snapshot, not a borrow of the global.
#[derive(Clone, PartialEq)]
enum EmbedState {
    Covered {
        absolute: Option<PathBuf>,
    },
    Loading,
    Missing,
    /// `absolute` is the note to open, or `None` for a section of the same note.
    Recursive {
        absolute: Option<PathBuf>,
    },
    Ready {
        body: SharedString,
        note_text: SharedString,
        absolute: PathBuf,
    },
    /// A section of the note the embed is written in.
    OwnSection {
        body: SharedString,
    },
    MissingSection,
}

impl EmbedState {
    /// The folder an embedded note's relative image paths resolve against:
    /// the embedded note's own, since that is where its author wrote them,
    /// not the folder of the note embedding it.
    fn image_base_directory(&self, embedding_directory: Option<&Path>) -> Option<PathBuf> {
        match self {
            Self::Ready { absolute, .. } => absolute.parent().map(Path::to_path_buf),
            Self::Covered { .. }
            | Self::Loading
            | Self::Missing
            | Self::Recursive { .. }
            | Self::OwnSection { .. }
            | Self::MissingSection => embedding_directory.map(Path::to_path_buf),
        }
    }
}

/// Reads an embed's state, starting the load if this is the first time it has
/// been asked for. The editor is recomputed when the load lands, which is what
/// gets the loaded body onto the screen.
fn embed_state(
    key: EmbedKey,
    project: Option<Entity<Project>>,
    editor: WeakEntity<Editor>,
    cx: &mut App,
) -> EmbedState {
    let entry = cx.default_global::<EmbedCache>().entries.get_mut(&key);
    let known_missing = matches!(entry, Some(EmbedEntry::Missing));
    if let Some(entry) = entry
        && !known_missing
    {
        return match entry {
            EmbedEntry::Pending(waiting) => {
                if !waiting.contains(&editor) {
                    waiting.push(editor);
                }
                EmbedState::Loading
            }
            EmbedEntry::Missing | EmbedEntry::Unreadable { .. } => EmbedState::Missing,
            EmbedEntry::Ready {
                body,
                note_text,
                absolute,
            } => EmbedState::Ready {
                body: body.clone(),
                note_text: note_text.clone(),
                absolute: absolute.clone(),
            },
        };
    }
    // Without a project there is no vault to resolve a note name against.
    let Some(project) = project else {
        return EmbedState::Missing;
    };

    let source_directory = key.source_directory.as_deref();
    let resolved = if known_missing {
        None
    } else {
        resolve_embed_target(&project, source_directory, &key.target, cx)
    };
    let absolute = match resolved {
        Some((_, absolute)) => absolute,
        None => {
            let lookup = note_files::find_note(
                &key.target,
                source_directory,
                Some(&project),
                editor.clone(),
                cx,
            );
            if !known_missing {
                cx.global_mut::<EmbedCache>()
                    .entries
                    .insert(key.clone(), EmbedEntry::Missing);
            }
            match lookup {
                note_files::Lookup::Found(absolute) => absolute,
                note_files::Lookup::Searching => return EmbedState::Loading,
                note_files::Lookup::Missing => return EmbedState::Missing,
            }
        }
    };

    cx.global_mut::<EmbedCache>()
        .entries
        .insert(key.clone(), EmbedEntry::Pending(vec![editor]));
    let fs = project.read(cx).fs().clone();
    cx.spawn(async move |cx| {
        let loaded = cx
            .background_spawn({
                let absolute = absolute.clone();
                async move { fs.load(&absolute).await }
            })
            .await;
        cx.update(|cx| {
            let cache = cx.global_mut::<EmbedCache>();
            if !cache.readers.contains_key(&key) {
                cache.entries.remove(&key);
                return;
            }
            let entry = match loaded {
                Ok(text) => {
                    let body = match &key.section {
                        Some(section) => embed_section(&text, section),
                        None => Some(without_properties(&text).to_string()),
                    };
                    match body {
                        Some(body) => EmbedEntry::Ready {
                            note_text: if sections::embeds_own_section(&body) {
                                SharedString::from(text)
                            } else {
                                SharedString::default()
                            },
                            body: SharedString::from(body),
                            absolute,
                        },
                        // The note exists but has no such section.
                        None => EmbedEntry::Unreadable { absolute },
                    }
                }
                Err(_) => EmbedEntry::Unreadable { absolute },
            };
            let previous = cache.entries.insert(key, entry);
            if let Some(EmbedEntry::Pending(waiting)) = previous {
                for editor in waiting.iter().filter_map(WeakEntity::upgrade) {
                    editor.update(cx, recompute);
                }
            }
        });
    })
    .detach();

    EmbedState::Loading
}

/// Resolves a wikilink target to a note, the way Obsidian does: a target that
/// spells out a path is matched against the whole relative path first, and a
/// bare name is matched by file stem, preferring a note beside the embedding
/// one and then the shallowest match. The `.md` extension is implied.
fn resolve_embed_target(
    project: &Entity<Project>,
    source_directory: Option<&Path>,
    target: &str,
    cx: &App,
) -> Option<(ProjectPath, PathBuf)> {
    let target = WikilinkTarget::new(target)?;

    let mut best: Option<(u32, usize, ProjectPath, PathBuf)> = None;
    for worktree in project.read(cx).worktrees(cx) {
        let worktree_id = worktree.read(cx).id();
        let worktree = worktree.read(cx);
        for entry in worktree.entries(false, 0) {
            if !entry.is_file() || !entry.path.extension().is_some_and(is_note_extension) {
                continue;
            }
            let Some(rank) = target.rank(entry.path.as_unix_str(), entry.path.file_stem(), || {
                source_directory.is_some_and(|directory| {
                    worktree.absolutize(&entry.path).parent() == Some(directory)
                })
            }) else {
                continue;
            };
            let depth = entry.path.components().count();
            let better = best.as_ref().is_none_or(|(best_rank, best_depth, ..)| {
                (rank, depth) < (*best_rank, *best_depth)
            });
            if better {
                let absolute = worktree.absolutize(&entry.path);
                let path = ProjectPath {
                    worktree_id,
                    path: entry.path.clone(),
                };
                best = Some((rank, depth, path, absolute));
            }
        }
    }
    best.map(|(_, _, path, absolute)| (path, absolute))
}

/// A wikilink's note name, prepared for matching against the project's
/// notes. The note graph resolves links through this too, so the note a
/// link opens and the note the graph draws it to are always the same one.
pub struct WikilinkTarget {
    path: String,
    stem: String,
}

impl WikilinkTarget {
    /// `target` is what precedes any `#heading` or `|alias`.
    pub fn new(target: &str) -> Option<Self> {
        let target = target.trim().trim_end_matches(".md");
        if target.is_empty() {
            return None;
        }
        Some(Self {
            path: target.to_lowercase(),
            stem: Path::new(target).file_stem()?.to_str()?.to_lowercase(),
        })
    }

    /// The lowercase path a note must have, without `.md`, to match in full.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The lowercase file stem a note must have to match by name.
    pub fn stem(&self) -> &str {
        &self.stem
    }

    /// How well the note at `relative_path` (a note's path in its
    /// worktree, with `/` separators) answers to this target; lower is
    /// better and `None` is no match. Among equal ranks the note fewest
    /// folders deep wins, then the first one found.
    pub fn rank(
        &self,
        relative_path: &str,
        stem: Option<&str>,
        beside: impl FnOnce() -> bool,
    ) -> Option<u32> {
        if relative_path.to_lowercase().trim_end_matches(".md") == self.path {
            Some(0)
        } else if stem.map(str::to_lowercase).as_deref() == Some(self.stem.as_str()) {
            Some(if beside() { 1 } else { 2 })
        } else {
            None
        }
    }
}

/// A lowercase heading title as a GitHub-style anchor slug: punctuation
/// dropped, whitespace and hyphens collapsed to single hyphens.
fn heading_slug(title: &str) -> String {
    let mut slug = String::with_capacity(title.len());
    let mut pending_hyphen = false;
    for character in title.chars() {
        if character.is_alphanumeric() || character == '_' {
            if pending_hyphen && !slug.is_empty() {
                slug.push('-');
            }
            pending_hyphen = false;
            slug.push(character);
        } else if character.is_whitespace() || character == '-' {
            pending_hyphen = true;
        }
    }
    slug
}

/// An ATX heading's level and trimmed title, or `None` for any other line.
fn heading_title(line: &str) -> Option<(usize, &str)> {
    let hashes = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    line.get(hashes..)
        .map(str::trim)
        .map(|title| (hashes, title))
}

/// An embed shows a note's text, without the properties at its top.
fn without_properties(text: &str) -> &str {
    for fence in ["---", "+++"] {
        let mut lines = text.split_inclusive('\n');
        if lines.next().is_none_or(|line| line.trim_end() != fence) {
            continue;
        }
        let mut end = text.len() - lines.clone().map(str::len).sum::<usize>();
        for line in lines {
            end += line.len();
            if line.trim_end() == fence {
                return text.get(end..).unwrap_or_default();
            }
        }
    }
    text
}

/// The part of a note an embed's `#section` names, ready to be drawn as a note
/// of its own. Returns `None` when the note has no such section, which the card
/// reports rather than silently embedding everything.
fn embed_section(text: &str, section: &str) -> Option<String> {
    let range = sections::section_range(text, section)?;
    Some(sections::section_body(text, range))
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct MathKey {
    source: SharedString,
    style: MathStyle,
}

enum MathEntry {
    /// A background render is in flight; callers show the LaTeX source.
    Pending,
    Ready {
        /// The formula as SVG documents, which gpui rasterizes at the size it is
        /// actually drawn.
        ink: FormulaInk,
        /// Fraction of the formula's height that sits below the text baseline.
        baseline_fraction: f32,
        /// Width of the formula in ems, used to size the element so it takes
        /// exactly the space the glyphs occupy.
        width_em: f32,
        height_em: f32,
        /// What each side of an equals sign gives, when they are numbers that
        /// disagree. Kept whatever the setting says, so that turning the
        /// number check on needs no new render.
        number_mismatch: Option<SharedString>,
        /// Names its commands that are not known here, which stand in it in code letters.
        unknown: Option<SharedString>,
        /// Where its rows are, if they can be told.
        rows: Arc<[RowPlace]>,
        /// Where its first row has its baseline and its equals signs.
        first_row: Arc<math_render::FirstRow>,
        /// Its numbers are in the picture too, but not in `width_em`.
        numbers: Option<NumbersPlace>,
    },
    /// The formula does not parse. Callers keep showing the source, which is
    /// also what the user needs to see in order to fix it, marked with the
    /// renderer's message.
    Failed { message: SharedString },
}

/// Typeset formulas, keyed by content.
///
/// This is a global rather than per-editor state because rendering depends
/// only on [`MathKey`], and because the placeholder closure that reads it
/// receives just an `&mut App`.
#[derive(Default)]
struct MathCache {
    entries: HashMap<MathKey, MathEntry>,
    readers: HashMap<MathKey, Vec<WeakEntity<Editor>>>,
    queue: std::collections::VecDeque<MathKey>,
    running: bool,
    inactive: HashMap<MathKey, (u64, usize)>,
    by_age: BTreeMap<u64, MathKey>,
    last_used: u64,
    inactive_bytes: usize,
}

impl gpui::Global for MathCache {}

/// Em size, in SVG user units, the formula's outlines are laid out in.
///
/// It sets only the coordinate scale of the vector document — `svg()` hands
/// the outlines to gpui, which rasterizes them at whatever size the element is
/// drawn — so any value works. It stays well above 1 so the emitted path
/// coordinates keep their precision.
const MATH_LAYOUT_EM: f32 = 64.0;

// This only bounds the reusable payload after the last editor lets go.
// Visible formulas must stay available to the render closures.
const INACTIVE_MATH_BYTES: usize = 8 * 1024 * 1024;
const INACTIVE_MATH_COUNT: usize = 1024;

/// How many formulas are typeset before the editors hear of it.
const MATH_BATCH: usize = 32;

impl MathCache {
    fn retire(&mut self, key: &MathKey) {
        let bytes = key.source.len()
            + match self.entries.get(key) {
                Some(MathEntry::Ready { ink, .. }) => ink.len(),
                Some(MathEntry::Failed { message }) => message.len(),
                // The queue and the completion path discard abandoned jobs.
                Some(MathEntry::Pending) | None => return,
            };
        self.last_used += 1;
        self.inactive.insert(key.clone(), (self.last_used, bytes));
        self.by_age.insert(self.last_used, key.clone());
        self.inactive_bytes += bytes;
        while self.inactive_bytes > INACTIVE_MATH_BYTES || self.inactive.len() > INACTIVE_MATH_COUNT
        {
            let Some((_, oldest)) = self.by_age.pop_first() else {
                break;
            };
            if let Some((_, bytes)) = self.inactive.remove(&oldest) {
                self.inactive_bytes -= bytes;
                self.entries.remove(&oldest);
            }
        }
    }

    fn unsubscribe(&mut self, key: &MathKey, editor: &WeakEntity<Editor>) {
        if let Some(readers) = self.readers.get_mut(key) {
            readers.retain(|reader| reader != editor);
            if readers.is_empty() {
                self.readers.remove(key);
                self.retire(key);
            }
        }
    }

    fn subscribe(&mut self, key: &MathKey, editor: &WeakEntity<Editor>) {
        if let Some((age, bytes)) = self.inactive.remove(key) {
            self.by_age.remove(&age);
            self.inactive_bytes -= bytes;
        }
        self.readers
            .entry(key.clone())
            .or_default()
            .push(editor.clone());
        self.entries.entry(key.clone()).or_insert_with(|| {
            self.queue.push_back(key.clone());
            MathEntry::Pending
        });
    }

    fn take_batch(&mut self) -> Vec<MathKey> {
        let mut batch = Vec::new();
        while batch.len() < MATH_BATCH {
            let Some(key) = self.queue.pop_front() else {
                break;
            };
            // A fast edit or close can retire a formula before it runs.
            if self.readers.contains_key(&key) {
                batch.push(key);
            } else {
                self.entries.remove(&key);
            }
        }
        batch
    }
}

fn update_math_requests(editor: &mut Editor, keys: HashSet<MathKey>, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if keys == addon.math_keys {
        return;
    }
    let owner = cx.weak_entity();
    let cache = cx.default_global::<MathCache>();
    for key in addon.math_keys.difference(&keys) {
        cache.unsubscribe(key, &owner);
    }
    for key in keys.difference(&addon.math_keys) {
        cache.subscribe(key, &owner);
    }
    addon.math_keys = keys;
    if cache.running || cache.queue.is_empty() {
        return;
    }
    cache.running = true;
    start_math_worker(cx);
}

// Bound both the number of tasks and the work per foreground update.
// Finishing a batch wakes each interested editor once, even when it
// contains many formulas. No window needs to be active to drain the queue.
fn start_math_worker(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let batch = cx.update(|cx| {
                sort_math_queue(cx);
                let cache = cx.global_mut::<MathCache>();
                let batch = cache.take_batch();
                cache.running = !batch.is_empty();
                batch
            });
            if batch.is_empty() {
                break;
            }
            let tasks = batch.chunks(batch.len().div_ceil(4)).map(|chunk| {
                let keys = chunk.to_vec();
                cx.background_spawn(async move {
                    keys.into_iter()
                        .map(|key| {
                            let entry = render_math_entry(&key);
                            (key, entry)
                        })
                        .collect::<Vec<_>>()
                })
            });
            let results = futures::future::join_all(tasks).await;
            cx.update(|cx| finish_math_batch(results.into_iter().flatten(), cx));
        }
    })
    .detach();
}

fn render_math_entry(key: &MathKey) -> MathEntry {
    // The alpha mask takes its color from the element, so one render serves
    // every theme.
    let theme = MathTheme {
        text_color: gpui::black(),
        font_size: MATH_LAYOUT_EM,
    };
    match math_render::render_to_svg(&key.source, key.style, &theme) {
        Ok(rendered) => MathEntry::Ready {
            unknown: (!rendered.unknown.is_empty())
                .then(|| format!("Not known here: {}", rendered.unknown.join(", ")).into()),
            baseline_fraction: rendered.baseline_fraction(),
            width_em: rendered.width_em,
            height_em: rendered.height_em + rendered.depth_em,
            rows: rendered.rows.into(),
            first_row: Arc::new(rendered.first_row),
            numbers: rendered.numbers,
            ink: FormulaInk::new(rendered.svg, rendered.colored),
            number_mismatch: math_render::check_numbers(&key.source)
                .map(|mismatch| mismatch.description().into()),
        },
        Err(error) => MathEntry::Failed {
            message: error.root_cause().to_string().into(),
        },
    }
}

fn finish_math_batch(results: impl IntoIterator<Item = (MathKey, MathEntry)>, cx: &mut App) {
    let cache = cx.global_mut::<MathCache>();
    let mut affected = HashSet::default();
    for (key, entry) in results {
        if let Some(readers) = cache.readers.get(&key) {
            affected.extend(readers.iter().cloned());
            cache.entries.insert(key, entry);
        } else {
            cache.entries.remove(&key);
        }
    }
    let mut bodies = Vec::new();
    for reader in affected.iter().filter_map(WeakEntity::upgrade) {
        reading::hold_page(&reader, cx, |editor, cx| {
            apply_math_line_styles(editor, cx);
            cx.notify();
            let Some(addon) = editor.addon::<LivePreviewAddon>() else {
                return;
            };
            let is_last = !awaits_formulas(addon, cx);
            if is_last {
                let parent = addon.callout.as_ref();
                bodies.extend(parent.map(|parent| (parent.editor.clone(), parent.range.start)));
            }
            heights::batch_was_typeset(editor, is_last, cx);
        });
    }
    for (outer, start) in bodies {
        heights::body_was_typeset(&outer, start, cx);
    }
}

/// Whether formulas of the editor are still to be typeset.
fn awaits_formulas(addon: &LivePreviewAddon, cx: &App) -> bool {
    cx.try_global::<MathCache>().is_some_and(|cache| {
        addon
            .math_keys
            .iter()
            .any(|key| matches!(cache.entries.get(key), Some(MathEntry::Pending)))
    })
}

/// Puts the formulas next to what is on the screen at the front of the queue. The reader can have
/// gone elsewhere since they were asked for.
fn sort_math_queue(cx: &mut App) {
    let Some(cache) = cx.try_global::<MathCache>() else {
        return;
    };
    // Whatever their order, these are typeset at once.
    if cache.queue.len() <= MATH_BATCH {
        return;
    }
    let readers = cache
        .queue
        .iter()
        .filter_map(|key| cache.readers.get(key))
        .flatten()
        .cloned()
        .collect::<HashSet<_>>();
    let mut distances: HashMap<MathKey, u32> = HashMap::default();
    for editor in readers.iter().filter_map(WeakEntity::upgrade) {
        let editor = editor.read(cx);
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        for (key, distance) in heights::distances(editor, &snapshot, cx) {
            match distances.get_mut(key) {
                Some(known) => *known = distance.min(*known),
                None => {
                    distances.insert(key.clone(), distance);
                }
            }
        }
    }
    cx.global_mut::<MathCache>()
        .queue
        .make_contiguous()
        .sort_by_cached_key(|key| distances.get(key).copied().unwrap_or(0));
}

/// Builds an inline placeholder at the font size of the editor painting it.
/// The minimap shares the main editor's display map, and so its
/// placeholders; a size read from settings draws minimap rows at full buffer
/// size, overlapping each other. Both editors push their own size as the
/// inherited text style while laying out and painting lines.
fn at_editor_font_size(
    render: impl 'static + FnOnce(Pixels, &mut App) -> AnyElement,
) -> AtEditorFontSize {
    AtEditorFontSize {
        render: Some(Box::new(render)),
    }
}

struct AtEditorFontSize {
    render: Option<Box<dyn FnOnce(Pixels, &mut App) -> AnyElement>>,
}

impl gpui::Element for AtEditorFontSize {
    type RequestLayoutState = Option<AnyElement>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let mut child = match self.render.take() {
            Some(render) => render(font_size, cx),
            None => Empty.into_any_element(),
        };
        let layout_id = child.request_layout(window, cx);
        (layout_id, Some(child))
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = child {
            child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = child {
            child.paint(window, cx);
        }
    }
}

/// The LaTeX source shown in place of a formula that is still rendering or
/// that failed to. A failure gets the editor's diagnostic styling and the
/// renderer's message on hover; left as plain text, it reads as a formula
/// that silently did not render, with no hint about why.
fn math_source_fallback(
    id: impl Into<ElementId>,
    source: SharedString,
    entry: Option<&MathEntry>,
    font_size: Pixels,
    look: Look,
    cx: &App,
) -> AnyElement {
    let text = div()
        .font(look.font(cx))
        .text_size(font_size)
        .text_color(cx.theme().colors().editor_foreground)
        .child(source);
    match entry {
        Some(MathEntry::Failed { message }) => text
            .id(id)
            .text_decoration_1()
            .text_decoration_wavy()
            .text_decoration_color(cx.theme().status().error)
            .tooltip(ui::Tooltip::text(format!("Math error: {message}")))
            .into_any_element(),
        _ => text.into_any_element(),
    }
}

/// Chunks carry their character positions in a `u128` bitmap, so the tab map
/// assumes no chunk exceeds 128 bytes. A placeholder is emitted as a single
/// chunk, so a label longer than that must be cut down (at a character
/// boundary) before it becomes display text; the rendered element still
/// shows the full label, and the measured width replaces this text's width
/// after the first layout.
fn placeholder_display_text(label: &SharedString) -> SharedString {
    const MAX_CHUNK_BYTES: usize = 128;
    if label.len() <= MAX_CHUNK_BYTES {
        label.clone()
    } else {
        label[..label.floor_char_boundary(MAX_CHUNK_BYTES)]
            .to_string()
            .into()
    }
}

/// Geometry of a rendered inline formula, shared by the placeholder that draws
/// it and by the line style that makes its row tall enough to hold it.
struct InlineMathLayout {
    width: Pixels,
    height: Pixels,
    pad_top: Pixels,
    pad_bottom: Pixels,
    /// The margin of the picture, top and bottom together, which only holds ink that reaches past
    /// the typeset formula.
    margin: Pixels,
    /// Where the line through the words beside it goes on, from the top of the element.
    strike: Pixels,
}

impl InlineMathLayout {
    fn new(
        baseline_fraction: f32,
        width_em: f32,
        height_em: f32,
        font_size: Pixels,
        look: Look,
        cx: &App,
    ) -> Self {
        let line_height = font_size * look.line_height(cx);
        let text_system = cx.text_system();
        let font_id = text_system.resolve_font(&look.font(cx));
        let ascent = text_system.ascent(font_id, font_size);
        // `TextSystem::descent` is negative on macOS (a signed offset below
        // the baseline), while the painted baseline's formula
        // (`gpui::paint_line`) works in magnitudes — feeding the signed value
        // into `baseline_offset` lands 2×descent too low, so compute the
        // baseline from magnitudes directly.
        let descent = text_system.descent(font_id, font_size).abs();
        let text_baseline = (line_height - ascent - descent) / 2.0 + ascent;

        let math_em = font_size * look.formula_scale(cx);
        let height = math_em * height_em;
        let width = math_em * width_em;
        // The editor centers inline elements in the line (element top lands at
        // `(line_height - height) / 2`), while text baselines sit at
        // `baseline_offset`. Shift the image by the difference so the
        // formula's baseline lands exactly on the text's. Text is centered in
        // the line too, so the shift does not depend on the line's height and
        // stays right on a row grown by `apply_math_line_styles`.
        let formula_ascent = height * (1.0 - baseline_fraction);
        let shift = text_baseline - (line_height - height) / 2.0 - formula_ascent;
        // The centering offsets a padded element by half its padding, so
        // doubling the needed shift as one-sided padding moves the image by
        // exactly `shift` without relying on inset positioning.
        let (pad_top, pad_bottom) = if shift >= gpui::px(0.) {
            (shift * 2.0, gpui::px(0.))
        } else {
            (gpui::px(0.), shift * -2.0)
        };
        // As `gpui::paint_line` places it.
        let text_strike = (ascent * 0.5 + text_baseline) * 0.5;
        let strike = text_strike - (line_height - height - pad_top - pad_bottom) / 2.0;
        Self {
            width,
            height,
            pad_top,
            pad_bottom,
            margin: math_em * (2.0 * math_render::EDGE_EM as f32),
            strike,
        }
    }

    fn element_height(&self) -> Pixels {
        self.height + self.pad_top + self.pad_bottom
    }

    /// The height that decides whether a row must grow: that of the typeset formula, so that its
    /// margin does not grow a line that fitted before.
    fn typeset_height(&self) -> Pixels {
        self.element_height() - self.margin
    }
}

/// An answer that was kept (`suzuri_asked`) has a long name for the file, and a short one on the
/// page.
fn footnote_name(label: &str) -> SharedString {
    match label.strip_prefix("sz-ask-") {
        Some(number) => format!("?{number}").into(),
        None => label.to_string().into(),
    }
}

fn fold_placeholder(
    marker: &InlineMarker,
    look: Look,
    is_marked: bool,
    is_struck: bool,
    is_missing: bool,
    editor: WeakEntity<Editor>,
) -> FoldPlaceholder {
    // Pure hides collapse to zero-width text; bullets and checkboxes keep the
    // default placeholder text, whose visual is replaced by the rendered
    // element at its measured width.
    let collapsed_text = match &marker.kind {
        InlineKind::Hide { .. } | InlineKind::LineBreak { .. } => {
            Some(SharedString::new_static(""))
        }
        // The label stands in for the link in the display text, so soft
        // wrapping and the cursor's column math see the width that is drawn.
        InlineKind::Link { label, .. } => Some(placeholder_display_text(label)),
        InlineKind::Citation { rendered } => Some(placeholder_display_text(rendered)),
        InlineKind::Bullet
        | InlineKind::Checkbox { .. }
        | InlineKind::Footnote { .. }
        | InlineKind::Math { .. } => None,
    };
    if let InlineKind::LineBreak { breaks, .. } = marker.kind {
        return line_break::hidden_placeholder(breaks);
    }
    let render: Arc<dyn Send + Sync + Fn(_, _, &mut App) -> gpui::AnyElement> = match &marker.kind {
        InlineKind::Hide { .. } | InlineKind::LineBreak { .. } => {
            Arc::new(|_, _, _| Empty.into_any_element())
        }
        InlineKind::Bullet => Arc::new(|_, _, _| {
            at_editor_font_size(|font_size, cx| {
                div()
                    .font(note_font(cx))
                    .text_size(font_size)
                    .text_color(cx.theme().colors().text)
                    .child("•")
                    .into_any_element()
            })
            .into_any_element()
        }),
        InlineKind::Checkbox {
            checked,
            marker_range,
        } => {
            let checked = *checked;
            let marker_range = marker_range.clone();
            Arc::new(move |fold_id, _, cx| {
                let editor = editor.clone();
                let marker_range = marker_range.clone();
                let colors = cx.theme().colors();
                let frame = colors.text_muted;
                let fill = if checked {
                    colors.element_background
                } else {
                    gpui::transparent_black()
                };
                // Toggling is the checkbox's job, so it claims the press
                // instead of letting the editor place the cursor on the
                // marker: that would reveal the source, drop this element,
                // and lose the click before it could fire.
                //
                // Keep the box at a fixed pixel size inside the fixed
                // container so a larger UI font size never pushes its left
                // border past the edge of a callout body, and draw its border
                // in muted text colour so empty boxes remain visible on light
                // pages where theme borders are faint.
                h_flex()
                    .id(fold_id)
                    .size(Checkbox::container_size())
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |_, _, cx| {
                        toggle_task_marker(&editor, &marker_range, checked, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .justify_center()
                            .items_center()
                            .size(gpui::px(16.))
                            .rounded_xs()
                            .bg(fill)
                            .border_1()
                            .border_color(frame)
                            .hover(move |this| this.border_color(frame.alpha(0.7)))
                            .when(checked, |this| {
                                this.child(
                                    gpui::svg()
                                        .path(IconName::Check.path())
                                        .size(gpui::px(14.))
                                        .flex_none()
                                        .text_color(colors.text_accent),
                                )
                            }),
                    )
                    .into_any_element()
            })
        }
        InlineKind::Link { destination, label } => {
            let destination = destination.clone();
            let label = label.clone();
            Arc::new(move |fold_id, _, _| {
                let editor = editor.clone();
                let destination = destination.clone();
                let label = label.clone();
                at_editor_font_size(move |font_size, cx| {
                    let colors = cx.theme().colors();
                    let words = div()
                        .when(is_struck, |this| {
                            let name = label.clone();
                            this.debug_selector(move || format!("mdlp-struck-{name}"))
                                .text_color(colors.text_muted)
                                .line_through()
                        })
                        .child(label);
                    div()
                        .id(fold_id)
                        .debug_selector(move || {
                            if is_missing {
                                "mdlp-missing-link".into()
                            } else {
                                "mdlp-link".into()
                            }
                        })
                        .cursor_pointer()
                        .font(look.font(cx))
                        .text_size(font_size)
                        // The colour of a link promises that it leads somewhere.
                        .text_color(if is_missing {
                            colors.text_muted
                        } else {
                            colors.text_accent
                        })
                        .when(look.is_reading(), |this| this.underline())
                        .hover(|style| style.underline())
                        .child(words)
                        // Opening the note is the link's job, so it claims the
                        // press instead of letting the editor place the cursor
                        // (which would reveal the source under the pointer).
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .on_click(move |_, window, cx| {
                            // With the modifier held the editor would also go
                            // to a definition, on top of the opened page.
                            cx.stop_propagation();
                            open_link(&editor, &destination, window, cx);
                        })
                        .into_any_element()
                })
                .into_any_element()
            })
        }
        InlineKind::Citation { rendered } => {
            let rendered = rendered.clone();
            Arc::new(move |_, _, _| {
                let rendered = rendered.clone();
                at_editor_font_size(move |font_size, cx| {
                    let colors = cx.theme().colors();
                    // The same chip the key carries in source, so a rendered
                    // citation and a revealed one read as the same object.
                    div()
                        .font(look.font(cx))
                        .text_size(font_size)
                        .text_color(if is_struck {
                            colors.text_muted
                        } else {
                            colors.text
                        })
                        .when(is_struck, |this| this.line_through())
                        .bg(colors.editor_document_highlight_read_background)
                        .rounded_sm()
                        .child(rendered)
                        .into_any_element()
                })
                .into_any_element()
            })
        }
        InlineKind::Footnote { label, .. } => {
            let label = footnote_name(label);
            Arc::new(move |_, _, _| {
                let label = label.clone();
                at_editor_font_size(move |font_size, cx| {
                    // The editor centers an inline element in the line, so the
                    // only way to raise a marker above the baseline is to pad it
                    // asymmetrically: bottom padding of 2d shifts it up by d.
                    let raise = font_size * 0.3;
                    div()
                        .pb(raise * 2.0)
                        .font(look.font(cx))
                        .text_size(font_size * 0.75)
                        .text_color(cx.theme().colors().text_accent)
                        .child(label)
                        .into_any_element()
                })
                .into_any_element()
            })
        }
        InlineKind::Math { source, style } => {
            let source = source.clone();
            let style = *style;
            let range = marker.range.clone();
            Arc::new(move |fold_id: editor::display_map::FoldId, _, cx| {
                let source = source.clone();
                let editor = editor.clone();
                let range = range.clone();
                let is_read = reading::is_read(&editor, cx);
                let is_quiet =
                    is_struck || is_read && reading::book::is_quiet(&editor, &range.start, cx);
                let (text_color, lit) = page_layer::formula_color(&editor, &range, is_quiet, cx);
                at_editor_font_size(move |font_size, cx| {
                    let key = MathKey {
                        source: source.clone(),
                        style,
                    };
                    let drawn = match cx
                        .try_global::<MathCache>()
                        .and_then(|cache| cache.entries.get(&key))
                    {
                        Some(MathEntry::Ready {
                            ink,
                            baseline_fraction,
                            width_em,
                            height_em,
                            number_mismatch,
                            unknown,
                            ..
                        }) => {
                            let layout = InlineMathLayout::new(
                                *baseline_fraction,
                                *width_em,
                                *height_em,
                                font_size,
                                look,
                                cx,
                            );
                            let formula = DrawnFormula::new(key.clone(), *width_em, *height_em);
                            let selector = formula.selector();
                            div()
                                .relative()
                                .h(layout.element_height())
                                .w(layout.width)
                                .pt(layout.pad_top)
                                .pb(layout.pad_bottom)
                                .on_children_prepainted(formula.follow())
                                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                                    formula.aim(&editor, &range, event, window, cx)
                                })
                                .child(
                                    match &lit {
                                        Some(part) => {
                                            let lit = cx.theme().colors().text_accent;
                                            ink.element_with(part, text_color, lit, cx)
                                        }
                                        None => ink.element(text_color, cx),
                                    }
                                    .debug_selector(selector)
                                    .h(layout.height)
                                    .w(layout.width),
                                )
                                .when(is_struck, |this| {
                                    let name = source.clone();
                                    this.child(
                                        div()
                                            .debug_selector(move || format!("mdlp-struck-{name}"))
                                            .absolute()
                                            .top(layout.strike)
                                            .left_0()
                                            .w_full()
                                            .h(gpui::px(1.))
                                            .bg(text_color),
                                    )
                                })
                                .children(number_check::unknown_word(
                                    fold_id,
                                    unknown.as_ref().filter(|_| !is_read),
                                    layout.pad_top + layout.height,
                                ))
                                .children(number_check::mismatch_line(
                                    fold_id,
                                    number_mismatch.as_ref().filter(|_| !is_read),
                                    layout.pad_top + layout.height,
                                    cx,
                                ))
                                .into_any_element()
                        }
                        // While a render is in flight — and permanently for a
                        // formula that does not parse — fall back to the LaTeX
                        // source, so the text never disappears out from under
                        // the user.
                        entry => math_source_fallback(fold_id, source, entry, font_size, look, cx),
                    };
                    if !is_marked {
                        return drawn;
                    }
                    // The editor lays this out in the height of its row, which a fraction further
                    // on can have made taller. The words beside it are marked as high.
                    h_flex()
                        .h_full()
                        .bg(cell_text::mark_background(cx))
                        .child(div().flex_none().child(drawn))
                        .into_any_element()
                })
                .into_any_element()
            })
        }
    };
    FoldPlaceholder {
        render,
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text,
        ..FoldPlaceholder::default()
    }
}

/// Distinct from every [`marker_content_key`], which are small integers or
/// hashes of a label.
const SOFT_BREAK_CONTENT_KEY: u64 = u64::MAX;

/// The single space a joined line break is drawn as.
fn soft_break_placeholder(look: Look) -> FoldPlaceholder {
    FoldPlaceholder {
        render: Arc::new(move |_, _, _| {
            at_editor_font_size(move |font_size, cx| {
                div()
                    .font(look.font(cx))
                    .text_size(font_size)
                    .child(" ")
                    .into_any_element()
            })
            .into_any_element()
        }),
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text: Some(SharedString::new_static(" ")),
        ..FoldPlaceholder::default()
    }
}

fn hidden_placeholder() -> FoldPlaceholder {
    FoldPlaceholder {
        render: Arc::new(|_, _, _| Empty.into_any_element()),
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text: Some(SharedString::new_static("")),
        ..FoldPlaceholder::default()
    }
}

fn marker_content_key(kind: &InlineKind) -> u64 {
    match kind {
        InlineKind::Hide { .. } => 0,
        InlineKind::LineBreak { breaks: true, .. } => line_break::BREAKS_CONTENT_KEY,
        InlineKind::LineBreak { breaks: false, .. } => line_break::HIDDEN_CONTENT_KEY,
        InlineKind::Bullet => 1,
        InlineKind::Checkbox { checked, .. } => 2 + u64::from(*checked),
        // The label is what the placeholder draws, so a `[^1]` edited into
        // `[^2]` over an unchanged range must not reuse the old concealment.
        InlineKind::Footnote { label, .. } => {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = collections::FxHasher::default();
            label.hash(&mut hasher);
            4 + hasher.finish()
        }
        // A style change re-renders every group over unchanged ranges.
        InlineKind::Citation { rendered } => {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = collections::FxHasher::default();
            rendered.hash(&mut hasher);
            6 + hasher.finish()
        }
        // Both take part: the label is what is drawn, the destination is
        // what a click opens, and either can change over an unchanged range.
        InlineKind::Link { destination, label } => {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = collections::FxHasher::default();
            destination.hash(&mut hasher);
            label.hash(&mut hasher);
            4 + hasher.finish()
        }
        // Editing a formula changes what its placeholder must draw even though
        // its range is unchanged, so the source has to take part in the key or
        // the concealment is reused with a stale image.
        InlineKind::Math { source, style } => {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = collections::FxHasher::default();
            source.hash(&mut hasher);
            style.hash(&mut hasher);
            // Keep clear of the discriminants above. Footnotes hash into the
            // same space; the differing seed text makes a collision no more
            // likely than between two formulas.
            4 + hasher.finish()
        }
    }
}

fn leave_formula_cursor(editor: &mut Editor, cx: &App) {
    if held_space::writes_in_formula(editor, cx)
        && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
    {
        addon.cursor_left_behind = true;
    }
}

fn toggle_task_marker(
    editor: &WeakEntity<Editor>,
    marker_range: &Range<Anchor>,
    currently_checked: bool,
    cx: &mut App,
) {
    if let Some(parent) = callout_parent(editor, cx) {
        // An embed's text lives in another file, so toggling a checkbox inside
        // it (or inside a callout within it) must never edit the host note.
        if !parent.edits_parent() {
            return;
        }
        if let Some((parent_editor, range)) = range_in_callout_parent(editor, marker_range, cx) {
            toggle_task_marker(&parent_editor, &range, currently_checked, cx);
        }
        return;
    }
    editor
        .update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let range =
                marker_range.start.to_offset(&snapshot)..marker_range.end.to_offset(&snapshot);
            let existing: String = snapshot.text_for_range(range.clone()).collect();
            let expected = if currently_checked { "[x]" } else { "[ ]" };
            if existing.eq_ignore_ascii_case(expected) {
                leave_formula_cursor(editor, cx);
                let replacement = if currently_checked { "[ ]" } else { "[x]" };
                // The one change that is made on a page, where the editor takes no others.
                cell_steps::edit(editor, cx, |buffer, cx| {
                    buffer.edit([(range, replacement)], None, cx)
                });
            }
        })
        .log_err();
}

fn buffer_base_directory(editor: &Editor, cx: &App) -> Option<PathBuf> {
    if let Some(callout) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
    {
        return callout.base_directory.clone();
    }
    if let Some(note) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.version_of.as_deref())
    {
        return note.parent().map(Path::to_path_buf);
    }
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let file = buffer.read(cx).file()?;
    let local = file.as_local()?;
    let mut path = local.abs_path(cx);
    path.pop();
    Some(path)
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

fn render_markdown_block(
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
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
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
                        }),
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
        // The scroll range can exceed the pane width because of other source
        // lines. Rendered prose must wrap inside the visible editor instead.
        let visible_width = editor
            .upgrade()
            .and_then(|entity| {
                entity
                    .read(block_cx.app)
                    .last_bounds()
                    .map(|bounds| bounds.size.width)
            })
            .unwrap_or(block_cx.max_width);
        let max_width = block_cx
            .max_width
            .min((visible_width - block_cx.margins.right).max(gpui::px(1.)));
        let source_click_editor = editor.clone();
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
fn indent_bytes(line: &str, columns: u32) -> usize {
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

fn dedent_block_source(source: &str, columns: u32) -> String {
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
fn index_before_dedent(original: &str, columns: u32, dedented_index: usize) -> usize {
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
fn reveal_at_source_index(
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

fn atx_heading_marker_offsets(source: &str, level: u8) -> (usize, usize) {
    let trimmed = source.trim_start_matches([' ', '\t']);
    let indent = source.len().saturating_sub(trimmed.len());
    let marker_end = (indent + level as usize).min(source.len());
    let after_marker = source.get(marker_end..).unwrap_or("");
    let content = after_marker.trim_start_matches([' ', '\t']);
    let content_start = source.len().saturating_sub(content.len());
    (marker_end, content_start)
}
/// next run of exactly N backticks closes it. An unclosed run opens nothing.
fn code_span_ranges(text: &str) -> Vec<Range<usize>> {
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

/// The destination scheme a wikilink in a block widget's markdown (a table
/// cell, a callout, an embed) is rewritten to, so the widget's link click can
/// tell it from a markdown link and open the note by name, as clicking a
/// wikilink in the body does.
const RENDERED_WIKILINK_SCHEME: &str = "suzuri-wikilink:";

/// Wikilinks are concealed on the buffer text by `scan_wikilinks`, but a
/// table cell, callout body, or embed is rendered by the markdown crate,
/// which has no wikilink support, so the raw `[[..]]` would reach the screen.
/// Rewrite each to a markdown link labeled with the text concealment shows,
/// which the widget can open. A target or label that markdown link syntax
/// cannot carry falls back to the plain display text.
fn wikilink_link_text(text: &str) -> Cow<'_, str> {
    replace_wikilinks(text, |inner, display| {
        let target = match inner.find('|') {
            // Inside a pipe table the alias pipe is escaped as `\|`.
            Some(pipe) => inner[..pipe].trim_end_matches('\\'),
            None => inner,
        }
        .trim();
        let carries = |text: &str, forbidden: &[char]| !text.contains(forbidden);
        if target.is_empty()
            || !carries(target, &['<', '>', '\\'])
            || !carries(display, &['[', ']'])
        {
            return display.to_string();
        }
        format!("[{display}](<{RENDERED_WIKILINK_SCHEME}{target}>)")
    })
}

/// What a wikilink without an alias shows: the names in its target, without the signs that make an
/// address of them. `Note#Part` is `Note › Part`, `#Part` in the same note is `Part`, and the mark
/// of a block (`#^id`), which nobody is meant to read, is left out.
fn wikilink_words(target: &str) -> Cow<'_, str> {
    let target = target.trim();
    let Some((file, places)) = target.split_once('#') else {
        return Cow::Borrowed(target);
    };
    let file = file.trim();
    if let Some((_, page_index, false)) = pdf_page::pdf_embed_target(target) {
        return Cow::Owned(format!("{file}, page {}", page_index + 1));
    }
    let names = std::iter::once(file)
        .chain(places.split('#').map(str::trim))
        .filter(|name| !name.is_empty() && !name.starts_with('^'))
        .collect::<Vec<_>>();
    match names.as_slice() {
        [] if places.contains('^') => Cow::Borrowed("here"),
        [] => Cow::Borrowed(target),
        [name] => Cow::Borrowed(*name),
        names => Cow::Owned(names.join(" \u{203a} ")),
    }
}

/// Rewrites each `[[..]]` in `text` to `replacement(inner, display)`, where
/// `display` is what concealment shows for it. Embeds (`![[..]]`) and code
/// spans are left raw, matching `scan_wikilinks`.
fn replace_wikilinks(text: &str, replacement: impl Fn(&str, &str) -> String) -> Cow<'_, str> {
    if !text.contains("[[") {
        return Cow::Borrowed(text);
    }
    let code_spans = code_span_ranges(text);
    let formulas = cell_math_ranges(text);
    let mut out = String::new();
    let mut copied = 0;
    let mut search_from = 0;
    while let Some(open_offset) = text[search_from..].find("[[") {
        let open = search_from + open_offset;
        let Some(close_offset) = text[open + 2..].find("]]") else {
            break;
        };
        let close = open + 2 + close_offset;
        search_from = close + 2;

        let inner = &text[open + 2..close];
        if inner.is_empty() || inner.contains('\n') || inner.contains("[[") {
            continue;
        }
        if text[..open].ends_with('!') {
            continue;
        }
        if code_spans
            .iter()
            .any(|span| span.start < close + 2 && open < span.end)
            || formulas.iter().any(|(math, _)| math.contains(&open))
        {
            continue;
        }

        // `[[target|alias]]` shows the alias.
        let display = match inner.find('|') {
            Some(pipe) => Cow::Borrowed(&inner[pipe + 1..]),
            None => wikilink_words(inner),
        };
        out.push_str(&text[copied..open]);
        out.push_str(&replacement(inner, &display));
        copied = close + 2;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

/// A table column's measured size in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TableColumnMetrics {
    /// The width the column takes when the table fits the editor: its longest
    /// cell, capped so one long cell cannot claim the whole row.
    natural: f32,
    /// The narrowest the column can get without breaking a word: its longest
    /// run of characters with no line-break opportunity.
    word: f32,
    /// The same, with short units and pairs of words held together. It is only
    /// kept where all columns have room for it.
    minimum: f32,
    /// The uncapped length of its longest cell, which decides how much of the
    /// spare width the column gets when the table has to shrink.
    length: f32,
}

const MAX_TABLE_COLUMN_CHARACTERS: f32 = 60.;

impl TableColumnMetrics {
    /// Makes room for the measured text of one more cell of the column.
    fn take_in_widths(&mut self, widths: callout_title::TextWidths) {
        self.natural = self.natural.max(f32::from(widths.line));
        self.length = self.length.max(f32::from(widths.line));
        self.minimum = self.minimum.max(f32::from(widths.held));
        self.word = self.word.max(f32::from(widths.word));
    }
}

/// The stretches of `text` that cannot wrap, without the space around them.
///
/// Uses the segmenter GPUI's line wrapper breaks lines with, so a column this
/// wide is the narrowest that wraps without splitting a word. Whitespace alone
/// would not do: text without spaces, such as Chinese, breaks between
/// characters, and would otherwise count as one word that pins its column.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut start = 0;
    for end in icu_segmenter::LineSegmenter::new_for_non_complex_scripts(Default::default())
        .segment_str(text)
    {
        if let Some(word) = text.get(start..end)
            && !word.trim().is_empty()
        {
            let first = start + word.len() - word.trim_start().len();
            words.push(first..first + word.trim().len());
        }
        start = end;
    }
    words
}

/// The stretches of `text` that should not wrap while there is room.
///
/// Short units with a slash or a space — such as `(kg/m³)`, `(W/m K)` or
/// `W/m² K` — stay whole so a table column does not strand `m³)` or `K` on a
/// line of its own while there is room.
fn unbreakable_runs(text: &str) -> Vec<Range<usize>> {
    const MAX_SLASH_RUN_CHARS: usize = 16;
    const MAX_UNIT_RUN_CHARS: usize = 12;
    const MAX_UNIT_FACTOR_CHARS: usize = 4;

    // Keep short slash-joined tokens such as `kg/m³` and `W/m²` together.
    let mut joined: Vec<Range<usize>> = Vec::new();
    for run in words(text) {
        if let Some(previous) = joined.last_mut()
            && text.get(previous.end..run.start) == Some("")
            && let Some(left) = text.get(previous.clone())
            && left.ends_with('/')
            && !left.contains("://")
            && text
                .get(previous.start..run.end)
                .is_some_and(|whole| whole.chars().count() <= MAX_SLASH_RUN_CHARS)
        {
            previous.end = run.end;
        } else {
            joined.push(run);
        }
    }

    // Keep short compound units across a single space, such as `(W/m K)` or `W/m² K`.
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(joined.len());
    for run in joined {
        if let Some(previous) = merged.last_mut()
            && text.get(previous.end..run.start) == Some(" ")
            && let (Some(left), Some(right), Some(whole)) = (
                text.get(previous.clone()),
                text.get(run.clone()),
                text.get(previous.start..run.end),
            )
            && whole.chars().count() <= MAX_UNIT_RUN_CHARS
        {
            let opens_paren = left.matches('(').count() > left.matches(')').count();
            let slash_unit_with_factor = left.contains('/')
                && !left.contains("://")
                && right.chars().count() <= MAX_UNIT_FACTOR_CHARS;
            if opens_paren || slash_unit_with_factor {
                previous.end = run.end;
                continue;
            }
        }
        merged.push(run);
    }
    merged
}

/// Column widths for a table that has `available` width to lay out in.
///
/// A table that fits keeps every column at its natural width. One that does
/// not is shrunk the way a browser shrinks it: each column keeps its longest
/// word, and its units whole if all columns can, and the width left over goes to the columns in proportion to how
/// much text they hold, so all of them wrap instead of only the ones over the
/// natural cap. Only when the longest words alone do not fit does the table
/// stay wider than `available`, for its container to scroll.
fn fit_table_column_widths(
    metrics: &[TableColumnMetrics],
    available: gpui::Pixels,
    column_width: impl Fn(f32) -> gpui::Pixels,
) -> Vec<gpui::Pixels> {
    let natural: Vec<gpui::Pixels> = metrics
        .iter()
        .map(|column| column_width(column.natural))
        .collect();
    let natural_total = natural
        .iter()
        .fold(gpui::px(0.), |total, width| total + *width);
    if natural_total <= available {
        return natural;
    }
    let least_widths = |least: fn(&TableColumnMetrics) -> f32| {
        let widths: Vec<gpui::Pixels> = metrics
            .iter()
            .map(|column| column_width(least(column)))
            .collect();
        let total = widths
            .iter()
            .fold(gpui::px(0.), |total, width| total + *width);
        (widths, total)
    };
    let (mut widths, mut minimum_total) = least_widths(|column| column.minimum);
    if minimum_total > available {
        (widths, minimum_total) = least_widths(|column| column.word);
    }
    if minimum_total >= available {
        return widths;
    }

    let mut spare = available - minimum_total;
    let mut growing: Vec<usize> = (0..metrics.len())
        .filter(|&index| natural[index] > widths[index])
        .collect();
    // A column never grows past its natural width, so one whose share would
    // take it there is settled at that width and the rest is shared again.
    while !growing.is_empty() {
        let share = |index: usize| (metrics[index].length - metrics[index].minimum).max(1.);
        let total_share: f32 = growing.iter().map(|&index| share(index)).sum();
        let settled: Vec<usize> = growing
            .iter()
            .copied()
            .filter(|&index| widths[index] + spare * (share(index) / total_share) >= natural[index])
            .collect();
        if settled.is_empty() {
            for &index in &growing {
                // Rounded down so the columns never add up to a fraction more
                // than `available`, which would leave the table scrollable.
                widths[index] = (widths[index] + spare * (share(index) / total_share)).floor();
            }
            // What the rounding left, so that the table ends where the text does.
            let total = widths
                .iter()
                .fold(gpui::px(0.), |total, width| total + *width);
            if let Some(width) = growing.last().and_then(|&index| widths.get_mut(index)) {
                *width += (available - total).floor().max(gpui::px(0.));
            }
            break;
        }
        for &index in &settled {
            spare -= natural[index] - widths[index];
            widths[index] = natural[index];
        }
        growing.retain(|index| !settled.contains(index));
    }
    widths
}

/// Starts editing a table cell: mounts a focused editor over it, in the
/// note's own letter and wrapping at the cell's width, committing on
/// enter/tab/blur and cancelling on escape.
///
/// The cursor goes to the sign of a formula that was `pressed` in it.
fn start_cell_edit(
    weak_editor: WeakEntity<Editor>,
    cell_range: Range<Anchor>,
    pressed: Option<PressedSign>,
    window: &mut Window,
    cx: &mut App,
) {
    if reading::is_read(&weak_editor, cx) {
        return;
    }
    let Some(main_editor) = weak_editor.upgrade() else {
        return;
    };
    // A callout's body is a copy, so its table is edited as source in the
    // note: moving the cursor there is handed on by `callout_body_editor`.
    if callout_parent(&weak_editor, cx).is_some() {
        main_editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let cell: String = snapshot.text_for_range(cell_range.clone()).collect();
            let place = pressed.and_then(|pressed| pressed.place_in(&cell));
            let cursor = cell_range.start.to_offset(&snapshot) + place.unwrap_or(0);
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([cursor..cursor]);
            });
        });
        return;
    }
    if is_locked(&weak_editor, cx) {
        return;
    }
    // Commit any cell already being edited.
    main_editor.update(cx, |editor, cx| commit_active_cell(editor, cx));

    // Re-resolve the clicked cell from live text: the widget's captured
    // ranges go stale whenever an edit lands before the widget refreshes.
    let snapshot = main_editor.read(cx).buffer().read(cx).snapshot(cx);
    let stale_start = cell_range.start.to_offset(&snapshot);
    let Some((_, structure)) = parse_table_at(&snapshot, stale_start) else {
        return;
    };
    // A short row has places without a cell.
    let all_cells = structure
        .cells_in_order()
        .into_iter()
        .filter(|cell| *cell != (Anchor::Min..Anchor::Min))
        .collect::<Vec<_>>();
    let Some(cell_range) = all_cells
        .iter()
        .find(|candidate| {
            let start = candidate.start.to_offset(&snapshot);
            let end = candidate.end.to_offset(&snapshot);
            start <= stale_start && stale_start <= end
        })
        .cloned()
    else {
        return;
    };
    let start = cell_range.start.to_offset(&snapshot);
    let end = cell_range.end.to_offset(&snapshot);
    let text: String = snapshot.text_for_range(start..end).collect();

    // The card follows the note's cursor. A cell has a cursor of its own,
    // so take the note's out of the formula when the cell gets the keys.
    if main_editor
        .read(cx)
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.open_row.is_open())
    {
        main_editor.update(cx, |editor, cx| {
            editor.change_selections(
                editor::SelectionEffects::no_scroll(),
                window,
                cx,
                |selections| {
                    selections.select_ranges([start..start]);
                },
            );
        });
    }

    let is_header = structure.header.contains(&cell_range);
    let side = structure
        .position_where(|cell| cell == &cell_range)
        .and_then(|(_, column)| structure.alignments.get(column))
        .map(|alignment| alignment.side());
    let cell_editor = cx.new(|cx| {
        // Not a single line, which scrolls sideways and shows only the end of
        // what is written. Its line breaks are never made: Enter ends the cell.
        let mut editor = Editor::auto_height_unbounded(1, window, cx);
        editor.set_soft_wrap_mode(SoftWrap::EditorWidth, cx);
        // Else room is kept at the right, and the text wraps too early.
        editor.set_page_column(Some(editor::PageColumn::FULL), cx);
        let mut style = Look::Writing.text_style(cx);
        if is_header {
            style.font_weight = Some(FontWeight::BOLD);
        }
        style.text_align = side;
        editor.set_text_style_refinement(style);
        // A table escape is not a TeX command. Only a backslash the reader
        // puts back into this field can mean a double bar.
        let field = text.trim().replace(r"\|", "|");
        fill_field(&mut editor, &field, window, cx);
        if let Some(place) = pressed.and_then(|pressed| pressed.place_in(&field)) {
            let place = MultiBufferOffset(place);
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([place..place]);
            });
        }
        editor
    });

    let bars = cell_bars::OriginalBars::new(text.trim(), cell_editor.read(cx), cx);
    let mut subscriptions = Vec::new();
    main_editor.update(cx, |editor, cx| {
        // A click elsewhere that brings the window back takes the keys before
        // the cell has them again, so the cell hears of no blur.
        let focus_handle = editor.focus_handle(cx);
        subscriptions.push(cx.on_focus(&focus_handle, window, |editor, _, cx| {
            commit_active_cell(editor, cx);
        }));
        // Ask for a finished formula while the cell still has the keys.
        // On leaving it, the table can draw it on the very first frame.
        let formulas = Rc::new(std::cell::RefCell::new(PieceFormulas::new(
            cell_editor.downgrade(),
        )));
        cell_editor.update(cx, |_, cx| {
            let formulas = formulas.clone();
            cx.on_release(move |_, cx| {
                formulas.borrow_mut().show_keys(HashSet::default(), cx);
            })
            .detach();
        });
        subscriptions.push(cx.subscribe_in(
            &cell_editor,
            window,
            move |editor, blurred, event: &EditorEvent, window, cx| {
                // The column grows with what is written, so the table is
                // drawn again at each letter.
                if matches!(event, EditorEvent::BufferEdited) {
                    let Some(cell) = editor
                        .addon::<LivePreviewAddon>()
                        .and_then(|addon| addon.active_cell.as_ref())
                        .filter(|cell| cell.editor == *blurred)
                    else {
                        return;
                    };
                    let field = blurred.read(cx).text(cx);
                    let keys = if field.contains('$') || field.contains(r"\)") {
                        let text = cell
                            .bars
                            .write(blurred.read(cx), &field, cx)
                            .replace(r"\|", "|");
                        cell_math_ranges(&text)
                            .into_iter()
                            .map(|(_, source)| MathKey {
                                source: text[source].to_string().into(),
                                style: MathStyle::Inline,
                            })
                            .collect()
                    } else {
                        HashSet::default()
                    };
                    formulas.borrow_mut().show_keys(keys, cx);
                    write_active_cell(editor, cx);
                    cx.notify();
                    return;
                }
                // Only commit if this editor is still the active cell: when
                // Tab moves editing to the next cell, the old editor's blur
                // must not commit (and clear) the new one.
                if !matches!(event, EditorEvent::Blurred)
                    || active_cell_editor(editor).as_ref() != Some(blurred)
                {
                    return;
                }
                if window.is_window_active() {
                    commit_active_cell(editor, cx);
                } else {
                    // Whoever comes back to the window goes on writing here.
                    write_active_cell(editor, cx);
                }
            },
        ));
    });

    let place = all_cells.iter().position(|candidate| {
        candidate.start.to_offset(&snapshot) == start && candidate.end.to_offset(&snapshot) == end
    });
    let next_cell = place.and_then(|index| all_cells.get(index + 1).cloned());
    let previous_cell = place.and_then(|index| all_cells.get(index.checked_sub(1)?).cloned());

    cell_editor.update(cx, |editor, cx| {
        subscriptions.extend(table_arrows::register(&weak_editor, editor, cx));
        subscriptions.extend(cell_steps::register(&weak_editor, editor, cx));
        let weak = weak_editor.clone();
        subscriptions.push(editor.register_action::<editor::actions::Newline>(
            move |_, window, cx| {
                weak.update(cx, |editor, cx| {
                    table_arrows::finish(editor, false, window, cx);
                })
                .log_err();
            },
        ));
        let weak = weak_editor.clone();
        subscriptions.push(
            editor.register_action::<editor::actions::Tab>(move |_, window, cx| {
                match next_cell.clone() {
                    Some(cell) => go_to_cell(&weak, cell, window, cx),
                    None => table_arrows::append_row(&weak, window, cx),
                }
            }),
        );
        let weak = weak_editor.clone();
        subscriptions.push(editor.register_action::<editor::actions::Backtab>(
            move |_, window, cx| {
                // The first cell keeps the keys. The cursor of the note is out of sight.
                if let Some(cell) = previous_cell.clone() {
                    go_to_cell(&weak, cell, window, cx);
                }
            },
        ));
        let weak = weak_editor.clone();
        subscriptions.push(editor.register_action::<editor::actions::Paste>(
            move |_, window, cx| {
                let is_pasted = weak
                    .update(cx, |editor, cx| {
                        copied_cells::paste_at_open_cell(editor, window, cx)
                    })
                    .unwrap_or(false);
                if !is_pasted {
                    cx.propagate();
                }
            },
        ));
        let weak = weak_editor.clone();
        subscriptions.push(editor.register_action::<editor::actions::Cancel>(
            move |_, window, cx| {
                weak.update(cx, |editor, cx| {
                    table_arrows::finish(editor, true, window, cx);
                })
                .log_err();
            },
        ));
    });

    let focus_handle = cell_editor.read(cx).focus_handle(cx);
    window.focus(&focus_handle, cx);

    main_editor.update(cx, |editor, cx| {
        let opened_after = editor.buffer().update(cx, |buffer, cx| {
            // What is written elsewhere from now on is a step of its own.
            buffer.finalize_last_transaction(cx);
            buffer.last_transaction_id(cx)
        });
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.selected_table_unit = None;
            addon.selected_cells = None;
            addon.active_cell = Some(ActiveTableCell {
                bars,
                cell_range,
                source: field_source::FieldSource::new(&snapshot, start..end),
                editor: cell_editor,
                checked_at: snapshot.edit_count(),
                opened_after,
                came_from: None,
                _subscriptions: subscriptions,
            });
        }
        cx.notify();
    });
}

/// Writes what is in the open cell, and opens another one.
fn go_to_cell(
    weak_editor: &WeakEntity<Editor>,
    cell: Range<Anchor>,
    window: &mut Window,
    cx: &mut App,
) {
    weak_editor
        .update(cx, |editor, cx| commit_active_cell(editor, cx))
        .log_err();
    start_cell_edit(weak_editor.clone(), cell, None, window, cx);
}

/// Puts what is to be changed in a field. Undo in the field does not take it away: an empty field
/// would be written into the note.
fn fill_field(field: &mut Editor, text: &str, window: &mut Window, cx: &mut Context<Editor>) {
    let filled = field.transact(window, cx, |field, window, cx| {
        field.set_text(text, window, cx);
    });
    if let Some(filled) = filled {
        field
            .buffer()
            .update(cx, |buffer, cx| buffer.forget_transaction(filled, cx));
    }
}

fn active_cell_editor(editor: &Editor) -> Option<Entity<Editor>> {
    let active = editor.addon::<LivePreviewAddon>()?.active_cell.as_ref()?;
    Some(active.editor.clone())
}

/// For what is asked of the note while a cell of one of its tables has the keys: writes what is
/// in the cell, closes it and gives the note the keys. Returns where the cell is.
pub fn leave_table_cell(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<Anchor> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    let at = addon.active_cell.as_ref()?.cell_range.start;
    commit_active_cell(editor, cx);
    refocus_main_editor(editor, window, cx);
    Some(at)
}

/// Writes text at the end of a cell, which stays open.
fn write_in_cell(
    weak_editor: &WeakEntity<Editor>,
    cell_range: Range<Anchor>,
    text: &str,
    window: &mut Window,
    cx: &mut App,
) {
    start_cell_edit(weak_editor.clone(), cell_range, None, window, cx);
    let cell_editor = weak_editor
        .upgrade()
        .and_then(|editor| active_cell_editor(editor.read(cx)));
    let Some(cell_editor) = cell_editor else {
        return;
    };
    beside::put_cursor_at_end(&cell_editor, true, window, cx);
    // A cell is one line.
    let text = text.lines().collect::<Vec<_>>().join(" ");
    cell_editor.update(cx, |cell_editor, cx| cell_editor.insert(&text, window, cx));
}

/// The text that the middle button pastes.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn middle_click_text(cx: &App) -> Option<String> {
    if !editor::EditorSettings::get_global(cx).middle_click_paste {
        return None;
    }
    cx.read_from_primary()?.text()
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn middle_click_text(_: &App) -> Option<String> {
    None
}

fn refocus_main_editor(editor: &Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let focus_handle = editor.focus_handle(cx);
    window.focus(&focus_handle, cx);
}

/// Drags the cell selection's head to `position` once the pointer, pressed
/// in a cell of this table, has left that cell. The cell editor the press
/// opened is committed and focus returns to the main editor, where Copy, Cut
/// and Delete act on the selection.
fn extend_cell_selection(
    weak_editor: &WeakEntity<Editor>,
    table_range: &Range<Anchor>,
    position: TableCellPosition,
    window: &mut Window,
    cx: &mut App,
) {
    weak_editor
        .update(cx, |editor, cx| {
            let edits = editor.buffer().read(cx).read(cx).edit_count();
            let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
                return;
            };
            let Some(anchor) = addon
                .cell_press
                .as_ref()
                .filter(|(press_table, _)| press_table.start == table_range.start)
                .map(|(_, anchor)| *anchor)
            else {
                return;
            };
            match &mut addon.selected_cells {
                Some(selection) if selection.anchor == anchor => {
                    if selection.head == position {
                        return;
                    }
                    selection.head = position;
                }
                _ => {
                    if anchor == position {
                        return;
                    }
                    addon.selected_table_unit = None;
                    addon.selected_cells = Some(TableCellSelection {
                        edits,
                        table_range: table_range.clone(),
                        anchor,
                        head: position,
                    });
                    commit_active_cell(editor, cx);
                    refocus_main_editor(editor, window, cx);
                }
            }
            cx.notify();
        })
        .log_err();
}

fn clear_cell_press(weak_editor: &WeakEntity<Editor>, cx: &mut App) {
    weak_editor
        .update(cx, |editor, _| {
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.cell_press = None;
            }
        })
        .log_err();
}

/// Records the insertion boundary the pointer indicates, notifying only on
/// change.
fn set_drop_boundary(
    weak_editor: &WeakEntity<Editor>,
    table_range: &Range<Anchor>,
    boundary: TableBoundary,
    cx: &mut App,
) {
    weak_editor
        .update(cx, |editor, cx| {
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                && addon.drop_boundary.as_ref().map(|(_, current)| *current) != Some(boundary)
            {
                addon.drop_boundary = Some((table_range.clone(), boundary));
                cx.notify();
            }
        })
        .log_err();
}

/// Marks the unit a handle drag just started from; the widget outlines it
/// in place while the drag is active.
fn record_drag_source(
    weak_editor: &WeakEntity<Editor>,
    table_range: &Range<Anchor>,
    unit: TableUnit,
    cx: &mut App,
) {
    weak_editor
        .update(cx, |editor, cx| {
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.selected_table_unit = None;
                addon.selected_cells = None;
                addon.drag_source = Some(TableUnitSelection {
                    table_range: table_range.clone(),
                    unit,
                });
                addon.drop_boundary = None;
            }
            cx.notify();
        })
        .log_err();
}

fn takes_no_writing(weak_editor: &WeakEntity<Editor>, cx: &App) -> bool {
    weak_editor
        .upgrade()
        .is_some_and(|editor| editor.read(cx).read_only(cx))
}

/// Deletes a single character in buffer space when the deletion borders a
/// rendered block widget, bypassing the editor's display-map-based deletion.
///
/// The editor's own backspace/delete compute their range with
/// `movement::left`/`right` on the display map, and those clip *through*
/// `BlockPlacement::Replace` rows: forward-deleting the empty line above a
/// rendered heading swallowed the heading's entire replaced range along with
/// the newline. Returns false when no rendered block borders the deletion,
/// so the caller can propagate to the editor's normal handling (which is
/// also what keeps indent-aware backspace and autoclose pairs working
/// everywhere else).
fn delete_adjacent_to_block(weak_editor: &WeakEntity<Editor>, forward: bool, cx: &mut App) -> bool {
    let Some(editor) = weak_editor.upgrade() else {
        return false;
    };
    editor.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let decorated_ranges: Vec<Range<usize>> = editor
            .addon::<LivePreviewAddon>()
            .map(|addon| {
                let mut ranges = addon
                    .applied_blocks
                    .iter()
                    .map(|block| {
                        block.range.start.to_offset(&snapshot).0
                            ..block.range.end.to_offset(&snapshot).0
                    })
                    .collect::<Vec<_>>();
                if let Some(markers) = &addon.markers {
                    ranges.extend(markers.blocks.iter().filter_map(|marker| {
                        matches!(marker.kind, BlockRenderKind::Heading { .. }).then(|| {
                            marker.range.start.to_offset(&snapshot).0
                                ..marker.range.end.to_offset(&snapshot).0
                        })
                    }));
                }
                ranges
            })
            .unwrap_or_default();
        if decorated_ranges.is_empty() {
            return false;
        }
        let selections = selection_offset_ranges(editor, &snapshot);
        if selections.iter().any(|range| range.start != range.end) {
            return false;
        }
        let deletions: Vec<Range<usize>> = selections
            .iter()
            .map(|caret| {
                let head = caret.start;
                if forward {
                    head..snapshot
                        .clip_offset(MultiBufferOffset(head + 1), text::Bias::Right)
                        .0
                } else {
                    snapshot
                        .clip_offset(MultiBufferOffset(head.saturating_sub(1)), text::Bias::Left)
                        .0..head
                }
            })
            .filter(|deletion| deletion.start < deletion.end)
            .collect();
        let borders_decoration = deletions.iter().any(|deletion| {
            decorated_ranges
                .iter()
                .any(|range| deletion.start <= range.end && range.start <= deletion.end)
        });
        if !borders_decoration || deletions.is_empty() {
            return false;
        }
        cell_steps::edit(editor, cx, |multibuffer, cx| {
            multibuffer.edit(
                deletions.into_iter().map(|deletion| {
                    (
                        MultiBufferOffset(deletion.start)..MultiBufferOffset(deletion.end),
                        "",
                    )
                }),
                None,
                cx,
            );
        });
        true
    })
}

/// Deletes a whole bracketed citation group when a single caret backspaces
/// at its end or forward-deletes at its start. A citation arrives as one
/// token through completion, so it should leave the same way; editing a key
/// letter by letter stays available by moving the cursor inside the group.
/// Returns false when no caret borders a group so the caller can propagate.
fn delete_adjacent_citation(weak_editor: &WeakEntity<Editor>, forward: bool, cx: &mut App) -> bool {
    let Some(editor) = weak_editor.upgrade() else {
        return false;
    };
    editor.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let groups: Vec<Range<usize>> = editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.markers.as_ref())
            .map(|markers| {
                markers
                    .citation_groups
                    .iter()
                    .map(|range| {
                        range.start.to_offset(&snapshot).0..range.end.to_offset(&snapshot).0
                    })
                    .collect()
            })
            .unwrap_or_default();
        if groups.is_empty() {
            return false;
        }
        let selections = selection_offset_ranges(editor, &snapshot);
        let [caret] = selections.as_slice() else {
            return false;
        };
        if caret.start != caret.end {
            return false;
        }
        let head = caret.start;
        let Some(group) = groups.iter().find(|group| {
            if forward {
                group.start == head
            } else {
                group.end == head
            }
        }) else {
            return false;
        };
        let deletion = MultiBufferOffset(group.start)..MultiBufferOffset(group.end);
        cell_steps::edit(editor, cx, |multibuffer, cx| {
            multibuffer.edit([(deletion, "")], None, cx);
        });
        true
    })
}

/// Copies the selected cells, or else the selected row or column. Returns false when there are
/// none.
fn copy_selected_in_table(weak_editor: &WeakEntity<Editor>, cx: &mut App) -> bool {
    copy_selected_table_cells(weak_editor, cx) || copy_selected_table_unit(weak_editor, cx)
}

/// Like [`copy_selected_in_table`]. Cells are emptied, a row or a column is deleted, but nothing in
/// an editor that takes no writing.
fn cut_selected_in_table(weak_editor: &WeakEntity<Editor>, cx: &mut App) -> bool {
    if takes_no_writing(weak_editor, cx) {
        return copy_selected_in_table(weak_editor, cx);
    }
    let cut_cells =
        copy_selected_table_cells(weak_editor, cx) && clear_selected_table_cells(weak_editor, cx);
    cut_cells
        || copy_selected_table_unit(weak_editor, cx) && delete_selected_table_unit(weak_editor, cx)
}

/// The selected cell rectangle with its table re-parsed from live text.
fn selected_cells_in_table(
    editor: &Editor,
    cx: &App,
) -> Option<(
    std::ops::RangeInclusive<usize>,
    std::ops::RangeInclusive<usize>,
    TableStructure,
)> {
    let selection = editor
        .addon::<LivePreviewAddon>()?
        .selected_cells
        .as_ref()?;
    let (_, structure) = fresh_table_at(editor, &selection.table_range, cx)?;
    Some((selection.grid_rows(), selection.columns(), structure))
}

/// Copies the dragged cell rectangle. Returns false when no cells are selected.
fn copy_selected_table_cells(weak_editor: &WeakEntity<Editor>, cx: &mut App) -> bool {
    let Some(editor) = weak_editor.upgrade() else {
        return false;
    };
    let Some(cells) = editor.read_with(cx, |editor, cx| {
        let (grid_rows, columns, structure) = selected_cells_in_table(editor, cx)?;
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let cells = grid_rows
            .map(|grid_row| {
                columns
                    .clone()
                    .map(|column| {
                        structure
                            .cell_at((grid_row, column))
                            .map(|range| table_cell_source(range, &snapshot))
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        Some(cells)
    }) else {
        return false;
    };
    copied_cells::copy(cells, cx);
    true
}

/// Empties every cell in the dragged rectangle, keeping the table's shape.
/// Returns false when no cells are selected.
fn clear_selected_table_cells(weak_editor: &WeakEntity<Editor>, cx: &mut App) -> bool {
    let Some(editor) = weak_editor.upgrade() else {
        return false;
    };
    editor.update(cx, |editor, cx| {
        let Some((grid_rows, columns, structure)) = selected_cells_in_table(editor, cx) else {
            return false;
        };
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let edits = grid_rows
            .flat_map(|grid_row| columns.clone().map(move |column| (grid_row, column)))
            .filter_map(|position| structure.cell_at(position))
            .filter(|range| !(range.start == Anchor::Min && range.end == Anchor::Min))
            .map(|range| {
                let start = range.start.to_offset(&snapshot);
                let bar = bar_before_empty_cell(&snapshot, start, "");
                (start..range.end.to_offset(&snapshot), format!("{bar}  "))
            })
            .collect::<Vec<_>>();
        cell_steps::edit(editor, cx, |multibuffer, cx| {
            multibuffer.edit(edits, None, cx);
        });
        cx.notify();
        true
    })
}

/// A control has the keys, or the selection belongs to a table still on the page.
fn keys_away_from_cursor(editor: &Editor, cx: &App) -> bool {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return false;
    };
    if addon.cursor_left_behind {
        return true;
    }
    let cells = addon
        .selected_cells
        .as_ref()
        .map(|cells| &cells.table_range);
    let unit = addon.selected_table_unit.as_ref();
    let Some(table) = cells.or(unit.map(|unit| &unit.table_range)) else {
        return false;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start = table.start.to_offset(&snapshot);
    addon.applied_blocks.iter().any(|block| {
        matches!(block.kind, BlockRenderKind::Table(_))
            && block.range.start.to_offset(&snapshot) == start
    })
}

/// Writes text over the selected cells, in the first of them, which opens for more. The cursor is
/// somewhere else in the note, so without this the text would go there. A selected row or column
/// takes no text, as it is deleted and not emptied by a key.
///
/// Returns whether to keep this input out of the note.
fn type_over_selected_cells(
    editor: &mut Editor,
    text: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if !keys_away_from_cursor(editor, cx) {
        return false;
    }
    let first = selected_cells_in_table(editor, cx).and_then(|(rows, columns, structure)| {
        structure
            .cell_at((*rows.start(), *columns.start()))
            .filter(|cell| **cell != (Anchor::Min..Anchor::Min))
            .cloned()
    });
    if let Some((first, text)) = first.zip(text.filter(|text| !text.is_empty())) {
        let text = text.to_string();
        let weak_editor = cx.weak_entity();
        // Opening a cell needs the editor, which is taken here.
        window.defer(cx, move |window, cx| {
            clear_selected_table_cells(&weak_editor, cx);
            write_in_cell(&weak_editor, first, &text, window, cx);
        });
    }
    true
}

/// For a key that would change the text at the cursor, which is not at the selected cells.
fn ignore_with_selected_cells<A: Action>(
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<A>(move |_, _, cx| {
        let is_ignored = weak_editor
            .read_with(cx, |editor, cx| keys_away_from_cursor(editor, cx))
            .unwrap_or(false);
        if !is_ignored {
            cx.propagate();
        }
    })
}

/// Copies the row/column currently selected via its handle. Returns false when
/// there is no selection so the caller can propagate.
fn copy_selected_table_unit(weak_editor: &WeakEntity<Editor>, cx: &mut App) -> bool {
    let Some(editor) = weak_editor.upgrade() else {
        return false;
    };
    let Some(cells) = editor.read_with(cx, |editor, cx| {
        let selection = editor
            .addon::<LivePreviewAddon>()?
            .selected_table_unit
            .as_ref()?;
        let (_, structure) = fresh_table_at(editor, &selection.table_range, cx)?;
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        Some(table_unit_cells(&structure, selection.unit, &snapshot))
    }) else {
        return false;
    };
    copied_cells::copy(cells, cx);
    true
}

/// What is written in a cell, without the spaces around it.
fn table_cell_source(range: &Range<Anchor>, snapshot: &MultiBufferSnapshot) -> String {
    let start = range.start.to_offset(snapshot);
    let end = range.end.to_offset(snapshot).max(start);
    let source = snapshot.text_for_range(start..end).collect::<String>();
    source.trim().to_string()
}

/// The cells of a row, or those of a column with its header, each in a row of
/// its own.
fn table_unit_cells(
    structure: &TableStructure,
    unit: TableUnit,
    snapshot: &MultiBufferSnapshot,
) -> Vec<Vec<String>> {
    let source = |range: &Range<Anchor>| table_cell_source(range, snapshot);
    match unit {
        TableUnit::Row(row) => structure
            .rows
            .get(row)
            .map(|cells| cells.iter().map(source).collect())
            .into_iter()
            .collect(),
        TableUnit::Column(column) => std::iter::once(&structure.header)
            .chain(&structure.rows)
            .filter_map(|cells| Some(vec![source(cells.get(column)?)]))
            .collect(),
    }
}

/// Deletes the row/column currently selected via its handle, if any.
/// Returns false when there is no selection so the caller can propagate.
fn delete_selected_table_unit(weak_editor: &WeakEntity<Editor>, cx: &mut App) -> bool {
    let Some(editor) = weak_editor.upgrade() else {
        return false;
    };
    let Some(selection) = editor.read_with(cx, |editor, _| {
        editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.selected_table_unit.as_ref())
            .map(|selection| (selection.table_range.clone(), selection.unit))
    }) else {
        return false;
    };
    let (table_range, unit) = selection;
    editor.update(cx, |editor, cx| {
        let change = match unit {
            TableUnit::Row(row) => TableStructuralChange::DeleteRow(row),
            TableUnit::Column(column) => TableStructuralChange::DeleteColumn(column),
        };
        apply_table_structural_change(editor, &table_range, change, cx);
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.selected_table_unit = None;
        }
        cx.notify();
    });
    true
}

/// Writes the active cell editor's text back into the table source, and closes
/// the cell.
fn commit_active_cell(editor: &mut Editor, cx: &mut Context<Editor>) {
    write_active_cell(editor, cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
        && addon.active_cell.take().is_some()
    {
        cx.notify();
    }
}

fn write_active_cell(editor: &mut Editor, cx: &mut Context<Editor>) {
    if !field_source::can_write(editor, cx) {
        return;
    }
    let buffer = editor.buffer().clone();
    let Some(active) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.active_cell.as_mut())
    else {
        return;
    };
    let snapshot = buffer.read(cx).snapshot(cx);
    let Some(span) = active.source.place(&snapshot) else {
        return;
    };
    let start = active.cell_range.start.to_offset(&snapshot);
    let end = active.cell_range.end.to_offset(&snapshot);
    if start < span.start || start > end || end != span.end {
        return;
    }
    let Some(current) = active.source.text.get(start.0 - span.start.0..) else {
        return;
    };
    let field = active.editor.read(cx);
    let text = field.text(cx).replace('\n', " ");
    if text.trim() == active.source.original.trim().replace(r"\|", "|") {
        // Undo all the way back restores the original bars and padding too.
        active.source.restore(&buffer, cx);
        let snapshot = buffer.read(cx).snapshot(cx);
        active.cell_range = snapshot.anchor_before(span.start)
            ..snapshot.anchor_after(span.start + active.source.text.len());
        return;
    }
    let encoded = active.bars.write(field, &text, cx);
    let value = encoded.trim();
    if current.trim() == value {
        return;
    }
    let mut replacement = if current.trim().is_empty() {
        format!(" {value} ")
    } else {
        let leading = &current[..current.len() - current.trim_start().len()];
        let trailing = &current[current.trim_end().len()..];
        format!("{leading}{value}{trailing}")
    };
    let bar = bar_before_empty_cell(&snapshot, span.start, &replacement);
    replacement.insert_str(0, bar);
    let written = span.start + bar.len()..span.start + replacement.len();
    let step = active.source.write(&buffer, span, replacement, cx);
    let snapshot = buffer.read(cx).snapshot(cx);
    active.checked_at = snapshot.edit_count();
    active.cell_range = snapshot.anchor_before(written.start)..snapshot.anchor_after(written.end);
    cell_steps::remember(editor, step, cx);
    cx.notify();
}

/// A row can be written without its first bar. Where its first cell has nothing in it, the next
/// one would then be read as the first.
fn bar_before_empty_cell(
    snapshot: &MultiBufferSnapshot,
    start: MultiBufferOffset,
    text: &str,
) -> &'static str {
    let row = start.to_point(snapshot).row;
    let line_start = Point::new(row, 0).to_offset(snapshot);
    let is_first = text.trim().is_empty()
        && !snapshot
            .text_for_range(line_start..start)
            .any(|part| part.contains('|'));
    if is_first { "|" } else { "" }
}

fn unescaped_table_pipes(text: &str) -> Vec<usize> {
    let mut boundaries = Vec::new();
    let mut escaped = false;
    for (offset, byte) in text.bytes().enumerate() {
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'|' {
            boundaries.push(offset);
        }
    }
    boundaries
}

/// A formula of a row that has a bar in it.
struct FormulaOverBars {
    range: Range<usize>,
    /// Two prices with the edge of a cell between them can be written like a formula too:
    /// `| $5 | 10$ |`.
    may_be_prices: bool,
}

/// The formulas of a row, read sign by sign: the parser of Markdown takes the text for a line of
/// words, where the dollar of one cell can pair with that of the next and hide a formula.
fn formulas_over_bars(row: &str) -> Vec<FormulaOverBars> {
    let mut found = Vec::new();
    if !row.contains('$') && !row.contains(r"\(") {
        return found;
    }
    let has_bar = |range: Range<usize>| !unescaped_table_pipes(&row[range]).is_empty();
    let mut brackets = inline_bracket_math(row).into_iter().peekable();
    let mut at = 0;
    while let Some(rest) = row.get(at..).filter(|rest| !rest.is_empty()) {
        while brackets.next_if(|(range, _)| range.start < at).is_some() {}
        if let Some((range, source)) = brackets.next_if(|(range, _)| range.start == at) {
            at = range.end;
            if has_bar(source) {
                found.push(FormulaOverBars {
                    range,
                    may_be_prices: false,
                });
            }
            continue;
        }
        let run_of = |sign: char| rest.len() - rest.trim_start_matches(sign).len();
        let sign = rest.chars().next().unwrap_or_default();
        match sign {
            '\\' => at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            '`' => {
                let ticks = run_of('`');
                // The edge of a cell also ends its code.
                at = end_of_code(row, at + ticks, ticks)
                    .filter(|end| !has_bar(at..*end))
                    .unwrap_or(at + ticks);
            }
            '$' => {
                let dollars = run_of('$').min(2);
                let source = at + dollars;
                let Some(end) = end_of_formula(row, source, dollars) else {
                    at = source;
                    continue;
                };
                let range = at..end + dollars;
                at = range.end;
                if has_bar(source..end) {
                    let may_be_prices = dollars == 1 && may_be_prices(&row[source..end]);
                    if may_be_prices {
                        // The second dollar can begin a formula: `|$5|$x$|`.
                        at = source;
                    }
                    found.push(FormulaOverBars {
                        range,
                        may_be_prices,
                    });
                }
            }
            _ => at += sign.len_utf8(),
        }
    }
    found
}

/// Where the code ends that so many backticks before `from` began.
fn end_of_code(text: &str, from: usize, ticks: usize) -> Option<usize> {
    let mut at = from;
    while let Some(next) = text[at..].find('`') {
        at += next;
        let run = text[at..].len() - text[at..].trim_start_matches('`').len();
        at += run;
        if run == ticks {
            return Some(at);
        }
    }
    None
}

/// Where the dollars are that close the formula which begins at `from`, by the rules for formulas
/// among words.
fn end_of_formula(text: &str, from: usize, dollars: usize) -> Option<usize> {
    let mut is_escaped = false;
    let end = text[from..].bytes().enumerate().find_map(|(at, byte)| {
        if is_escaped {
            is_escaped = false;
            return None;
        }
        is_escaped = byte == b'\\';
        (byte == b'$' && (dollars == 1 || text[from + at + 1..].starts_with('$')))
            .then_some(from + at)
    })?;
    let source = &text[from..end];
    let is_formula = if dollars == 1 {
        !source.is_empty() && !loose_dollars(text, source, end + 1)
    } else {
        source.contains(|sign: char| !sign.is_whitespace() && sign != '|')
    };
    is_formula.then_some(end)
}

/// Whether what is between two dollars reads like the end of one price, cells, and the beginning
/// of another: `5 | 10`, `5 each | about 7`, `5 | US`.
fn may_be_prices(source: &str) -> bool {
    let bars = unescaped_table_pipes(source);
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return false;
    };
    let (first, last) = (source[..*first].trim(), source[last + 1..].trim());
    if [first, last]
        .iter()
        .any(|part| part.contains(['\\', '^', '_', '{', '}', '=', '<', '>']))
    {
        return false;
    }
    if first.is_empty() || last.is_empty() {
        // `|x|` has a second bar. A dollar alone in its cell leaves only one.
        return bars.len() == 1 || starts_with_amount(first);
    }
    let has_word = first
        .split(|character: char| !character.is_alphabetic())
        .any(|word| word.chars().count() >= 3);
    let ends_like_a_price = last.split_whitespace().last().is_some_and(|word| {
        let is_currency = word.len() >= 2 && word.bytes().all(|byte| byte.is_ascii_uppercase());
        let amount = word.trim_start_matches(|character: char| !character.is_alphanumeric());
        is_currency || is_amount(amount)
    });
    starts_with_amount(first) && (has_word || ends_like_a_price)
}

fn is_amount(word: &str) -> bool {
    word.starts_with(|character: char| character.is_ascii_digit())
        && word
            .chars()
            .all(|character| character.is_ascii_digit() || matches!(character, '.' | ',' | '\''))
}

/// Whether the text begins with a number that is a price, as in `5 each`, `1.2k` or `5/month`, and
/// not with one that belongs to a letter, as in `2x`.
fn starts_with_amount(text: &str) -> bool {
    let end = text
        .find(|character: char| {
            !character.is_ascii_digit() && !matches!(character, '.' | ',' | '\'')
        })
        .unwrap_or(text.len());
    let after = text[end..].trim_start_matches(['k', 'K', 'M']);
    text.starts_with(|character: char| character.is_ascii_digit())
        && !after.starts_with(char::is_alphabetic)
}

/// Leaves the bars that are edges of cells.
fn exclude_math_pipes(text: &str, pipes: &mut Vec<usize>) {
    if pipes.is_empty() {
        return;
    }
    let formulas = formulas_over_bars(text);
    pipes.retain(|pipe| {
        !formulas
            .iter()
            .any(|formula| !formula.may_be_prices && formula.range.contains(pipe))
    });
}

fn table_cell_ranges(text: &str, boundaries: &[usize]) -> Vec<Range<usize>> {
    let mut segments = Vec::new();
    let mut segment_start = 0;
    for &boundary in boundaries {
        segments.push(segment_start..boundary);
        segment_start = boundary + 1;
    }
    segments.push(segment_start..text.len());
    let is_blank = |range: &Range<usize>| {
        text.get(range.clone())
            .is_none_or(|segment| segment.trim().is_empty())
    };
    if segments.len() > 1 && is_blank(&segments[0]) {
        segments.remove(0);
    }
    if segments.len() > 1 && segments.last().is_some_and(is_blank) {
        segments.pop();
    }
    segments
}

fn table_alignments(line: &str) -> Option<Vec<CellAlignment>> {
    let trimmed = line.trim();
    if !trimmed.contains('|') {
        return None;
    }
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    trimmed
        .split('|')
        .map(|cell| {
            let cell = cell.trim();
            let dashes = cell.strip_prefix(':').unwrap_or(cell);
            let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
            if dashes.is_empty() || !dashes.bytes().all(|byte| byte == b'-') {
                return None;
            }
            Some(match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => CellAlignment::Center,
                (true, false) => CellAlignment::Left,
                (false, true) => CellAlignment::Right,
                (false, false) => CellAlignment::None,
            })
        })
        .collect()
}

/// The cells of a row of a table with so many columns, and whether bars in formulas were counted
/// with their cells to have no more than that.
fn split_table_row_text(text: &str, columns: usize) -> (Vec<Range<usize>>, bool) {
    // The bar of a formula is never the edge of a cell: a row can have fewer cells than the table,
    // and more, and rewriting it must not tear the formula.
    let mut pipes = unescaped_table_pipes(text);
    let written = pipes.len();
    let formulas = formulas_over_bars(text);
    let in_formula = |pipe: &usize, may_be_prices: bool| {
        formulas
            .iter()
            .any(|formula| formula.may_be_prices == may_be_prices && formula.range.contains(pipe))
    };
    pipes.retain(|pipe| !in_formula(pipe, false));
    let mut cells = table_cell_ranges(text, &pipes);
    // Only where the row has too many cells is `$5 | 10$` more likely a formula than two prices.
    if cells.len() > columns {
        let mut fewer = pipes.clone();
        fewer.retain(|pipe| !in_formula(pipe, true));
        let joined = table_cell_ranges(text, &fewer);
        if fewer.len() < pipes.len() && joined.len() <= columns {
            cells = joined;
            pipes = fewer;
        }
    }
    let is_joined = pipes.len() < written && cells.len() <= columns;
    (cells, is_joined)
}

fn table_line(snapshot: &MultiBufferSnapshot, row: u32) -> (String, MultiBufferOffset) {
    let start = Point::new(row, 0).to_offset(snapshot);
    let end = Point::new(row, snapshot.line_len(MultiBufferRow(row))).to_offset(snapshot);
    (snapshot.text_for_range(start..end).collect(), start)
}

/// Where the first cell of a row begins, after the space before it or the mark of a list.
fn row_edge(line: &str) -> usize {
    let bar = line.find('|').unwrap_or(0);
    if is_list_marks(&line[..bar]) {
        return bar;
    }
    line.len() - line.trim_start().len()
}

/// A bar in a heading, a quote or a new list item does not give the table
/// another row. Otherwise growing the table can write over the next block.
fn continues_table(line: &str) -> bool {
    let line = line.trim_start();
    if !line.contains('|')
        || line.starts_with('>')
        || line.starts_with("~~~")
        || line.starts_with("```")
    {
        return false;
    }
    let Some((mark, _)) = line.split_once([' ', '\t']) else {
        return true;
    };
    // With no outer bars the delimiter can itself start with a single dash.
    if mark == "-" && table_alignments(line).is_some() {
        return true;
    }
    !(mark.len() <= 6 && mark.bytes().all(|byte| byte == b'#')
        || matches!(mark, "*" | "+" | "-")
        || mark.strip_suffix(['.', ')']).is_some_and(|number| {
            (1..=9).contains(&number.len()) && number.bytes().all(|byte| byte.is_ascii_digit())
        }))
}

/// Parses the pipe table containing `near` straight from buffer text. Widget
/// click handlers must use this instead of the syntax tree: reparses are
/// asynchronous, so right after an edit the tree describes text that no
/// longer exists.
fn parse_table_at(
    snapshot: &MultiBufferSnapshot,
    near: MultiBufferOffset,
) -> Option<(Range<MultiBufferOffset>, TableStructure)> {
    let near = near.min(snapshot.len());
    let click_row = near.to_point(snapshot).row;
    let max_row = snapshot.max_point().row;
    let is_table_line = |row: u32| -> bool {
        let (text, _) = table_line(snapshot, row);
        !text.trim().is_empty() && text.contains('|')
    };

    if !is_table_line(click_row) {
        return None;
    }
    let mut first_row = click_row;
    while first_row > 0
        && continues_table(&table_line(snapshot, first_row).0)
        && is_table_line(first_row - 1)
    {
        first_row -= 1;
    }
    let mut last_row = click_row;
    while last_row < max_row && continues_table(&table_line(snapshot, last_row + 1).0) {
        last_row += 1;
    }
    // The block may over-extend into adjacent prose that happens to contain a
    // pipe; anchor on the delimiter row and take the line above as header.
    let (delimiter_row, alignments) = (first_row + 1..=last_row)
        .find_map(|row| Some((row, table_alignments(&table_line(snapshot, row).0)?)))?;
    parse_table_rows(
        snapshot,
        delimiter_row - 1,
        alignments,
        delimiter_row + 1..=last_row,
        false,
    )
}

fn parse_table_rows(
    snapshot: &MultiBufferSnapshot,
    header_row: u32,
    alignments: Vec<CellAlignment>,
    body_rows: impl Iterator<Item = u32>,
    require_math_header: bool,
) -> Option<(Range<MultiBufferOffset>, TableStructure)> {
    let split_row = |row| {
        let (text, start) = table_line(snapshot, row);
        // A table can begin in the line of a list's mark.
        let edge = if row == header_row {
            row_edge(&text)
        } else {
            0
        };
        let (text, start) = (&text[edge..], start + edge);
        let (cells, recovered) = split_table_row_text(text, alignments.len());
        let cells: Vec<_> = cells
            .into_iter()
            .map(|range| {
                // Outward bias lets a cell's anchors survive its own rewrite.
                snapshot.anchor_before(MultiBufferOffset(start.0 + range.start))
                    ..snapshot.anchor_after(MultiBufferOffset(start.0 + range.end))
            })
            .collect();
        (cells, recovered)
    };
    let (header, recovered) = split_row(header_row);
    if require_math_header && !recovered {
        return None;
    }
    let mut rows = Vec::new();
    let mut last_row = header_row + 1;
    for row in body_rows {
        rows.push(split_row(row).0);
        last_row = row;
    }

    let mut header = header;
    let columns = header
        .len()
        .max(rows.iter().map(|row| row.len()).max().unwrap_or(0));
    let sentinel = || Anchor::Min..Anchor::Min;
    header.resize_with(columns, sentinel);
    for row in &mut rows {
        row.resize_with(columns, sentinel);
    }

    let table_start = Point::new(header_row, 0).to_offset(snapshot);
    let table_end =
        Point::new(last_row, snapshot.line_len(MultiBufferRow(last_row))).to_offset(snapshot);
    Some((
        table_start..table_end,
        TableStructure {
            header,
            alignments,
            rows,
        },
    ))
}

#[derive(Clone, Copy)]
enum TableStructuralChange {
    AddColumn,
    AddRow,
    /// Before the column that is there now.
    InsertColumn(usize),
    /// Above the row that is there now.
    InsertRow(usize),
    MoveRow {
        from: usize,
        to: usize,
    },
    MoveColumn {
        from: usize,
        to: usize,
    },
    DeleteRow(usize),
    DeleteColumn(usize),
    /// Makes room for at least so many rows below the header, and columns.
    Grow {
        rows: usize,
        columns: usize,
    },
    /// Rewrites the table without structural additions, materializing any
    /// cells the source omitted.
    Normalize,
}

/// Finds the table currently at `table_range` by parsing live buffer text.
fn fresh_table_at(
    editor: &Editor,
    table_range: &Range<Anchor>,
    cx: &App,
) -> Option<(Range<MultiBufferOffset>, TableStructure)> {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    parse_table_at(&snapshot, table_range.start.to_offset(&snapshot))
        .or_else(|| parse_table_at(&snapshot, table_range.end.to_offset(&snapshot)))
}

/// Rebuilds the whole table source with an added row or column, normalized.
/// Resolves the table fresh at call time rather than trusting the caller's
/// captured structure.
fn apply_table_structural_change(
    editor: &mut Editor,
    stale_table_range: &Range<Anchor>,
    change: TableStructuralChange,
    cx: &mut Context<Editor>,
) {
    commit_active_cell(editor, cx);
    let Some((table_offsets, structure)) = fresh_table_at(editor, stale_table_range, cx) else {
        log::warn!(
            "markdown live preview: no table found at click position; ignoring structural change"
        );
        return;
    };
    let structure = &structure;
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let cell_text = |range: &Range<Anchor>| -> String {
        let start = range.start.to_offset(&snapshot);
        let end = range.end.to_offset(&snapshot);
        let text: String = snapshot.text_for_range(start..end).collect();
        text.trim().to_string()
    };

    let mut header: Vec<String> = structure.header.iter().map(&cell_text).collect();
    let mut alignments = structure.alignments.clone();
    let mut rows: Vec<Vec<String>> = structure
        .rows
        .iter()
        .map(|row| row.iter().map(&cell_text).collect())
        .collect();

    match change {
        TableStructuralChange::AddColumn => {
            header.push(String::new());
            alignments.push(CellAlignment::None);
            for row in &mut rows {
                row.push(String::new());
            }
        }
        TableStructuralChange::AddRow => {
            rows.push(vec![String::new(); header.len()]);
        }
        TableStructuralChange::InsertColumn(index) => {
            let index = index.min(header.len());
            header.insert(index, String::new());
            alignments.insert(index.min(alignments.len()), CellAlignment::None);
            for row in &mut rows {
                row.insert(index.min(row.len()), String::new());
            }
        }
        TableStructuralChange::InsertRow(index) => {
            rows.insert(index.min(rows.len()), vec![String::new(); header.len()]);
        }
        TableStructuralChange::MoveRow { from, to } => {
            if from < rows.len() && to < rows.len() {
                let row = rows.remove(from);
                rows.insert(to, row);
            }
        }
        TableStructuralChange::MoveColumn { from, to } => {
            if from < header.len() && to < header.len() {
                let cell = header.remove(from);
                header.insert(to, cell);
                if from < alignments.len() && to < alignments.len() {
                    let alignment = alignments.remove(from);
                    alignments.insert(to, alignment);
                }
                for row in &mut rows {
                    if from < row.len() && to < row.len() {
                        let cell = row.remove(from);
                        row.insert(to, cell);
                    }
                }
            }
        }
        TableStructuralChange::DeleteRow(index) => {
            if index < rows.len() {
                rows.remove(index);
            }
        }
        TableStructuralChange::DeleteColumn(index) => {
            // The last column stays, and the source as it is written.
            if header.len() <= 1 || index >= header.len() {
                return;
            }
            header.remove(index);
            if index < alignments.len() {
                alignments.remove(index);
            }
            for row in &mut rows {
                if index < row.len() {
                    row.remove(index);
                }
            }
        }
        TableStructuralChange::Grow {
            rows: least_rows,
            columns,
        } => {
            header.resize(columns.max(header.len()), String::new());
            rows.resize(least_rows.max(rows.len()), Vec::new());
        }
        TableStructuralChange::Normalize => {}
    }

    let columns = header.len();
    alignments.resize(columns, CellAlignment::None);
    for row in &mut rows {
        row.resize(columns, String::new());
    }

    // Without the space before it, a table in a list would leave the list.
    let header_row = table_offsets.start.to_point(&snapshot).row;
    let edge_of = |row| {
        let (mut line, _) = table_line(&snapshot, row);
        line.truncate(row_edge(&line));
        line
    };
    let (header_edge, edge) = (edge_of(header_row), edge_of(header_row + 1));

    let format_row = |edge: &str, cells: &[String]| -> String {
        let mut line = format!("{edge}|");
        for cell in cells {
            line.push(' ');
            if cell.is_empty() {
                line.push(' ');
            } else {
                line.push_str(cell);
            }
            line.push_str(" |");
        }
        line
    };
    let delimiter: String = {
        let mut line = format!("{edge}|");
        for alignment in &alignments {
            let marker = match alignment {
                CellAlignment::None => " --- ",
                CellAlignment::Left => " :-- ",
                CellAlignment::Center => " :-: ",
                CellAlignment::Right => " --: ",
            };
            line.push_str(marker);
            line.push('|');
        }
        line
    };

    let mut source = format_row(&header_edge, &header);
    source.push('\n');
    source.push_str(&delimiter);
    for row in &rows {
        source.push('\n');
        source.push_str(&format_row(&edge, row));
    }

    cell_steps::edit(editor, cx, |multibuffer, cx| {
        multibuffer.edit([(table_offsets.start..table_offsets.end, source)], None, cx);
    });
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.cursor_left_behind = true;
    }
}

/// Adds a row or a column, and puts the cursor in its first cell.
fn add_and_edit(
    weak_editor: &WeakEntity<Editor>,
    table_range: &Range<Anchor>,
    change: TableStructuralChange,
    window: &mut Window,
    cx: &mut App,
) {
    let new_cell = weak_editor
        .update(cx, |editor, cx| {
            apply_table_structural_change(editor, table_range, change, cx);
            let (_, structure) = fresh_table_at(editor, table_range, cx)?;
            let cell = match change {
                TableStructuralChange::AddRow => structure.rows.last()?.first(),
                TableStructuralChange::AddColumn => structure.header.last(),
                TableStructuralChange::InsertRow(index) => structure.rows.get(index)?.first(),
                TableStructuralChange::InsertColumn(index) => structure.header.get(index),
                _ => None,
            };
            cell.cloned()
        })
        .log_err()
        .flatten();
    if let Some(cell) = new_cell {
        start_cell_edit(weak_editor.clone(), cell, None, window, cx);
    }
}

/// The editable table widget: rendered grid, click-to-edit cells, and
/// add-row/add-column affordances.
#[allow(clippy::too_many_arguments)]
fn cell_math_ranges(text: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let mut formulas = Vec::new();
    let mut code = Vec::new();
    let parser = pulldown_cmark::Parser::new_ext(text, pulldown_cmark::Options::ENABLE_MATH);
    for (event, range) in parser.into_offset_iter() {
        // A cell is one line, so `$$...$$` renders inline there, as it does
        // mid-line in the editor; only single-`$` math needs tight delimiters.
        let source = match event {
            pulldown_cmark::Event::Code(_) => {
                code.push(range);
                continue;
            }
            pulldown_cmark::Event::InlineMath(source) => {
                if loose_dollars(text, &source, range.end) {
                    continue;
                }
                source
            }
            pulldown_cmark::Event::DisplayMath(source) => source,
            _ => continue,
        };
        if source.trim().is_empty() {
            continue;
        }
        let delimiter = text.get(range.clone()).map_or(1, |construct| {
            construct.len() - construct.trim_start_matches('$').len()
        });
        let (Some(source_start), Some(source_end)) = (
            range.start.checked_add(delimiter),
            range.end.checked_sub(delimiter),
        ) else {
            continue;
        };
        if source_start < source_end {
            formulas.push((range, source_start..source_end));
        }
    }
    let taken: Vec<Range<usize>> = code
        .into_iter()
        .chain(formulas.iter().map(|(construct, _)| construct.clone()))
        .collect();
    for (construct, source) in inline_bracket_math(text) {
        if !taken
            .iter()
            .any(|span| span.start < construct.end && construct.start < span.end)
        {
            formulas.push((construct, source));
        }
    }
    formulas.sort_by_key(|(construct, _)| construct.start);
    formulas
}

/// The `\(...\)` formulas of one line of text, as (construct, source) byte
/// ranges. A delimiter's backslash must not itself be escaped, so `\\(` is a
/// backslash and a parenthesis.
fn inline_bracket_math(text: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let is_delimiter = |index: usize, delimiter: &str| {
        text.get(index..)
            .is_some_and(|rest| rest.starts_with(delimiter))
            && text[..index]
                .bytes()
                .rev()
                .take_while(|&byte| byte == b'\\')
                .count()
                % 2
                == 0
    };
    let mut formulas = Vec::new();
    let mut search_from = 0;
    while let Some(offset) = text.get(search_from..).and_then(|rest| rest.find(r"\(")) {
        let open = search_from + offset;
        search_from = open + 2;
        if !is_delimiter(open, r"\(") {
            continue;
        }
        let mut close_search = open + 2;
        let close = loop {
            let Some(offset) = text.get(close_search..).and_then(|rest| rest.find(r"\)")) else {
                break None;
            };
            let candidate = close_search + offset;
            if is_delimiter(candidate, r"\)") {
                break Some(candidate);
            }
            close_search = candidate + 2;
        };
        let Some(close) = close else {
            break;
        };
        // As in the editor, a later opener means this one was a stray escape.
        let open = text[open + 2..close]
            .match_indices(r"\(")
            .map(|(offset, _)| open + 2 + offset)
            .filter(|&candidate| is_delimiter(candidate, r"\("))
            .last()
            .unwrap_or(open);
        if text[open + 2..close].trim().is_empty() {
            continue;
        }
        formulas.push((open..close + 2, open + 2..close));
        search_from = close + 2;
    }
    formulas
}

/// Pandoc's rule for single-`$` math: a closing `$` followed by a digit is a
/// price, not a delimiter, so "$0.20 / $0.80 ≈ **$1.00**" stays prose even
/// though `$0.80 ≈ **$` has no space inside either delimiter.
fn loose_dollars(text: &str, source: &str, end: usize) -> bool {
    source.starts_with(char::is_whitespace)
        || source.ends_with(char::is_whitespace)
        || closes_before_digit(text, end)
}

fn closes_before_digit(text: &str, close_end: usize) -> bool {
    text.get(close_end..)
        .and_then(|rest| rest.chars().next())
        .is_some_and(|character| character.is_ascii_digit())
}

/// The style of a cell's text with the alignment of its column. A Markdown
/// element takes its alignment from the style, not from the box around it, so
/// only this puts the lines of a text that wraps where the column asks.
fn aligned(style: &MarkdownStyle, alignment: CellAlignment) -> MarkdownStyle {
    let mut style = style.clone();
    style.base_text_style.text_align = alignment.side();
    style
}

/// A table's block as it was on the page, when a new one takes its place.
struct RemovedTable {
    rows: usize,
    /// Its height in rows, as the page measured it.
    measured: u32,
    /// The height it was first drawn at, before it was measured.
    estimate: u32,
}

/// The Markdown of the texts in one table's cells: the data row (`None` for the
/// header), the column, and the index of the piece in the cell.
type TableCells = HashMap<(Option<usize>, usize, usize), Entity<Markdown>>;

/// What a table cell draws: its Markdown runs and the formulas between them.
enum CellPiece {
    Text {
        markdown: Entity<Markdown>,
        space_before: bool,
        space_after: bool,
        /// Such as the bracket before a formula.
        is_only_signs: bool,
    },
    Math {
        key: MathKey,
        /// Where the link leads that it is in the text of.
        link: Option<SharedString>,
        /// Whether it is within `==…==`.
        marked: bool,
    },
    /// What follows begins a new line.
    Break,
}

impl CellPiece {
    /// Whether no line may begin with this piece, as it is a formula and the bracket before it is
    /// `before`, or the other way round.
    fn holds_to(&self, before: &CellPiece) -> bool {
        match (before, self) {
            (
                Self::Text {
                    space_after,
                    is_only_signs,
                    ..
                },
                Self::Math { .. },
            ) => *is_only_signs && !space_after,
            (
                Self::Math { .. },
                Self::Text {
                    space_before,
                    is_only_signs,
                    ..
                },
            ) => *is_only_signs && !space_before,
            _ => false,
        }
    }

    /// Whether there is a space between the piece at `index` and the next one. It goes with this
    /// piece, so that a line which the next one begins does not stand in.
    fn is_space_after(pieces: &[Self], index: usize) -> bool {
        let Some(next) = pieces.get(index + 1) else {
            return false;
        };
        matches!(
            pieces.get(index),
            Some(Self::Text {
                space_after: true,
                ..
            })
        ) || matches!(
            next,
            Self::Text {
                space_before: true,
                ..
            }
        )
    }
}

fn render_cell_pieces(
    cell_id: SharedString,
    look: Look,
    space: gpui::AbsoluteLength,
    pieces: &[CellPiece],
    on_formula_press: OnFormulaPress,
    math_color: Hsla,
    alignment: CellAlignment,
    editor: &WeakEntity<Editor>,
    markdown_element: &dyn Fn(&Entity<Markdown>) -> AnyElement,
) -> AnyElement {
    // `min_w_0` is load-bearing: as a flex item the markdown container would
    // otherwise take its min-content width, which for text measured without a
    // definite width is the whole unwrapped line. The cell itself still
    // shrinks to its column share, so long content spills over the border
    // instead of wrapping.
    if let [CellPiece::Text { markdown, .. }] = pieces {
        return div()
            .min_w_0()
            .child(markdown_element(markdown))
            .into_any_element();
    }
    let has_breaks = pieces.iter().any(|piece| matches!(piece, CellPiece::Break));
    let mut items: Vec<Vec<AnyElement>> = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        let begins_line = index
            .checked_sub(1)
            .and_then(|before| pieces.get(before))
            .is_none_or(|before| matches!(before, CellPiece::Break));
        let has_space = CellPiece::is_space_after(pieces, index);
        let element = match piece {
            // As wide as the cell, it takes a row of the pieces to itself, and what follows
            // goes below. One at the start or after another one is an empty line.
            CellPiece::Break => div()
                .w_full()
                .when(begins_line, |this| this.child(" "))
                .into_any_element(),
            CellPiece::Text { markdown, .. } => div()
                .debug_selector({
                    let cell_id = cell_id.clone();
                    move || format!("{cell_id}-piece-{index}")
                })
                .min_w_0()
                .when(has_space, |this| this.mr(space))
                .child(markdown_element(markdown))
                .into_any_element(),
            CellPiece::Math { key, link, marked } => {
                let key = key.clone();
                let piece_id = SharedString::from(format!("{cell_id}-piece-{index}"));
                let on_formula_press = on_formula_press.clone();
                let index_among_same = pieces
                        .iter()
                        .take(index)
                        .filter(|piece| matches!(piece, CellPiece::Math { key: other, .. } if *other == key))
                        .count();
                let around_id = piece_id.clone();
                let formula = at_editor_font_size(move |font_size, cx| {
                    match cx
                        .try_global::<MathCache>()
                        .and_then(|cache| cache.entries.get(&key))
                    {
                        Some(MathEntry::Ready {
                            ink,
                            baseline_fraction,
                            width_em,
                            height_em,
                            number_mismatch,
                            unknown,
                            ..
                        }) => {
                            let line_id = ElementId::Name(piece_id.clone());
                            // The row centers its pieces, as the editor
                            // centers inline elements in a line, so the
                            // placeholder's padding puts the formula's
                            // baseline on the text's here too.
                            let layout = InlineMathLayout::new(
                                *baseline_fraction,
                                *width_em,
                                *height_em,
                                font_size,
                                look,
                                cx,
                            );
                            let formula = DrawnFormula::new(key.clone(), *width_em, *height_em);
                            let selector = formula.selector();
                            div()
                                .debug_selector(move || piece_id.to_string())
                                .relative()
                                .flex_none()
                                .h(layout.element_height())
                                .w(layout.width)
                                .pt(layout.pad_top)
                                .pb(layout.pad_bottom)
                                .on_children_prepainted(formula.follow())
                                .on_any_mouse_down(move |event, window, cx| {
                                    on_formula_press(&formula, index_among_same, event, window, cx)
                                })
                                .child(
                                    ink.element(math_color, cx)
                                        .debug_selector(selector)
                                        .h(layout.height)
                                        .w(layout.width),
                                )
                                .children(number_check::unknown_word(
                                    line_id.clone(),
                                    unknown.as_ref().filter(|_| !look.is_reading()),
                                    layout.pad_top + layout.height,
                                ))
                                .children(number_check::mismatch_line(
                                    line_id,
                                    number_mismatch.as_ref(),
                                    layout.pad_top + layout.height,
                                    cx,
                                ))
                                .into_any_element()
                        }
                        entry => math_source_fallback(
                            ElementId::Name(piece_id),
                            format!("${}$", key.source).into(),
                            entry,
                            font_size,
                            look,
                            cx,
                        ),
                    }
                })
                .into_any_element();
                let formula =
                    cell_text::formula_in_text(formula, around_id, link.clone(), *marked, editor);
                div()
                    .flex_none()
                    .when(has_space, |this| this.mr(space))
                    .child(formula)
                    .into_any_element()
            }
        };
        // A formula is less tall than a line of text. Where a cell has more lines than one,
        // what begins a line goes with a sign that takes no width, as one item, so that
        // the line is as tall as one of text.
        let element = if !has_breaks || !begins_line || matches!(piece, CellPiece::Break) {
            element
        } else {
            h_flex()
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child("\u{200b}"),
                )
                .child(element)
                .into_any_element()
        };
        let before = index.checked_sub(1).and_then(|before| pieces.get(before));
        match items.last_mut() {
            Some(item) if before.is_some_and(|before| piece.holds_to(before)) => item.push(element),
            _ => items.push(vec![element]),
        }
    }
    h_flex()
        .min_w_0()
        .flex_wrap()
        // The rows of pieces that wrap stand where the cell's text does.
        .map(|this| match alignment {
            CellAlignment::Center => this.justify_center(),
            CellAlignment::Right => this.justify_end(),
            _ => this,
        })
        .children(items.into_iter().map(|mut item| match item.len() {
            1 => item.remove(0),
            _ => h_flex().flex_none().children(item).into_any_element(),
        }))
        .into_any_element()
}

/// The handles of the columns stand in one above the table, and the button that adds a row in one
/// below it, so that there is as much room above as below.
const TABLE_STRIP_HEIGHT: gpui::Pixels = gpui::px(16.);
/// Of the buttons to the right of it.
const TABLE_BUTTONS_WIDTH: gpui::Pixels = gpui::px(22.);

/// Cached shaped pixel widths of a table's columns while writing, so a
/// proportional font does not wrap a short unit because `'0'` is narrower than
/// `W` or `m`.
#[derive(Default)]
struct WritingTableColumns(
    parking_lot::Mutex<Option<((SharedString, gpui::Pixels, usize), Vec<TableColumnMetrics>)>>,
);

impl WritingTableColumns {
    fn get<'a>(
        &self,
        rows: impl Iterator<Item = &'a Vec<Vec<CellPiece>>> + Clone,
        window: &Window,
        cx: &App,
    ) -> Vec<TableColumnMetrics> {
        let setting = (
            Look::Writing.font(cx).family,
            Look::Writing.text_size(cx),
            rows.clone()
                .flatten()
                .flatten()
                .filter(|piece| match piece {
                    CellPiece::Math { key, .. } => cx
                        .try_global::<MathCache>()
                        .and_then(|cache| cache.entries.get(key))
                        .is_some_and(|entry| matches!(entry, MathEntry::Ready { .. })),
                    _ => false,
                })
                .count(),
        );
        let mut known = self.0.lock();
        if let Some((known_setting, columns)) = &*known
            && *known_setting == setting
        {
            return columns.clone();
        }
        let space = window.rem_size() * 0.3;
        let mut columns: Vec<TableColumnMetrics> = Vec::new();
        for (row_index, row) in rows.enumerate() {
            for (index, pieces) in row.iter().enumerate() {
                let widths = cell_widths(pieces, Look::Writing, row_index == 0, space, window, cx);
                if columns.len() == index {
                    columns.push(TableColumnMetrics::default());
                }
                if let Some(column) = columns.get_mut(index) {
                    column.take_in_widths(widths);
                }
            }
        }
        *known = Some((setting, columns.clone()));
        columns
    }
}

/// The widths of a cell's text, in which `space` stands between two pieces.
fn cell_widths(
    pieces: &[CellPiece],
    look: Look,
    is_header: bool,
    space: Pixels,
    window: &Window,
    cx: &App,
) -> callout_title::TextWidths {
    let mut line = px(0.);
    let mut widest = callout_title::TextWidths::default();
    // What a line cannot break in, such as a formula and its bracket.
    let mut run = callout_title::TextWidths::default();
    for (index, piece) in pieces.iter().enumerate() {
        let source = match piece {
            // Each line counts by itself.
            CellPiece::Break => {
                line = px(0.);
                continue;
            }
            CellPiece::Text { markdown, .. } => markdown.read(cx).source().clone(),
            CellPiece::Math { key, .. } => format!("${}$", key.source).into(),
        };
        let widths = callout_title::text_widths(look, &source, is_header, window, cx);
        // The space behind it stays where the next piece has a line to itself.
        let space_after = match CellPiece::is_space_after(pieces, index) {
            true => space,
            false => px(0.),
        };
        line += widths.line + space_after;
        let before = index.checked_sub(1).and_then(|before| pieces.get(before));
        if !before.is_some_and(|before| piece.holds_to(before)) {
            run = callout_title::TextWidths::default();
        }
        run.held += widths.held + space_after;
        run.word += widths.word + space_after;
        widest.line = widest.line.max(line);
        widest.held = widest.held.max(run.held);
        widest.word = widest.word.max(run.word);
    }
    // Give a short group such as a sign and its unit, or a list of
    // signs, one line while all columns have room for it.
    if widest.line <= look.text_size(cx) * 8.
        && pieces
            .iter()
            .any(|piece| matches!(piece, CellPiece::Math { .. }))
    {
        widest.held = widest.line;
    }
    widest
}

fn render_table_block(
    structure: TableStructure,
    header_markdown: Vec<Vec<CellPiece>>,
    rows_markdown: Vec<Vec<Vec<CellPiece>>>,
    editor: WeakEntity<Editor>,
    table_range: Range<Anchor>,
    indent_columns: u32,
    base_directory: Option<PathBuf>,
    image_cache: Entity<RetainAllImageCache>,
    drawing_cache: Entity<suzuri_ink::DrawingCache>,
) -> RenderBlock {
    let known_columns = reading::table::KnownColumns::default();
    let writing_columns = WritingTableColumns::default();
    let across = table_scroll::Across::default();
    Arc::new(move |block_cx| {
        let look = Look::of_weak(&editor, block_cx.app);
        let measures = look.is_reading().then(|| Measures::new(block_cx.app));
        let style = {
            let mut style = block_markdown_style(look, block_cx.window, block_cx.app);
            style.height_is_multiple_of_line_height = true;
            if let Some(measures) = &measures {
                let line_height = gpui::relative(measures.tight_line_height());
                style.base_text_style.line_height = line_height;
                style.container_style.text.line_height = Some(line_height);
                style.paragraph_line_height = line_height;
            }
            style
        };
        let header_style = measures.is_some().then(|| {
            let mut style = style.clone();
            style.base_text_style.font_weight = TABLE_HEADER_WEIGHT;
            style.container_style.text.font_weight = Some(TABLE_HEADER_WEIGHT);
            style
        });
        // A table wider than the text scrolls inside the block: replace
        // blocks never extend the editor's own scroll range, so content past
        // the viewport would be unreachable.
        let room = TextRoom::of(&editor, indent_columns, block_cx);
        let editable = !look.is_reading() && !is_locked(&editor, block_cx.app);
        let colors = block_cx.app.theme().colors().clone();
        let style_of_rows = style;
        let text_pressed = Rc::new(std::cell::Cell::new(false));
        let pressed_sign = Rc::new(std::cell::Cell::new(None));
        // What a right click is on, for the menu of its cell.
        let right_clicked = Rc::new(std::cell::Cell::new(None));
        let on_formula_press: OnFormulaPress = Rc::new({
            let pressed_sign = pressed_sign.clone();
            let right_clicked = right_clicked.clone();
            move |formula, index, event, _, _| match event.button {
                MouseButton::Left => pressed_sign.set(formula.pressed(index, event)),
                MouseButton::Right => {
                    right_clicked.set(Some(note_menu::Thing::drawn_formula(formula.source())))
                }
                _ => {}
            }
        });
        let is_read = look.is_reading();
        let cell_markdown_element = |markdown: &Entity<Markdown>, style: &MarkdownStyle| {
            let editor = editor.clone();
            let text_pressed = text_pressed.clone();
            let right_clicked = right_clicked.clone();
            let pressed_markdown = markdown.clone();
            let base_directory = base_directory.clone();
            let image_cache = image_cache.clone();
            let drawing_cache = drawing_cache.clone();
            let element = MarkdownElement::new(markdown.clone(), style.clone())
                .image_resolver(move |destination, _cx| {
                    resolve_image_source(
                        destination,
                        base_directory.as_deref(),
                        &image_cache,
                        &drawing_cache,
                    )
                })
                .paint_images_as(Rc::new(lamp_pictures::paint_figure))
                .on_url_click(move |url, window, cx| {
                    open_rendered_link(&editor, &url, None, window, cx)
                })
                // Reported only for a press off any link. Blocking it keeps
                // the markdown from taking focus for a selection; the cell's
                // own press handler opens the cell editor instead.
                .on_source_click(move |_, _, _, _| {
                    text_pressed.set(!is_read);
                    !is_read
                });
            div()
                .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                    let link = pressed_markdown.read(cx).context_menu_link();
                    right_clicked.set(link.map(|url| note_menu::Thing::drawn_link(url)));
                })
                .child(element)
                .into_any_element()
        };

        let (active_range, active_editor) = editor
            .upgrade()
            .and_then(|entity| {
                let editor_ref = entity.read(block_cx.app);
                let snapshot = editor_ref
                    .buffer()
                    .read(block_cx.app)
                    .snapshot(block_cx.app);
                editor_ref
                    .addon::<LivePreviewAddon>()
                    .and_then(|addon| addon.active_cell.as_ref())
                    .map(|cell| {
                        (
                            Some(
                                cell.cell_range.start.to_offset(&snapshot).0
                                    ..cell.cell_range.end.to_offset(&snapshot).0,
                            ),
                            Some(cell.editor.clone()),
                        )
                    })
            })
            .unwrap_or((None, None));
        let resolved = editor.upgrade().map(|entity| {
            entity
                .read(block_cx.app)
                .buffer()
                .read(block_cx.app)
                .snapshot(block_cx.app)
        });
        let selected_cells =
            editor
                .upgrade()
                .zip(resolved.as_ref())
                .and_then(|(entity, snapshot)| {
                    let selection = entity
                        .read(block_cx.app)
                        .addon::<LivePreviewAddon>()?
                        .selected_cells
                        .as_ref()?;
                    (selection.table_range.start.to_offset(snapshot)
                        == table_range.start.to_offset(snapshot))
                    .then(|| (selection.grid_rows(), selection.columns()))
                });
        let (selected_unit, drag_source_unit, drop_boundary) = editor
            .upgrade()
            .zip(resolved.as_ref())
            .and_then(|(entity, snapshot)| {
                let addon = entity.read(block_cx.app).addon::<LivePreviewAddon>()?;
                let table_start = table_range.start.to_offset(snapshot);
                let unit_in_this_table = |selection: &Option<TableUnitSelection>| {
                    selection
                        .as_ref()
                        .filter(|selection| {
                            selection.table_range.start.to_offset(snapshot) == table_start
                        })
                        .map(|selection| selection.unit)
                };
                let dragging = block_cx.app.has_active_drag();
                let boundary = addon
                    .drop_boundary
                    .as_ref()
                    .filter(|(range, _)| range.start.to_offset(snapshot) == table_start)
                    .map(|(_, boundary)| *boundary)
                    .filter(|_| dragging);
                Some((
                    unit_in_this_table(&addon.selected_table_unit),
                    unit_in_this_table(&addon.drag_source).filter(|_| dragging),
                    boundary,
                ))
            })
            .unwrap_or((None, None, None));

        // Fixed per-column widths keep every row's cells aligned without
        // flex growth: growing distributed leftover space equally, which
        // ballooned short columns whenever the block was wider than the
        // table's content.
        // A cap on a long paragraph, in the font of the page.
        let character_width = {
            let font = look.font(block_cx.app);
            let font_size = look.text_size(block_cx.app);
            let text_system = block_cx.window.text_system();
            let font_id = text_system.resolve_font(&font);
            text_system
                .ch_advance(font_id, font_size)
                .log_err()
                .unwrap_or(block_cx.em_width)
        };
        // `px_2` on both sides, plus the cell border and rounding slack.
        let cell_padding = block_cx.window.rem_size() + gpui::px(6.);
        let column_width =
            move |characters: f32| (character_width * characters + cell_padding).max(gpui::px(48.));
        // The handles hang into the margin, where there is one.
        let handle_width = if editable {
            gpui::px(14.).min(room.left - block_cx.margins.gutter.width)
        } else {
            gpui::px(0.)
        };
        // What is being written in a cell is not in the note yet, so its
        // column is made as wide as that text asks, not the saved one.
        let mut active_column: Option<(usize, bool, String)> = None;
        if let (Some(snapshot), Some(active), Some(active_editor)) =
            (&resolved, &active_range, &active_editor)
        {
            let found = std::iter::once(&structure.header)
                .chain(&structure.rows)
                .enumerate()
                .find_map(|(row_index, cells)| {
                    cells
                        .iter()
                        .position(|cell| {
                            let start = cell.start.to_offset(snapshot).0;
                            let end = cell.end.to_offset(snapshot).0;
                            *active == (start..end)
                        })
                        .map(|column| (column, row_index == 0))
                });
            if let Some((column_index, is_header)) = found {
                let text = active_editor.read(block_cx.app).text(block_cx.app);
                active_column = Some((column_index, is_header, text));
            }
        }
        let editing = active_column
            .as_ref()
            .zip(active_editor.as_ref())
            .map(|((column, _, _), cell)| (*column, cell.entity_id()));
        let mut column_widths = match &measures {
            None => {
                // Only the drawn pieces need room. Counting the source too
                // would make even a short fraction as wide as its LaTeX.
                let mut columns = writing_columns.get(
                    std::iter::once(&header_markdown).chain(&rows_markdown),
                    block_cx.window,
                    block_cx.app,
                );
                if let Some((index, is_header, text)) = active_column
                    && let Some(column) = columns.get_mut(index)
                {
                    // This cell alone shows the Markdown itself. Leave room
                    // for the source where it fits, or let the editor wrap it.
                    let mut font = look.font(block_cx.app);
                    if is_header {
                        font.weight = FontWeight::BOLD;
                    }
                    let size = look.text_size(block_cx.app);
                    for line in text.lines() {
                        let run = gpui::TextRun {
                            len: line.len(),
                            font: font.clone(),
                            ..Default::default()
                        };
                        let line = block_cx.window.text_system().shape_line(
                            line.to_owned().into(),
                            size,
                            &[run],
                            None,
                        );
                        column.take_in_widths(callout_title::TextWidths {
                            line: line.width().ceil(),
                            ..Default::default()
                        });
                    }
                }
                let max_width = f32::from(character_width * MAX_TABLE_COLUMN_CHARACTERS);
                for column in &mut columns {
                    // A long line of words can wrap. A single formula cannot.
                    column.natural = column.natural.min(max_width).max(column.word);
                    column.minimum = column.minimum.min(column.natural);
                }
                fit_table_column_widths(&columns, room.width, |content| {
                    (gpui::px(content) + cell_padding).max(gpui::px(48.))
                })
            }
            Some(measures) => {
                let columns = known_columns.get(
                    std::iter::once(&header_markdown).chain(&rows_markdown),
                    block_cx.window,
                    block_cx.app,
                );
                let (padding, _) = measures.cell_padding();
                // The first column has a line on both of its sides.
                let edge = gpui::px(1.);
                fit_table_column_widths(&columns, room.width - edge, |content| {
                    (gpui::px(content) + padding * 2. + edge).max(measures.least_table_column())
                })
            }
        };
        // Layout snaps each cell separately. Add those same widths when
        // finding the far edge and the cell the cursor has reached.
        for width in &mut column_widths {
            *width = block_cx.window.pixel_snap(*width);
        }
        let fallback_column_width = column_width(8.);
        let mut table_width = column_widths
            .iter()
            .fold(gpui::px(0.), |total, width| total + *width)
            + gpui::px(if look.is_reading() { 1. } else { 0. });
        // If only the last padding and border would be hidden, bring the
        // frame in without taking any space from the text.
        let padding = measures.as_ref().map_or_else(
            || block_cx.window.rem_size() / 2.,
            |measures| measures.cell_padding().0,
        );
        let excess = (table_width - room.width).ceil();
        let mut last_padding = padding;
        if excess > px(0.)
            && excess <= padding + px(1.)
            && let Some(last) = column_widths.last_mut()
        {
            *last -= excess;
            table_width -= excess;
            last_padding -= excess / 2.;
        }
        // The grid needs its explicit content width: fixed-width cells only
        // overflow their rows visually, so without it the scroll container
        // measures no overflow and refuses to scroll.
        let grid_width = handle_width + table_width;
        let table_left = room.left + ((room.width - table_width) / 2.).max(gpui::px(0.)).floor();

        let space: gpui::AbsoluteLength = match look {
            Look::Writing => rems(0.3).into(),
            Look::Reading => {
                let text_size = look.text_size(block_cx.app);
                reading::page::space_width(text_size, block_cx.app).into()
            }
        };

        let render_cell = |cell_range: &Range<Anchor>,
                           pieces: &[CellPiece],
                           column: usize,
                           data_row: Option<usize>| {
            let is_header = data_row.is_none();
            let unit_covers_cell = |unit: Option<TableUnit>| match unit {
                Some(TableUnit::Row(row)) => data_row == Some(row),
                Some(TableUnit::Column(unit_column)) => column == unit_column,
                None => false,
            };
            let in_selected_unit = unit_covers_cell(selected_unit);
            let grid_row = data_row.map_or(0, |row| row + 1);
            let position = (grid_row, column);
            // Which outer edges of the selected rectangle this cell sits on.
            let selection_edges = selected_cells
                .as_ref()
                .filter(|(rows, columns)| rows.contains(&grid_row) && columns.contains(&column))
                .map(|(rows, columns)| {
                    (
                        grid_row == *rows.start(),
                        column == *columns.end(),
                        grid_row == *rows.end(),
                        column == *columns.start(),
                    )
                });
            // The dragged unit gets the tint only: recoloring its borders
            // reads as a second insertion line.
            let is_drag_source_cell = unit_covers_cell(drag_source_unit);
            // Full-height line exactly on the insertion boundary. Boundary b
            // draws on the left edge of column b; the end boundary draws on
            // the right edge of the last column.
            let column_insertion = match (drag_source_unit, drop_boundary) {
                (Some(TableUnit::Column(_)), Some(TableBoundary::Column(boundary))) => {
                    if boundary == column {
                        Some(false)
                    } else if boundary == structure.header.len()
                        && column + 1 == structure.header.len()
                    {
                        Some(true)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            let mut width = column_widths
                .get(column)
                .copied()
                .unwrap_or(fallback_column_width);
            if look.is_reading() && column == 0 {
                width += gpui::px(1.);
            }
            let is_active = match (&resolved, &active_range) {
                (Some(snapshot), Some(active)) => {
                    let start = cell_range.start.to_offset(snapshot).0;
                    let end = cell_range.end.to_offset(snapshot).0;
                    *active == (start..end)
                }
                _ => false,
            };
            let alignment = structure
                .alignments
                .get(column)
                .copied()
                .unwrap_or(CellAlignment::None);

            let is_sentinel = cell_range.start == Anchor::Min && cell_range.end == Anchor::Min;
            let mut cell = div()
                .debug_selector(|| {
                    format!(
                        "mdlp-cell-{}-{column}",
                        data_row
                            .map(|row| row.to_string())
                            .unwrap_or_else(|| "h".into())
                    )
                })
                .flex_none()
                .w(width)
                .px(if column + 1 == column_widths.len() {
                    last_padding
                } else {
                    padding
                })
                .map(|this| match &measures {
                    None => this.py_1().min_h(block_cx.line_height + gpui::px(10.)),
                    Some(measures) => this
                        .py(measures.cell_padding().1)
                        .line_height(gpui::relative(measures.tight_line_height())),
                })
                .border_r_1()
                .border_b_1()
                .when(column == 0, |this| this.border_l_1())
                .when(is_header, |this| this.border_t_1())
                .border_color(if look.is_reading() {
                    reading::page::line_color(&editor, block_cx.app)
                } else {
                    colors.border_variant
                })
                .flex()
                .items_center()
                .map(|this| match alignment {
                    CellAlignment::Center => this.justify_center(),
                    CellAlignment::Right => this.justify_end(),
                    _ => this,
                })
                .when(is_header, |this| match look {
                    Look::Writing => this
                        .bg(colors.elevated_surface_background)
                        .font_weight(FontWeight::BOLD),
                    Look::Reading => this.font_weight(TABLE_HEADER_WEIGHT),
                })
                .when(in_selected_unit, |this| {
                    this.bg(colors.element_selected)
                        .border_color(colors.border_focused)
                })
                .when(is_drag_source_cell, |this| this.bg(colors.element_selected))
                .when_some(selection_edges, |this, (top, right, bottom, left)| {
                    // Overlay, not the cell's own borders, which draw only
                    // the right and bottom grid lines.
                    let outline = div()
                        .absolute()
                        .top(gpui::px(-1.))
                        .bottom(gpui::px(-1.))
                        .left(gpui::px(-1.))
                        .right(gpui::px(-1.))
                        .border_color(colors.border_focused)
                        .when(top, |outline| outline.border_t_2())
                        .when(right, |outline| outline.border_r_2())
                        .when(bottom, |outline| outline.border_b_2())
                        .when(left, |outline| outline.border_l_2());
                    this.relative().bg(colors.element_selected).child(outline)
                })
                .when_some(column_insertion, |this, after| {
                    // Overlay, not a border: borders recolor the cell's own
                    // grid lines and shift layout; an absolute bar draws one
                    // continuous line on the boundary.
                    let bar = div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .w(gpui::px(3.))
                        .bg(colors.border_focused);
                    this.relative().child(if after {
                        bar.right(gpui::px(-2.))
                    } else {
                        bar.left(gpui::px(-2.))
                    })
                })
                .when(editable, |this| {
                    this.capture_any_mouse_down({
                        let weak = editor.clone();
                        let cell_table_range = table_range.clone();
                        move |event, _, cx| {
                            if event.button != MouseButton::Left {
                                return;
                            }
                            weak.update(cx, |editor, _| {
                                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                                    addon.cell_press = Some((cell_table_range.clone(), position));
                                }
                            })
                            .log_err();
                        }
                    })
                    .on_mouse_move({
                        let weak = editor.clone();
                        let cell_table_range = table_range.clone();
                        move |event, window, cx| {
                            if event.pressed_button != Some(MouseButton::Left) {
                                return;
                            }
                            extend_cell_selection(&weak, &cell_table_range, position, window, cx);
                        }
                    })
                    .on_drag_move::<TableColumnDrag>({
                        let weak = editor.clone();
                        let cell_table_range = table_range.clone();
                        move |event, _, cx| {
                            if !event.bounds.contains(&event.event.position) {
                                return;
                            }
                            if event.drag(cx).table_start != cell_table_range.start {
                                return;
                            }
                            // Pointer-side precision: the near half of a column
                            // targets the boundary before it, the far half after.
                            let after = event.event.position.x > event.bounds.center().x;
                            let boundary = TableBoundary::Column(column + usize::from(after));
                            set_drop_boundary(&weak, &cell_table_range, boundary, cx);
                        }
                    })
                });

            let menu_place = note_menu::PlaceInTable {
                table: table_range.clone(),
                part: note_menu::PartOfTable::Cell(position),
            };
            if is_active && let Some(active_editor) = active_editor.clone() {
                let menu_editor = editor.clone();
                let menu_range = cell_range.clone();
                cell = cell
                    // The cell has a menu of its own as an editor, which knows of no table.
                    .capture_any_mouse_down(move |event, window, cx| {
                        if event.button != MouseButton::Right {
                            return;
                        }
                        let place = menu_place.clone();
                        note_menu::open_for_cell(
                            &menu_editor,
                            &menu_range,
                            place,
                            None,
                            event,
                            window,
                            cx,
                        );
                    })
                    .child(div().w_full().child(active_editor));
            } else if is_sentinel {
                // Clicking a cell the source omitted first rewrites the table
                // in normalized form so the cell exists to edit.
                let weak = editor.clone();
                let normalize_range = table_range.clone();
                let menu_editor = editor.clone();
                let menu_range = table_range.start..table_range.start;
                cell = cell
                    .cursor_text()
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        let place = menu_place.clone();
                        note_menu::open_for_cell(
                            &menu_editor,
                            &menu_range,
                            place,
                            None,
                            event,
                            window,
                            cx,
                        );
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        if !editable {
                            let table = normalize_range.clone();
                            start_cell_edit(weak.clone(), table, None, window, cx);
                            return;
                        }
                        let missing = weak
                            .update(cx, |editor, cx| {
                                if !field_source::can_write(editor, cx) {
                                    return None;
                                }
                                let (_, table) = fresh_table_at(editor, &normalize_range, cx)?;
                                if *table.cell_at(position)? != (Anchor::Min..Anchor::Min) {
                                    return None;
                                }
                                apply_table_structural_change(
                                    editor,
                                    &normalize_range,
                                    TableStructuralChange::Normalize,
                                    cx,
                                );
                                let (_, table) = fresh_table_at(editor, &normalize_range, cx)?;
                                table.cell_at(position).cloned()
                            })
                            .log_err()
                            .flatten();
                        if let Some(cell) = missing {
                            start_cell_edit(weak.clone(), cell, None, window, cx);
                        }
                    });
            } else {
                let weak = editor.clone();
                let cell_range = cell_range.clone();
                let menu_editor = editor.clone();
                let menu_range = cell_range.clone();
                let right_clicked = right_clicked.clone();
                let paste_editor = editor.clone();
                let paste_range = cell_range.clone();
                cell = cell
                    .when(editable, |this| {
                        this.on_mouse_up(MouseButton::Middle, move |_, window, cx| {
                            // Pressed in the text, it has been selecting there.
                            let is_selecting = paste_editor
                                .read_with(cx, |editor, _| editor.has_pending_selection())
                                .unwrap_or(true);
                            if !is_selecting && let Some(text) = middle_click_text(cx) {
                                cx.stop_propagation();
                                let cell = paste_range.clone();
                                write_in_cell(&paste_editor, cell, &text, window, cx);
                            }
                        })
                    })
                    // `min_w_0` is load-bearing: as a flex item the markdown
                    // container would otherwise take its min-content width,
                    // which for text measured without a definite width is the
                    // whole unwrapped line. The cell itself still shrinks to
                    // its column share, so long content spills over the border
                    // instead of wrapping.
                    .child(reading::marked(
                        render_cell_pieces(
                            format!(
                                "mdlp-cell-{}-{column}",
                                data_row
                                    .map(|row| row.to_string())
                                    .unwrap_or_else(|| "h".into())
                            )
                            .into(),
                            look,
                            space,
                            pieces,
                            on_formula_press.clone(),
                            colors.editor_foreground,
                            alignment,
                            &editor,
                            &|markdown| {
                                let style = header_style.as_ref().filter(|_| is_header);
                                let style = aligned(style.unwrap_or(&style_of_rows), alignment);
                                let style = &style;
                                let cx = &*block_cx.app;
                                let mut font = look.font(cx);
                                if is_header {
                                    font.weight = match look {
                                        Look::Writing => FontWeight::BOLD,
                                        Look::Reading => TABLE_HEADER_WEIGHT,
                                    };
                                }
                                let source = markdown.read(cx).source();
                                level_text::on_baseline(
                                    cell_markdown_element(markdown, style).into_any_element(),
                                    source,
                                    &level_text::fonts_of(source, &font, look, cx),
                                    look.text_size(cx),
                                    look,
                                    block_cx.window,
                                    cx,
                                )
                            },
                        ),
                        &editor,
                        &cell_range,
                        block_cx.app,
                    ))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        let drawn = right_clicked.take();
                        note_menu::open_for_cell(
                            &menu_editor,
                            &menu_range,
                            menu_place.clone(),
                            drawn,
                            event,
                            window,
                            cx,
                        );
                    })
                    .on_mouse_down(MouseButton::Left, {
                        let text_pressed = text_pressed.clone();
                        let pressed_sign = pressed_sign.clone();
                        move |_, window, cx| {
                            cx.stop_propagation();
                            let pressed = pressed_sign.take();
                            // The cell's markdown sees the press first and
                            // claims any press on its text. One it did not
                            // report as plain text landed on a link, which it
                            // opens on release, so the cell stays rendered.
                            let pressed_plain_text = text_pressed.replace(false);
                            if window.default_prevented() && !pressed_plain_text {
                                return;
                            }
                            start_cell_edit(weak.clone(), cell_range.clone(), pressed, window, cx);
                        }
                    });
            }
            cell
        };

        let record_press = {
            let weak = editor.clone();
            move |event: &gpui::MouseDownEvent, _: &mut Window, cx: &mut App| {
                // Record only — no notify. A re-render here would tear down
                // the per-frame listeners that arm the drag gesture.
                let position = event.position;
                weak.update(cx, |editor, _| {
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.handle_press = Some(position);
                    }
                })
                .log_err();
            }
        };
        let select_unit = |unit: TableUnit| {
            let weak = editor.clone();
            let unit_table_range = table_range.clone();
            move |event: &gpui::MouseUpEvent, window: &mut Window, cx: &mut App| {
                weak.update(cx, |editor, cx| {
                    let Some(press) = editor
                        .addon_mut::<LivePreviewAddon>()
                        .and_then(|addon| addon.handle_press.take())
                    else {
                        return;
                    };
                    // A real drag ends far from where it started; only a
                    // click (press + release in place) selects.
                    if (event.position - press).magnitude() > 4. {
                        return;
                    }
                    commit_active_cell(editor, cx);
                    // The table swallows mouse downs, so nothing else gives
                    // the main editor focus for Copy/Cut/Delete to reach it.
                    refocus_main_editor(editor, window, cx);
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.selected_cells = None;
                        let already = addon
                            .selected_table_unit
                            .as_ref()
                            .is_some_and(|selection| selection.unit == unit);
                        // The first click of two has selected it.
                        let is_selected = !already || event.click_count > 1;
                        addon.selected_table_unit = is_selected.then(|| TableUnitSelection {
                            table_range: unit_table_range.clone(),
                            unit,
                        });
                    }
                    cx.notify();
                })
                .log_err();
            }
        };
        let open_unit_menu = |unit: TableUnit| {
            let weak = editor.clone();
            let table = table_range.clone();
            let place = match unit {
                TableUnit::Row(row) => structure.rows.get(row).and_then(|cells| cells.first()),
                TableUnit::Column(column) => structure.header.get(column),
            };
            let place = place
                .filter(|cell| **cell != (Anchor::Min..Anchor::Min))
                .cloned()
                .unwrap_or(table.start..table.start);
            move |event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
                let part = note_menu::PlaceInTable {
                    table: table.clone(),
                    part: note_menu::PartOfTable::Unit(unit),
                };
                note_menu::open_for_cell(&weak, &place, part, None, event, window, cx);
            }
        };
        let handle_pill = |selected: bool| {
            div()
                .rounded_sm()
                .bg(if selected {
                    colors.border_focused
                } else {
                    colors.element_hover
                })
                .when(!selected, |this| {
                    this.opacity(0.)
                        .group_hover("mdlp-table", |this| this.opacity(1.))
                })
        };

        let mut grid = v_flex().flex_none().w(grid_width);
        if editable {
            // Column handles.
            grid = grid.child(h_flex().child(div().w(handle_width)).children(
                structure.header.iter().enumerate().map(|(column, _)| {
                    let width = column_widths
                        .get(column)
                        .copied()
                        .unwrap_or(fallback_column_width);
                    let selected = selected_unit == Some(TableUnit::Column(column));
                    div()
                        .id(("mdlp-column-handle", column))
                        .debug_selector(|| format!("mdlp-column-handle-{column}"))
                        .flex_none()
                        .w(width)
                        .h(TABLE_STRIP_HEIGHT)
                        .px_2()
                        .cursor_pointer()
                        .child(
                            handle_pill(selected)
                                .w_full()
                                .h(gpui::px(4.))
                                .mt(gpui::px(9.)),
                        )
                        .on_mouse_down(MouseButton::Left, record_press.clone())
                        .on_mouse_up(MouseButton::Left, select_unit(TableUnit::Column(column)))
                        .on_mouse_down(
                            MouseButton::Right,
                            open_unit_menu(TableUnit::Column(column)),
                        )
                        .on_drag_move::<TableColumnDrag>({
                            let weak = editor.clone();
                            let strip_table_range = table_range.clone();
                            move |event, _, cx| {
                                if !event.bounds.contains(&event.event.position) {
                                    return;
                                }
                                if event.drag(cx).table_start != strip_table_range.start {
                                    return;
                                }
                                let after = event.event.position.x > event.bounds.center().x;
                                let boundary = TableBoundary::Column(column + usize::from(after));
                                set_drop_boundary(&weak, &strip_table_range, boundary, cx);
                            }
                        })
                        .on_drag(
                            TableColumnDrag {
                                table_start: table_range.start,
                                column,
                            },
                            {
                                let weak = editor.clone();
                                let drag_table_range = table_range.clone();
                                move |_, _, _, cx| {
                                    record_drag_source(
                                        &weak,
                                        &drag_table_range,
                                        TableUnit::Column(column),
                                        cx,
                                    );
                                    cx.new(|_| EmptyDragPreview)
                                }
                            },
                        )
                }),
            ));
        }
        let row_handle = |data_row: Option<usize>| {
            let container = div().w(handle_width).py_1().pr(gpui::px(4.)).flex();
            match data_row {
                None => container.into_any_element(),
                Some(row_index) => {
                    let selected = selected_unit == Some(TableUnit::Row(row_index));
                    container
                        .id(("mdlp-row-handle", row_index))
                        .debug_selector(|| format!("mdlp-row-handle-{row_index}"))
                        .cursor_pointer()
                        .child(handle_pill(selected).w(gpui::px(4.)).h_full())
                        .on_mouse_down(MouseButton::Left, record_press.clone())
                        .on_mouse_up(MouseButton::Left, select_unit(TableUnit::Row(row_index)))
                        .on_mouse_down(
                            MouseButton::Right,
                            open_unit_menu(TableUnit::Row(row_index)),
                        )
                        .on_drag(
                            TableRowDrag {
                                table_start: table_range.start,
                                row: row_index,
                            },
                            {
                                let weak = editor.clone();
                                let drag_table_range = table_range.clone();
                                move |_, _, _, cx| {
                                    record_drag_source(
                                        &weak,
                                        &drag_table_range,
                                        TableUnit::Row(row_index),
                                        cx,
                                    );
                                    cx.new(|_| EmptyDragPreview)
                                }
                            },
                        )
                        .into_any_element()
                }
            }
        };
        let rows_len = structure.rows.len();
        let row_track_drag = |data_row: Option<usize>| {
            let weak = editor.clone();
            let row_table_range = table_range.clone();
            move |event: &gpui::DragMoveEvent<TableRowDrag>, _: &mut Window, cx: &mut App| {
                if !event.bounds.contains(&event.event.position) {
                    return;
                }
                if event.drag(cx).table_start != row_table_range.start {
                    return;
                }
                // Rows can only land below the header, so the header always
                // targets boundary 0; data rows use pointer-side precision.
                let boundary = match data_row {
                    None => 0,
                    Some(row) => {
                        let after = event.event.position.y > event.bounds.center().y;
                        row + usize::from(after)
                    }
                };
                set_drop_boundary(&weak, &row_table_range, TableBoundary::Row(boundary), cx);
            }
        };
        // Boundary b sits above data row b; b == 0 is the header's bottom
        // edge and b == rows_len the last row's bottom edge. `Some(true)`
        // draws at the container's bottom, `Some(false)` at its top.
        let row_insertion = |data_row: Option<usize>| {
            let boundary = match (drag_source_unit, drop_boundary) {
                (Some(TableUnit::Row(_)), Some(TableBoundary::Row(boundary))) => boundary,
                _ => return None,
            };
            match data_row {
                None => (boundary == 0).then_some(true),
                Some(row) => {
                    if boundary == row && row > 0 {
                        Some(false)
                    } else if boundary == rows_len && row + 1 == rows_len {
                        Some(true)
                    } else {
                        None
                    }
                }
            }
        };
        let accent = colors.border_focused;
        let with_place = |row: gpui::Div, index: usize| {
            let place = page::table_row_place(&editor, index, block_cx.block_id, block_cx.app);
            row.relative().children(place)
        };
        grid =
            grid.child(
                h_flex()
                    .items_stretch()
                    .map(|row| with_place(row, 0))
                    .when_some(row_insertion(None), |this, after| {
                        let bar = div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .h(gpui::px(3.))
                            .bg(accent);
                        this.relative().child(if after {
                            bar.bottom(gpui::px(-2.))
                        } else {
                            bar.top(gpui::px(-2.))
                        })
                    })
                    .when(editable, |this| {
                        this.on_drag_move::<TableRowDrag>(row_track_drag(None))
                            .child(row_handle(None))
                    })
                    .child(h_flex().items_stretch().children(
                        header_markdown.iter().enumerate().map(|(column, pieces)| {
                            let empty = Range {
                                start: Anchor::Min,
                                end: Anchor::Min,
                            };
                            let range = structure.header.get(column).unwrap_or(&empty);
                            render_cell(range, pieces, column, None)
                        }),
                    )),
            );
        for (row_index, row_markdown) in rows_markdown.iter().enumerate() {
            grid =
                grid.child(
                    h_flex()
                        .items_stretch()
                        .map(|row| with_place(row, row_index + 1))
                        .when_some(row_insertion(Some(row_index)), |this, after| {
                            let bar = div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .h(gpui::px(3.))
                                .bg(accent);
                            this.relative().child(if after {
                                bar.bottom(gpui::px(-2.))
                            } else {
                                bar.top(gpui::px(-2.))
                            })
                        })
                        .when(editable, |this| {
                            this.on_drag_move::<TableRowDrag>(row_track_drag(Some(row_index)))
                                .child(row_handle(Some(row_index)))
                        })
                        .child(h_flex().items_stretch().children(
                            row_markdown.iter().enumerate().map(|(column, pieces)| {
                                let empty = Range {
                                    start: Anchor::Min,
                                    end: Anchor::Min,
                                };
                                let range = structure
                                    .rows
                                    .get(row_index)
                                    .and_then(|row| row.get(column))
                                    .unwrap_or(&empty);
                                render_cell(range, pieces, column, Some(row_index))
                            }),
                        )),
                );
        }

        let add_column_editor = editor.clone();
        let add_column_range = table_range.clone();
        let add_row_editor = editor.clone();
        let add_row_range = table_range.clone();
        let reveal_source_editor = editor.clone();
        let reveal_source_range = table_range.clone();

        let unit_button =
            |id: &'static str,
             icon: IconName,
             action: Option<(TableStructuralChange, Option<TableUnit>)>| {
                let weak = editor.clone();
                let action_range = table_range.clone();
                let enabled = action.is_some();
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .px_1()
                    .py_0p5()
                    .rounded_sm()
                    .child(Icon::new(icon).size(IconSize::XSmall).color(if enabled {
                        Color::Muted
                    } else {
                        Color::Disabled
                    }))
                    .when_some(action, move |this, (change, new_unit)| {
                        this.cursor_pointer()
                            .hover(|this| this.bg(colors.element_hover))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                weak.update(cx, |editor, cx| {
                                    apply_table_structural_change(
                                        editor,
                                        &action_range,
                                        change,
                                        cx,
                                    );
                                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                                        addon.selected_table_unit =
                                            new_unit.map(|unit| TableUnitSelection {
                                                table_range: action_range.clone(),
                                                unit,
                                            });
                                    }
                                    cx.notify();
                                })
                                .log_err();
                            })
                    })
            };
        // Beside the table and not above it, or the table would move under the
        // pointer, and the second click of two would be on the button.
        let delete_button = selected_unit.map(|unit| {
            let rows_len = structure.rows.len();
            let columns_len = structure.header.len();
            let delete = match unit {
                TableUnit::Row(row) => {
                    (row < rows_len).then_some((TableStructuralChange::DeleteRow(row), None))
                }
                TableUnit::Column(column) => (columns_len > 1 && column < columns_len)
                    .then_some((TableStructuralChange::DeleteColumn(column), None)),
            };
            h_flex()
                .h(gpui::px(22.))
                .justify_center()
                .child(unit_button("mdlp-unit-delete", IconName::Trash, delete))
        });

        let apply_boundary_drop = |weak: WeakEntity<Editor>,
                                   container_table_range: Range<Anchor>,
                                   from_unit: TableUnit| {
            move |cx: &mut App| {
                weak.update(cx, |editor, cx| {
                    let Some(boundary) = editor
                        .addon::<LivePreviewAddon>()
                        .and_then(|addon| addon.drop_boundary.as_ref())
                        .filter(|(range, _)| range.start == container_table_range.start)
                        .map(|(_, boundary)| *boundary)
                    else {
                        return;
                    };
                    // Boundary b means "insert before index b". Removing the
                    // source first shifts later indices down by one; the two
                    // boundaries flanking the source are no-ops.
                    let move_to = |from: usize, boundary: usize| {
                        if boundary == from || boundary == from + 1 {
                            None
                        } else if boundary > from {
                            Some(boundary - 1)
                        } else {
                            Some(boundary)
                        }
                    };
                    let (change, unit) = match (from_unit, boundary) {
                        (TableUnit::Row(from), TableBoundary::Row(boundary)) => {
                            match move_to(from, boundary) {
                                Some(to) => (
                                    TableStructuralChange::MoveRow { from, to },
                                    TableUnit::Row(to),
                                ),
                                None => return,
                            }
                        }
                        (TableUnit::Column(from), TableBoundary::Column(boundary)) => {
                            match move_to(from, boundary) {
                                Some(to) => (
                                    TableStructuralChange::MoveColumn { from, to },
                                    TableUnit::Column(to),
                                ),
                                None => return,
                            }
                        }
                        _ => return,
                    };
                    apply_table_structural_change(editor, &container_table_range, change, cx);
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.drag_source = None;
                        addon.drop_boundary = None;
                        addon.selected_table_unit = Some(TableUnitSelection {
                            table_range: container_table_range.clone(),
                            unit,
                        });
                    }
                    cx.notify();
                })
                .log_err();
            }
        };
        let container_row_drop = {
            let weak = editor.clone();
            let container_table_range = table_range.clone();
            move |drag: &TableRowDrag, _: &mut Window, cx: &mut App| {
                if drag.table_start != container_table_range.start {
                    return;
                }
                apply_boundary_drop(
                    weak.clone(),
                    container_table_range.clone(),
                    TableUnit::Row(drag.row),
                )(cx);
            }
        };
        let container_column_drop = {
            let weak = editor.clone();
            let container_table_range = table_range.clone();
            move |drag: &TableColumnDrag, _: &mut Window, cx: &mut App| {
                if drag.table_start != container_table_range.start {
                    return;
                }
                apply_boundary_drop(
                    weak.clone(),
                    container_table_range.clone(),
                    TableUnit::Column(drag.column),
                )(cx);
            }
        };

        // The new cell already has the keys, but a background parse can
        // leave the old grid on screen for a frame. Keep the cell's focus
        // here until it can draw itself, or the workspace returns it to
        // the cursor in the note.
        let waiting = active_editor.as_ref().filter(|_| {
            editing.is_none()
                && resolved
                    .as_ref()
                    .zip(active_range.as_ref())
                    .is_some_and(|(snapshot, active)| {
                        table_range.start.to_offset(snapshot).0 <= active.start
                            && active.end <= table_range.end.to_offset(snapshot).0
                    })
        });
        let table = v_flex()
            .when_some(waiting, |this, cell| {
                this.track_focus(&cell.focus_handle(block_cx.app))
            })
            // The buttons to its right hang into the margin.
            .flex_none()
            .group("mdlp-table")
            .when(editable, |this| {
                this.on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .capture_any_mouse_up({
                    let weak = editor.clone();
                    move |_, _, cx| clear_cell_press(&weak, cx)
                })
                .on_mouse_up_out(MouseButton::Left, {
                    let weak = editor.clone();
                    move |_, _, cx| clear_cell_press(&weak, cx)
                })
                .on_drop::<TableRowDrag>(container_row_drop)
                .on_drop::<TableColumnDrag>(container_column_drop)
            })
            .child(
                h_flex()
                    .items_stretch()
                    .child(across.view(
                        grid,
                        block_cx.block_id.into(),
                        handle_width + room.width.min(table_width),
                        grid_width,
                        editing.and_then(|(column, id)| {
                            let width = *column_widths.get(column)?;
                            let left =
                                handle_width + column_widths[..column].iter().sum::<Pixels>();
                            Some((id, left..left + width))
                        }),
                        reading::page::background(&editor, block_cx.app),
                    ))
                    .when(editable, |this| {
                        this.child(
                            v_flex()
                                .w(TABLE_BUTTONS_WIDTH)
                                .child(
                                    // Reveal the table's markdown source.
                                    div()
                                        .id("mdlp-table-source")
                                        .h(gpui::px(22.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_color(colors.text_muted)
                                        .opacity(0.)
                                        .group_hover("mdlp-table", |this| this.opacity(0.7))
                                        .hover(|this| this.opacity(1.))
                                        .child(
                                            Icon::new(IconName::Code)
                                                .size(IconSize::XSmall)
                                                .color(Color::Muted),
                                        )
                                        .tooltip(ui::Tooltip::text("Edit table source"))
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            cx.stop_propagation();
                                            reveal_source_editor
                                                .update(cx, |editor, cx| {
                                                    if let Some(addon) =
                                                        editor.addon_mut::<LivePreviewAddon>()
                                                    {
                                                        addon.source_revealed =
                                                            Some(reveal_source_range.clone());
                                                    }
                                                    let snapshot =
                                                        editor.buffer().read(cx).snapshot(cx);
                                                    let offset = reveal_source_range
                                                        .start
                                                        .to_offset(&snapshot);
                                                    editor.change_selections(
                                                        Default::default(),
                                                        window,
                                                        cx,
                                                        |selections| {
                                                            selections
                                                                .select_ranges([offset..offset]);
                                                        },
                                                    );
                                                })
                                                .log_err();
                                        }),
                                )
                                .children(delete_button)
                                .child(
                                    // Add column to the right.
                                    div()
                                        .id("mdlp-add-column")
                                        .debug_selector(|| "mdlp-add-column".into())
                                        .flex_grow(1.)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_color(colors.text_muted)
                                        .opacity(0.)
                                        .group_hover("mdlp-table", |this| this.opacity(0.7))
                                        .hover(|this| this.opacity(1.))
                                        .child("+")
                                        .tooltip(ui::Tooltip::text("Add column to the right"))
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            cx.stop_propagation();
                                            // Else the note takes the keys from the new cell.
                                            window.prevent_default();
                                            add_and_edit(
                                                &add_column_editor,
                                                &add_column_range,
                                                TableStructuralChange::AddColumn,
                                                window,
                                                cx,
                                            );
                                        }),
                                ),
                        )
                    }),
            )
            .when(editable, |this| {
                this.child(
                    // Add row below.
                    div()
                        .id("mdlp-add-row")
                        .debug_selector(|| "mdlp-add-row".into())
                        .h(TABLE_STRIP_HEIGHT)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(colors.text_muted)
                        .opacity(0.)
                        .group_hover("mdlp-table", |this| this.opacity(0.7))
                        .hover(|this| this.opacity(1.))
                        .child("+")
                        .tooltip(ui::Tooltip::text("Add row below"))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            // Else the note takes the keys from the new cell.
                            window.prevent_default();
                            add_and_edit(
                                &add_row_editor,
                                &add_row_range,
                                TableStructuralChange::AddRow,
                                window,
                                cx,
                            );
                        }),
                )
            });

        let around = if editable {
            Edges {
                top: TABLE_STRIP_HEIGHT,
                right: TABLE_BUTTONS_WIDTH,
                bottom: TABLE_STRIP_HEIGHT,
                left: handle_width,
            }
        } else {
            Edges::default()
        };
        let table = page::placed_ink_within(
            &editor,
            around,
            table.into_any_element(),
            block_cx.block_id,
            block_cx.app,
        );
        // At its left edge, so that the table takes its content width and the
        // add-row strip hugs the grid.
        column::with_even_room()
            .items_start()
            .pl(table_left - handle_width)
            .w(block_cx.max_width)
            .child(table)
            .into_any_element()
    })
}

/// Drag payload for the image resize handle; renders no preview.
struct ImageResizeDrag {
    range: Range<Anchor>,
    /// The middle of the image, from the left of its block.
    middle: gpui::Pixels,
}

/// Drag payload for moving an image to another line. Carries the marker range
/// of the image being moved, which is its whole line — `push_block_rows`
/// anchors block markers to full lines, and an image only becomes a block
/// widget when it is alone on its line.
struct ImageMoveDrag {
    range: Range<Anchor>,
}

/// Type tag scoping the row highlight that marks where a dragged image will
/// land, so clearing it cannot disturb any other row highlight.
struct ImageDropTarget;

/// Shows that an image is selected, and is there unseen all the time.
const IMAGE_BORDER: gpui::Pixels = gpui::px(2.);

struct EmptyDragPreview;

impl gpui::Render for EmptyDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The chip that trails the pointer while an image is being dragged,
/// Obsidian-style: a comfortable distance below-right of the mouse, with the
/// drop cursor and tinted line marking where the image will land.
///
/// gpui paints the drag element at `pointer - grab_offset` and ignores
/// margins on its root, so the chip is placed with an absolutely-positioned
/// child offset by `grab_offset` plus the trailing distance, which puts it at
/// a fixed offset from the live pointer.
struct ImageDragPreview {
    name: SharedString,
    grab_offset: gpui::Point<gpui::Pixels>,
}

impl gpui::Render for ImageDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        div().size_0().child(
            div()
                .absolute()
                .left(self.grab_offset.x + px(16.))
                // Vertically centered on the pointer: half the chip's height.
                .top(self.grab_offset.y - px(13.))
                .occlude()
                .child(
                    h_flex()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.elevated_surface_background)
                        .shadow_md()
                        .child(
                            Icon::new(IconName::Image)
                                .size(IconSize::Small)
                                .color(Color::Muted),
                        )
                        .child(Label::new(self.name.clone()).size(LabelSize::Small)),
                ),
        )
    }
}

/// Where Obsidian's `|width` suffix goes in the alt text of the first image,
/// or the one that is there.
fn image_width_range(image_markdown: &str) -> Option<Range<usize>> {
    let alt_start = image_markdown.find("![")? + 2;
    let alt_end = alt_start + image_markdown.get(alt_start..)?.find(']')?;
    let width = frames_page::width_range(image_markdown.get(alt_start..alt_end)?);
    Some(alt_start + width.start..alt_start + width.end)
}

/// Selects a picture that was pressed. The cursor goes after it on its line, or what is typed next
/// would go to where the cursor was before. A callout's body shows a copy, which has none.
fn select_image(
    editor: &mut Editor,
    range: Range<Anchor>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if !editor.read_only(cx) {
        refocus_main_editor(editor, window, cx);
        let place = range.end.to_offset(&editor.buffer().read(cx).snapshot(cx));
        let effects = editor::SelectionEffects::no_scroll();
        editor.change_selections(effects, window, cx, |selections| {
            selections.select_ranges([place..place]);
        });
    }
    // Moving the cursor ends the selection of a picture.
    cx.defer_in(window, move |editor, _, cx| {
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.selected_image = Some(range);
        }
        cx.notify();
    });
}

/// The cursors in front of a picture and after it, on the side where the next letter goes. The
/// editor draws none on a line that the picture stands in place of.
fn picture_cursors(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    block_cx: &mut editor::display_map::BlockContext,
) -> Vec<gpui::Div> {
    let line_height = block_cx.line_height;
    let color = block_cx.app.theme().players().local().cursor;
    let Some(editor) = editor.upgrade() else {
        return Vec::new();
    };
    let is_shown = editor.update(block_cx.app, |editor, cx| {
        editor.show_local_cursors(block_cx.window, cx)
    });
    if !is_shown {
        return Vec::new();
    }
    let editor = editor.read(block_cx.app);
    let snapshot = editor.buffer().read(block_cx.app).snapshot(block_cx.app);
    let start = range.start.to_point(&snapshot);
    let end = range.end.to_point(&snapshot);
    let has_cursor = |is_there: &dyn Fn(text::Point) -> bool| {
        let selections = editor.selections.disjoint_anchors();
        selections.iter().any(|selection| {
            let head = selection.head().to_point(&snapshot);
            selection.tail().to_point(&snapshot) == head && is_there(head)
        })
    };
    let is_before = has_cursor(&|head| head.row == start.row && head <= start);
    let is_after = has_cursor(&|head| head.row == end.row && head >= end);
    let cursor = || {
        div()
            .debug_selector(|| "mdlp-picture-cursor".into())
            .absolute()
            .bottom_0()
            .w(IMAGE_BORDER)
            .h(line_height)
            .max_h_full()
            .bg(color)
    };
    // Just outside the frame that a picture has when it is selected.
    let outside = -IMAGE_BORDER * 2.;
    is_before
        .then(|| cursor().left(outside))
        .into_iter()
        .chain(is_after.then(|| cursor().right(outside)))
        .collect()
}

/// An Obsidian-style image widget: click to select, showing a border, a
/// corner drag handle that resizes by rewriting `|width` into the source,
/// and a code button that reveals the raw markdown.
fn render_image_block(
    markdown: Entity<Markdown>,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    file: Option<note_files::Lookup>,
    indent_columns: u32,
    display_width: Option<f32>,
    destination: Option<String>,
    alt: SharedString,
    // What the picture is, where that is not in a file.
    written: Option<suzuri_ink::WrittenDrawing>,
    can_be_moved: bool,
    // It stands in place of its line, and not under it.
    is_its_line: bool,
    image_cache: Entity<RetainAllImageCache>,
    drawing_cache: Entity<suzuri_ink::DrawingCache>,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let look = Look::of_weak(&editor, block_cx.app);
        let mut style = block_markdown_style(look, block_cx.window, block_cx.app);
        // Suppress the paragraph's trailing margin so the selection border
        // hugs the image instead of leaving a gap beneath it.
        style.height_is_multiple_of_line_height = true;
        let start = range.start;
        let room = TextRoom::of(&editor, indent_columns, block_cx);
        let max_width = room.width;
        // Images render at their explicit width, or capped at two thirds of
        // the pane so screenshots do not dominate the note. A column is narrow
        // enough by itself.
        let widest = if column::current(&editor, block_cx.app).is_some() {
            max_width
        } else {
            max_width * 0.66
        };
        let accent = block_cx.app.theme().colors().text_accent;
        let surface = block_cx.app.theme().colors().elevated_surface_background;

        let content_width = display_width
            .map(|width| gpui::px(width).min(max_width))
            .map(gpui::Length::from);

        // In a callout's body, moving or resizing would edit a copy.
        let editable = !look.is_reading()
            && editor
                .upgrade()
                .is_some_and(|editor| !editor.read(block_cx.app).read_only(block_cx.app));
        let selected = !look.is_reading()
            && editor
                .upgrade()
                .map(|editor_entity| {
                    let editor_ref = editor_entity.read(block_cx.app);
                    let snapshot = editor_ref
                        .buffer()
                        .read(block_cx.app)
                        .snapshot(block_cx.app);
                    editor_ref
                        .addon::<LivePreviewAddon>()
                        .and_then(|addon| addon.selected_image.as_ref())
                        .is_some_and(|selection| {
                            selection.start.to_offset(&snapshot) == range.start.to_offset(&snapshot)
                                && selection.end.to_offset(&snapshot)
                                    == range.end.to_offset(&snapshot)
                        })
                })
                .unwrap_or(false);

        let read_editor = editor.clone();
        let select_editor = editor.clone();
        let select_range = range.clone();
        let reveal_editor = editor.clone();
        let reveal_range = range.clone();
        let drag_editor = editor.clone();
        let drag_range = range.clone();
        let move_editor = editor.clone();
        let move_drag_range = range.clone();
        let menu_editor = editor.clone();
        let menu_range = range.clone();
        let image_path = match &file {
            Some(note_files::Lookup::Found(path)) => Some(path.clone()),
            _ => None,
        };

        // A direct image element lets the selection border hug the image
        // exactly; a reference-style image whose label nothing defines falls
        // back to the markdown renderer.
        let resolved = match (&written, &image_path) {
            (Some(drawing), _) => Some(svg_block::drawing_source(drawing, &drawing_cache)),
            (None, Some(path)) => Some(cached_image_source(path, &image_cache, &drawing_cache)),
            (None, None) if file.is_some() => None,
            (None, None) => destination.as_deref().and_then(|destination| {
                resolve_image_source(destination, None, &image_cache, &drawing_cache)
            }),
        };
        let muted = block_cx.app.theme().colors().text_muted;
        let preview_name: SharedString = destination
            .as_deref()
            .and_then(|destination| {
                Path::new(destination)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .map(SharedString::from)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                if alt.is_empty() {
                    SharedString::from("image")
                } else {
                    alt.clone()
                }
            });
        let move_range = range.clone();
        let image_content: gpui::AnyElement = match (&destination, resolved, &file) {
            (Some(_), Some(source), _) => {
                let fallback_alt = if alt.is_empty() {
                    preview_name.clone()
                } else {
                    alt.clone()
                };
                gpui::img(source)
                    .id(("mdlp-image", f32::from(max_width) as u64))
                    .paint_as(Rc::new(lamp_pictures::paint_figure))
                    // Not `max_w_full`: a share of its container makes a picture
                    // narrower and leaves its box as tall as the file, with the
                    // difference as empty room under it.
                    .max_w(if content_width.is_some() {
                        max_width
                    } else {
                        widest
                    })
                    .rounded_sm()
                    // The explicit width goes on the image itself, as an
                    // absolute length, and the bordered container shrink-wraps
                    // it. Sizing the container and giving the image `w_full()`
                    // instead hits a gpui quirk: a percentage-width image with
                    // auto height lays out at the file's natural height, not
                    // the aspect-scaled one, so a widget stretched past the
                    // file's natural width overflowed its container. Pinned by
                    // `test_an_absolute_width_image_keeps_its_aspect_ratio`.
                    .when_some(content_width, |this, width| this.w(width))
                    .with_fallback(move || {
                        div()
                            .text_color(muted)
                            .child(fallback_alt.clone())
                            .into_any_element()
                    })
                    .into_any_element()
            }
            (Some(destination), None, Some(file)) => {
                let is_missing = *file == note_files::Lookup::Missing;
                note_files::render_absent_image(destination, is_missing, muted)
            }
            (Some(_), None, None) => div()
                .text_color(muted)
                .child(alt.clone())
                .into_any_element(),
            (None, ..) => MarkdownElement::new(markdown.clone(), style).into_any_element(),
        };

        let mut content = div()
            // `on_drag` is a stateful-element API, and the id must be unique
            // per block: `Block::Custom` renders this closure with no id scope
            // of its own, so a shared static id here would make every image
            // block share one element-state entry — including the pending
            // mouse-down that arms a drag, letting a different image's
            // listener claim the gesture and drag the wrong image.
            .id(block_cx.block_id)
            // A no-op outside test builds.
            .debug_selector(|| {
                format!(
                    "MDLP-IMAGE-{}",
                    destination.as_deref().unwrap_or(alt.as_ref())
                )
            })
            .relative()
            .border(IMAGE_BORDER)
            // Around the image, which may be as wide as the text.
            .mx(-IMAGE_BORDER)
            .rounded_sm()
            .map(|this| {
                if selected {
                    this.border_color(accent)
                } else {
                    this.border_color(gpui::transparent_black())
                }
            })
            .when(content_width.is_none(), |this| {
                this.max_w(widest + IMAGE_BORDER * 2.)
            })
            .child(image_content)
            .when(editable && can_be_moved, |this| {
                this.on_drag(
                    ImageMoveDrag { range: move_range },
                    move |_, grab_offset, _, cx| {
                        cx.new(|_| ImageDragPreview {
                            name: preview_name.clone(),
                            grab_offset,
                        })
                    },
                )
            })
            // Beside it a press is one beside text.
            .when(!look.is_reading(), |this| {
                this.cursor(reading::widget_cursor(&select_editor, block_cx.app))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        select_editor
                            .update(cx, |editor, cx| {
                                select_image(editor, select_range.clone(), window, cx)
                            })
                            .log_err();
                    })
            });

        if is_its_line {
            content = content.children(picture_cursors(&editor, &range, block_cx));
        }
        if selected {
            content = content
                .child(
                    // Reveal-source button, top right.
                    div().absolute().top_1().right_1().child(
                        IconButton::new("mdlp-show-source", IconName::Code)
                            .style(ButtonStyle::Filled)
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                reveal_editor
                                    .update(cx, |editor, cx| {
                                        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                                        {
                                            addon.source_revealed = Some(reveal_range.clone());
                                        }
                                        let snapshot = editor.buffer().read(cx).snapshot(cx);
                                        let offset = start.to_offset(&snapshot);
                                        editor.change_selections(
                                            Default::default(),
                                            window,
                                            cx,
                                            |selections| {
                                                selections.select_ranges([offset..offset]);
                                            },
                                        );
                                    })
                                    .log_err();
                            }),
                    ),
                )
                .when(editable && written.is_none(), |this| {
                    this.child(
                        // Resize handle, bottom right.
                        div()
                            .id("mdlp-resize-handle")
                            .absolute()
                            .bottom_neg_1()
                            .right_neg_1()
                            .size_3()
                            .rounded_full()
                            .border_2()
                            .border_color(accent)
                            .bg(surface)
                            .cursor_col_resize()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_drag(
                                ImageResizeDrag {
                                    range: drag_range,
                                    middle: room.left + room.width / 2.,
                                },
                                |_, _, _, cx| cx.new(|_| EmptyDragPreview),
                            ),
                    )
                });
        }

        // The bordered container has to hug the image: as a plain child it would
        // stretch to its own `max_w` cap, leaving the selection border, the
        // `</>` button and the resize handle floating out to the right of any
        // narrower image. Pinned by
        // `test_a_block_child_fills_its_parent_but_a_flex_child_hugs`.
        let content = page::placed_ink(
            &editor,
            content.into_any_element(),
            block_cx.block_id,
            block_cx.app,
        );
        room.in_the_middle(content)
            .when(look.is_reading(), |this| {
                this.cursor(gpui::CursorStyle::Arrow).on_mouse_down(
                    MouseButton::Left,
                    move |_, window, cx| {
                        cx.stop_propagation();
                        reading::press_widget(&read_editor, window, cx);
                    },
                )
            })
            // The editor's own right-click menu acts on the markdown buffer,
            // so its "Reveal in Finder" would open the note's folder, not the
            // image's. Stopping propagation here keeps that menu from
            // deploying and replaces it with one that targets the image file.
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                let image_path = image_path.clone();
                let range = menu_range.clone();
                menu_editor
                    .update(cx, |editor, cx| {
                        if let Some(addon) = editor
                            .addon_mut::<LivePreviewAddon>()
                            .filter(|addon| !addon.reading.on)
                        {
                            addon.selected_image = Some(range);
                        }
                        let project = editor.project().cloned();
                        let ways_on = note_menu::WaysOn::new(editor, cx);
                        let menu = image_context_menu(
                            cx.weak_entity(),
                            editor.focus_handle(cx),
                            ways_on,
                            menu_range.clone(),
                            image_path,
                            project,
                            window,
                            cx,
                        );
                        editor.deploy_mouse_context_menu(event.position, menu, window, cx);
                        cx.notify();
                    })
                    .log_err();
            })
            .on_drag_move::<ImageResizeDrag>(move |event, _window, cx| {
                let drag = event.drag(cx);
                // It stands in the middle, so both of its sides move.
                let from_middle = event.event.position.x - event.bounds.left() - drag.middle;
                let width = (from_middle * 2.).min(max_width).max(gpui::px(64.));
                let width = (f32::from(width) / 4.).round() * 4.;
                let drag_range = drag.range.clone();
                drag_editor
                    .update(cx, |editor, cx| {
                        resize_image_to_width(editor, &drag_range, width as u32, cx);
                    })
                    .log_err();
            })
            // `on_drag_move` fires for every pointer move while the drag is
            // live, not just those over this block, which is what lets one
            // image widget follow the pointer across the whole document. Every
            // image block hears every move, so each only handles its own.
            .on_drag_move::<ImageMoveDrag>({
                let editor = move_editor.clone();
                let range = move_drag_range;
                move |event, window, cx| {
                    if event.drag(cx).range != range {
                        return;
                    }
                    let position = event.event.position;
                    editor
                        .update(cx, |editor, cx| {
                            let boundary = editor
                                .buffer_row_boundary_at_position(position)
                                .map(|row| row.0);
                            track_image_drop_target(editor, &range, boundary, window, cx);
                        })
                        .log_err();
                }
            })
            // The drop can land anywhere, so it is caught on mouse up rather
            // than through `on_drop`, which only fires over this block.
            .on_mouse_up(MouseButton::Left, {
                let editor = move_editor.clone();
                move |_, _window, cx| {
                    let dropped = cx.has_active_drag();
                    editor
                        .update(cx, |editor, cx| finish_image_move(editor, dropped, cx))
                        .log_err();
                }
            })
            .on_mouse_up_out(MouseButton::Left, {
                let editor = move_editor;
                move |_, _window, cx| {
                    let dropped = cx.has_active_drag();
                    editor
                        .update(cx, |editor, cx| finish_image_move(editor, dropped, cx))
                        .log_err();
                }
            })
            .into_any_element()
    })
}

/// Writes `|width` into the image markdown at `range`, throttled to actual
/// changes; the edit round-trips through the normal reparse pipeline, so the
/// widget re-renders at the new size and the whole drag undoes as one step.
fn resize_image_to_width(
    editor: &mut Editor,
    range: &Range<Anchor>,
    width: u32,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start = range.start.to_offset(&snapshot);
    let end = range.end.to_offset(&snapshot);
    if start >= end {
        return;
    }
    let current: String = snapshot.text_for_range(start..end).collect();
    // A comment before the image can hold one too.
    let hidden = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.markers.as_ref())
        .map(|markers| markers.hidden_offsets(&snapshot))
        .unwrap_or_default()
        .into_iter()
        .filter(|hidden| start.0 <= hidden.start && hidden.end <= end.0)
        .map(|hidden| hidden.start - start.0..hidden.end - start.0)
        .collect::<Vec<_>>();
    let Some(old_width) = image_width_range(&comments::blank_ranges(&current, &hidden)) else {
        return;
    };
    let new_width = format!("|{width}");
    if current[old_width.clone()] == new_width {
        return;
    }
    let old_width = start + old_width.start..start + old_width.end;
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.last_resize_at = Some(std::time::Instant::now());
        // Keep the widget selected across the rewrite.
        addon.selected_image = Some(range.clone());
    }
    cell_steps::edit(editor, cx, |multibuffer, cx| {
        multibuffer.edit([(old_width, new_width)], None, cx);
    });
}

/// Records the boundary a dragged image would land at and shows it two ways:
/// the editor's own cursor moves to the drop point — a caret walking through
/// the text as the reader drags, the same feedback dragging text gives — and
/// the line the image will land above is tinted. `boundary` means "lands
/// above this row"; it is `None` when the pointer is outside the text area,
/// and may be one past the last row.
fn track_image_drop_target(
    editor: &mut Editor,
    range: &Range<Anchor>,
    boundary: Option<u32>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let unchanged = editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        addon
            .image_move
            .as_ref()
            .is_some_and(|(_, row)| *row == boundary)
    });
    if unchanged {
        return;
    }
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.image_move = Some((range.clone(), boundary));
    }
    editor.clear_row_highlights::<ImageDropTarget>();
    if let Some(boundary) = boundary {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let max_row = snapshot.max_point().row;
        let cursor = if boundary > max_row {
            snapshot.max_point()
        } else {
            Point::new(boundary, 0)
        };
        let cursor = snapshot.point_to_offset(cursor);
        let row = boundary.min(max_row);
        let start = snapshot.anchor_before(Point::new(row, 0));
        let end = snapshot.anchor_after(Point::new(row, snapshot.line_len(MultiBufferRow(row))));
        editor.highlight_rows::<ImageDropTarget>(
            start..end,
            |cx| {
                let mut color = cx.theme().colors().text_accent;
                color.a = 0.2;
                color
            },
            RowHighlightOptions {
                autoscroll: false,
                include_gutter: true,
            },
            cx,
        );
        editor.change_selections(
            editor::SelectionEffects::default().nav_history(false),
            window,
            cx,
            |selections| {
                selections.select_ranges([cursor..cursor]);
            },
        );
    }
    cx.notify();
}

/// Completes an image move: drops the image on the row the pointer last
/// indicated, and clears the drag's highlight either way. Runs on every mouse
/// up, so it must be a no-op when no image is being dragged. `dropped` is
/// false when the gesture ended without a live drag — the pointer was released
/// after Escape cancelled it — and the tracked position is then only cleared,
/// never acted on.
fn finish_image_move(editor: &mut Editor, dropped: bool, cx: &mut Context<Editor>) {
    let Some((range, target_row)) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.image_move.take())
    else {
        return;
    };
    editor.clear_row_highlights::<ImageDropTarget>();
    if let Some(target_row) = target_row
        && dropped
    {
        move_image_to_row(editor, &range, target_row, cx);
    }
    cx.notify();
}

/// Moves an image's whole line so it lands above `target_row`, as one undo
/// step; `target_row` may be one past the last row, meaning the end of the
/// document. Moving the line rather than the image span is safe because only
/// an image that is alone on its line can be moved.
///
/// Blank lines are adjusted around both ends so the image stays a block of its
/// own: dropped against a paragraph it would otherwise join that paragraph, and
/// lifted out from between two blank lines it would otherwise leave a widening
/// gap behind.
fn move_image_to_row(
    editor: &mut Editor,
    range: &Range<Anchor>,
    target_row: u32,
    cx: &mut Context<Editor>,
) {
    if editor.read_only(cx) {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let row = range.start.to_point(&snapshot).row;
    let max_row = snapshot.max_point().row;
    let target_row = target_row.min(max_row + 1);
    // Landing above its own line, or above the line under it, leaves the image
    // exactly where it already is.
    if target_row == row || target_row == row + 1 {
        return;
    }

    let line = |row: u32| -> String {
        let start = Point::new(row, 0);
        let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
        snapshot.text_for_range(start..end).collect()
    };
    let is_blank = |row: u32| line(row).trim().is_empty();
    let line_text = line(row);

    // The line's own newline travels with it, or the one in front of it when
    // the image is the last line in the buffer.
    let cut = if row < max_row {
        // An image sitting alone between two blank lines takes one of them
        // with it, so repeated moves do not widen the gap it leaves behind.
        let stranded_blank = row > 0 && row + 1 < max_row && is_blank(row - 1) && is_blank(row + 1);
        let cut_end_row = if stranded_blank { row + 2 } else { row + 1 };
        Point::new(row, 0)..Point::new(cut_end_row, 0)
    } else if row > 0 {
        Point::new(row - 1, snapshot.line_len(MultiBufferRow(row - 1)))
            ..Point::new(row, snapshot.line_len(MultiBufferRow(row)))
    } else {
        Point::new(row, 0)..Point::new(row, snapshot.line_len(MultiBufferRow(row)))
    };

    let (insert_at, insert_text, prefix_len) = if target_row > max_row {
        let prefix = if is_blank(max_row) { "\n" } else { "\n\n" };
        (
            snapshot.max_point(),
            format!("{prefix}{line_text}"),
            prefix.len(),
        )
    } else {
        let prefix = if target_row > 0 && !is_blank(target_row - 1) {
            "\n"
        } else {
            ""
        };
        let suffix = if is_blank(target_row) { "" } else { "\n" };
        (
            Point::new(target_row, 0),
            format!("{prefix}{line_text}\n{suffix}"),
            prefix.len(),
        )
    };

    let cut = snapshot.point_to_offset(cut.start)..snapshot.point_to_offset(cut.end);
    let insert_at = snapshot.point_to_offset(insert_at);
    // Where the image ends up, in the edited buffer: the insertion point, past
    // any blank line added in front of it, less whatever the cut removed from
    // above it.
    let landed_offset = if cut.end <= insert_at {
        insert_at + prefix_len - (cut.end - cut.start)
    } else {
        insert_at + prefix_len
    };
    let mut edits = vec![(cut, String::new()), (insert_at..insert_at, insert_text)];
    edits.sort_by_key(|(range, _)| range.start);

    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        // The edit refreshes selections, which would otherwise deselect the
        // widget the reader just dropped.
        addon.last_resize_at = Some(std::time::Instant::now());
    }
    cell_steps::edit(editor, cx, |multibuffer, cx| {
        multibuffer.edit(edits, None, cx);
    });

    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let landed_row = landed_offset.to_point(&snapshot).row;
    let start = snapshot.anchor_before(Point::new(landed_row, 0));
    let end = snapshot.anchor_after(Point::new(
        landed_row,
        snapshot.line_len(MultiBufferRow(landed_row)),
    ));
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.selected_image = Some(start..end);
    }
}

/// Of the headings these lists are written under, as a rule.
const REFERENCES_LEVEL: u8 = 2;

fn render_references_block(
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    heading: String,
    items: Vec<(SharedString, SharedString)>,
    note: Option<ReferencesNote>,
    indent_columns: u32,
) -> RenderBlock {
    let heading = SharedString::from(heading);
    Arc::new(move |block_cx| {
        let editor = editor.clone();
        let start = range.start;
        let note = note.clone();
        let text_color = block_cx.app.theme().colors().text;
        let link_color = block_cx.app.theme().colors().text_accent;
        let warning_color = block_cx.app.theme().status().warning;
        let look = Look::of_weak(&editor, block_cx.app);
        let entry_gap = match look {
            Look::Writing => look.text_size(block_cx.app) * 1.2,
            Look::Reading => Measures::new(block_cx.app).between_paragraphs(),
        };
        let heading_metrics = look.heading(REFERENCES_LEVEL, block_cx.app);
        let heading_color = look.heading_color(REFERENCES_LEVEL, block_cx.app);
        let room = TextRoom::of(&editor, indent_columns, block_cx);
        let text_width = room.width;
        div()
            .pl(room.left)
            .w(block_cx.max_width)
            .flex()
            .flex_col()
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .text_color(text_color)
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor, start),
            )
            .child(
                div()
                    .w(text_width)
                    .map(|this| match look {
                        Look::Writing => this.text_xl().font_weight(FontWeight::BOLD).pb_2(),
                        Look::Reading => this
                            .text_size(heading_metrics.font_size)
                            .line_height(heading_metrics.content_line_height)
                            .font_weight(heading_metrics.text.font_weight)
                            .text_color(heading_color)
                            .pb(Measures::new(block_cx.app).below_heading()),
                    })
                    .child(heading.clone()),
            )
            // Entries wrap at the body's line height and sit Typst's
            // paragraph spacing (1.2em) apart: enough that the next work
            // starts visibly after a long author list, less than the blank
            // line between body paragraphs.
            .children(items.iter().enumerate().map(|(index, (_, text))| {
                div()
                    .w(text_width)
                    .line_height(block_cx.line_height)
                    .when(index + 1 < items.len(), |this| this.pb(entry_gap))
                    .child(text.clone())
            }))
            .when_some(note, |this, note| {
                let url = note.url.clone();
                this.child(
                    div()
                        .w(text_width)
                        .pt_1()
                        .flex()
                        .flex_col()
                        .items_start()
                        .text_color(warning_color)
                        .child(note.text)
                        .child(
                            div()
                                .id("mdlp-references-note-link")
                                .cursor_pointer()
                                .text_color(link_color)
                                .underline()
                                .child(note.link_label)
                                // The block above reveals the heading's source
                                // on mouse down; the link must not.
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        ),
                )
            })
            .into_any_element()
    })
}

fn render_rule_block(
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

/// Opens a link clicked in markdown that a block widget renders: a table
/// cell, a callout body, or an embedded note. `source_note` is the absolute
/// path of the note that markdown came from when it is not the editor's own,
/// as for an embed, so its relative links resolve where its author wrote them.
fn open_rendered_link(
    editor: &WeakEntity<Editor>,
    destination: &str,
    source_note: Option<&Path>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(target) = destination.strip_prefix(RENDERED_WIKILINK_SCHEME) {
        open_wikilink(editor, target, window, cx);
        return;
    }
    let Some(source_note) = source_note else {
        open_markdown_link(editor, destination, window, cx);
        return;
    };
    // `[text](#heading)` in an embed names a heading of the embedded note,
    // not of the note embedding it.
    let destination = destination.trim();
    let destination = match (destination.starts_with('#'), source_note.file_name()) {
        (true, Some(file_name)) => format!(
            "{}{destination}",
            urlencoding::encode(&file_name.to_string_lossy())
        ),
        _ => destination.to_string(),
    };
    open_markdown_link_from(
        OpenIn::Place,
        editor,
        &destination,
        source_note.parent().map(Path::to_path_buf),
        window,
        cx,
    );
}

fn open_link(
    editor: &WeakEntity<Editor>,
    destination: &LinkDestination,
    window: &mut Window,
    cx: &mut App,
) {
    open_link_in(OpenIn::Place, editor, destination, window, cx);
}

fn open_link_in(
    place: OpenIn,
    editor: &WeakEntity<Editor>,
    destination: &LinkDestination,
    window: &mut Window,
    cx: &mut App,
) {
    match destination {
        LinkDestination::Wikilink(target) => open_wikilink_in(place, editor, target, window, cx),
        LinkDestination::Markdown(destination) => {
            open_markdown_link_from(place, editor, destination, None, window, cx)
        }
    }
}

/// Opens a markdown link's destination: a URL goes to the browser, anything
/// else is a file path relative to the note (absolute paths are taken as
/// they are), opened in the workspace. A `#fragment` on a file puts the
/// cursor on the heading it names. A path with no file behind it is reported
/// in a toast rather than silently doing nothing.
fn open_markdown_link(
    editor: &WeakEntity<Editor>,
    destination: &str,
    window: &mut Window,
    cx: &mut App,
) {
    open_markdown_link_from(OpenIn::Place, editor, destination, None, window, cx);
}

fn has_scheme(destination: &str) -> bool {
    destination.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character))
    })
}

/// `open_markdown_link`, resolving a relative path against `base_directory`
/// instead of the editor's note when one is given.
fn open_markdown_link_from(
    place: OpenIn,
    editor: &WeakEntity<Editor>,
    destination: &str,
    base_directory: Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    let source_note = editor_source_note(editor, cx);
    let base_directory = base_directory
        .or_else(|| callout_parent(editor, cx).and_then(|parent| parent.base_directory));
    let editor = &note_editor(editor, cx);
    let destination = destination.trim();
    if destination.is_empty() {
        return;
    }
    if has_scheme(destination) {
        // Through the OS, a zed:// link would reach Zed itself, since Suzuri
        // registers suzuri:// instead. Both are Suzuri's own commands here.
        if destination.starts_with("zed://") || destination.starts_with("suzuri://") {
            window.dispatch_action(
                Box::new(zed_actions::OpenZedUrl {
                    url: destination.into(),
                }),
                cx,
            );
        } else {
            cx.open_url(destination);
        }
        return;
    }

    let (path, fragment) = match destination.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment.to_string())),
        None => (destination, None),
    };
    // Markdown links percent-encode spaces; the filesystem stores them raw.
    let decoded = urlencoding::decode(path)
        .map(|decoded| decoded.into_owned())
        .unwrap_or_else(|_| path.to_string());
    let Some((workspace, project, source_directory)) = editor
        .read_with(cx, |editor, cx| {
            let project = editor.project()?.clone();
            let source_directory = if let Some(base_directory) = base_directory {
                Some(base_directory)
            } else if project.read(cx).is_via_remote_server() {
                editor.buffer().read(cx).as_singleton().and_then(|buffer| {
                    let file = buffer.read(cx).file()?;
                    let source_path = file.file_system_abs_path(cx)?;
                    file.path_style(cx)
                        .parent(&source_path)
                        .map(Path::to_path_buf)
                })
            } else {
                buffer_base_directory(editor, cx)
            };
            let source_directory =
                source_directory.or_else(|| note_files::folder_of_new_notes(&project, cx));
            Some((editor.workspace()?, project, source_directory))
        })
        .ok()
        .flatten()
    else {
        return;
    };

    let origin = editor.clone();
    let missing = LinkDestination::Markdown(destination.to_string().into());
    let pdf_page_index = pdf_page::pdf_target(destination).map(|(_, page_index)| page_index);
    let path_style = project.read(cx).path_style(cx);
    let named_file = (!decoded.is_empty() && !path_style.is_absolute(Path::new(&decoded)))
        .then(|| (decoded.clone(), source_directory.clone(), editor.clone()));
    let mut has_place = true;
    let mut path = if decoded.is_empty() {
        // `[text](#heading)` stays in the current note, or opens the embedded
        // note at that heading when clicked inside a transclusion.
        let Some(source_note) = source_note else {
            if let Some(fragment) = fragment {
                editor
                    .update(cx, |editor, cx| {
                        jump_to_heading(editor, &fragment, true, window, cx)
                    })
                    .log_err();
            }
            return;
        };
        source_note
    } else {
        let path = Path::new(&decoded);
        if path_style.is_absolute(path) {
            path.to_path_buf()
        } else {
            // Nothing is there for a note that was never saved, with no folder open. That is said.
            has_place = source_directory.is_some();
            path_style.join(source_directory.unwrap_or_default(), path)
        }
    };
    let fs = project.read(cx).fs().clone();
    let is_remote = project.read(cx).is_via_remote_server();
    let resolve_remote = (has_place && is_remote).then(|| {
        project.update(cx, |project, cx| {
            project.resolve_abs_file_link(&path.to_string_lossy(), cx)
        })
    });
    window
        .spawn(cx, async move |cx| {
            let (is_file, remote_target) = if let Some(resolve_remote) = resolve_remote {
                match resolve_remote.await {
                    Ok(target) => (target.is_some(), target),
                    Err(error) => {
                        workspace.update(cx, |workspace, cx| {
                            workspace.show_error(
                                format!(
                                    "Could not resolve file link at “{}”. {error:#}",
                                    path.display()
                                ),
                                cx,
                            );
                        });
                        return Err(error);
                    }
                }
            } else {
                (has_place && fs.is_file(&path).await, None)
            };
            let found_by_name = if !is_file && let Some((name, directory, editor)) = named_file {
                let project = project.clone();
                cx.update(|_, cx| {
                    note_files::find_file_for_click(vec![name], directory, project, editor, cx)
                })?
                .await
            } else {
                None
            };
            if let Some(found) = found_by_name {
                path = found;
            } else if !is_file {
                workspace.update(cx, |workspace, cx| {
                    say_missing(workspace, &missing, cx);
                });
                return anyhow::Ok(());
            }
            let open = workspace.update_in(cx, |workspace, window, cx| {
                if let Some(target) = remote_target {
                    return workspace.open_resolved_path(target, window, cx);
                }
                note_files::open_file(workspace, path, place, window, cx)
            })?;
            let item = open.await?;
            if let Some(page_index) = pdf_page_index {
                cx.update(|window, cx| pdf_page::show_page(item.as_ref(), page_index, window, cx))?;
            }
            if let Some(fragment) = fragment
                && let Some(opened) = item.downcast::<Editor>()
            {
                let leaves_here = origin == opened;
                opened.update_in(cx, |editor, window, cx| {
                    jump_to_heading(editor, &fragment, leaves_here, window, cx)
                })?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
}

/// Opens the note a wikilink names, resolved like an embed's target, and
/// puts the cursor on the heading when the link carries one
/// (`[[Note#Heading]]`). `[[#Heading]]` names a heading of the current note
/// and only moves the cursor. A name no note answers to is reported in a
/// toast rather than silently doing nothing.
fn open_wikilink(editor: &WeakEntity<Editor>, target: &str, window: &mut Window, cx: &mut App) {
    open_wikilink_in(OpenIn::Place, editor, target, window, cx);
}

fn open_wikilink_in(
    place: OpenIn,
    editor: &WeakEntity<Editor>,
    target: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let source_note = editor_source_note(editor, cx);
    let body_directory = callout_parent(editor, cx).and_then(|parent| parent.base_directory);
    let editor = &note_editor(editor, cx);
    let (note, section) = match target.split_once('#') {
        Some((note, section)) => (note.trim(), Some(section.trim().to_string())),
        None => (target.trim(), None),
    };
    let Some((workspace, project, source_directory)) = editor
        .read_with(cx, |editor, cx| {
            Some((
                editor.workspace()?,
                editor.project()?.clone(),
                body_directory.or_else(|| buffer_base_directory(editor, cx)),
            ))
        })
        .ok()
        .flatten()
    else {
        return;
    };

    if let Some((file, page_index)) = pdf_page::pdf_target(target) {
        pdf_page::open_wikilinked_page(
            file,
            page_index,
            place,
            source_directory,
            workspace,
            editor.clone(),
            window,
            cx,
        );
        return;
    }

    let path = if note.is_empty() {
        let Some(source_note) = source_note else {
            if let Some(section) = section {
                editor
                    .update(cx, |editor, cx| {
                        jump_to_heading(editor, &section, true, window, cx)
                    })
                    .log_err();
            }
            return;
        };
        let Some(path) = project.read(cx).find_project_path(&source_note, cx) else {
            return;
        };
        path
    } else {
        let Some((path, _)) = resolve_embed_target(&project, source_directory.as_deref(), note, cx)
        else {
            note_files::open_note_by_name(
                note,
                section,
                place,
                source_directory,
                workspace,
                editor.clone(),
                window,
                cx,
            );
            return;
        };
        path
    };

    let open = workspace.update(cx, |workspace, cx| {
        let pane = place.pane(workspace, window, cx);
        workspace.open_path(path, pane, true, window, cx)
    });
    let origin = editor.clone();
    window
        .spawn(cx, async move |cx| {
            let item = open.await?;
            if let Some(section) = section
                && let Some(opened) = item.downcast::<Editor>()
            {
                let leaves_here = origin == opened;
                opened.update_in(cx, |editor, window, cx| {
                    jump_to_heading(editor, &section, leaves_here, window, cx)
                })?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
}

/// Moves the cursor to the heading or block `section` names, scrolling it into
/// view. Markdown fragments usually spell the heading as a slug (`#my-heading`
/// for `# My Heading`), so a slug of the title matches too. A note without that
/// section is left where it is. `leaves_here` says that the link was in this note.
fn jump_to_heading(
    editor: &mut Editor,
    section: &str,
    leaves_here: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    if let Some(range) = sections::section_range(&snapshot.text(), section) {
        let start = MultiBufferOffset(range.start);
        if reading::jump_to(editor, start, leaves_here, window, cx) {
            return;
        }
        editor.change_selections(
            editor::SelectionEffects::scroll(editor::scroll::Autoscroll::center()),
            window,
            cx,
            |selections| selections.select_ranges([start..start]),
        );
    }
}

/// Opens the note a transclusion is showing, in the workspace the embedding
/// editor belongs to.
fn open_embedded_note(
    editor: &WeakEntity<Editor>,
    path: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    let editor = &note_editor(editor, cx);
    let Some(workspace) = editor
        .read_with(cx, |editor, _| editor.workspace())
        .ok()
        .flatten()
    else {
        return;
    };
    workspace.update(cx, |workspace, cx| {
        note_files::open_file(workspace, path, OpenIn::Place, window, cx).detach_and_log_err(cx);
    });
}

/// Renders a note transclusion as a card: a header naming the note, which
/// opens it, over the note's own markdown.
///
/// The body is loaded asynchronously, so the card also has to draw the two
/// states that are not content — still loading, and no such note — rather
/// than collapsing to nothing and leaving the reader with a blank line where
/// they wrote an embed.
fn render_embed_block(
    state: EmbedState,
    label: SharedString,
    body: Option<CalloutBodyEditor>,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    indent_columns: u32,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let colors = block_cx.app.theme().colors();
        let border_color = reading::page::line_color(&editor, block_cx.app);
        let muted_color = colors.text_muted;
        let accent_color = colors.text_accent;
        let gutter_width =
            block_cx.margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        let header_id = block_cx.block_id;
        let start = range.start;
        let body_element = body
            .as_ref()
            .map(|body| body.render(block_cx.window, block_cx.app));
        let open_editor = editor.clone();
        let open_path = match &state {
            EmbedState::Ready { absolute, .. } => Some(absolute.clone()),
            EmbedState::Covered { absolute } | EmbedState::Recursive { absolute } => {
                absolute.clone()
            }
            EmbedState::Loading
            | EmbedState::Missing
            | EmbedState::OwnSection { .. }
            | EmbedState::MissingSection => None,
        };
        // The label of a section of the same note is the section's name.
        let own_section = matches!(
            &state,
            EmbedState::OwnSection { .. } | EmbedState::Recursive { absolute: None }
        )
        .then(|| SharedString::from(format!("#{label}")));
        // Accent color promises a click. A target that has not resolved has
        // nothing to open, so its header recedes instead of lying.
        let label_color = if open_path.is_some() || own_section.is_some() {
            accent_color
        } else {
            muted_color
        };

        div()
            .pl(gutter_width)
            .w(block_cx.max_width)
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor.clone(), start),
            )
            .child(
                v_flex()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_1()
                    .border_color(border_color)
                    .rounded_md()
                    .child(
                        h_flex()
                            .id(header_id)
                            .debug_selector({
                                let label = label.clone();
                                move || format!("mdlp-embed-header-{label}")
                            })
                            .gap_1p5()
                            .items_center()
                            .when_some(open_path, |this, path| {
                                // Opening the note is the header's job, so it
                                // claims the click instead of letting the
                                // wrapper reveal the embed's source.
                                this.on_mouse_down(MouseButton::Left, |_, window, _| {
                                    window.prevent_default()
                                })
                                .on_click(move |_, window, cx| {
                                    open_embedded_note(&open_editor, path.clone(), window, cx);
                                })
                            })
                            .when_some(own_section, |this, target| {
                                let editor = editor.clone();
                                this.on_mouse_down(MouseButton::Left, |_, window, _| {
                                    window.prevent_default()
                                })
                                .on_click(move |_, window, cx| {
                                    open_wikilink(&editor, &target, window, cx);
                                })
                            })
                            .child(
                                Icon::new(IconName::Link)
                                    .size(IconSize::XSmall)
                                    .color(Color::Custom(muted_color)),
                            )
                            .child(
                                div()
                                    .text_size(
                                        block_cx
                                            .window
                                            .text_style()
                                            .font_size
                                            .to_pixels(block_cx.window.rem_size())
                                            * 0.9,
                                    )
                                    .text_color(label_color)
                                    .child(label.clone()),
                            ),
                    )
                    .map(|this| match (&state, body_element) {
                        (EmbedState::Ready { .. } | EmbedState::OwnSection { .. }, element) => {
                            this.children(element)
                        }
                        (EmbedState::Covered { .. }, _) => this.child(
                            div()
                                .text_color(muted_color)
                                .child("Part of this note is covered."),
                        ),
                        (EmbedState::Recursive { .. }, _) => {
                            this.child(div().text_color(muted_color).child("Recursive embed."))
                        }
                        (EmbedState::Missing, _) => this.child(
                            div()
                                .text_color(muted_color)
                                .child("No note in this project answers to that name."),
                        ),
                        (EmbedState::MissingSection, _) => this.child(
                            div()
                                .text_color(muted_color)
                                .child("This note has no such section."),
                        ),
                        _ => this.child(div().text_color(muted_color).child("Loading\u{2026}")),
                    }),
            )
            .into_any_element()
    })
}

/// The line to the left of a nested callout, and the space after it.
const SIDE_LINE_WIDTH: Pixels = gpui::px(1.);
const SIDE_LINE_GAP: Pixels = gpui::px(12.);

/// Renders a callout the way a printed page would: its title, then its body,
/// both on the text's own left edge.
///
/// A collapsible callout's title row claims its own click so it toggles
/// instead of revealing source, the way a rendered code block's copy button
/// does. Everything else falls through to the wrapper and reveals the markdown
/// for editing, like any other block widget.
#[allow(clippy::too_many_arguments)]
fn render_callout_block(
    kind: CalloutKind,
    title: CalloutTitle,
    body: Option<CalloutBodyEditor>,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    indent_columns: u32,
    collapsible: bool,
    collapsed: bool,
    side_line: bool,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let title_color = kind.title_color(collapsed, block_cx.app);
        let line_color = block_cx.app.theme().colors().border_variant;
        let gutter_width =
            block_cx.margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        // The scroll range and the scrollbar are both in `max_width`, and the
        // text must wrap short of them.
        let right_margin = block_cx.margins.right;
        let width = editor
            .upgrade()
            .and_then(|entity| entity.read(block_cx.app).last_bounds().copied())
            .map_or(block_cx.max_width, |bounds| {
                (bounds.size.width - right_margin)
                    .max(gpui::px(1.))
                    .min(block_cx.max_width)
            });
        // The title row is the only stateful element in the block, so the
        // block's own id is enough to keep it distinct from every other
        // callout on screen.
        let title_id = block_cx.block_id;
        let start = range.start;
        if Look::of_weak(&editor, block_cx.app).is_reading() {
            return reading::callout::render(
                kind,
                &title,
                body.as_ref(),
                reading::callout::Folding {
                    is_possible: collapsible,
                    is_folded: collapsed,
                },
                &editor,
                &range,
                gutter_width,
                width,
                block_cx,
            );
        }
        // A folded title is cut short so that its triangle still fits.
        let title_gap = rems(0.375);
        let rem_size = block_cx.window.rem_size();
        let mut title_width =
            width - gutter_width - (title_gap + IconSize::XSmall.rems()).to_pixels(rem_size);
        if side_line {
            title_width -= SIDE_LINE_WIDTH + SIDE_LINE_GAP;
        }
        let drawn_title = DrawnTitle::default();
        let title_element = title.render(
            title_color,
            !collapsed || kind.is_alert(),
            title_width,
            &drawn_title,
            &editor,
            block_cx.window,
            block_cx.app,
        );
        let title_element = reading::marked_title(title_element, &editor, &range, block_cx.app);
        let editor_body = body
            .as_ref()
            .map(|body| body.render(block_cx.window, block_cx.app));
        let toggle_editor = editor.clone();
        let toggle_range = range.clone();

        // The rows of the block can be higher than what is drawn in them.
        column::with_even_room()
            .relative()
            .child(aim_beside(
                body.as_ref().map(|body| &body.body),
                Some((drawn_title, range.clone())),
                &editor,
            ))
            .pl(gutter_width)
            .w(width)
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor.clone(), start),
            )
            .child(
                v_flex()
                    .debug_selector({
                        let title = title.source.clone();
                        move || format!("mdlp-callout-{title}")
                    })
                    // A formula a few pixels taller than the line would round
                    // a folded title up to two rows. It may use the leading
                    // around it instead. An open box has no room of its own: its
                    // title and its body are rows, as its lines are, and any
                    // more would round it up by a row.
                    .when(collapsed, |this| {
                        this.my(-callout_title::FOLDED_TITLE_LEADING)
                    })
                    .when(side_line, |this| {
                        this.border_l(SIDE_LINE_WIDTH)
                            .border_color(line_color)
                            .pl(SIDE_LINE_GAP)
                    })
                    .child(
                        h_flex()
                            .id(title_id)
                            .debug_selector({
                                let title = title.source.clone();
                                move || format!("mdlp-callout-title-{title}")
                            })
                            .gap(title_gap)
                            .items_center()
                            .when(collapsible, |this| {
                                this.on_mouse_down(MouseButton::Left, |_, window, _| {
                                    window.prevent_default()
                                })
                                .on_click(move |_, _, cx| {
                                    toggle_callout(&toggle_editor, &toggle_range, collapsed, cx);
                                })
                            })
                            .child(title_element)
                            .when(collapsible, |this| {
                                this.child(
                                    Icon::new(if collapsed {
                                        IconName::ChevronRight
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .size(IconSize::XSmall)
                                    .color(Color::Muted),
                                )
                            }),
                    )
                    .children(editor_body),
            )
            .into_any_element()
    })
}

fn render_quote_block(
    body: Option<CalloutBodyEditor>,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    indent_columns: u32,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let quote_settings = MarkdownLivePreviewSettings::get_global(block_cx.app);
        let border_width = quote_settings.block_quote_border_width.map(gpui::px);
        let gap = quote_settings.block_quote_gap.map(gpui::px);
        let border_color = block_quote_border_color(block_cx.app);
        let start = range.start;
        let gutter_width =
            block_cx.margins.gutter.full_width() + block_cx.em_width * indent_columns as f32;
        // The scroll range can exceed the pane width because of other source
        // lines. Rendered prose must wrap inside the visible editor instead.
        let visible_width = editor
            .upgrade()
            .and_then(|entity| {
                entity
                    .read(block_cx.app)
                    .last_bounds()
                    .map(|bounds| bounds.size.width)
            })
            .unwrap_or(block_cx.max_width);
        let max_width = block_cx
            .max_width
            .min((visible_width - block_cx.margins.right).max(gpui::px(1.)));
        let body_element = body
            .as_ref()
            .map(|body| body.render(block_cx.window, block_cx.app));

        div()
            .debug_selector(|| "mdlp-prose-block".into())
            // The editor rounds block heights up to whole rows. Share that
            // unused space above and below a quote instead of leaving it below.
            .flex()
            .flex_col()
            .justify_center()
            .h_full()
            .relative()
            .child(aim_beside(
                body.as_ref().map(|body| &body.body),
                None,
                &editor,
            ))
            .pl(gutter_width)
            .w(max_width)
            .cursor(reading::widget_cursor(&editor, block_cx.app))
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor.clone(), start),
            )
            .child(
                v_flex()
                    .debug_selector(|| "markdown-quote".into())
                    .pl_4()
                    .border_l_4()
                    .when_some(border_width, |block, width| block.border_l(width))
                    .when_some(gap, |block, gap| block.pl(gap))
                    .border_color(border_color)
                    .map(|quote| match body_element {
                        Some(element) => quote.child(element),
                        None => quote.h(block_cx.line_height),
                    }),
            )
            .into_any_element()
    })
}

/// Lies under a callout or a quote. A press beside its text puts the cursor on the line that is
/// drawn there, and one above the text of a callout in its title. The editor by itself only finds
/// the start of the block, where a letter before the `>` would break it. What is drawn on top of
/// this hears of the press later, and can say the place more exactly.
fn aim_beside(
    body: Option<&Arc<CalloutBody>>,
    title: Option<(DrawnTitle, Range<Anchor>)>,
    editor: &WeakEntity<Editor>,
) -> impl IntoElement {
    let body = body.cloned();
    let editor = editor.clone();
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                // Not in the gutter, where a click selects lines.
                let is_over_text = || {
                    let drawn = editor.upgrade()?.read(cx).drawn_text()?;
                    Some(drawn.bounds().contains(&event.position))
                };
                if phase != gpui::DispatchPhase::Capture
                    || !(bounds.top()..bounds.bottom()).contains(&event.position.y)
                    || is_over_text() != Some(true)
                    || !aim::shows_source(&editor, event, window, cx)
                {
                    return;
                }
                let text = body.as_ref().and_then(|body| {
                    let state = body.state.lock();
                    let drawn = state.editor.as_ref()?.read(cx).drawn_text()?;
                    Some((drawn, state.parent.clone()))
                });
                if let Some((title, range)) = &title
                    && text
                        .as_ref()
                        .is_none_or(|(drawn, _)| event.position.y < drawn.bounds().top())
                {
                    return title.aim(&editor, range, event, window, cx);
                }
                let place = text
                    .and_then(|(drawn, parent)| place_beside(&drawn, &parent, event.position, cx));
                if let Some(place) = place {
                    editor
                        .update(cx, |editor, _| editor.aim_press(event.position, place))
                        // The editor was closed.
                        .ok();
                }
            })
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The start of the line beside `position`, or its end when that is on the right. `None` in the
/// text, which has a mouse of its own.
fn place_beside(
    drawn: &editor::DrawnText,
    parent: &CalloutParent,
    position: gpui::Point<gpui::Pixels>,
    cx: &App,
) -> Option<Anchor> {
    let bounds = drawn.bounds();
    if bounds.contains(&position) {
        return None;
    }
    let last_line = bounds.bottom() - gpui::px(1.);
    let row = drawn.row_at(position.y.min(last_line).max(bounds.top()))?;
    let map = &drawn.snapshot().display_snapshot;
    let column = if position.x < bounds.left() {
        0
    } else {
        map.line_len(row)
    };
    let point = editor::DisplayPoint::new(row, column).to_point(map);
    let snapshot = parent
        .editor
        .upgrade()?
        .read(cx)
        .buffer()
        .read(cx)
        .snapshot(cx);
    Some(snapshot.anchor_before(parent.position(point, &snapshot)))
}

/// How positions inside a body editor map back into the enclosing editor.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyMapping {
    /// The text belongs to another file, so every position maps to the embed.
    Embed,
    CalloutQuote,
    /// Body begins `first_row_offset` rows after the opening fence with no line
    /// prefix and ends before the closing `:::` fence.
    Quarto {
        first_row_offset: u32,
    },
    /// Like a callout, with its text starting on the first line that has any.
    PlainQuote {
        first_row_offset: u32,
        indent_columns: u32,
    },
}

/// Everything needed to draw a callout's body with an editor of its own.
///
/// The `markdown` crate knows neither math nor nested callouts, and live
/// preview knows both, so the body is a small note rendered by live preview.
/// It is built when the callout is first drawn rather than when decorations
/// are applied: a note can hold hundreds of callouts, few of them on screen.
struct CalloutBodyEditor {
    body: Arc<CalloutBody>,
    cache: Arc<parking_lot::Mutex<CalloutBodyCache>>,
    language: Option<Arc<Language>>,
    language_registry: Option<Arc<LanguageRegistry>>,
    project: Option<Entity<Project>>,
    image_cache: Entity<RetainAllImageCache>,
    drawing_cache: Entity<suzuri_ink::DrawingCache>,
    pdf_pages: Entity<pdf_page::PageStore>,
    diagrams: Entity<frames_page::NoteDiagrams>,
    places: Arc<parking_lot::Mutex<page::Places>>,
}

/// Where the text of an embedded body editor lives in `editor`.
#[derive(Clone)]
struct CalloutParent {
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    base_directory: Option<PathBuf>,
    /// The note's link definitions, which lie outside the callout.
    definitions: SharedString,
    mapping: BodyMapping,
    /// The embedded note this body is part of, if any, so that a `#heading`
    /// link in it opens that note.
    source_note: Option<PathBuf>,
    /// The notes being drawn, from the outermost in, so that two notes
    /// embedding each other do not nest forever.
    embed_ancestors: Vec<PathBuf>,
    /// The same for the sections of one note that embed each other.
    embed_sections: Vec<SharedString>,
    /// The whole note this body is part of, when the body embeds a section of
    /// it. The body cannot read it from the note's editor, which is in the
    /// middle of an update when the body is recomputed.
    note_text: SharedString,
    quarto: bool,
    /// A comment that opens in the callout's title goes on in the body.
    starts_in_comment: bool,
    /// Whether the note is being read. See [`reading`].
    reading: bool,
    /// What the callout is, if it is one.
    kind: Option<CalloutKind>,
}

impl CalloutParent {
    fn edits_parent(&self) -> bool {
        !matches!(self.mapping, BodyMapping::Embed)
    }

    fn muted_text(&self) -> bool {
        matches!(self.mapping, BodyMapping::PlainQuote { .. })
    }

    fn is_callout(&self) -> bool {
        matches!(
            self.mapping,
            BodyMapping::CalloutQuote | BodyMapping::Quarto { .. }
        )
    }

    /// The position in the parent of a position in the body.
    fn position(&self, body_position: Point, snapshot: &MultiBufferSnapshot) -> Point {
        let start_row = self.range.start.to_point(snapshot).row;
        let end_row = self.range.end.to_point(snapshot).row;
        let quoted_position = |first_row_offset: u32, indent_columns: u32| {
            let row = (start_row + first_row_offset + body_position.row).min(end_row);
            let line_len = snapshot.line_len(MultiBufferRow(row));
            let line: String = snapshot
                .text_for_range(Point::new(row, 0)..Point::new(row, line_len))
                .collect();
            let prefix = quote_line_prefix_len(&line, indent_columns) as u32;
            (row, prefix + body_position.column)
        };
        let (row, column) = match self.mapping {
            BodyMapping::Embed => (start_row, 0),
            BodyMapping::CalloutQuote => quoted_position(1, 0),
            BodyMapping::PlainQuote {
                first_row_offset,
                indent_columns,
            } => quoted_position(first_row_offset, indent_columns),
            BodyMapping::Quarto { first_row_offset } => {
                let first_row = (start_row + first_row_offset).min(end_row);
                let last_row = end_row.saturating_sub(1).max(first_row).min(end_row);
                let row = (first_row + body_position.row).min(last_row);
                (row, body_position.column)
            }
        };
        // The note may have been edited since the body was made from it.
        snapshot.clip_point(Point::new(row, column), language::Bias::Left)
    }

    /// The position in the body of a position in the parent, or `None` for one
    /// before the body. The other way round than [`Self::position`].
    fn body_position(&self, position: Point, snapshot: &MultiBufferSnapshot) -> Option<Point> {
        let (first_row_offset, indent_columns) = match self.mapping {
            BodyMapping::Embed => return None,
            BodyMapping::CalloutQuote => (1, Some(0)),
            BodyMapping::PlainQuote {
                first_row_offset,
                indent_columns,
            } => (first_row_offset, Some(indent_columns)),
            BodyMapping::Quarto { first_row_offset } => (first_row_offset, None),
        };
        let start_row = self.range.start.to_point(snapshot).row;
        let row = position.row.checked_sub(start_row + first_row_offset)?;
        let prefix = indent_columns.map_or(0, |indent_columns| {
            let line_len = snapshot.line_len(MultiBufferRow(position.row));
            let line: String = snapshot
                .text_for_range(Point::new(position.row, 0)..Point::new(position.row, line_len))
                .collect();
            quote_line_prefix_len(&line, indent_columns) as u32
        });
        Some(Point::new(row, position.column.saturating_sub(prefix)))
    }
}

/// How long parsing a callout's body may hold up the frame that first shows
/// it. Past this the body appears as source and is rendered when the parse
/// finishes.
const CALLOUT_SYNC_PARSE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(10);

impl CalloutBodyEditor {
    fn render(&self, window: &mut Window, cx: &mut App) -> CalloutBodyElement {
        let (editor, muted, look) = {
            let state = self.body.state.lock();
            let look = if state.parent.reading {
                Look::Reading
            } else {
                Look::Writing
            };
            (state.editor.clone(), state.parent.muted_text(), look)
        };
        let editor = editor.unwrap_or_else(|| {
            let (source, parent) = {
                let state = self.body.state.lock();
                (state.source.clone(), state.parent.clone())
            };
            let outer_editor = parent.editor.clone();
            let editor = self.create_editor(source, parent, window, cx);
            self.body.state.lock().editor = Some(editor.clone());
            if reading::is_read(&outer_editor, cx) {
                cx.defer(move |cx| {
                    outer_editor.update(cx, reading::mark_matches).ok();
                });
            }
            editor
        });
        let outer_editor = self.body.state.lock().parent.editor.clone();
        heights::follow_note(&editor, &outer_editor, cx);
        {
            let mut cache = self.cache.lock();
            if cache.drawn.is_empty() && cache.measured.is_empty() {
                // A frame may measure the same block repeatedly. Evict only
                // after the full set of visible bodies is known.
                let cache = self.cache.clone();
                window.defer(cx, move |window, cx| cache.lock().finish_frame(window, cx));
            }
            let is_only_measured = outer_editor
                .upgrade()
                .is_some_and(|outer| outer.read(cx).is_measuring_ahead());
            let body = Arc::downgrade(&self.body);
            if is_only_measured {
                cache.measured.push(body);
            } else {
                cache.drawn.insert(editor.entity_id(), body);
            }
        }
        let text_style = TextStyleRefinement {
            color: muted.then(|| cx.theme().colors().text_muted),
            ..look.text_style(cx)
        };
        let column = column::of_body(&outer_editor, cx);
        editor.update(cx, |editor, cx| {
            editor.set_text_style_refinement(text_style);
            editor.set_page_column(column, cx);
        });
        CalloutBodyElement {
            child: editor.clone().into_any_element(),
            editor,
            places: self.places.clone(),
        }
    }

    fn create_editor(
        &self,
        source: SharedString,
        parent: CalloutParent,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Editor> {
        let buffer = cx.new(|cx| {
            let mut buffer = Buffer::local(source.to_string(), cx);
            if let Some(language_registry) = self.language_registry.clone() {
                buffer.set_language_registry(language_registry);
            }
            buffer.set_sync_parse_timeout(Some(CALLOUT_SYNC_PARSE_TIMEOUT));
            buffer.set_language(self.language.clone(), cx);
            buffer.set_capability(Capability::ReadOnly, cx);
            buffer
        });
        let multibuffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(
                EditorMode::AutoHeight {
                    min_lines: 1,
                    max_lines: None,
                },
                multibuffer,
                self.project.clone(),
                window,
                cx,
            );
            editor.set_read_only(true);
            editor.set_show_gutter(false, cx);
            if parent.is_callout() {
                // The default inset would put the body to the right of its
                // title and of the paragraphs around the callout.
                editor.set_offset_content(false, cx);
            }
            editor.set_use_modal_editing(false);
            editor.set_soft_wrap_mode(SoftWrap::EditorWidth, cx);
            editor.disable_mouse_wheel_zoom();
            editor.disable_scrollbars_and_minimap(window, cx);
            attach_live_preview(&mut editor, Some(parent), window, cx);
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.image_cache = self.image_cache.clone();
                addon.drawing_cache = self.drawing_cache.clone();
                addon.pdf_pages = self.pdf_pages.clone();
                addon.diagrams = self.diagrams.clone();
                addon.places = self.places.clone();
            }
            editor
        });
        // A click, or a widget's button, that would reveal source here moves
        // this editor's cursor. The source is the parent's to reveal, so the
        // cursor goes to the same spot there, and from there on outwards when
        // the parent is a callout's body too.
        window
            .subscribe(&editor, cx, |body, event, window, cx| {
                // A right click, and the menu it opens, give this editor the
                // keys, which would be typed into nothing.
                if matches!(event, EditorEvent::Focused) && !reading::is_reading(body.read(cx)) {
                    note_editor(&body.downgrade(), cx)
                        .update(cx, |note, cx| refocus_main_editor(note, window, cx))
                        .log_err();
                    return;
                }
                if !matches!(event, EditorEvent::SelectionsChanged { .. }) {
                    return;
                }
                if reading::is_reading(body.read(cx)) {
                    return reading::body_selected(&body, window, cx);
                }
                let body_editor = body.clone();
                let mouse = window.mouse_position();
                let is_press = body.update(cx, |body, cx| body.is_first_press_at(mouse, cx));
                let body = body.read(cx);
                let has_pending_selection = body.has_pending_selection();
                let Some(parent) = body
                    .addon::<LivePreviewAddon>()
                    .and_then(|addon| addon.callout.clone())
                else {
                    return;
                };
                let snapshot = body.buffer().read(cx).snapshot(cx);
                let head = body.selections.newest_anchor().head().to_point(&snapshot);
                parent
                    .editor
                    .update(cx, |editor, cx| {
                        let snapshot = editor.buffer().read(cx).snapshot(cx);
                        let position = parent.position(head, &snapshot);
                        editor.change_selections(clicked_in_sight(), window, cx, |selections| {
                            selections.select_ranges([position..position]);
                        });
                        // SUZURI: The parent never hears of a press that the body took, so a
                        // second one is about this place and not the text under the mouse by then.
                        if is_press {
                            let place = snapshot.anchor_after(position);
                            editor.remember_first_press(mouse, place, cx);
                        }
                        let focus_handle = editor.focus_handle(cx);
                        window.focus(&focus_handle, cx);
                    })
                    .log_err();
                // The source takes the place of this editor, which then never hears that the
                // button came up. It would end the press at the next click anywhere, once it is
                // drawn again, and bring the cursor back here. This runs again for the change, when
                // no press is left to end.
                if has_pending_selection {
                    body_editor.update(cx, |body, cx| body.end_unheard_press(window, cx));
                }
            })
            .detach();
        editor.update(cx, |editor, cx| recompute(editor, cx));
        editor
    }
}

/// Draws a callout's body, and asks for another frame when drawing it changed
/// its height. The body's own widgets are measured while it is prepainted, by
/// which time the block around it has been given the height they were
/// estimated to need.
struct CalloutBodyElement {
    editor: Entity<Editor>,
    child: AnyElement,
    places: Arc<parking_lot::Mutex<page::Places>>,
}

impl CalloutBodyElement {
    fn last_row(&self, cx: &mut App) -> editor::display_map::DisplayRow {
        self.editor.update(cx, |editor, cx| {
            editor.display_snapshot(cx).max_point().row()
        })
    }
}

impl gpui::Element for CalloutBodyElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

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

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        page::record_body(&self.places, &self.editor);
        let measured = self.last_row(cx);
        self.child.prepaint(window, cx);
        if self.last_row(cx) != measured {
            window.request_animation_frame();
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

fn editor_source_note(editor: &WeakEntity<Editor>, cx: &App) -> Option<PathBuf> {
    callout_parent(editor, cx)?.source_note
}

fn embed_ancestors(editor: &Editor, cx: &App) -> Vec<PathBuf> {
    if let Some(parent) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
    {
        return parent.embed_ancestors.clone();
    }
    editor
        .buffer()
        .read(cx)
        .as_singleton()
        .and_then(|buffer| buffer.read(cx).file().cloned())
        .and_then(|file| Some(file.as_local()?.abs_path(cx)))
        .into_iter()
        .collect()
}

fn is_quarto_path(path: &Path) -> bool {
    path.extension().and_then(|extension| extension.to_str()) == Some(QUARTO_EXTENSION)
}

fn set_callout_parent(body: &mut Editor, parent: CalloutParent, cx: &mut Context<Editor>) {
    let Some(addon) = body.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let draws_differently = addon.callout.as_ref().is_none_or(|current| {
        current.base_directory != parent.base_directory
            || current.definitions != parent.definitions
            || current.quarto != parent.quarto
            || current.note_text != parent.note_text
            || current.muted_text() != parent.muted_text()
            || current.reading != parent.reading
    });
    addon.callout = Some(parent);
    if draws_differently {
        recompute(body, cx);
    }
}

fn is_quarto_editor(editor: &Editor, cx: &App) -> bool {
    if let Some(parent) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
    {
        return parent.quarto;
    }
    editor
        .buffer()
        .read(cx)
        .as_singleton()
        .and_then(|buffer| buffer.read(cx).file().cloned())
        // By its name: the path in the project of a note opened by itself is empty.
        .is_some_and(|file| {
            Path::new(file.file_name(cx))
                .extension()
                .is_some_and(|extension| extension == QUARTO_EXTENSION)
        })
}

fn callout_parent(editor: &WeakEntity<Editor>, cx: &App) -> Option<CalloutParent> {
    editor
        .upgrade()?
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .callout
        .clone()
}

/// The editor of the note itself, for an editor that may draw one of its
/// callouts. Only the note's editor belongs to a workspace.
fn note_editor(editor: &WeakEntity<Editor>, cx: &App) -> WeakEntity<Editor> {
    let mut editor = editor.clone();
    while let Some(parent) = callout_parent(&editor, cx) {
        editor = parent.editor;
    }
    editor
}

/// The note's editor and the range in it, for a range in an editor that may
/// draw one of its callouts.
fn range_in_note(
    editor: &WeakEntity<Editor>,
    range: Range<Anchor>,
    cx: &App,
) -> (WeakEntity<Editor>, Range<Anchor>) {
    let mut location = (editor.clone(), range);
    while let Some(outer) = range_in_callout_parent(&location.0, &location.1, cx) {
        location = outer;
    }
    location
}

/// Where `range` of a callout's body is in the editor the callout is in, or
/// `None` when `editor` does not draw a callout's body.
fn range_in_callout_parent(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    cx: &App,
) -> Option<(WeakEntity<Editor>, Range<Anchor>)> {
    let parent = callout_parent(editor, cx)?;
    let body_snapshot = editor.upgrade()?.read(cx).buffer().read(cx).snapshot(cx);
    let parent_snapshot = parent
        .editor
        .upgrade()?
        .read(cx)
        .buffer()
        .read(cx)
        .snapshot(cx);
    let start = parent.position(range.start.to_point(&body_snapshot), &parent_snapshot);
    let end = parent.position(range.end.to_point(&body_snapshot), &parent_snapshot);
    let range = parent_snapshot.anchor_before(start)..parent_snapshot.anchor_after(end);
    Some((parent.editor, range))
}

/// Renders display math as a centered formula.
///
/// In replace mode (`below == false`) the widget stands in for the source
/// lines, so while the render is pending — or permanently, if the LaTeX does
/// not parse — it shows the source text instead: the buffer content must
/// never disappear. In below mode the source lines are already visible above
/// the widget, so those states keep showing the last formula drawn there, and
/// nothing if there never was one.
fn render_math_block(
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    source: SharedString,
    below: bool,
    indent_columns: u32,
    last_drawing: LastDrawing,
    held: bool,
    is_covered: bool,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let editor = editor.clone();
        let start = range.start;
        // Nor one that the sheet covers part of: the open row would show the rest.
        if !below
            && !is_covered
            && let Some(drawing) = open_row::draw(&editor, &range, indent_columns, block_cx)
        {
            return drawing;
        }
        let room = TextRoom::of(&editor, indent_columns, block_cx);
        let text_width = room.width.max(block_cx.em_width);
        let horizontal_padding = block_cx.em_width;
        let available_width = text_width - horizontal_padding * 2.0;
        let cx = &mut *block_cx.app;
        #[cfg(test)]
        if let Some(editor) = editor.upgrade()
            && let Some(addon) = editor.read(cx).addon::<LivePreviewAddon>()
        {
            addon
                .math_blocks_rendered
                .set(addon.math_blocks_rendered.get() + 1);
        }
        let look = Look::of_weak(&editor, cx);
        let (placed, scale) = if below {
            (None, 1.)
        } else {
            reading::book::placed(&editor, &start, block_cx.line_height, cx)
        };
        let font_size = look.text_size(cx) * scale;
        let available_width = if placed.is_some() {
            text_width
        } else {
            available_width
        };
        let text_color = cx.theme().colors().editor_foreground;
        let key = MathKey {
            source: source.clone(),
            style: MathStyle::Display,
        };

        let is_read = reading::is_read(&editor, cx);
        let mut drawn = None;
        let mut numbers_at_edge = None;
        let content = match cx
            .try_global::<MathCache>()
            .and_then(|cache| cache.entries.get(&key))
        {
            Some(MathEntry::Ready {
                ink,
                width_em,
                height_em,
                number_mismatch,
                unknown,
                numbers,
                ..
            }) if !held => {
                let drawing = FormulaDrawing {
                    ink: ink.clone(),
                    width_em: *width_em,
                    height_em: *height_em,
                    numbers: *numbers,
                };
                let formula = DrawnFormula::new(key.clone(), *width_em, *height_em);
                let available = equation_numbers::room_for_formula(
                    *width_em * scale,
                    *numbers,
                    text_width,
                    available_width,
                );
                let size = drawing.size(font_size, look, available, cx);
                let stand = equation_numbers::Stand {
                    left: placed.map(|placed| placed.left),
                    scale,
                };
                let (element, numbers) =
                    drawing.in_column(size, text_width, stand, text_color, formula.selector(), cx);
                let formula = formula.with_numbers(numbers.as_ref());
                numbers_at_edge = numbers;
                // Typing lifts the sheet, and then all of it was drawn last.
                if !is_covered {
                    *last_drawing.lock() = Some(drawing);
                }
                drawn = Some(formula.clone());
                div()
                    .debug_selector(|| "mdlp-math".into())
                    .relative()
                    .flex_none()
                    .on_children_prepainted(formula.follow())
                    .child(element)
                    // Below its own source the formula is still being written.
                    .children(number_check::unknown_word(
                        block_cx.block_id,
                        unknown.as_ref().filter(|_| !below && !is_read),
                        size.height,
                    ))
                    .children(number_check::mismatch_line(
                        block_cx.block_id,
                        number_mismatch.as_ref().filter(|_| !below && !is_read),
                        size.height,
                        cx,
                    ))
                    .into_any_element()
            }
            entry if below => still_page::unfinished_formula(
                last_drawing.lock().as_ref(),
                entry,
                font_size,
                text_width,
                available_width,
                cx,
            ),
            entry => div()
                .max_w_full()
                .child(math_source_fallback(
                    block_cx.block_id,
                    source.clone(),
                    entry,
                    font_size,
                    look,
                    cx,
                ))
                .into_any_element(),
        };
        let content = page::placed_ink(&editor, content, block_cx.block_id, cx);
        let content = reading::marked(content, &editor, &range, cx);
        // What reads the place of a formula takes its picture for all of it.
        let content = match numbers_at_edge {
            Some(numbers) => numbers.around(content),
            None => content,
        };
        let cx = &*cx;
        if let Some((top, height)) = placed.and_then(|placed| placed.beside) {
            // Beside the text above, so it has the presses that are on it, and no others.
            let left = room.left + placed.map_or(gpui::px(0.), |placed| placed.left);
            return div()
                .relative()
                .w(room.left + text_width)
                .h(height)
                .child(
                    div()
                        .absolute()
                        .left(left)
                        .top(top)
                        .on_mouse_down(MouseButton::Left, {
                            let editor = editor.clone();
                            move |event, _, cx| {
                                editor
                                    .update(cx, |editor, _| editor.aim_press(event.position, start))
                                    .ok();
                            }
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            reveal_source_on_mouse_down(editor, start),
                        )
                        .child(content),
                )
                .into_any_element();
        }
        div()
            .w(room.left + text_width)
            .pl(room.left + horizontal_padding)
            .pr(horizontal_padding)
            .map(|this| match look {
                Look::Writing => this.py(block_cx.line_height * 0.25),
                Look::Reading => {
                    let (above, below) = Measures::new(cx).beside_formula();
                    this.pt(above).pb(below)
                }
            })
            .flex()
            .map(|this| match placed {
                Some(placed) => this.pl(room.left + placed.left).pr_0(),
                None => this.justify_center(),
            })
            .items_center()
            .when_some(drawn.clone(), |this, formula| {
                let editor = editor.clone();
                let range = range.clone();
                this.on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    formula.aim(&editor, &range, event, window, cx)
                })
            })
            .when(!below, |this| {
                // In the middle of its rows. Below its own source it would move as it is written.
                this.h_full()
                    .cursor(reading::widget_cursor(&editor, cx))
                    .on_mouse_down(MouseButton::Left, {
                        let range = range.clone();
                        let source = source.clone();
                        let reveal_source = reveal_source_on_mouse_down(editor.clone(), start);
                        move |event, window, cx| {
                            let picture = drawn.as_ref().and_then(DrawnFormula::bounds);
                            let has_opened = picture.is_some_and(|picture| {
                                open_row::press_whole(
                                    &editor, &range, &source, picture, event, window, cx,
                                )
                            });
                            if !has_opened {
                                reveal_source(event, window, cx);
                            }
                        }
                    })
            })
            .child(content)
            .into_any_element()
    })
}

/// Shrinks a display formula, keeping its aspect ratio, to the width it is
/// centered in. A formula that is wider than the text area cannot be centered
/// in it: flex centering overflows both sides equally, so the left half lands
/// on the gutter and the right half past the viewport, where nothing can
/// scroll to it. A formula that fits is returned unchanged.
fn fit_display_math(
    size: gpui::Size<gpui::Pixels>,
    available: gpui::Pixels,
) -> gpui::Size<gpui::Pixels> {
    if size.width <= available || size.width <= gpui::Pixels::ZERO {
        return size;
    }
    let scale = f32::from(available.max(gpui::Pixels::ZERO)) / f32::from(size.width);
    gpui::size(size.width * scale, size.height * scale)
}

/// Parses frontmatter (YAML `---` or TOML `+++`) into Properties-card rows.
/// Deliberately shallow: top-level `key: value` lines, inline `[a, b]`
/// arrays, and block lists. Nested mappings and multi-line scalars stay
/// unparsed and are edited through the card's `</>` source view.
fn parse_frontmatter_properties(source: &str) -> Vec<FrontmatterProperty> {
    let mut lines = Vec::new();
    let mut offset = 0;
    for line in source.split('\n') {
        lines.push((offset, line));
        offset += line.len() + 1;
    }

    let mut properties = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let (line_start, line) = lines[index];
        index += 1;
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed == "---"
            || trimmed == "+++"
            || trimmed.starts_with('#')
            || line.starts_with(char::is_whitespace)
        {
            continue;
        }
        let Some(separator) = line.find(':').or_else(|| line.find('=')) else {
            continue;
        };
        let key = line[..separator].trim();
        if key.is_empty() {
            continue;
        }
        let value_start = separator + 1;
        let raw_value = line[value_start..].trim();
        let value_span = line_start + value_start..line_start + line.len();
        let value = if raw_value.is_empty() {
            let mut items = Vec::new();
            let mut entries = Vec::new();
            let mut child_indent = None;
            while let Some((_, next)) = lines.get(index).copied() {
                let next_trimmed = next.trim();
                let continues = !next_trimmed.is_empty()
                    && (next.starts_with(char::is_whitespace) || next_trimmed.starts_with("- "));
                if !continues {
                    break;
                }
                index += 1;
                if let Some(item) = next_trimmed.strip_prefix('-') {
                    let item = unquote(item.trim());
                    if !item.is_empty() {
                        items.push(item.to_string());
                    }
                    continue;
                }
                if next_trimmed.starts_with('#') {
                    continue;
                }
                let indent = next.len() - next.trim_start().len();
                if *child_indent.get_or_insert(indent) != indent {
                    continue;
                }
                let Some((child_key, child_value)) = next_trimmed.split_once(':') else {
                    continue;
                };
                let child_value = unquote(child_value.trim());
                let child_value = if child_value.is_empty() {
                    "…"
                } else {
                    child_value
                };
                entries.push(format!("{}: {child_value}", child_key.trim()));
            }
            if !items.is_empty() {
                FrontmatterValue::List(items)
            } else if !entries.is_empty() {
                FrontmatterValue::Mapping(entries)
            } else {
                FrontmatterValue::Scalar(String::new())
            }
        } else if let Some(inner) = raw_value
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            FrontmatterValue::List(
                inner
                    .split(',')
                    .map(|item| unquote(item.trim()).to_string())
                    .filter(|item| !item.is_empty())
                    .collect(),
            )
        } else {
            FrontmatterValue::Scalar(unquote(raw_value).to_string())
        };
        properties.push(FrontmatterProperty {
            key: key.to_string(),
            value_span,
            value,
        });
    }
    properties
}

/// Shortens ISO 8601 timestamps for the Properties card. Tools that write
/// frontmatter from JavaScript store a plain date as `new Date(..)
/// .toISOString()`, i.e. midnight UTC, so that case shows as the date alone
/// rather than shifting to the previous day in western timezones. The source
/// text is untouched; editing the value still shows it verbatim.
fn display_scalar_property(text: &str) -> String {
    use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, Utc};

    if let Ok(timestamp) = DateTime::parse_from_rfc3339(text) {
        let utc = timestamp.with_timezone(&Utc);
        if utc.time() == NaiveTime::MIN {
            return utc.format("%Y-%m-%d").to_string();
        }
        return timestamp
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M")
            .to_string();
    }
    if let Ok(timestamp) = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f") {
        return if timestamp.time() == NaiveTime::MIN {
            timestamp.format("%Y-%m-%d").to_string()
        } else {
            timestamp.format("%Y-%m-%d %H:%M").to_string()
        };
    }
    text.to_string()
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

/// Re-resolves a scalar property's value span from live text (spans captured
/// at render time go stale whenever an edit lands before the widget
/// refreshes). Returns the absolute byte range starting right after the
/// separator, and its current text.
fn resolve_property_value_span(
    snapshot: &MultiBufferSnapshot,
    frontmatter_range: &Range<Anchor>,
    key: &str,
) -> Option<(Range<usize>, String)> {
    let start = frontmatter_range.start.to_offset(snapshot).0;
    let end = frontmatter_range.end.to_offset(snapshot).0;
    if start > end || end > snapshot.len().0 {
        return None;
    }
    let source: String = snapshot
        .text_for_range(MultiBufferOffset(start)..MultiBufferOffset(end))
        .collect();
    let property = parse_frontmatter_properties(&source)
        .into_iter()
        .find(|property| property.key == key)?;
    if !matches!(property.value, FrontmatterValue::Scalar(_)) {
        return None;
    }
    let text = source.get(property.value_span.clone())?.to_string();
    let span = start + property.value_span.start..start + property.value_span.end;
    Some((span, text))
}

/// Do not offer a field whose letters could not be written into the note.
fn is_locked(editor: &WeakEntity<Editor>, cx: &App) -> bool {
    editor
        .upgrade()
        .is_none_or(|editor| !field_source::can_write(editor.read(cx), cx))
}

/// Rewrites `key`'s value in place; used by the bool checkbox toggle.
fn set_property_value(
    editor: &WeakEntity<Editor>,
    frontmatter_range: &Range<Anchor>,
    key: &str,
    new_value: &str,
    cx: &mut App,
) {
    if is_locked(editor, cx) {
        return;
    }
    editor
        .update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let Some((span, _)) = resolve_property_value_span(&snapshot, frontmatter_range, key)
            else {
                return;
            };
            leave_formula_cursor(editor, cx);
            cell_steps::edit(editor, cx, |multibuffer, cx| {
                multibuffer.edit(
                    [(
                        MultiBufferOffset(span.start)..MultiBufferOffset(span.end),
                        format!(" {new_value}"),
                    )],
                    None,
                    cx,
                );
            });
        })
        .log_err();
}

/// Starts editing `key`'s value in place: mounts a focused single-line editor
/// in the property's row, committing on enter/tab/blur and cancelling on
/// escape.
fn start_property_edit(
    weak_editor: WeakEntity<Editor>,
    frontmatter_range: Range<Anchor>,
    key: String,
    window: &mut Window,
    cx: &mut App,
) {
    if is_locked(&weak_editor, cx) {
        return;
    }
    let Some(main_editor) = weak_editor.upgrade() else {
        return;
    };
    main_editor.update(cx, |editor, cx| {
        commit_active_property(editor, cx);
    });

    let snapshot = main_editor.read(cx).buffer().read(cx).snapshot(cx);
    let Some((_, raw_value)) = resolve_property_value_span(&snapshot, &frontmatter_range, &key)
    else {
        return;
    };

    let property_editor = cx.new(|cx| {
        let mut editor = Editor::single_line(window, cx);
        fill_field(&mut editor, raw_value.trim(), window, cx);
        editor
    });
    install_property_editor(
        weak_editor,
        main_editor,
        frontmatter_range,
        PropertyEditTarget::Value { key },
        property_editor,
        window,
        cx,
    );
}

/// Starts the Obsidian-style "Add property" flow: an inline key editor whose
/// commit inserts a `<key>: ` line, chaining into editing its value.
fn start_add_property(
    weak_editor: WeakEntity<Editor>,
    frontmatter_range: Range<Anchor>,
    window: &mut Window,
    cx: &mut App,
) {
    if is_locked(&weak_editor, cx) {
        return;
    }
    let Some(main_editor) = weak_editor.upgrade() else {
        return;
    };
    main_editor.update(cx, |editor, cx| {
        commit_active_property(editor, cx);
    });

    let property_editor = cx.new(|cx| {
        let mut editor = Editor::single_line(window, cx);
        editor.set_placeholder_text("Property name", window, cx);
        editor
    });
    install_property_editor(
        weak_editor,
        main_editor,
        frontmatter_range,
        PropertyEditTarget::NewKey,
        property_editor,
        window,
        cx,
    );
}

fn install_property_editor(
    weak_editor: WeakEntity<Editor>,
    main_editor: Entity<Editor>,
    frontmatter_range: Range<Anchor>,
    target: PropertyEditTarget,
    property_editor: Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
) {
    let mut subscriptions = Vec::new();
    main_editor.update(cx, |editor, cx| {
        // A property has its own cursor. The old one can be hidden behind the
        // card until a click or a motion in the note brings it back.
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.cursor_left_behind = true;
        }
        // As for a cell in `start_cell_edit`.
        let focus_handle = editor.focus_handle(cx);
        subscriptions.push(cx.on_focus(&focus_handle, window, |editor, _, cx| {
            commit_active_property(editor, cx);
        }));
        subscriptions.push(cx.subscribe_in(
            &property_editor,
            window,
            |editor, blurred, event: &EditorEvent, window, cx| {
                // Only commit if this editor is still the active property:
                // when Enter chains the key editor into the value editor, the
                // old editor's blur must not commit (and clear) the new one.
                if !editor
                    .addon::<LivePreviewAddon>()
                    .and_then(|addon| addon.active_property.as_ref())
                    .is_some_and(|active| active.editor == *blurred)
                {
                    return;
                }
                match event {
                    EditorEvent::BufferEdited => write_active_value(editor, cx),
                    EditorEvent::Blurred if window.is_window_active() => {
                        commit_active_property(editor, cx);
                    }
                    _ => {}
                }
            },
        ));
    });

    property_editor.update(cx, |editor, _| {
        let weak = weak_editor.clone();
        let chain_range = frontmatter_range.clone();
        subscriptions.push(editor.register_action::<editor::actions::Newline>(
            move |_, window, cx| {
                let created_key = weak
                    .update(cx, |editor, cx| commit_active_property(editor, cx))
                    .ok()
                    .flatten();
                match created_key {
                    // Enter in the key editor chains straight into editing
                    // the new property's value, like Obsidian.
                    Some(key) => {
                        start_property_edit(weak.clone(), chain_range.clone(), key, window, cx)
                    }
                    None => {
                        weak.update(cx, |editor, cx| refocus_main_editor(editor, window, cx))
                            .log_err();
                    }
                }
            },
        ));
        let weak = weak_editor.clone();
        let leave = move |window: &mut Window, cx: &mut App| {
            weak.update(cx, |editor, cx| {
                commit_active_property(editor, cx);
                refocus_main_editor(editor, window, cx);
            })
            .log_err();
        };
        let leave_back = leave.clone();
        subscriptions.extend([
            editor.register_action(move |_: &editor::actions::Tab, window, cx| leave(window, cx)),
            editor.register_action(move |_: &editor::actions::Backtab, window, cx| {
                leave_back(window, cx)
            }),
            // A field of one line hands these on, and they would change the note at a cursor that
            // nobody sees.
            editor.register_action(|_: &editor::actions::Indent, _, _| {}),
            editor.register_action(|_: &editor::actions::Outdent, _, _| {}),
            editor.register_action(|_: &editor::actions::AutoIndent, _, _| {}),
            editor.register_action(|_: &editor::actions::MoveLineUp, _, _| {}),
            editor.register_action(|_: &editor::actions::MoveLineDown, _, _| {}),
        ]);
        let weak = weak_editor.clone();
        subscriptions.push(editor.register_action::<editor::actions::Cancel>(
            move |_, window, cx| {
                weak.update(cx, |editor, cx| {
                    if let Some(mut active) = editor
                        .addon_mut::<LivePreviewAddon>()
                        .and_then(|addon| addon.active_property.take())
                        && field_source::can_write(editor, cx)
                    {
                        active.source.restore(editor.buffer(), cx);
                    }
                    refocus_main_editor(editor, window, cx);
                    cx.notify();
                })
                .log_err();
            },
        ));
    });

    let focus_handle = property_editor.read(cx).focus_handle(cx);
    window.focus(&focus_handle, cx);

    main_editor.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            let span = match &target {
                PropertyEditTarget::Value { key } => {
                    let Some((span, _)) =
                        resolve_property_value_span(&snapshot, &frontmatter_range, key)
                    else {
                        return;
                    };
                    MultiBufferOffset(span.start)..MultiBufferOffset(span.end)
                }
                PropertyEditTarget::NewKey => {
                    let row = frontmatter_range.end.to_point(&snapshot).row;
                    let at = Point::new(row, 0).to_offset(&snapshot);
                    at..at
                }
            };
            addon.active_property = Some(ActivePropertyEdit {
                frontmatter_range,
                target,
                source: field_source::FieldSource::new(&snapshot, span),
                editor: property_editor,
                _subscriptions: subscriptions,
            });
        }
        cx.notify();
    });
}

/// Writes the active property editor's text back into the frontmatter.
/// Returns the key of a property line the commit just created, so Enter in
/// the "Add property" key editor can chain into editing its value.
fn commit_active_property(editor: &mut Editor, cx: &mut Context<Editor>) -> Option<String> {
    write_active_value(editor, cx);
    let active = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.active_property.take())?;
    cx.notify();
    if active.target != PropertyEditTarget::NewKey || !field_source::can_write(editor, cx) {
        return None;
    }
    active
        .source
        .place(&editor.buffer().read(cx).snapshot(cx))?;
    field_source::new_key(&active.source.text).map(str::to_owned)
}

fn write_active_value(editor: &mut Editor, cx: &mut Context<Editor>) {
    if !field_source::can_write(editor, cx) {
        return;
    }
    let buffer = editor.buffer().clone();
    let Some(active) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.active_property.as_mut())
    else {
        return;
    };
    let snapshot = buffer.read(cx).snapshot(cx);
    let Some(span) = active.source.place(&snapshot) else {
        return;
    };
    let field = active.editor.read(cx).text(cx).replace('\n', " ");
    let text = field.trim();
    let replacement = match &active.target {
        PropertyEditTarget::Value { key } => {
            if text == active.source.text.trim() {
                return;
            }
            // The value may now be a list. Check the key independently of its type.
            if !field_source::has_key(&snapshot, span.start, key) {
                return;
            }
            if text == active.source.original.trim() {
                active.source.restore(&buffer, cx);
                return;
            }
            if text.is_empty() {
                String::new()
            } else {
                format!(" {text}")
            }
        }
        PropertyEditTarget::NewKey => {
            let key = text.trim_end_matches(':').trim();
            let row = active.frontmatter_range.end.to_point(&snapshot).row;
            if span.end != Point::new(row, 0).to_offset(&snapshot) {
                return;
            }
            let before: String = snapshot
                .text_for_range(active.frontmatter_range.start.to_offset(&snapshot)..span.start)
                .collect();
            if key.is_empty()
                || key.contains(':')
                || parse_frontmatter_properties(&before)
                    .iter()
                    .any(|property| property.key == key)
            {
                String::new()
            } else {
                let suffix = active
                    .source
                    .original
                    .split_once(':')
                    .map_or(" \n", |(_, suffix)| suffix);
                format!("{key}:{suffix}")
            }
        }
    };
    let step = active.source.write(&buffer, span, replacement, cx);
    cell_steps::remember(editor, step, cx);
    cx.notify();
}

fn render_frontmatter_block(
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    source: String,
) -> RenderBlock {
    let properties = Arc::new(parse_frontmatter_properties(&source));

    Arc::new(move |block_cx| {
        let colors = block_cx.app.theme().colors().clone();
        let room = TextRoom::of(&editor, 0, block_cx);
        let is_read = reading::is_read(&editor, block_cx.app);

        // The single-line editor mounted in the row being edited, if any.
        let active = editor.upgrade().and_then(|entity| {
            let editor_ref = entity.read(block_cx.app);
            let snapshot = editor_ref
                .buffer()
                .read(block_cx.app)
                .snapshot(block_cx.app);
            editor_ref
                .addon::<LivePreviewAddon>()
                .and_then(|addon| addon.active_property.as_ref())
                .filter(|active| {
                    active.frontmatter_range.start.to_offset(&snapshot)
                        == range.start.to_offset(&snapshot)
                })
                .map(|active| {
                    (
                        active.target.clone(),
                        active.editor.clone(),
                        active.source.text.clone(),
                    )
                })
        });

        let reveal_source = {
            let weak = editor.clone();
            let reveal_range = range.clone();
            move |window: &mut Window, cx: &mut App| {
                if reading::is_read(&weak, cx) {
                    return;
                }
                weak.update(cx, |editor, cx| {
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.source_revealed = Some(reveal_range.clone());
                    }
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let offset = reveal_range.start.to_offset(&snapshot);
                    editor.change_selections(Default::default(), window, cx, |selections| {
                        selections.select_ranges([offset..offset]);
                    });
                })
                .log_err();
            }
        };

        // Reveal the frontmatter's raw source, mirroring the table widget's
        // `</>` button in its right-hand rail.
        let source_button = div()
            .id("mdlp-frontmatter-source")
            .h(gpui::px(22.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(colors.text_muted)
            .opacity(0.)
            .group_hover("mdlp-frontmatter", |this| this.opacity(0.7))
            .hover(|this| this.opacity(1.))
            .child(
                Icon::new(IconName::Code)
                    .size(IconSize::XSmall)
                    .color(Color::Muted),
            )
            .tooltip(ui::Tooltip::text("Edit frontmatter source"))
            .on_mouse_down(MouseButton::Left, {
                let reveal_source = reveal_source.clone();
                move |_, window, cx| {
                    cx.stop_propagation();
                    reveal_source(window, cx);
                }
            });

        // Styled after Zed's own markdown preview, which renders frontmatter
        // as a bordered two-column table with a muted key column.
        let mut table = v_flex();

        for (index, property) in properties.iter().enumerate() {
            let key = property.key.clone();
            // The new line is already in the file. Show its name only once, in the field.
            if let Some((PropertyEditTarget::NewKey, _, written)) = &active
                && field_source::new_key(written) == Some(key.as_str())
            {
                continue;
            }
            let active_value_editor = match &active {
                Some((PropertyEditTarget::Value { key: active_key }, active_editor, _))
                    if *active_key == key =>
                {
                    Some(active_editor.clone())
                }
                _ => None,
            };

            let value_element: AnyElement = if let Some(active_editor) = active_value_editor {
                div().w_full().child(active_editor).into_any_element()
            } else {
                match &property.value {
                    FrontmatterValue::List(items) | FrontmatterValue::Mapping(items) => h_flex()
                        .id(("mdlp-property-list", index))
                        .flex_wrap()
                        .gap_1()
                        .cursor_pointer()
                        .children(items.iter().map(|item| {
                            div()
                                .px_1p5()
                                .rounded_md()
                                .bg(colors.element_background)
                                .child(SharedString::from(item.clone()))
                        }))
                        .tooltip(ui::Tooltip::text(
                            if matches!(property.value, FrontmatterValue::List(_)) {
                                "Edit list in source"
                            } else {
                                "Edit in source"
                            },
                        ))
                        .on_mouse_down(MouseButton::Left, {
                            let reveal_source = reveal_source.clone();
                            move |_, window, cx| {
                                cx.stop_propagation();
                                reveal_source(window, cx);
                            }
                        })
                        .into_any_element(),
                    FrontmatterValue::Scalar(text) if text == "true" || text == "false" => {
                        let checked = text == "true";
                        let weak = editor.clone();
                        let toggle_range = range.clone();
                        Checkbox::new(
                            ("mdlp-property-bool", index),
                            if checked {
                                ToggleState::Selected
                            } else {
                                ToggleState::Unselected
                            },
                        )
                        .on_click(move |_, _, cx| {
                            set_property_value(
                                &weak,
                                &toggle_range,
                                &key,
                                if checked { "false" } else { "true" },
                                cx,
                            );
                        })
                        .into_any_element()
                    }
                    FrontmatterValue::Scalar(text) => {
                        let weak = editor.clone();
                        let edit_range = range.clone();
                        div()
                            .id(("mdlp-property-value", index))
                            .w_full()
                            .px_1()
                            .rounded_sm()
                            .cursor_text()
                            .hover(|this| this.bg(colors.element_hover))
                            .map(|this| {
                                if text.is_empty() {
                                    this.text_color(colors.text_muted).child("Empty")
                                } else {
                                    this.child(SharedString::from(display_scalar_property(text)))
                                }
                            })
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                start_property_edit(
                                    weak.clone(),
                                    edit_range.clone(),
                                    key.clone(),
                                    window,
                                    cx,
                                );
                            })
                            .into_any_element()
                    }
                }
            };

            table = table.child(
                h_flex()
                    .relative()
                    .items_stretch()
                    .children(page::table_row_place(
                        &editor,
                        index,
                        block_cx.block_id,
                        block_cx.app,
                    ))
                    .child(
                        div()
                            .w(rems(9.))
                            .px_2()
                            .py_1()
                            .border_l_1()
                            .border_r_1()
                            .border_b_1()
                            .when(index == 0, |this| this.border_t_1())
                            .border_color(colors.border_variant)
                            .bg(colors.elevated_surface_background)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(property.key.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .border_r_1()
                            .border_b_1()
                            .when(index == 0, |this| this.border_t_1())
                            .border_color(colors.border_variant)
                            .flex()
                            .items_center()
                            .debug_selector(move || format!("mdlp-property-field-{index}"))
                            .child(value_element),
                    ),
            );
        }

        let add_property: AnyElement =
            if let Some((PropertyEditTarget::NewKey, active_editor, _)) = &active {
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Icon::new(IconName::Plus)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(div().w_full().child(active_editor.clone()))
                    .into_any_element()
            } else {
                let weak = editor.clone();
                let add_range = range.clone();
                h_flex()
                    .id("mdlp-add-property")
                    .debug_selector(|| "mdlp-add-property".into())
                    .gap_1p5()
                    .items_center()
                    .cursor_pointer()
                    .text_color(colors.text_muted)
                    .opacity(0.6)
                    .hover(|this| this.opacity(1.))
                    .child(
                        Icon::new(IconName::Plus)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child("Add property")
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        start_add_property(weak.clone(), add_range.clone(), window, cx);
                    })
                    .into_any_element()
            };
        div()
            .pl(room.left)
            .w(room.right())
            .pb(gpui::px(4.))
            .group("mdlp-frontmatter")
            .when(is_read, |this| {
                this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .child(
                v_flex()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Zed's markdown preview leaves generous air above the
                    // frontmatter table; without it the card hugs the tab
                    // bar. The padding lives on this opaquely-painted wrapper
                    // rather than the block's outer div: the editor still
                    // paints the replaced first line's cursor at the block's
                    // origin, and the background is what keeps that bar from
                    // showing through the breathing room.
                    .when(!is_read, |this| {
                        this.pt(gpui::px(14.)).bg(colors.editor_background)
                    })
                    .gap_1()
                    .text_size(rems(0.85))
                    .child(
                        h_flex()
                            .relative()
                            .items_start()
                            .child(table.flex_grow(1.))
                            // In the margin, so that the table ends where the
                            // text does.
                            .when(!is_read, |this| {
                                this.child(
                                    v_flex()
                                        .absolute()
                                        .top_0()
                                        .left_full()
                                        .w(gpui::px(22.))
                                        .child(source_button),
                                )
                            }),
                    )
                    .when(!is_locked(&editor, block_cx.app), |this| {
                        this.child(add_property)
                    }),
            )
            .into_any_element()
    })
}

const QUARTO_EXTENSION: &str = "qmd";

/// Extensions of the files that are notes: what wikilinks resolve to and
/// the note graph draws. Quarto documents are Markdown with extras.
pub fn is_note_extension(extension: &str) -> bool {
    extension == "md" || extension == QUARTO_EXTENSION
}

/// Quarto's cross-reference kinds (`@fig-plot`, `@tbl-results`, …), whose
/// keys share the citation syntax: <https://quarto.org/docs/authoring/cross-references.html>.
fn is_quarto_cross_reference(key: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "fig", "tbl", "lst", "sec", "eq", "tip", "nte", "wrn", "imp", "cau", "thm", "lem", "cor",
        "prp", "cnj", "def", "exm", "exr", "sol", "rem", "alg",
    ];
    // Quarto capitalizes the label for a reference that opens a sentence:
    // `@Fig-plot` renders as "Figure 1".
    key.split_once('-').is_some_and(|(prefix, rest)| {
        !rest.is_empty() && PREFIXES.contains(&prefix.to_ascii_lowercase().as_str())
    })
}

/// Extensions live preview treats as images. Shared by the `![[embed]]`
/// scanner and the on-disk change watcher so the two agree on what counts.
fn is_image_extension(extension: &str) -> bool {
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp"
    )
}

fn is_svg_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
}

fn resolve_image_source(
    destination: &str,
    base_directory: Option<&std::path::Path>,
    image_cache: &Entity<RetainAllImageCache>,
    drawing_cache: &Entity<suzuri_ink::DrawingCache>,
) -> Option<ImageSource> {
    if destination.starts_with("data:") {
        return None;
    }
    if destination.starts_with("http://") || destination.starts_with("https://") {
        return Some(ImageSource::Resource(Resource::Uri(SharedUri::from(
            destination.to_string(),
        ))));
    }
    let path = local_image_path(destination, base_directory)?;
    Some(cached_image_source(&path, image_cache, drawing_cache))
}

fn cached_image_source(
    path: &Path,
    image_cache: &Entity<RetainAllImageCache>,
    drawing_cache: &Entity<suzuri_ink::DrawingCache>,
) -> ImageSource {
    if is_svg_path(path) {
        let file: Arc<Path> = Arc::from(path);
        let drawing_cache = drawing_cache.clone();
        return ImageSource::Custom(Arc::new(move |window, cx| {
            let page = lamp_pictures::page_colors(cx);
            drawing_cache.update(cx, |drawing_cache, cx| {
                drawing_cache.load(&file, page, window, cx)
            })
        }));
    }
    // Deliberately not `ImageSource::Resource`: that reads through gpui's
    // app-level asset cache, which has no eviction, so a file rewritten in
    // place would keep serving its first-decoded bitmap. Routing every local
    // image through the editor's own cache is what makes the eviction in
    // `register_editor` possible.
    let resource = Resource::Path(Arc::from(path));
    let image_cache = image_cache.clone();
    ImageSource::Custom(Arc::new(move |window, cx| {
        image_cache.update(cx, |image_cache, cx| {
            image_cache.load(&resource, window, cx)
        })
    }))
}

/// The image source for a local picture belonging to `editor`: local SVGs go
/// through the editor's [`suzuri_ink::DrawingCache`], and all other pictures
/// through its [`RetainAllImageCache`].
pub fn picture_source(editor: &Entity<Editor>, file: &Path, cx: &App) -> ImageSource {
    let path = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    if let Some(addon) = editor.read(cx).addon::<LivePreviewAddon>() {
        cached_image_source(&path, &addon.image_cache, &addon.drawing_cache)
    } else {
        ImageSource::Resource(Resource::Path(Arc::from(path)))
    }
}

/// An image's destination as written, or the one its label is defined with.
fn image_destination<'a>(destination: Option<&'a str>, source: &str) -> Option<Cow<'a, str>> {
    match destination {
        Some(destination) => Some(Cow::Borrowed(destination)),
        None => note_files::reference_image_destination(source).map(Cow::Owned),
    }
}

/// The on-disk file an image link points at, or `None` for remote and
/// data-URI images and for links whose file does not exist.
fn local_image_path(destination: &str, base_directory: Option<&Path>) -> Option<PathBuf> {
    if destination.starts_with("data:")
        || destination.starts_with("http://")
        || destination.starts_with("https://")
    {
        return None;
    }
    // Markdown links percent-encode spaces; the filesystem stores them raw.
    let decoded = urlencoding::decode(destination)
        .map(|decoded| decoded.into_owned())
        .unwrap_or_else(|_| destination.to_string());
    let path = Path::new(&decoded);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_directory?.join(path)
    };
    // Canonicalizing proves the file exists *and* collapses `..` and symlinks,
    // so a note that spells its image `../images/x.png` keys the cache by the
    // same path the worktree reports when that file changes. Without it the two
    // spellings hash differently and the eviction in `register_editor` silently
    // matches nothing — which is the common case, since a shared `images/`
    // folder beside the notes is an ordinary vault layout.
    std::fs::canonicalize(&path).ok()
}

/// The right-click menu for an image widget. What it copies is the image's
/// line of the note, which shows the same image where it is pasted.
fn image_context_menu(
    editor: WeakEntity<Editor>,
    focus_handle: gpui::FocusHandle,
    ways_on: note_menu::WaysOn,
    range: Range<Anchor>,
    image_path: Option<PathBuf>,
    project: Option<Entity<Project>>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ContextMenu> {
    ContextMenu::build(window, cx, |menu, _, _| {
        let reveal_path = image_path.clone();
        let menu = menu.context(focus_handle);
        let menu = menu
            .entry("Copy", None, move |_, cx| {
                let source = editor.read_with(cx, |editor, cx| {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    snapshot.text_for_range(range.clone()).collect::<String>()
                });
                if let Some(source) = source.log_err() {
                    cx.write_to_clipboard(ClipboardItem::new_string(source));
                }
            })
            .item(
                ContextMenuEntry::new("Show in Folder")
                    .disabled(image_path.is_none())
                    .handler(move |_, cx| {
                        let Some(path) = reveal_path.as_deref() else {
                            return;
                        };
                        match project.as_ref() {
                            Some(project) => {
                                project.update(cx, |project, cx| project.reveal_path(path, cx))
                            }
                            None => cx.reveal_path(path),
                        }
                    }),
            );
        ways_on.lines(menu)
    })
}

fn block_quote_border_color(cx: &App) -> Hsla {
    let colors = cx.theme().colors();
    match MarkdownLivePreviewSettings::get_global(cx).block_quote_border_color {
        settings::MarkdownQuoteBorderColor::Accent => colors.text_accent,
        settings::MarkdownQuoteBorderColor::Text => colors.editor_foreground,
        settings::MarkdownQuoteBorderColor::MutedText => colors.text_muted,
        settings::MarkdownQuoteBorderColor::LineNumber => colors.editor_line_number,
    }
}

fn block_markdown_style(look: Look, window: &Window, cx: &App) -> MarkdownStyle {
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

// --- Marker extraction ---

fn extract_markers(editor: &Editor, cx: &App) -> Option<MarkerSet> {
    let multibuffer = editor.buffer().read(cx);
    let buffer = multibuffer.as_singleton()?;
    // Extraction reads tree-sitter's byte offsets, which are buffer-relative,
    // and anchors them as multibuffer offsets. An expanded diff hunk splices
    // the deleted rows into the multibuffer's coordinate space, so the two
    // stop agreeing and every decoration below the hunk lands shifted by the
    // deleted text's length — replacing the wrong rows and concealing the
    // wrong spans, which reads as missing text. Reviewing a diff wants
    // unconcealed source anyway; the preview returns when the hunks collapse
    // (`DiffHunksToggled` drives that recompute, since collapsing edits no
    // buffer text and so reparses nothing).
    if multibuffer.has_expanded_diff_hunks_in_ranges(&[Anchor::Min..Anchor::Max], cx) {
        return None;
    }
    let buffer = buffer.read(cx);
    let language = buffer.language()?;
    if language.name() != LanguageName::new(MARKDOWN) {
        return None;
    }
    let buffer_snapshot = buffer.snapshot();
    let multibuffer_snapshot = editor.buffer().read(cx).snapshot(cx);
    let text = buffer_snapshot.text();

    let mut extraction = Extraction {
        text: &text,
        snapshot: &multibuffer_snapshot,
        prose_regions: Vec::new(),
        code_spans: Vec::new(),
        literal_regions: Vec::new(),
        quotes: Vec::new(),
        comments: Vec::new(),
        hidden: Vec::new(),
        heading_regions: Vec::new(),
        last_table_end_row: None,
        references_heading: None,
        inline: Vec::new(),
        blocks: Vec::new(),
        pictures: Vec::new(),
        strikethrough: Vec::new(),
        italic: Vec::new(),
        bold: Vec::new(),
        false_emphasis: Vec::new(),
        link_text: Vec::new(),
        definitions: Vec::new(),
        definition_ranges: Vec::new(),
        ordered_markers: Vec::new(),
        list_items: Vec::new(),
        indented_code: Vec::new(),
        citations: Vec::new(),
        citation_groups: Vec::new(),
        bare_citations: Vec::new(),
        highlights: Vec::new(),
        tags: Vec::new(),
        code: Vec::new(),
        bracket_math: Vec::new(),
        quarto: is_quarto_editor(editor, cx),
    };

    let mut block_roots = Vec::new();
    let mut inline_roots = Vec::new();
    for layer in buffer_snapshot.syntax_layers() {
        match layer.language.name().as_ref() {
            MARKDOWN => block_roots.push(layer.node()),
            MARKDOWN_INLINE => inline_roots.push(layer.node()),
            _ => {}
        }
    }
    let read_again = empty_rows::read_again(
        &text,
        &block_roots,
        &inline_roots,
        editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.markers.as_ref()?.read_again.as_ref()),
    );
    if let Some(read_again) = &read_again {
        read_again.replace(&mut block_roots, &mut inline_roots);
    }
    let mut retry_dollars = Vec::new();
    let mut delimiters = Vec::new();
    for root in &inline_roots {
        collect_math_delimiters(*root, &text, &mut delimiters, &mut retry_dollars);
    }
    delimiters.sort_by_key(|(range, _)| range.start);
    let (displays, unclosed) = extraction.claim_display_lines(&block_roots, &inline_roots);
    let in_display = |offset| {
        let index = displays.partition_point(|math| math.end <= offset);
        displays
            .get(index)
            .is_some_and(|math| math.contains(&offset))
    };
    delimiters.retain(|(range, _)| !in_display(range.start));
    for root in block_roots {
        extraction.walk_block_layer(root, &delimiters, in_display);
    }
    extraction.recover_tables_below(&displays, unclosed);
    extraction.claim_bracket_math(delimiters);
    extraction.bracket_math.sort_by_key(|range| range.start);
    extraction.retry_dollars(retry_dollars);
    for root in inline_roots {
        extraction.walk_inline_layer(root);
    }

    let starts_in_comment = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
        .is_some_and(|callout| callout.starts_in_comment);
    extraction.scan_comments(starts_in_comment);
    extraction.scan_drawings();
    order_spans(&mut extraction.code_spans);
    // Heading text can carry links, notes and marks too. Keep it separate
    // for paragraph breaks and tags, where a leading # means something else.
    let paragraphs = extraction.prose_regions.len();
    extraction
        .prose_regions
        .extend_from_slice(&extraction.heading_regions);
    extraction.scan_wikilinks();
    extraction.scan_citations();
    extraction.scan_footnotes();
    extraction.scan_highlights();
    extraction.prose_regions.truncate(paragraphs);
    extraction.scan_tags();
    // Pandoc syntax that plain notes never meant: a `:::` or `{#id}` in a
    // `.md` note stays text, as it always has.
    if extraction.quarto {
        extraction.scan_quarto_callouts();
        extraction.scan_quarto_attributes();
    }
    extraction.hide_comments_and_block_ids();
    extraction.hide_signs_without_width();
    extraction.drop_pictures_in_blocks();
    let soft_breaks = extraction.soft_breaks();

    let Extraction {
        inline,
        mut blocks,
        pictures,
        references_heading,
        strikethrough,
        italic,
        bold,
        false_emphasis,
        link_text,
        definitions,
        definition_ranges,
        ordered_markers,
        list_items,
        indented_code,
        citations,
        citation_groups,
        bare_citations,
        highlights,
        tags,
        code,
        hidden,
        ..
    } = extraction;

    // Blocks from different layers can overlap (e.g. an image inside a table
    // row); keep the outermost region and drop any block nested in or
    // overlapping a previous one.
    blocks.sort_by(|a, b| {
        let a_start = a.range.start.to_offset(&multibuffer_snapshot);
        let b_start = b.range.start.to_offset(&multibuffer_snapshot);
        a_start.cmp(&b_start).then_with(|| {
            let a_end = a.range.end.to_offset(&multibuffer_snapshot);
            let b_end = b.range.end.to_offset(&multibuffer_snapshot);
            b_end.cmp(&a_end)
        })
    });
    let mut last_end = 0;
    blocks.retain(|block| {
        let start = block.range.start.to_offset(&multibuffer_snapshot).0;
        let end = block.range.end.to_offset(&multibuffer_snapshot).0;
        if start < last_end {
            false
        } else {
            last_end = end;
            true
        }
    });

    let note_text = match editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.callout.as_ref())
    {
        Some(parent) => parent.note_text.clone(),
        None if sections::embeds_own_section(&text) => SharedString::from(text.clone()),
        None => SharedString::default(),
    };
    let own_sections = OwnSection::find_all(
        &note_text,
        blocks.iter().filter_map(|block| match &block.kind {
            BlockRenderKind::Embed {
                target,
                section: Some(section),
            } if target.is_empty() => Some(section.as_str()),
            _ => None,
        }),
    );

    Some(MarkerSet {
        read_again,
        inline,
        blocks,
        pictures,
        references_heading,
        strikethrough,
        italic,
        bold,
        false_emphasis,
        link_text,
        definitions: definitions.join("\n"),
        definition_ranges,
        ordered_markers,
        list_items,
        indented_code,
        citations,
        citation_groups,
        bare_citations,
        highlights,
        tags,
        code,
        soft_breaks,
        note_text,
        own_sections,
        hidden,
    })
}

// A drawing or comment may enclose other spans. Keep both ends in order
// so later scans can find the first possible overlap by halves.
fn order_spans(spans: &mut Vec<Range<usize>>) {
    spans.sort_by_key(|range| range.start);
    spans.dedup_by(|next, previous| {
        if next.start >= previous.end {
            return false;
        }
        previous.end = previous.end.max(next.end);
        true
    });
}

struct Extraction<'a> {
    text: &'a str,
    snapshot: &'a MultiBufferSnapshot,
    /// Prose regions (the block grammar's `inline` nodes), and the code spans
    /// and `\(...\)`/`\[...\]` formulas within them, used to scan for
    /// wikilinks and the like only where they can occur.
    prose_regions: Vec<Range<usize>>,
    code_spans: Vec<Range<usize>>,
    /// Code blocks, `$` formulas and properties, where `%%` and `^id` are text.
    literal_regions: Vec<Range<usize>>,
    /// Quotes and callouts, one in another as well.
    quotes: Vec<Range<usize>>,
    /// `%%comments%%`, sorted and disjoint. They are in `code_spans` as well.
    comments: Vec<Range<usize>>,
    /// See [`MarkerSet::hidden`].
    hidden: Vec<Range<Anchor>>,
    /// The text of ATX headings, where formulas pair as in a paragraph.
    heading_regions: Vec<Range<usize>>,
    /// End row of the last table block pushed, for deduplicating table nodes
    /// that fall inside an already-claimed textual table.
    last_table_end_row: Option<u32>,
    inline: Vec<InlineMarker>,
    blocks: Vec<BlockMarker>,
    /// See [`MarkerSet::pictures`].
    pictures: Vec<BlockMarker>,
    references_heading: Option<Range<Anchor>>,
    strikethrough: Vec<Range<Anchor>>,
    italic: Vec<Range<Anchor>>,
    bold: Vec<Range<Anchor>>,
    false_emphasis: Vec<Range<Anchor>>,
    link_text: Vec<Range<Anchor>>,
    definitions: Vec<String>,
    definition_ranges: Vec<Range<Anchor>>,
    ordered_markers: Vec<Range<Anchor>>,
    list_items: Vec<reading::page::ListItem>,
    indented_code: Vec<Range<Anchor>>,
    citations: Vec<Range<Anchor>>,
    citation_groups: Vec<Range<Anchor>>,
    bare_citations: Vec<Range<Anchor>>,
    highlights: Vec<Range<Anchor>>,
    tags: Vec<Range<Anchor>>,
    /// Inline code content (between the backticks), styled like the
    /// preview's pill: plain text color on a faint background.
    code: Vec<Range<Anchor>>,
    /// Claimed `\(...\)` and `\[...\]` constructs, delimiters included,
    /// sorted and disjoint.
    bracket_math: Vec<Range<usize>>,
    /// A Quarto document, whose `@fig-…`-style keys are cross-references
    /// that Quarto resolves, not citations.
    quarto: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BracketMathDelimiter {
    OpenInline,
    CloseInline,
    OpenDisplay,
    CloseDisplay,
}

/// Where a syntax node sits relative to the claimed bracket formulas.
enum BracketMathOverlap {
    Clear,
    Inside,
    Straddles,
}

/// Collects the `\(`, `\)`, `\[`, and `\]` escapes of an inline tree, in no
/// particular order. Working from the tree rather than the text means a
/// formula's `\\[2pt]` line break is the escape `\\` followed by `[`, not an
/// opening `\[`, and code spans and `$` math are skipped for free.
fn collect_math_delimiters(
    root: tree_sitter::Node,
    text: &str,
    delimiters: &mut Vec<(Range<usize>, BracketMathDelimiter)>,
    retry_dollars: &mut Vec<usize>,
) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            // `Foo_\(bar\)` in a destination escapes a URL's parentheses.
            "code_span" | "html_tag" | "uri_autolink" | "email_autolink" | "link_destination"
            | "link_title" => {}
            "latex_block" if holds_other_formulas(&text[node.byte_range()]) => {
                let source = &text[node.byte_range()];
                let lines = source.match_indices('\n').map(|(end, _)| end + 1);
                retry_dollars.extend(
                    std::iter::once(0)
                        .chain(lines)
                        .map(|line| node.start_byte() + line),
                );
            }
            "latex_block" => {
                if let Some(body) = text[node.byte_range()]
                    .strip_prefix('$')
                    .and_then(|s| s.strip_suffix('$'))
                    && !body.starts_with('$')
                    && !body.ends_with('$')
                    && loose_dollars(text, body, node.end_byte())
                {
                    retry_dollars.push(node.end_byte() - 1);
                }
            }
            "backslash_escape" => {
                let delimiter = match text.get(node.byte_range()) {
                    Some(r"\(") => BracketMathDelimiter::OpenInline,
                    Some(r"\)") => BracketMathDelimiter::CloseInline,
                    Some(r"\[") => BracketMathDelimiter::OpenDisplay,
                    Some(r"\]") => BracketMathDelimiter::CloseDisplay,
                    _ => continue,
                };
                delimiters.push((node.byte_range(), delimiter));
            }
            _ => push_children(node, &mut stack),
        }
    }
}

/// Whether a `$$…$$` holds more dollars: then its first pair is one that somebody has just begun in
/// front of other formulas. Those in the braces of `\text{}` are part of the formula.
fn holds_other_formulas(formula: &str) -> bool {
    let Some(body) = formula
        .strip_prefix("$$")
        .and_then(|formula| formula.strip_suffix("$$"))
    else {
        return false;
    };
    let mut depth = 0usize;
    let mut is_escaped = false;
    for byte in body.bytes() {
        if is_escaped {
            is_escaped = false;
            continue;
        }
        match byte {
            b'\\' => is_escaped = true,
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'$' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

impl<'a> Extraction<'a> {
    /// The LaTeX between two delimiters, without the marks of the quote it is
    /// written in. The text of a drawn callout has none of them either.
    fn formula_source(&self, range: Range<usize>) -> Option<Cow<'a, str>> {
        let source = self.text.get(range.clone())?;
        if !source.contains('\n') {
            return Some(Cow::Borrowed(source));
        }
        let depth = self
            .quotes
            .iter()
            .filter(|quote| quote.contains(&range.start))
            .count();
        Some(aim::without_quote_marks(source, depth))
    }
}

impl Extraction<'_> {
    /// A paragraph's line breaks that render as a space: not a hard break
    /// (two trailing spaces or a backslash), and not followed by a block
    /// quote marker, whose line keeps its own decoration.
    fn soft_breaks(&self) -> Vec<Range<Anchor>> {
        let mut soft_breaks = Vec::new();
        for region in &self.prose_regions {
            let Some(prose) = self.text.get(region.clone()) else {
                continue;
            };
            for (index, _) in prose.match_indices('\n') {
                let before = &prose[..index];
                let trimmed = before.trim_end_matches([' ', '\t']);
                let trailing = before.len() - trimmed.len();
                if trailing >= 2
                    || trimmed.ends_with('\\')
                    || line_break::ends_with_line_break(trimmed)
                {
                    continue;
                }
                let after = &prose[index + 1..];
                let next = after.trim_start_matches([' ', '\t']);
                if next.is_empty() || next.starts_with(['>', '\n']) {
                    continue;
                }
                let start = region.start + trimmed.len();
                let end = region.start + index + 1 + (after.len() - next.len());
                soft_breaks.push(self.anchor_range(start..end));
            }
        }
        soft_breaks
    }

    fn anchor_range(&self, range: Range<usize>) -> Range<Anchor> {
        // Bias the anchors inward so text inserted at the boundaries falls
        // outside the hidden range rather than growing it.
        self.snapshot.anchor_after(MultiBufferOffset(range.start))
            ..self.snapshot.anchor_before(MultiBufferOffset(range.end))
    }

    fn hide(&mut self, range: Range<usize>, reveal_span: Range<usize>) {
        if range.start < range.end {
            self.inline.push(InlineMarker {
                range: self.anchor_range(range),
                kind: InlineKind::Hide {
                    reading_only: false,
                    reveal_span: self.anchor_range(reveal_span),
                },
            });
        }
    }

    /// In "$5 then $x$" the grammar used the opener of x to close the price.
    /// Read that line again from the disputed dollar before walking its syntax,
    /// so the next pair of misplaced delimiters cannot claim the same signs.
    fn retry_dollars(&mut self, mut starts: Vec<usize>) {
        starts.sort_unstable();
        let mut through = 0;
        let mut found = Vec::new();
        for start in starts {
            if start < through {
                continue;
            }
            let line = self.text[start..].split('\n').next().unwrap_or_default();
            through = start + line.len();
            for (math, source) in cell_math_ranges(line) {
                if !line[math.clone()].starts_with('$') {
                    continue;
                }
                let range = start + math.start..start + math.end;
                let next = self
                    .bracket_math
                    .partition_point(|other| other.end <= range.start);
                if self
                    .bracket_math
                    .get(next)
                    .is_some_and(|other| other.start < range.end)
                {
                    continue;
                }
                found.push((
                    range.start..start + source.start,
                    start + source.end..range.end,
                ));
            }
        }
        if !found.is_empty() {
            for (open, close) in found {
                self.claim_bracket_formula(open, close, false);
            }
            self.bracket_math.sort_by_key(|range| range.start);
        }
    }

    /// Claims a `latex_block` node (`$x$` or `$$x$$`) as a math marker
    /// spanning the delimiters as well as the body, so concealing it replaces
    /// the whole construct with one typeset image.
    ///
    /// The grammar treats a run of one or more `$` as the delimiter, so the
    /// opening run's length is what separates inline from display math.
    /// Following Obsidian, `$...$` requires a non-space immediately inside
    /// each delimiter — so prose like "cost $5 and $10" stays prose — and,
    /// following Pandoc, no digit right after the closing `$`, while
    /// `$$...$$` tolerates padding. Display math that sits alone on its lines
    /// becomes a centered block; mid-line `$$...$$` renders inline (in
    /// compact text style) because a block replacement would swallow its
    /// neighbors and display-style layout cannot fit within a line.
    fn latex(&mut self, node: tree_sitter::Node) {
        if self
            .text
            .get(node.byte_range())
            .is_some_and(holds_other_formulas)
        {
            return;
        }
        let mut delimiters = Vec::new();
        for index in 0..node.child_count() {
            let Some(child) = node.child(index) else {
                continue;
            };
            if child.kind() == "latex_span_delimiter" {
                delimiters.push(child);
            }
        }
        // An unterminated `$` parses without a closing delimiter; leave it as
        // plain text so typing a lone dollar sign does not flicker.
        let (Some(open), Some(close)) = (delimiters.first(), delimiters.last()) else {
            return;
        };
        if delimiters.len() < 2 || open.end_byte() > close.start_byte() {
            return;
        }

        let Some(source) = self.formula_source(open.end_byte()..close.start_byte()) else {
            return;
        };
        if source.trim().is_empty() {
            return;
        }

        let display = open.byte_range().len() >= 2;
        if !display && loose_dollars(self.text, &source, close.end_byte()) {
            return;
        }

        self.literal_regions.push(node.byte_range());
        if display && self.node_is_alone_on_its_lines(node) {
            let (start_row, end_row) = self.node_rows(node);
            self.push_block_rows(
                start_row,
                end_row,
                DISPLAY_MATH_ROWS,
                BlockRenderKind::Math {
                    source: source.into_owned(),
                },
            );
            return;
        }

        self.inline.push(InlineMarker {
            range: self.anchor_range(node.byte_range()),
            kind: InlineKind::Math {
                source: SharedString::from(source.into_owned()),
                // Mid-line `$$...$$` also uses inline (text) style: display
                // style stacks limits and full-size fractions, which cannot
                // fit within a fixed-height editor line.
                style: MathStyle::Inline,
            },
        });
    }

    /// Pairs the `\(...\)` and `\[...\]` delimiters within each paragraph and
    /// claims the formulas, rendering them like `$...$` and `$$...$$`.
    ///
    /// In CommonMark these are escaped punctuation, so the claim is narrower
    /// than for `$`: `\[...\]` is math only when it sits alone on its lines,
    /// the way LLMs and LaTeX write display math, which leaves the escaped
    /// brackets of `see \[1\]` (common in Pandoc and Notion output) as text.
    /// `\(...\)` may sit mid-line, since prose rarely escapes both
    /// parentheses, and tolerates padding like `$$`.
    fn claim_bracket_math(&mut self, delimiters: Vec<(Range<usize>, BracketMathDelimiter)>) {
        if delimiters.is_empty() {
            return;
        }
        let mut regions = self.prose_regions.clone();
        regions.extend(self.heading_regions.iter().cloned());
        regions.sort_by_key(|region| region.start);
        let region_of = |offset: usize| {
            let index = regions.partition_point(|region| region.start <= offset);
            index
                .checked_sub(1)
                .filter(|&index| regions[index].end > offset)
        };

        let mut open: Option<(Range<usize>, BracketMathDelimiter, usize)> = None;
        for (range, delimiter) in delimiters {
            let Some(region) = region_of(range.start) else {
                continue;
            };
            if open
                .as_ref()
                .is_some_and(|(_, _, opener_region)| *opener_region != region)
            {
                open = None;
            }
            match delimiter {
                // A mid-line `\[` is an escaped bracket, never an opener, so
                // it cannot hold the paragraph's later formulas hostage.
                BracketMathDelimiter::OpenDisplay if !self.starts_its_line(range.start) => {}
                // A second opener means the first was a stray escape, as in
                // `\(1) see \(x\)`; no formula contains its own opener.
                BracketMathDelimiter::OpenInline | BracketMathDelimiter::OpenDisplay => {
                    open = Some((range, delimiter, region));
                }
                BracketMathDelimiter::CloseInline | BracketMathDelimiter::CloseDisplay => {
                    let closes = open.as_ref().is_some_and(|(_, opener_kind, _)| {
                        matches!(
                            (opener_kind, delimiter),
                            (
                                BracketMathDelimiter::OpenInline,
                                BracketMathDelimiter::CloseInline
                            ) | (
                                BracketMathDelimiter::OpenDisplay,
                                BracketMathDelimiter::CloseDisplay
                            )
                        )
                    });
                    if closes && let Some((opener, opener_kind, _)) = open.take() {
                        self.claim_bracket_formula(
                            opener,
                            range,
                            opener_kind == BracketMathDelimiter::OpenDisplay,
                        );
                    }
                }
            }
        }
    }

    fn starts_its_line(&self, offset: usize) -> bool {
        self.text.get(..offset).is_some_and(|before| {
            before
                .rsplit('\n')
                .next()
                .is_none_or(|line| line.trim().is_empty())
        })
    }

    fn claim_bracket_formula(
        &mut self,
        open: Range<usize>,
        close: Range<usize>,
        display: bool,
    ) -> bool {
        let construct = open.start..close.end;
        let Some(source) = self.formula_source(open.end..close.start) else {
            return false;
        };
        if source.trim().is_empty() {
            return false;
        }
        if display {
            if !self.range_is_alone_on_its_lines(construct.clone()) {
                return false;
            }
            let start_row = MultiBufferOffset(construct.start)
                .to_point(self.snapshot)
                .row;
            let end_row = MultiBufferOffset(construct.end).to_point(self.snapshot).row;
            self.push_block_rows(
                start_row,
                end_row,
                DISPLAY_MATH_ROWS,
                BlockRenderKind::Math {
                    source: source.into_owned(),
                },
            );
        } else {
            self.inline.push(InlineMarker {
                range: self.anchor_range(construct.clone()),
                kind: InlineKind::Math {
                    source: SharedString::from(source.into_owned()),
                    style: MathStyle::Inline,
                },
            });
        }
        self.code_spans.push(construct.clone());
        self.bracket_math.push(construct);
        true
    }

    fn bracket_math_overlap(&self, range: Range<usize>) -> BracketMathOverlap {
        let first = self
            .bracket_math
            .partition_point(|math| math.end <= range.start);
        let last = self
            .bracket_math
            .partition_point(|math| math.start < range.end);
        if first >= last {
            return BracketMathOverlap::Clear;
        }
        let (first_math, last_math) = (&self.bracket_math[first], &self.bracket_math[last - 1]);
        if first + 1 == last && first_math.start <= range.start && range.end <= first_math.end {
            BracketMathOverlap::Inside
        } else if first_math.start < range.start || last_math.end > range.end {
            BracketMathOverlap::Straddles
        } else {
            BracketMathOverlap::Clear
        }
    }

    /// Whether the node is all the reader sees on its first and last lines.
    fn node_is_alone_on_its_lines(&self, node: tree_sitter::Node) -> bool {
        self.range_is_alone_on_its_lines(node.byte_range())
    }

    fn range_is_alone_on_its_lines(&self, range: Range<usize>) -> bool {
        let line_start = self.text[..range.start]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line_end = self.text[range.end..]
            .find('\n')
            .map_or(self.text.len(), |index| range.end + index);
        let before = self.text.get(line_start..range.start);
        let after = self.text.get(range.end..line_end);
        match (before, after) {
            (Some(before), Some(after)) => comments::nothing_shown_beside(before, after),
            _ => false,
        }
    }

    /// The row extent of a node, excluding a trailing newline that tree-sitter
    /// includes in block constructs.
    fn node_rows(&self, node: tree_sitter::Node) -> (u32, u32) {
        let start_row = node.start_position().row as u32;
        let mut end_row = node.end_position().row as u32;
        if node.end_position().column == 0 && end_row > start_row {
            end_row -= 1;
        }
        (start_row, end_row)
    }

    fn are_rows_blank(&self, rows: Range<u32>) -> bool {
        rows.into_iter()
            .all(|row| self.snapshot.is_line_blank(MultiBufferRow(row)))
    }

    /// Pushes the pages an HTML block begins with, and returns how many rows
    /// they take. `None` where a page cannot have the whole line, as after the
    /// marker of a list: there its source shows, rather than nothing.
    fn iframe_blocks(&mut self, node: tree_sitter::Node) -> Option<u32> {
        let line_start = node.start_byte() - node.start_position().column;
        let (Some(before), Some(html)) = (
            self.text.get(line_start..node.start_byte()),
            self.text.get(node.byte_range()),
        ) else {
            return Some(0);
        };
        let pages = frames_page::iframes(html);
        if !before.trim().is_empty() {
            let is_in_quote = before
                .chars()
                .all(|mark| mark.is_whitespace() || mark == '>');
            return (is_in_quote || pages.is_empty()).then_some(0);
        }
        let first_row = node.start_position().row as u32;
        let mut rows_taken = 0;
        for (rows, line) in pages {
            self.push_block_rows(
                first_row + rows.start,
                first_row + rows.end - 1,
                1,
                BlockRenderKind::SliderPage(line),
            );
            rows_taken = rows.end;
        }
        Some(rows_taken)
    }

    /// Remembers the heading block just pushed when it names the reference
    /// list. The last such heading wins, matching where a reference list
    /// sits in a manuscript.
    fn note_references_heading(&mut self, node: tree_sitter::Node) {
        let title = self
            .text
            .get(node.byte_range())
            .and_then(|text| text.lines().next())
            .map(plain_heading_text)
            .unwrap_or_default();
        if is_references_heading(&title)
            && let Some(block) = self.blocks.last()
        {
            self.references_heading = Some(block.range.clone());
        }
    }

    fn push_block_rows(
        &mut self,
        start_row: u32,
        end_row: u32,
        height_estimate: u32,
        kind: BlockRenderKind,
    ) {
        let start = Point::new(start_row, 0);
        let end = Point::new(end_row, self.snapshot.line_len(MultiBufferRow(end_row)));
        let line_start = self.snapshot.point_to_offset(start);
        let line_end = self.snapshot.point_to_offset(end);
        let first_line: String = self.snapshot.text_for_range(line_start..line_end).collect();
        let indent_columns = first_line
            .chars()
            .take_while(|character| character.is_whitespace())
            .map(|character| if character == '\t' { 4 } else { 1 })
            .sum();
        let range = self.snapshot.anchor_before(start)..self.snapshot.anchor_after(end);
        self.blocks.push(BlockMarker {
            range,
            height_estimate,
            kind,
            indent_columns,
            last_drawing: LastDrawing::default(),
            held: false,
        });
    }

    /// A run of Setext underlines can split one display formula across several inline trees.
    fn claim_math_across_underlines(
        &mut self,
        mut heading: tree_sitter::Node,
        delimiters: &[(Range<usize>, BracketMathDelimiter)],
    ) -> bool {
        let boundary = delimiters.partition_point(|(range, _)| range.start < heading.end_byte());
        let (before, after) = delimiters.split_at(boundary);
        let (
            Some((open, BracketMathDelimiter::OpenDisplay)),
            Some((close, BracketMathDelimiter::CloseDisplay)),
        ) = (before.last(), after.first())
        else {
            return false;
        };
        if open.start < heading.start_byte() {
            return false;
        }
        while let Some(next) = heading.next_named_sibling() {
            if next.start_position().row != heading.end_position().row {
                break;
            }
            match next.kind() {
                "setext_heading" if next.end_byte() <= close.start => heading = next,
                "paragraph" if close.end <= next.end_byte() => {
                    return self.claim_bracket_formula(open.clone(), close.clone(), true);
                }
                _ => break,
            }
        }
        false
    }

    fn push_table(&mut self, offsets: Range<MultiBufferOffset>, table: TableStructure) {
        let start = offsets.start.to_point(self.snapshot).row;
        let end = offsets.end.to_point(self.snapshot).row;
        // One textual table can contain several syntax nodes.
        if self.last_table_end_row.is_none_or(|last| start > last) {
            self.last_table_end_row = Some(end);
            self.push_block_rows(start, end, end - start + 2, BlockRenderKind::Table(table));
        }
    }

    fn recover_paragraph_tables(&mut self, paragraph: tree_sitter::Node) {
        // The block grammar sees an over-wide header as prose, before it recognizes inline math.
        let text = &self.text[paragraph.byte_range()];
        let mut lines = text.lines().zip(paragraph.start_position().row as u32..);
        while let Some((header, row)) = lines.next() {
            if self.last_table_end_row.is_some_and(|end| row <= end)
                || !header.contains('|')
                || !(header.contains('$') || header.contains(r"\("))
            {
                continue;
            }
            let mut following = lines.clone();
            let Some(alignments) = following
                .next()
                .and_then(|(line, _)| table_alignments(line))
            else {
                continue;
            };
            let body = following
                .take_while(|(line, _)| continues_table(line))
                .map(|(_, row)| row);
            if let Some((range, table)) =
                parse_table_rows(self.snapshot, row, alignments, body, true)
            {
                self.push_table(range, table);
            }
        }
    }

    /// A sign at the left of a formula can make the grammar take the lines below the formula for the
    /// text of a list, and a table there for words. So it is while the formula is being written.
    fn recover_tables_below(&mut self, displays: &[Range<usize>], unclosed: Vec<usize>) {
        for start in displays.iter().map(|math| math.end).chain(unclosed) {
            let next = displays.partition_point(|math| math.end <= start);
            let end = displays
                .get(next)
                .map_or(self.text.len(), |math| math.start);
            let first = MultiBufferOffset(start).to_point(self.snapshot).row + 1;
            let lines = self.text.get(start..end).unwrap_or_default();
            let lines = lines.split('\n').skip(1).take_while(|line| {
                let line = line.trim_start();
                !line.is_empty() && !line.starts_with(['<', '`', '~'])
            });
            let mut lines = lines.zip(first..).peekable();
            while let Some((header, row)) = lines.next() {
                let alignments = lines.peek().and_then(|(line, _)| table_alignments(line));
                let Some(alignments) = alignments else {
                    continue;
                };
                let cells = split_table_row_text(header, alignments.len()).0;
                let is_known = self.blocks.iter().any(|block| {
                    block.range.start.to_point(self.snapshot).row <= row
                        && row <= block.range.end.to_point(self.snapshot).row
                });
                if is_known || cells.len() != alignments.len() || !header.contains('|') {
                    continue;
                }
                let body = lines
                    .clone()
                    .skip(1)
                    .take_while(|(line, _)| continues_table(line))
                    .map(|(_, row)| row);
                if let Some((range, table)) =
                    parse_table_rows(self.snapshot, row, alignments, body, false)
                {
                    let end = range.end.to_point(self.snapshot).row;
                    self.push_block_rows(row, end, end - row + 2, BlockRenderKind::Table(table));
                    while lines.next_if(|(_, row)| *row <= end).is_some() {}
                }
            }
        }
    }

    /// Signs at the left of a sum can split it into lists, headings and quotes
    /// before the inline grammar gets to see both delimiters. Only join whole
    /// lines with a closing delimiter in the same run of nonblank text.
    fn claim_display_lines(
        &mut self,
        blocks: &[tree_sitter::Node],
        inlines: &[tree_sitter::Node],
    ) -> (Vec<Range<usize>>, Vec<usize>) {
        if !self.text.contains("$$") && !self.text.contains(r"\[") {
            return Default::default();
        }

        let mut literal = Vec::new();
        let mut stack = blocks.iter().chain(inlines).copied().collect::<Vec<_>>();
        while let Some(node) = stack.pop() {
            match node.kind() {
                "fenced_code_block"
                | "indented_code_block"
                | "html_block"
                | "minus_metadata"
                | "plus_metadata"
                | "pipe_table"
                | "code_span"
                | "html_tag"
                | "link_destination"
                | "link_title" => literal.push(node.byte_range()),
                _ => push_children(node, &mut stack),
            }
        }
        literal.sort_by_key(|range| range.start);
        let mut literal = literal.into_iter().peekable();
        let mut runs = Vec::new();
        let mut signs = Vec::new();
        let mut offset = 0;
        for line in self.text.split_inclusive('\n') {
            let start = offset;
            offset += line.len();
            while literal.peek().is_some_and(|range| range.end <= start) {
                literal.next();
            }
            if line.trim().is_empty()
                || literal.peek().is_some_and(|range| range.start < offset)
                || line.contains("%%")
            {
                runs.push(std::mem::take(&mut signs));
                continue;
            }
            match display_line(line, start) {
                DisplayLine::Nothing => {}
                DisplayLine::Sign(sign) => signs.push(sign),
                DisplayLine::Wall => runs.push(std::mem::take(&mut signs)),
            }
        }
        runs.push(signs);
        let mut unclosed = Vec::new();
        for signs in runs {
            let pairs = pair_signs(self.text, &signs);
            unclosed.extend(signs.iter().map(|sign| sign.range.end).filter(|end| {
                !pairs
                    .iter()
                    .any(|(open, close)| *end == open.end || *end == close.end)
            }));
            for (open, close) in pairs {
                // After the mark of a list there is no room for a line of its own.
                let is_alone = self.range_is_alone_on_its_lines(open.start..close.end);
                self.claim_bracket_formula(open, close, is_alone);
            }
        }
        (self.bracket_math.clone(), unclosed)
    }

    fn walk_block_layer(
        &mut self,
        root: tree_sitter::Node,
        delimiters: &[(Range<usize>, BracketMathDelimiter)],
        in_display: impl Fn(usize) -> bool + Copy,
    ) {
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            // A container can continue beyond the closing line. Keep walking
            // so that a later list item or paragraph still gets its markers.
            if in_display(node.start_byte())
                || (node.kind() == "setext_heading"
                    && in_display(node.end_byte().saturating_sub(2)))
            {
                push_children(node, &mut stack);
                continue;
            }
            match node.kind() {
                "atx_heading" => {
                    self.heading_regions.extend(
                        (0..node.child_count())
                            .filter_map(|index| node.child(index))
                            .filter(|child| child.kind() == "inline")
                            .map(|child| child.byte_range()),
                    );
                    let (start_row, end_row) = self.node_rows(node);
                    let level = heading_level(node) as u8;
                    self.push_block_rows(start_row, end_row, 1, BlockRenderKind::Heading { level });
                    self.note_references_heading(node);
                }
                "setext_heading"
                    if self.bracket_math.last().is_some_and(|math| {
                        math.start <= node.start_byte() && node.end_byte() <= math.end
                    }) => {}
                "setext_heading" if self.claim_math_across_underlines(node, delimiters) => {
                    push_children(node, &mut stack);
                }
                "setext_heading" => {
                    let (start_row, end_row) = self.node_rows(node);
                    self.push_block_rows(start_row, end_row, 2, BlockRenderKind::Markdown);
                    self.note_references_heading(node);
                }
                "thematic_break" => {
                    let (start_row, end_row) = self.node_rows(node);
                    self.push_block_rows(start_row, end_row, 1, BlockRenderKind::Rule);
                }
                "paragraph" => {
                    self.recover_paragraph_tables(node);
                    push_children(node, &mut stack);
                }
                "pipe_table" => {
                    // Tree-sitter can end a table early at an all-empty row.
                    if let Some((range, table)) =
                        parse_table_at(self.snapshot, MultiBufferOffset(node.start_byte()))
                    {
                        self.push_table(range, table);
                    } else {
                        let (start, end) = self.node_rows(node);
                        self.push_block_rows(
                            start,
                            end,
                            end - start + 2,
                            BlockRenderKind::Markdown,
                        );
                    }
                }
                "indented_code_block" => {
                    self.literal_regions.push(node.byte_range());
                    let code = self.text.get(node.byte_range()).unwrap_or_default();
                    let end = node.start_byte() + code.trim_end().len();
                    self.indented_code
                        .push(self.anchor_range(node.start_byte()..end));
                }
                "fenced_code_block" => {
                    self.literal_regions.push(node.byte_range());
                    let (start_row, end_row) = self.node_rows(node);
                    self.push_block_rows(
                        start_row,
                        end_row,
                        end_row - start_row + 2,
                        BlockRenderKind::Markdown,
                    );
                }
                "minus_metadata" | "plus_metadata" => {
                    self.literal_regions.push(node.byte_range());
                    let (start_row, end_row) = self.node_rows(node);
                    // The card adds a "Properties" header and an "Add
                    // property" row beyond the property lines themselves.
                    self.push_block_rows(
                        start_row,
                        end_row,
                        end_row - start_row + 2,
                        BlockRenderKind::Frontmatter,
                    );
                }
                "html_block" => {
                    let (mut start_row, end_row) = self.node_rows(node);
                    let Some(page_rows) = self.iframe_blocks(node) else {
                        continue;
                    };
                    if page_rows > 0 && self.are_rows_blank(start_row + page_rows..end_row + 1) {
                        continue;
                    }
                    start_row += page_rows;
                    self.push_block_rows(
                        start_row,
                        end_row,
                        end_row - start_row + 1,
                        BlockRenderKind::Markdown,
                    );
                }
                "block_quote" => {
                    self.quotes.push(node.byte_range());
                    let (start_row, end_row) = self.node_rows(node);
                    let line_start = node.start_byte() - node.start_position().column;
                    // A widget takes whole lines, and without its marker a
                    // list item would be another text.
                    let follows_text =
                        self.text
                            .get(line_start..node.start_byte())
                            .is_some_and(|before| {
                                before.contains(|character: char| {
                                    !character.is_whitespace() && character != '>'
                                })
                            });
                    let header = self
                        .text
                        .get(node.byte_range())
                        .and_then(|text| text.lines().next())
                        .and_then(parse_callout_header);
                    let (kind, height) = match header {
                        Some((kind, title, collapse)) => (
                            BlockRenderKind::Callout {
                                kind,
                                title,
                                collapse,
                                syntax: CalloutSyntax::Quote,
                            },
                            // The same row count a plain block quote uses.
                            // It looks taller than its source — padding,
                            // a title row — but its body is markdown, where
                            // consecutive quoted lines collapse into one
                            // wrapped paragraph, so it usually is not.
                            // Guessing high made every callout on screen
                            // need a resize round, and enough of them at
                            // once exhausted the editor's prepaint depth.
                            end_row - start_row + 1,
                        ),
                        None if follows_text => {
                            push_children(node, &mut stack);
                            continue;
                        }
                        None => (BlockRenderKind::Quote, end_row - start_row + 1),
                    };
                    self.push_block_rows(start_row, end_row, height, kind);
                    push_children(node, &mut stack);
                }
                "link_reference_definition" => {
                    if let Some(text) = self.text.get(node.byte_range()) {
                        self.definitions.push(text.trim_end().to_string());
                    }
                    let trimmed_len = self
                        .text
                        .get(node.byte_range())
                        .map_or(0, |text| text.trim_end().len());
                    if trimmed_len > 0 {
                        let start = node.start_byte();
                        let range = self.anchor_range(start..start + trimmed_len);
                        self.definition_ranges.push(range);
                    }
                }
                "list_item" => {
                    self.list_item_markers(node);
                    self.list_item(node);
                    push_children(node, &mut stack);
                }
                "inline" => self.prose_regions.push(node.byte_range()),
                _ => push_children(node, &mut stack),
            }
        }
    }

    fn list_item_markers(&mut self, node: tree_sitter::Node) {
        let mut list_marker = None;
        let mut task_marker = None;
        for index in 0..node.child_count() {
            let Some(child) = node.child(index) else {
                continue;
            };
            match child.kind() {
                "list_marker_minus" | "list_marker_plus" | "list_marker_star" => {
                    list_marker = Some(child);
                }
                "list_marker_dot" | "list_marker_parenthesis" => {
                    let Some(marker_text) = self.text.get(child.byte_range()) else {
                        continue;
                    };
                    let trimmed_len = marker_text.trim_end().len();
                    if trimmed_len > 0 {
                        let start = child.start_byte();
                        let range = self.anchor_range(start..start + trimmed_len);
                        self.ordered_markers.push(range);
                    }
                }
                "task_list_marker_checked" => task_marker = Some((child, true)),
                "task_list_marker_unchecked" => task_marker = Some((child, false)),
                _ => {}
            }
        }

        let Some(list_marker) = list_marker else {
            return;
        };

        if let Some((task_node, checked)) = task_marker {
            let range = list_marker.start_byte()..task_node.end_byte();
            let marker_range = self.anchor_range(task_node.byte_range());
            self.inline.push(InlineMarker {
                range: self.anchor_range(range),
                kind: InlineKind::Checkbox {
                    checked,
                    marker_range,
                },
            });
        } else {
            let Some(marker_text) = self.text.get(list_marker.byte_range()) else {
                return;
            };
            let trimmed_len = marker_text.trim_end().len();
            if trimmed_len == 0 {
                return;
            }
            let start = list_marker.start_byte();
            self.inline.push(InlineMarker {
                range: self.anchor_range(start..start + trimmed_len),
                kind: InlineKind::Bullet,
            });
        }
    }

    fn suppress_false_emphasis(&mut self, node: tree_sitter::Node) {
        // Nested markup (for example a link) has its own syntax capture.
        // Only suppress the parts that inherit the rejected emphasis.
        let mut start = node.start_byte();
        for child in node.named_children(&mut node.walk()) {
            if matches!(
                child.kind(),
                "emphasis_delimiter"
                    | "backslash_escape"
                    | "entity_reference"
                    | "numeric_character_reference"
                    | "hard_line_break"
            ) {
                continue;
            }
            if start < child.start_byte() {
                let range = self.anchor_range(start..child.start_byte());
                self.false_emphasis.push(range);
            }
            start = child.end_byte();
        }
        if start < node.end_byte() {
            let range = self.anchor_range(start..node.end_byte());
            self.false_emphasis.push(range);
        }
    }

    fn walk_inline_layer(&mut self, root: tree_sitter::Node) {
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            match self.bracket_math_overlap(node.byte_range()) {
                BracketMathOverlap::Clear => {}
                BracketMathOverlap::Inside => continue,
                // Emphasis the grammar paired across a formula's edge, as in
                // `\( a*b \) and c*`, is not emphasis the reader wrote.
                BracketMathOverlap::Straddles => {
                    if matches!(
                        node.kind(),
                        "emphasis" | "strong_emphasis" | "strikethrough"
                    ) {
                        self.suppress_false_emphasis(node);
                    }
                    push_children(node, &mut stack);
                    continue;
                }
            }
            match node.kind() {
                "emphasis" | "strong_emphasis" | "strikethrough" => {
                    let range = self.anchor_range(node.byte_range());
                    match node.kind() {
                        "strikethrough" => self.strikethrough.push(range),
                        "emphasis" => self.italic.push(range),
                        _ => self.bold.push(range),
                    }
                    for index in 0..node.child_count() {
                        let Some(child) = node.child(index) else {
                            continue;
                        };
                        if child.kind() == "emphasis_delimiter" {
                            self.hide(child.byte_range(), node.byte_range());
                        }
                    }
                    push_children(node, &mut stack);
                }
                "latex_block" => {
                    self.latex(node);
                }
                // Two spaces that end a line are not seen, but a backslash is.
                "backslash_escape" | "hard_line_break"
                    if self
                        .text
                        .get(node.byte_range())
                        .is_some_and(|sign| sign.starts_with('\\')) =>
                {
                    let start = node.start_byte();
                    self.inline.push(InlineMarker {
                        range: self.anchor_range(start..start + 1),
                        kind: InlineKind::Hide {
                            reveal_span: self.anchor_range(node.byte_range()),
                            reading_only: true,
                        },
                    });
                }
                "html_tag" => self.line_break(node),
                "code_span" => {
                    self.code_spans.push(node.byte_range());
                    let mut content = node.byte_range();
                    for index in 0..node.child_count() {
                        let Some(child) = node.child(index) else {
                            continue;
                        };
                        if child.kind() == "code_span_delimiter" {
                            let delimiter = child.byte_range();
                            if delimiter.start == content.start {
                                content.start = delimiter.end;
                            } else {
                                content.end = content.end.min(delimiter.start);
                            }
                            self.hide(delimiter, node.byte_range());
                        }
                    }
                    if content.start < content.end {
                        let range = self.anchor_range(content);
                        self.code.push(range);
                    }
                }
                // Footnotes side by side, `[^1][^2]`, are a link with a name to the grammar.
                // As a link, the brackets would be hidden with all that is between them.
                "full_reference_link"
                    if self.text.get(node.byte_range()).is_some_and(|source| {
                        source.starts_with("[^") || source.contains("][^")
                    }) =>
                {
                    push_children(node, &mut stack);
                }
                "inline_link" | "full_reference_link" | "collapsed_reference_link" => {
                    let mut open_bracket = None;
                    let mut close_bracket = None;
                    for index in 0..node.child_count() {
                        let Some(child) = node.child(index) else {
                            continue;
                        };
                        match child.kind() {
                            "[" if open_bracket.is_none() => open_bracket = Some(child),
                            "]" => close_bracket = Some(child),
                            _ => {}
                        }
                    }
                    // A standalone link wrapping an image renders as an image
                    // widget built from just the inner image markdown: the
                    // markdown renderer degrades a link-wrapped image to
                    // literal text (the preview pane has the same limit). The
                    // image sits under a `link_text` node, not directly under
                    // the link.
                    let wrapped_image = (0..node.child_count())
                        .filter_map(|index| node.child(index))
                        .find_map(|child| {
                            if child.kind() == "image" {
                                Some(child)
                            } else if child.kind() == "link_text" {
                                (0..child.child_count())
                                    .filter_map(|index| child.child(index))
                                    .find(|grandchild| grandchild.kind() == "image")
                            } else {
                                None
                            }
                        });
                    if let (Some(open), Some(close)) = (open_bracket, close_bracket)
                        && open.end_byte() < close.start_byte()
                    {
                        let range = self.anchor_range(open.end_byte()..close.start_byte());
                        self.link_text.push(range);
                    }
                    // A link with a destination and plain text becomes a
                    // click target that opens it. Link text carrying its own
                    // markup (`[**bold**](x)`) keeps the bracket-only
                    // concealment below, which renders that markup, since the
                    // click target draws its label as plain text.
                    let destination = (node.kind() == "inline_link" && wrapped_image.is_none())
                        .then(|| self.link_node_destination(node))
                        .flatten();
                    let plain_label = match (open_bracket, close_bracket) {
                        (Some(open), Some(close)) => self
                            .text
                            .get(open.end_byte()..close.start_byte())
                            .map(str::trim)
                            .filter(|label| {
                                !label.is_empty()
                                    && !label
                                        .contains(['*', '_', '`', '[', ']', '!', '<', '\\', '\n'])
                                    && cell_math_ranges(label).is_empty()
                            }),
                        _ => None,
                    };
                    if let (Some(destination), Some(label)) = (destination, plain_label) {
                        self.inline.push(InlineMarker {
                            range: self.anchor_range(node.byte_range()),
                            kind: InlineKind::Link {
                                destination: LinkDestination::Markdown(SharedString::from(
                                    destination,
                                )),
                                label: SharedString::from(label.to_string()),
                            },
                        });
                        push_children(node, &mut stack);
                        continue;
                    }
                    if let Some(open) = open_bracket {
                        self.hide(open.byte_range(), node.byte_range());
                    }
                    if let Some(close) = close_bracket {
                        self.hide(close.start_byte()..node.end_byte(), node.byte_range());
                    }
                    if let Some(image_node) = wrapped_image
                        && self.is_alone_on_line(node)
                    {
                        let image_range = image_node.byte_range();
                        let range = self
                            .snapshot
                            .anchor_before(MultiBufferOffset(image_range.start))
                            ..self
                                .snapshot
                                .anchor_after(MultiBufferOffset(image_range.end));
                        let kind = self.image_kind(image_node);
                        self.blocks.push(BlockMarker {
                            range,
                            height_estimate: 8,
                            kind,
                            indent_columns: 0,
                            last_drawing: LastDrawing::default(),
                            held: false,
                        });
                    }
                    push_children(node, &mut stack);
                }
                "uri_autolink" | "email_autolink" => {
                    let range = node.byte_range();
                    if range.len() < 2 {
                        continue;
                    }
                    let inner = range.start + 1..range.end - 1;
                    match self.text.get(inner).map(str::trim) {
                        // `<https://..>` opens like any other link; the
                        // angle brackets are its only syntax.
                        Some(url) if node.kind() == "uri_autolink" && !url.is_empty() => {
                            self.inline.push(InlineMarker {
                                range: self.anchor_range(range),
                                kind: InlineKind::Link {
                                    destination: LinkDestination::Markdown(SharedString::from(
                                        url.to_string(),
                                    )),
                                    label: SharedString::from(url.to_string()),
                                },
                            });
                        }
                        _ => {
                            self.hide(range.start..range.start + 1, range.clone());
                            self.hide(range.end - 1..range.end, range);
                        }
                    }
                }
                "image" => {
                    // `![[...]]` is an Obsidian embed, not a markdown image;
                    // `embed_image_block` (via `scan_wikilinks`) renders it.
                    if self
                        .text
                        .get(node.byte_range())
                        .is_some_and(|text| text.starts_with("![["))
                    {
                        continue;
                    }
                    if self.image_block(node) {
                        continue;
                    }
                    if let Some(description) = (0..node.child_count())
                        .filter_map(|index| node.child(index))
                        .find(|child| child.kind() == "image_description")
                    {
                        // Nothing says where the picture is, but the alt
                        // text can show: conceal `![` and `](url)` like links.
                        self.hide(
                            node.start_byte()..description.start_byte(),
                            node.byte_range(),
                        );
                        self.hide(description.end_byte()..node.end_byte(), node.byte_range());
                    }
                }
                _ => push_children(node, &mut stack),
            }
        }
    }

    fn overlaps_code(&self, range: Range<usize>) -> bool {
        let first = self
            .code_spans
            .partition_point(|span| span.end <= range.start);
        self.code_spans
            .get(first)
            .is_some_and(|span| span.start < range.end)
    }

    /// Conceal Obsidian-style wikilinks: `[[Note]]`, `[[Note|alias]]`, and
    /// `[[Note#heading]]`. Zed's markdown grammar has no wikilink nodes, so
    /// this scans the prose regions directly, skipping code spans; embeds
    /// (`![[...]]`) are left raw.
    fn scan_wikilinks(&mut self) {
        if !self.text.contains("[[") {
            return;
        }
        let mut replaced = Vec::new();
        let mut links = std::mem::take(&mut self.link_text);
        let mut inline = std::mem::take(&mut self.inline);
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            let mut search_from = 0;
            while let Some(open_offset) = region_text[search_from..].find("[[") {
                let open = search_from + open_offset;
                let Some(close_offset) = region_text[open + 2..].find("]]") else {
                    break;
                };
                let close = open + 2 + close_offset;
                search_from = close + 2;

                let inner = &region_text[open + 2..close];
                if inner.is_empty() || inner.contains('\n') || inner.contains("[[") {
                    continue;
                }
                let is_embed = region_text[..open].ends_with('!');
                let start = region.start + open;
                let end = region.start + close + 2;
                if self.overlaps_code(start..end) {
                    continue;
                }
                if is_embed {
                    self.embed_block(start - 1, end, inner, &mut replaced);
                    continue;
                }

                // `[[target|alias]]` shows only the alias. The link text is
                // also colored as a link for when the cursor reveals the raw
                // `[[..]]`.
                let (target, label, label_start) = match inner.find('|') {
                    Some(pipe) => (
                        &inner[..pipe],
                        Cow::Borrowed(&inner[pipe + 1..]),
                        start + 2 + pipe + 1,
                    ),
                    None => (inner, wikilink_words(inner), start + 2),
                };
                // The grammar takes the inner brackets for a link of their own.
                replaced.push(start..end);
                let range = self.anchor_range(label_start..end - 2);
                self.link_text.push(range);
                // As with a Markdown link, a formula in the label is drawn in the text.
                if !cell_math_ranges(&label).is_empty() {
                    // The words around it are those of the file, so only the heading can show.
                    let address = match inner.rfind('#') {
                        Some(sign) if !inner.contains('|') => sign + 1,
                        _ => 0,
                    };
                    self.hide(start..label_start + address, start..end);
                    self.hide(end - 2..end, start..end);
                    continue;
                }
                self.inline.push(InlineMarker {
                    range: self.anchor_range(start..end),
                    kind: InlineKind::Link {
                        destination: LinkDestination::Wikilink(SharedString::from(
                            target.trim().to_string(),
                        )),
                        label: SharedString::from(label.trim().to_string()),
                    },
                });
            }
        }
        self.prose_regions = regions;

        // Remove the inner links once, before adding the labels and markers
        // just made. Each search only has to check one wikilink.
        replaced.sort_by_key(|range| range.start);
        let snapshot = self.snapshot;
        let is_within = |inner: &Range<Anchor>| {
            let start = inner.start.to_offset(snapshot).0;
            let index = replaced.partition_point(|range| range.end <= start);
            replaced.get(index).is_some_and(|range| {
                range.start <= start && inner.end.to_offset(snapshot).0 <= range.end
            })
        };
        links.retain(|text| !is_within(text));
        inline.retain(|marker| {
            let InlineKind::Hide { reveal_span, .. } = &marker.kind else {
                return true;
            };
            let starts_with_bracket = self
                .text
                .get(reveal_span.start.to_offset(snapshot).0..)
                .is_some_and(|text| text.starts_with('['));
            !starts_with_bracket || !is_within(reveal_span)
        });
        links.append(&mut self.link_text);
        inline.append(&mut self.inline);
        self.link_text = links;
        self.inline = inline;
    }

    /// Renders an Obsidian embed as a block widget when it is the only
    /// content on its line. With text beside it a picture is drawn under the
    /// line, and a note stays raw.
    ///
    /// A target that names an image (`![[photo.png]]`, with Obsidian's
    /// `![[photo.png|640]]` width syntax) becomes an image block, resolved
    /// like a regular markdown image destination — relative to the buffer's
    /// directory. One that names a PDF (`![[sheet.pdf#page=3]]`) shows that
    /// page, and one that names a web page (`![[figure.html]]`) its diagram.
    /// Anything else is a note transclusion (`![[Some Note]]`,
    /// `![[Some Note#Part]]`), whose target is a note name resolved against
    /// the whole project rather than a path.
    fn embed_block(
        &mut self,
        embed_start: usize,
        embed_end: usize,
        inner: &str,
        replaced: &mut Vec<Range<usize>>,
    ) {
        let row = self
            .snapshot
            .offset_to_point(MultiBufferOffset(embed_start))
            .row;
        let is_alone = self.range_is_alone_on_its_lines(embed_start..embed_end);
        let (target, words) = inner.split_once('|').unwrap_or((inner, ""));
        let target = target.trim();
        if let Some((kind, height)) = line_pictures::embedded_picture(target, words) {
            if is_alone {
                self.push_block_rows(row, row, height, kind);
            } else {
                // The grammar takes the inner brackets for a link of their own.
                replaced.push(embed_start..embed_end);
                self.picture_in_line(embed_start..embed_end, kind, height);
            }
            return;
        }
        if !is_alone {
            return;
        }

        let (target, section) = match target.split_once('#') {
            Some((target, section)) => (target.trim(), Some(section.trim().to_string())),
            None => (target, None),
        };
        // `![[#Heading]]` embeds a section of the note itself.
        let names_nothing = section.as_ref().is_none_or(String::is_empty);
        if target.is_empty() && (names_nothing || !inner.starts_with('#')) {
            return;
        }
        self.push_block_rows(
            row,
            row,
            6,
            BlockRenderKind::Embed {
                target: target.to_string(),
                section,
            },
        );
    }

    /// Conceal pandoc-style citations: `[@key]`, `[-@key]`, and citation
    /// groups like `[see @doe2020, p. 3; also @roe2021]`. The markdown
    /// grammar has no citation nodes (it parses `[@key]` as a shortcut
    /// link), so like wikilinks this scans the prose regions directly,
    /// skipping code spans. Brackets that are really links (`[@key](url)`,
    /// `[@key][label]`) are left to the link machinery, and brackets with no
    /// valid `@key` are left raw.
    fn scan_citations(&mut self) {
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            let mut search_from = 0;
            // Every `[...]` span seen, kept or not, so the bare pass below
            // never claims a key inside a bracket construct (a rejected
            // group, a link label, a wikilink).
            let mut bracket_spans: Vec<Range<usize>> = Vec::new();
            while let Some(open_offset) = region_text[search_from..].find('[') {
                let open = search_from + open_offset;
                search_from = open + 1;
                let Some(close_offset) = region_text[open + 1..].find(']') else {
                    break;
                };
                let close = open + 1 + close_offset;
                bracket_spans.push(open..close + 1);
                let inner = &region_text[open + 1..close];
                if inner.is_empty() || inner.contains('\n') || inner.contains('[') {
                    continue;
                }
                // A preceding `[`, `!`, or `]` makes this bracket part of a
                // wikilink, image, or reference link's label instead.
                if matches!(
                    region_text[..open].chars().last(),
                    Some('[') | Some('!') | Some(']')
                ) {
                    continue;
                }
                // `[...](url)` and `[...][label]` are links, not citations.
                if matches!(
                    region_text[close + 1..].chars().next(),
                    Some('(') | Some('[')
                ) {
                    continue;
                }
                let keys = citation_keys(inner);
                if keys.is_empty() {
                    continue;
                }
                // `[@fig-a; @fig-b]` and the rare mix with a real citation
                // are left as written rather than half-rendered.
                if self.quarto
                    && keys
                        .iter()
                        .any(|key| is_quarto_cross_reference(&inner[key.start + 1..key.end]))
                {
                    continue;
                }
                let start = region.start + open;
                let end = region.start + close + 1;
                if self.overlaps_code(start..end) {
                    continue;
                }

                let reveal = start..end;
                self.hide(start..start + 1, reveal.clone());
                self.hide(end - 1..end, reveal);
                self.citation_groups.push(self.anchor_range(start..end));
                for key in keys {
                    let range = self.anchor_range(start + 1 + key.start..start + 1 + key.end);
                    self.citations.push(range);
                }
                search_from = close + 1;
            }

            // Pandoc also allows in-text citations with no brackets
            // (`@hayashi2003 argues`), which is what accepting a bare `@`
            // completion produces. `citation_keys`'s boundary rules already
            // reject an email's or URL's infix `@`.
            for key in citation_keys(region_text) {
                if self.quarto && is_quarto_cross_reference(&region_text[key.start + 1..key.end]) {
                    continue;
                }
                if bracket_spans
                    .iter()
                    .any(|span| span.start < key.end && key.start < span.end)
                {
                    continue;
                }
                let start = region.start + key.start;
                let end = region.start + key.end;
                if self.overlaps_code(start..end) {
                    continue;
                }
                self.bare_citations.push(self.anchor_range(start..end));
            }
        }
        self.prose_regions = regions;
    }

    /// Conceal footnote references (`[^label]`), rendering each as a raised
    /// chip carrying the label. The markdown grammar has no footnote nodes, so
    /// like wikilinks this scans the prose regions directly, skipping code
    /// spans.
    ///
    /// A definition (`[^label]: text` at the start of a line) is not a
    /// reference: concealing its marker would leave a bare paragraph with no
    /// sign of which footnote it defines, so it recedes like a link reference
    /// definition instead of disappearing.
    fn scan_footnotes(&mut self) {
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            let mut search_from = 0;
            while let Some(open_offset) = region_text[search_from..].find("[^") {
                let open = search_from + open_offset;
                search_from = open + 2;
                let Some(close_offset) = region_text[open + 2..].find(']') else {
                    break;
                };
                let close = open + 2 + close_offset;
                let label = &region_text[open + 2..close];
                if label.is_empty() || label.contains(char::is_whitespace) || label.contains('[') {
                    continue;
                }
                let start = region.start + open;
                let end = region.start + close + 1;
                if self.overlaps_code(start..end) {
                    continue;
                }
                search_from = close + 1;

                let line_start = self.text[..start].rfind('\n').map_or(0, |index| index + 1);
                let is_definition = self.text[line_start..start]
                    .chars()
                    .all(char::is_whitespace)
                    && self.text[end..].starts_with(':');
                if is_definition {
                    // A kept answer is named for the file. A page says its short name here too.
                    if label.starts_with("sz-ask-") {
                        let range = self.anchor_range(start..end);
                        self.inline.push(InlineMarker {
                            range,
                            kind: InlineKind::Footnote {
                                label: SharedString::from(label.to_string()),
                                is_definition: true,
                            },
                        });
                    }
                    let range = self.anchor_range(start..end + 1);
                    self.definition_ranges.push(range);
                    continue;
                }

                let range = self.anchor_range(start..end);
                self.inline.push(InlineMarker {
                    range,
                    kind: InlineKind::Footnote {
                        label: SharedString::from(label.to_string()),
                        is_definition: false,
                    },
                });
            }
        }
        self.prose_regions = regions;
    }

    /// Conceal Obsidian's `==highlight==` marks, leaving the body painted with
    /// a highlighter background. The markdown grammar has no highlight node,
    /// so like wikilinks this scans the prose regions directly, skipping code
    /// spans.
    fn scan_highlights(&mut self) {
        if !self.text.contains("==") {
            return;
        }
        // A highlight may contain a formula. Only the equal signs inside
        // it are unavailable as delimiters, not the words on either side.
        order_spans(&mut self.literal_regions);
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            let signs: Vec<_> = region_text
                .match_indices("==")
                .filter_map(|(offset, _)| {
                    let start = region.start + offset;
                    let index = self
                        .literal_regions
                        .partition_point(|range| range.end <= start);
                    self.literal_regions
                        .get(index)
                        .is_none_or(|range| range.start >= start + 2)
                        .then_some(offset)
                        .filter(|_| {
                            matches!(
                                self.bracket_math_overlap(start..start + 2),
                                BracketMathOverlap::Clear
                            )
                        })
                })
                .collect();
            let mut signs = signs.into_iter().peekable();
            while let (Some(open), Some(&close)) = (signs.next(), signs.peek()) {
                let inner = &region_text[open + 2..close];
                // Delimiters bind tightly, as emphasis does: without this,
                // prose comparing two values ("a == b == c") reads as a mark.
                if inner.is_empty()
                    || inner.contains('\n')
                    || inner.starts_with(char::is_whitespace)
                    || inner.ends_with(char::is_whitespace)
                {
                    continue;
                }
                let start = region.start + open;
                let end = region.start + close + 2;
                // A whole formula in it is marked with the words around it.
                let first = self.code_spans.partition_point(|span| span.end <= start);
                let holds_code = self.code_spans[first..]
                    .iter()
                    .take_while(|span| span.start < end)
                    .any(|span| {
                        !self
                            .bracket_math
                            .binary_search_by_key(&span.start, |math| math.start)
                            .is_ok_and(|index| self.bracket_math[index] == *span)
                    });
                if holds_code {
                    continue;
                }
                signs.next();

                let reveal = start..end;
                self.hide(start..start + 2, reveal.clone());
                self.hide(end - 2..end, reveal);
                let range = self.anchor_range(start + 2..end - 2);
                self.highlights.push(range);
            }
        }
        self.prose_regions = regions;
    }

    /// Style Obsidian tags (`#tag`, `#area/topic`) as chips. A tag is the one
    /// inline construct with no syntax to hide — the `#` is part of its name —
    /// so it is only highlighted.
    ///
    /// A heading can never be mistaken for a tag: `walk_block_layer` claims
    /// `atx_heading` without descending into it, so a heading's text never
    /// becomes a prose region in the first place.
    /// Quarto's fenced-div callouts. The grammar has no fenced divs and reads
    /// the fences as paragraph text, so the callout's block claims their
    /// rows itself; as the outermost block it absorbs whatever the grammar
    /// found inside, the way an Obsidian callout absorbs its quote.
    fn scan_quarto_callouts(&mut self) {
        let source = self.text;
        let lines: Vec<&str> = source.split('\n').collect();
        let mut first_row = 0;
        if lines.first().map(|line| line.trim_end()) == Some("---")
            && let Some(end) = lines
                .iter()
                .skip(1)
                .position(|line| matches!(line.trim_end(), "---" | "..."))
        {
            first_row = end + 2;
        }
        let mut code_fence: Option<(char, usize)> = None;
        let mut open_divs: Vec<(usize, Option<QuartoCallout>)> = Vec::new();
        for (row, line) in lines.iter().enumerate().skip(first_row) {
            let trimmed = line.trim_start();
            let fence_run = |fence: char| trimmed.len() - trimmed.trim_start_matches(fence).len();
            if let Some((fence, length)) = code_fence {
                let run = fence_run(fence);
                if run >= length && trimmed[run..].trim().is_empty() {
                    code_fence = None;
                }
                continue;
            }
            if let Some(fence) = trimmed
                .chars()
                .next()
                .filter(|first| matches!(first, '`' | '~'))
                && fence_run(fence) >= 3
            {
                code_fence = Some((fence, fence_run(fence)));
                continue;
            }
            if is_quarto_div_closer(line) {
                if let Some((open_row, Some(callout))) = open_divs.pop() {
                    let body = lines.get(open_row + 1..row).unwrap_or_default();
                    self.push_quarto_callout(open_row, row, callout, body);
                }
                continue;
            }
            if let Some(div) = parse_quarto_div_opener(line) {
                open_divs.push((row, div));
            }
        }
    }

    fn push_quarto_callout(
        &mut self,
        open_row: usize,
        close_row: usize,
        callout: QuartoCallout,
        body: &[&str],
    ) {
        let (title, title_from_heading) = match callout.title {
            Some(title) => (title, false),
            None => match quarto_heading_title(body.iter().copied()) {
                Some(title) => (title, true),
                None => {
                    let mut name = callout.name.chars();
                    let title = name
                        .next()
                        .map(|first| first.to_uppercase().chain(name).collect())
                        .unwrap_or_default();
                    (title, false)
                }
            },
        };
        let (Ok(open_row), Ok(close_row)) = (u32::try_from(open_row), u32::try_from(close_row))
        else {
            return;
        };
        self.push_block_rows(
            open_row,
            close_row,
            close_row - open_row + 1,
            BlockRenderKind::Callout {
                kind: callout.kind,
                title,
                collapse: callout.collapse,
                syntax: CalloutSyntax::QuartoDiv { title_from_heading },
            },
        );
    }

    /// Hides Quarto's attribute blocks (`{#sec-intro}`), each revealed when
    /// the selection touches it, like the other syntax live preview hides.
    fn scan_quarto_attributes(&mut self) {
        let source = self.text;
        let regions: Vec<Range<usize>> = self
            .prose_regions
            .iter()
            .chain(&self.heading_regions)
            .cloned()
            .collect();
        for region in regions {
            let Some(text) = source.get(region.clone()) else {
                continue;
            };
            for span in quarto_attribute_spans(text) {
                let range = region.start + span.start..region.start + span.end;
                if self.overlaps_code(range.clone()) {
                    continue;
                }
                self.hide(range.clone(), range);
            }
        }
    }

    fn scan_tags(&mut self) {
        let regions = std::mem::take(&mut self.prose_regions);
        for region in &regions {
            let Some(region_text) = self.text.get(region.clone()) else {
                continue;
            };
            for (hash, _) in region_text.match_indices('#') {
                // A tag has to open a word. This is what keeps a URL fragment
                // (`example.com/#top`) and a wikilink's heading target
                // (`[[Note#section]]`) from reading as tags.
                let opens_word = match region_text[..hash].chars().last() {
                    None => true,
                    Some(character) => character.is_whitespace(),
                };
                if !opens_word {
                    continue;
                }
                let body: String = region_text[hash + 1..]
                    .chars()
                    .take_while(|character| {
                        character.is_alphanumeric() || matches!(character, '_' | '-' | '/')
                    })
                    .collect();
                // Trailing separators belong to the prose, not the tag.
                let body = body.trim_end_matches(['-', '/']);
                // `#1` is an issue reference or a heading level; Obsidian
                // likewise requires at least one non-numeric character.
                if body.is_empty() || body.chars().all(|character| character.is_numeric()) {
                    continue;
                }
                let start = region.start + hash;
                let end = start + 1 + body.len();
                if self.overlaps_code(start..end) {
                    continue;
                }
                let range = self.anchor_range(start..end);
                self.tags.push(range);
            }
        }
        self.prose_regions = regions;
    }

    /// Whether this single-line node is the only content on its line.
    fn is_alone_on_line(&self, node: tree_sitter::Node) -> bool {
        node.start_position().row == node.end_position().row
            && self.node_is_alone_on_its_lines(node)
    }

    fn image_alt(&self, image_node: tree_sitter::Node) -> Option<&str> {
        let description = (0..image_node.child_count())
            .filter_map(|index| image_node.child(index))
            .find(|child| child.kind() == "image_description")?;
        self.text.get(description.byte_range())
    }

    /// A link's destination as written, or `None` for a link without one
    /// (`[text]()`).
    fn link_node_destination(&self, link_node: tree_sitter::Node) -> Option<String> {
        let destination = (0..link_node.child_count())
            .filter_map(|index| link_node.child(index))
            .find(|child| child.kind() == "link_destination")?;
        self.text
            .get(destination.byte_range())
            .map(str::trim)
            .filter(|destination| !destination.is_empty())
            .map(|destination| destination.to_string())
    }

    fn image_destination(&self, image_node: tree_sitter::Node) -> Option<String> {
        let destination = (0..image_node.child_count())
            .filter_map(|index| image_node.child(index))
            .find(|child| child.kind() == "link_destination")?;
        self.text
            .get(destination.byte_range())
            .map(|text| text.to_string())
    }

    fn image_kind(&self, image_node: tree_sitter::Node) -> BlockRenderKind {
        let brackets = self.image_alt(image_node).unwrap_or_default();
        let alt = brackets
            .split_once('|')
            .map_or(brackets, |(description, _)| description);
        BlockRenderKind::Image {
            wish: frames_page::PageWish::of_image(brackets),
            destination: self.image_destination(image_node),
            alt: alt.to_string(),
        }
    }

    /// Renders an image as a block widget: in place of its line when it is the
    /// only content on it, else under the line. Returns false for one that
    /// nothing gives an address for, or that goes on in the next line.
    fn image_block(&mut self, node: tree_sitter::Node) -> bool {
        let is_alone = self.is_alone_on_line(node);
        let kind = self.image_kind(node);
        let (destination, wish) = match &kind {
            BlockRenderKind::Image {
                destination, wish, ..
            } => (destination.as_deref(), *wish),
            _ => (None, frames_page::PageWish::default()),
        };
        let row = node.start_position().row;
        if !is_alone
            && (row != node.end_position().row
                || destination.is_none() && !self.has_address(node.byte_range()))
        {
            return false;
        }
        let page = destination.and_then(|address| frames_page::PageLine::embed(address, wish));
        let (kind, height) = match page {
            Some(page) => (BlockRenderKind::SliderPage(page), 1),
            None => (kind, 8),
        };
        if is_alone {
            self.push_block_rows(row as u32, row as u32, height, kind);
        } else {
            self.picture_in_line(node.byte_range(), kind, height);
        }
        true
    }
}

/// Byte ranges (relative to a citation group's inner text, `@` included) of
/// the valid pandoc citation keys it contains. An `@` only starts a key at an
/// item boundary — the group start, after whitespace, `;`, or a `-` (author
/// suppression) — so an email address in brackets does not read as a
/// citation. Key syntax follows pandoc: a leading alphanumeric or `_`, then
/// alphanumerics with internal punctuation.
fn citation_keys(inner: &str) -> Vec<Range<usize>> {
    let mut keys = Vec::new();
    for (at, _) in inner.match_indices('@') {
        let boundary = match inner[..at].chars().last() {
            None => true,
            Some(character) => character.is_whitespace() || character == ';' || character == '-',
        };
        if !boundary {
            continue;
        }
        let after = &inner[at + 1..];
        let mut length = 0;
        for character in after.chars() {
            let internal_punctuation = matches!(
                character,
                ':' | '.' | '#' | '$' | '%' | '&' | '-' | '+' | '?' | '<' | '>' | '~' | '/'
            );
            if character.is_ascii_alphanumeric() || character == '_' || internal_punctuation {
                length += character.len_utf8();
            } else {
                break;
            }
        }
        // Punctuation is only valid inside a key, not at its edges.
        let key = after[..length].trim_end_matches(|character: char| {
            !(character.is_ascii_alphanumeric() || character == '_')
        });
        if key.is_empty()
            || !key
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            continue;
        }
        keys.push(at..at + 1 + key.len());
    }
    keys
}

/// Parses a callout's header line — `> [!type]`, `> [!type] Title`, with an
/// optional `+`/`-` collapse suffix on the type — into its kind, title, and
/// initial collapsed state. Returns `None` for an ordinary block quote, which
/// keeps rendering as one.
fn parse_callout_header(line: &str) -> Option<(CalloutKind, String, Option<bool>)> {
    let rest = line.trim_start().strip_prefix('>')?.trim_start();
    let (name, after) = rest.strip_prefix("[!")?.split_once(']')?;
    // The fold character sits immediately after the `]`, so a title that
    // merely opens with a dash (`> [!note] - like this`) is left alone.
    let (collapse, title) = match after.strip_prefix('+') {
        Some(title) => (Some(false), title),
        None => match after.strip_prefix('-') {
            Some(title) => (Some(true), title),
            None => (None, after),
        },
    };
    let name = name.trim();
    // A type is one word. Without this, an ordinary quote that happens to
    // open with a bracketed aside would be claimed as a callout.
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let kind = CalloutKind::from_name(name);
    let title = title.trim();
    let title = if title.is_empty() {
        kind.default_title().to_string()
    } else {
        title.to_string()
    };
    Some((kind, title, collapse))
}

/// A callout's body: the block quote's `>` prefixes stripped, and its header
/// line dropped, leaving markdown a widget can render. Lines with no `>` pass
/// through unchanged, which is what carries the reference definitions
/// `apply_decorations` appends past the quote's own text.
fn callout_body(source: &str) -> String {
    source
        .lines()
        .skip(1)
        .map(|line| &line[callout_line_prefix_len(line)..])
        .collect::<Vec<_>>()
        .join("\n")
}

/// A long LaTeX source can draw as a single short equation. Reserving all
/// its lines in a body editor can make each shrinking callout expose another
/// one and exhaust the editor's prepaint passes. Tall formulas grow on measure.
const DISPLAY_MATH_ROWS: u32 = 2;

/// Rows a callout showing only its title takes up.
const FOLDED_CALLOUT_ROWS: u32 = 1;

/// Rows an embed takes up besides its body: the title, and the padding, which
/// the editor rounds up to a row.
const TITLED_BLOCK_ROWS: u32 = 2;
/// A callout of the writing view has no room beside its title and its body.
const CALLOUT_TITLE_ROWS: u32 = 1;

/// The rows a callout is drawn in, leaving out what is collapsed inside it
/// and counting a line that wraps once.
///
/// This errs on the low side. A block that shrinks when drawn can reveal
/// another, and the editor only allows a few such passes per frame, while one
/// that grows pushes the blocks below it away.
fn callout_height_estimate(source: &str, syntax: CalloutSyntax, collapsed: bool) -> u32 {
    if collapsed {
        return FOLDED_CALLOUT_ROWS;
    }
    let (body, quarto) = match syntax {
        CalloutSyntax::Quote => {
            // Every line of a quote has text, so a blank one ends it. What follows is
            // the note's link definitions, which draw nothing.
            let quote = source.split("\n\n").next().unwrap_or(source);
            (callout_body(quote), false)
        }
        CalloutSyntax::QuartoDiv { title_from_heading } => {
            (quarto_callout_body(source, title_from_heading).1, true)
        }
    };
    CALLOUT_TITLE_ROWS + body_height_estimate(&body, quarto)
}

/// Count display math as one paragraph even when its terms start with
/// digits or operators that would otherwise each look like a list item.
/// This is only an estimate. A blank line ends an unmatched opener.
fn body_lines_for_height(body: &str) -> impl Iterator<Item = &str> {
    let mut closing = None;
    body.lines().filter(move |line| {
        let line = line.trim();
        if line.is_empty() {
            closing = None;
        } else if let Some(end) = closing {
            if line.ends_with(end) {
                closing = None;
            }
            return false;
        } else if line
            .strip_prefix("$$")
            .is_some_and(|rest| !rest.ends_with("$$"))
        {
            closing = Some("$$");
        } else if line.starts_with(r"\[") && !line.ends_with(r"\]") {
            closing = Some(r"\]");
        }
        true
    })
}

/// Whether `line` gives a paragraph another row. The end of a code block and
/// a link definition are not drawn.
fn adds_row(line: &str) -> bool {
    let is_definition = line.starts_with('[') && !line.starts_with("[^") && line.contains("]:");
    !is_definition && !line.starts_with("```") && !line.starts_with("~~~")
}

fn body_height_estimate(body: &str, quarto: bool) -> u32 {
    let mut rows = 0u32;
    let mut in_paragraph = false;
    let mut lines = body_lines_for_height(body).peekable();
    while let Some(line) = lines.next() {
        if let Some((_, _, collapse)) = parse_callout_header(line) {
            let mut nested = line.to_string();
            while let Some(line) = lines.next_if(|line| !line.trim().is_empty()) {
                nested.push('\n');
                nested.push_str(line);
            }
            rows +=
                callout_height_estimate(&nested, CalloutSyntax::Quote, collapse.unwrap_or(false));
            in_paragraph = false;
            continue;
        }
        if quarto && let Some(Some(callout)) = parse_quarto_div_opener(line) {
            let mut depth = 1usize;
            let mut nested = vec![line];
            for inner in lines.by_ref() {
                nested.push(inner);
                if is_quarto_div_closer(inner) {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                } else if parse_quarto_div_opener(inner).is_some() {
                    depth += 1;
                }
            }
            let title_from_heading = callout.title.is_none()
                && nested
                    .get(1..nested.len().saturating_sub(1))
                    .is_some_and(|inner| quarto_heading_title(inner.iter().copied()).is_some());
            rows += callout_height_estimate(
                &nested.join("\n"),
                CalloutSyntax::QuartoDiv { title_from_heading },
                callout.collapse.unwrap_or(false),
            );
            in_paragraph = false;
            continue;
        }
        let line = line.trim_start();
        if !in_paragraph || adds_row(line) {
            rows += 1;
        }
        in_paragraph = !line.is_empty();
    }
    rows
}

/// The length of the quote marker that puts `line` in a callout: its
/// indentation, the `>`, and one space. Zero for a lazy continuation line.
fn callout_line_prefix_len(line: &str) -> usize {
    quote_line_prefix_len(line, 0)
}

/// Like [`callout_line_prefix_len`], also stripping up to `indent_columns` of
/// leading whitespace on a lazy continuation line inside a nested block quote.
fn quote_line_prefix_len(line: &str, indent_columns: u32) -> usize {
    match line.trim_start().strip_prefix('>') {
        Some(rest) => line.len() - rest.strip_prefix(' ').unwrap_or(rest).len(),
        None => indent_bytes(line, indent_columns),
    }
}

/// A plain block quote's body and the row offset of its first non-blank line.
fn plain_quote_body(source: &str, indent_columns: u32) -> (u32, String) {
    let lines: Vec<&str> = source
        .lines()
        .map(|line| {
            let prefix = quote_line_prefix_len(line, indent_columns);
            line.get(prefix..).unwrap_or_default()
        })
        .collect();
    let Some(start) = lines.iter().position(|line| !line.trim().is_empty()) else {
        return (0, String::new());
    };
    let end = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(start, |index| index + 1);
    (
        start as u32,
        lines.get(start..end).unwrap_or_default().join("\n"),
    )
}

/// Low-side row estimate for a plain block quote, collapsing blank runs and
/// nested collapsed callouts so a sequence of quotes settles within the
/// editor's prepaint budget.
fn quote_height_estimate(source: &str, indent_columns: u32) -> u32 {
    let (_, body) = plain_quote_body(source, indent_columns);
    if body.trim().is_empty() {
        return 1;
    }
    let mut rows = 0u32;
    let mut in_paragraph = false;
    let mut in_blank_run = false;
    let mut lines = body_lines_for_height(&body).peekable();
    while let Some(line) = lines.next() {
        if let Some((_, _, collapse)) = parse_callout_header(line) {
            let mut nested = line.to_string();
            while let Some(line) = lines.next_if(|line| !line.trim().is_empty()) {
                nested.push('\n');
                nested.push_str(line);
            }
            rows +=
                callout_height_estimate(&nested, CalloutSyntax::Quote, collapse.unwrap_or(false));
            in_paragraph = false;
            in_blank_run = false;
            continue;
        }
        let line = line.trim_start();
        if line.is_empty() {
            if !in_blank_run {
                rows += 1;
                in_blank_run = true;
            }
            in_paragraph = false;
            continue;
        }
        in_blank_run = false;
        if !in_paragraph || adds_row(line) {
            rows += 1;
        }
        in_paragraph = true;
    }
    rows.max(1)
}

/// A Quarto callout's opening fence, read from its attributes.
#[derive(Debug, PartialEq)]
struct QuartoCallout {
    kind: CalloutKind,
    /// The `callout-` type as written, which is also its default title.
    name: String,
    title: Option<String>,
    collapse: Option<bool>,
}

/// Reads a Pandoc fenced div's opening line: `::: {.callout-note
/// title="…"}`, or the bare-class shorthand `::: callout-note`. `None` when
/// the line opens no div; `Some(None)` for a div that is not a callout,
/// which still has to be tracked so its closing fence pairs correctly.
fn parse_quarto_div_opener(line: &str) -> Option<Option<QuartoCallout>> {
    let line = line.trim_end();
    let colons = line.len() - line.trim_start_matches(':').len();
    if colons < 3 {
        return None;
    }
    let rest = line[colons..].trim().trim_end_matches(':').trim_end();
    if rest.is_empty() {
        return None;
    }
    let attributes = match rest
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        Some(inner) => quarto_attribute_tokens(inner),
        None if !rest.contains(char::is_whitespace) => vec![format!(".{rest}")],
        None => return None,
    };
    let mut name = None;
    let mut title = None;
    let mut collapse = None;
    for token in &attributes {
        if let Some(class) = token.strip_prefix('.') {
            if let Some(kind) = class.strip_prefix("callout-")
                && !kind.is_empty()
            {
                name = Some(kind.to_string());
            }
        } else if let Some((key, value)) = token.split_once('=') {
            let value = value.trim_matches(['"', '\'']);
            match key {
                "title" => title = Some(value.to_string()),
                "collapse" => collapse = Some(value == "true"),
                _ => {}
            }
        }
    }
    Some(name.map(|name| QuartoCallout {
        kind: CalloutKind::from_quarto_name(&name),
        name,
        title,
        collapse,
    }))
}

/// Splits a Pandoc attribute block's inside on whitespace, keeping quoted
/// values (`title="Two words"`) whole.
fn quarto_attribute_tokens(inner: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for character in inner.chars() {
        match quote {
            Some(open) if character == open => {
                quote = None;
                current.push(character);
            }
            Some(_) => current.push(character),
            None if character == '"' || character == '\'' => {
                quote = Some(character);
                current.push(character);
            }
            None if character.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(character),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn is_quarto_div_closer(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3 && line.chars().all(|character| character == ':')
}

/// The title Quarto would show for a callout with no `title=`: the text of a
/// heading that opens its body.
fn quarto_heading_title<'a>(body_lines: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let first = body_lines
        .into_iter()
        .find(|line| !line.trim().is_empty())?
        .trim_start();
    first
        .starts_with('#')
        .then(|| plain_heading_text(first))
        .filter(|title| !title.is_empty())
}

/// A Quarto callout's body and the row offset of its first line from the
/// opening fence: the lines between its fences, without the heading Quarto
/// lifted into the title or leading and trailing blank lines (which an editor
/// would draw as blank rows around the body).
fn quarto_callout_body(source: &str, title_from_heading: bool) -> (u32, String) {
    let lines: Vec<&str> = source.lines().skip(1).collect();
    let end = lines
        .iter()
        .rposition(|line| is_quarto_div_closer(line))
        .unwrap_or(lines.len());
    let inner = lines.get(..end).unwrap_or_default();
    let after_heading = if title_from_heading {
        inner
            .iter()
            .position(|line| !line.trim().is_empty())
            .map_or(inner.len(), |heading| heading + 1)
    } else {
        0
    };
    let start = inner
        .get(after_heading..)
        .unwrap_or_default()
        .iter()
        .position(|line| !line.trim().is_empty())
        .map_or(inner.len(), |offset| after_heading + offset);
    let body_end = inner
        .get(start..)
        .unwrap_or_default()
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(start, |offset| start + offset + 1);
    (
        1 + start as u32,
        inner.get(start..body_end).unwrap_or_default().join("\n"),
    )
}

/// Pandoc attribute blocks a Quarto document attaches to what precedes them
/// — `{#sec-intro}` after a heading, `{#tbl-ratios}` after a table caption,
/// `{width=50%}` after an image, `{.smallcaps}` after a bracketed span — as
/// byte ranges in `text`, including any spaces that set a trailing one off.
/// An attribute block either sits right after a `)` or `]`, or ends its
/// line; braces anywhere else (LaTeX, prose) are left alone.
fn quarto_attribute_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    for (open, _) in text.match_indices('{') {
        let after = &text[open + 1..];
        let opens_attributes = match after.chars().next() {
            Some('#') | Some('.') => after
                .chars()
                .nth(1)
                .is_some_and(|character| character.is_alphabetic() || character == '_'),
            Some(character) if character.is_alphabetic() => {
                let key_length = after
                    .find(|character: char| {
                        !(character.is_alphanumeric() || character == '-' || character == '_')
                    })
                    .unwrap_or(after.len());
                after[key_length..].starts_with('=')
            }
            _ => false,
        };
        if !opens_attributes {
            continue;
        }
        let Some(close_offset) = after.find(['}', '{', '\n']) else {
            continue;
        };
        if !after[close_offset..].starts_with('}') {
            continue;
        }
        let close = open + 1 + close_offset;
        // A div fence's attributes are the fence itself; hidden, a
        // `::: {.column-margin}` would read as a closing `:::`.
        let line_start = text[..open].rfind('\n').map_or(0, |newline| newline + 1);
        if text[line_start..].trim_start().starts_with(":::") {
            continue;
        }
        let before = text[..open].chars().last();
        match before {
            Some(')') | Some(']') => spans.push(open..close + 1),
            None | Some(' ') | Some('\t') => {
                let rest_of_line = text[close + 1..].split('\n').next().unwrap_or("");
                if !rest_of_line.trim().is_empty() {
                    continue;
                }
                let start = text[..open].trim_end_matches([' ', '\t']).len();
                spans.push(start..close + 1);
            }
            _ => {}
        }
    }
    spans
}

/// Flips a callout between expanded and collapsed, recording the choice on
/// the addon so it survives the redraw and overrides the `+`/`-` the syntax
/// asked for.
fn toggle_callout(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    collapsed: bool,
    cx: &mut App,
) {
    note_editor(editor, cx)
        .update(cx, |editor, cx| leave_formula_cursor(editor, cx))
        .log_err();
    editor
        .update(cx, |editor, cx| {
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                // The title the reader clicked stays under the pointer.
                addon.uncovered_piece = None;
            }
            set_callout_collapsed(editor, range, !collapsed, cx);
        })
        .log_err();
}

fn set_callout_collapsed(
    editor: &mut Editor,
    range: &Range<Anchor>,
    collapsed: bool,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start = range.start.to_offset(&snapshot);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon
            .callout_collapse
            .retain(|(existing, _)| existing.start.to_offset(&snapshot) != start);
        addon.callout_collapse.push((range.clone(), collapsed));
    }
    recompute(editor, cx);
}

/// Unfolds the callouts around `row`, and those inside them, down to the one
/// that draws it. With `keeps_answers`, stops at one that would show what
/// follows the row in it.
fn unfold_callouts_around(
    editor: &mut Editor,
    row: u32,
    keeps_answers: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let holds_row = |range: &Range<Anchor>| {
        (range.start.to_point(&snapshot).row..=range.end.to_point(&snapshot).row).contains(&row)
    };
    let Some(block) = addon
        .applied_blocks
        .iter()
        .find(|block| !block.below && holds_row(&block.range))
    else {
        return;
    };
    let range = block.range.clone();
    if block.collapsed {
        let last_row = range.end.to_point(&snapshot).row;
        let has_text = |row| {
            let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
            snapshot
                .text_for_range(Point::new(row, 0)..end)
                .flat_map(str::chars)
                .any(|character| !matches!(character, '>' | ':' | ' ' | '\t'))
        };
        if keeps_answers && (row + 1..=last_row).any(has_text) {
            return;
        }
        set_callout_collapsed(editor, &range, false, cx);
    }
    if unfold_callouts_in_body(editor, &range, row, keeps_answers, window, cx) {
        return;
    }
    // The callout can still be open as source, until a sheet is laid. Its body
    // is made when it is drawn, and callbacks for a frame run before that frame
    // is.
    cx.on_next_frame(window, move |_, window, cx| {
        cx.on_next_frame(window, move |editor, window, cx| {
            unfold_callouts_in_body(editor, &range, row, keeps_answers, window, cx);
        });
    });
}

/// False while no body of a widget at `range` has been drawn.
fn unfold_callouts_in_body(
    editor: &mut Editor,
    range: &Range<Anchor>,
    row: u32,
    keeps_answers: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start = range.start.to_offset(&snapshot);
    let body = editor
        .addon::<LivePreviewAddon>()
        .into_iter()
        .flat_map(|addon| &addon.callout_bodies)
        .find_map(|body| {
            let state = body.state.lock();
            (state.parent.range.start.to_offset(&snapshot) == start)
                .then(|| (state.parent.clone(), state.editor.clone()))
        });
    let Some((parent, Some(body))) = body else {
        return false;
    };
    let first_row = parent.position(Point::zero(), &snapshot).row;
    if parent.edits_parent()
        && let Some(row) = row.checked_sub(first_row)
    {
        body.update(cx, |body, cx| {
            unfold_callouts_around(body, row, keeps_answers, window, cx)
        });
    }
    true
}

fn push_children<'a>(node: tree_sitter::Node<'a>, stack: &mut Vec<tree_sitter::Node<'a>>) {
    for index in (0..node.child_count()).rev() {
        if let Some(child) = node.child(index) {
            stack.push(child);
        }
    }
}

/// A heading line's plain title: `## References ##` → `References`.
fn plain_heading_text(line: &str) -> String {
    line.trim()
        .trim_start_matches('#')
        .trim_end_matches('#')
        .trim()
        .to_string()
}

fn is_references_heading(title: &str) -> bool {
    matches!(
        title.trim().to_ascii_lowercase().as_str(),
        "references" | "bibliography" | "works cited" | "reference list"
    )
}

/// Renders the note's citations in its CSL style (the frontmatter `csl:`
/// key, else APA): every group whose keys all resolve becomes a concealed
/// span drawn as the in-text form, and the reference-list heading, when the
/// note has one, becomes a block that also lists the cited works. One pass
/// renders both so numbered styles agree between marks and list.
fn attach_citation_rendering(markers: &mut MarkerSet, editor: &Editor, cx: &mut App) {
    if markers.citation_groups.is_empty() && markers.bare_citations.is_empty() {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let head_end = MultiBufferOffset(snapshot.len().0.min(FRONTMATTER_SCAN_BYTES));
    let head: String = snapshot
        .text_for_range(MultiBufferOffset(0)..head_end)
        .collect();
    let source = citations::document_style_source(&head);
    let search_dirs = editor
        .buffer()
        .read(cx)
        .as_singleton()
        .map(|buffer| citations::style_search_dirs(buffer.read(cx), cx))
        .unwrap_or_default();
    let Some(fs) = editor
        .project()
        .map(|project| project.read(cx).fs().clone())
    else {
        return;
    };
    let Some(resolved) = citations::resolve_style(source.as_ref(), &search_dirs, fs, cx) else {
        return;
    };
    let style = resolved.style;
    let style_problem = resolved.problem;
    let bibliography = Bibliography::global(cx);
    let bibliography = bibliography.read(cx);

    // Every group in document order, bracketed and bare alike.
    let mut groups: Vec<(Range<Anchor>, bool)> = markers
        .citation_groups
        .iter()
        .map(|range| (range.clone(), true))
        .chain(
            markers
                .bare_citations
                .iter()
                .map(|range| (range.clone(), false)),
        )
        .collect();
    groups.sort_by_key(|(range, _)| range.start.to_offset(&snapshot));

    // A group renders when its keys all resolve and its syntax has a slot in
    // the renderer; otherwise its chips stay as they are.
    let parsed: Vec<(Range<Anchor>, Option<Vec<citation_group::Item>>)> = groups
        .into_iter()
        .map(|(range, bracketed)| {
            let text: String = snapshot.text_for_range(range.clone()).collect();
            let items = citation_group::parse(&text, bracketed).filter(|items| {
                items
                    .iter()
                    .all(|item| bibliography.entry_for_rendering(&item.key).is_some())
            });
            (range, items)
        })
        .collect();
    let cite_groups: Vec<Vec<citations::CiteItem<'_>>> = parsed
        .iter()
        .filter_map(|(_, items)| items.as_ref())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    Some(citations::CiteItem {
                        entry: bibliography.entry_for_rendering(&item.key)?,
                        locator: item.locator.clone(),
                        form: item.form,
                    })
                })
                .collect()
        })
        .collect();
    if cite_groups.is_empty() {
        return;
    }
    let rendered = citations::render_document(&cite_groups, &style);

    let mut rendered_citations = rendered.citations.into_iter();
    for (range, items) in &parsed {
        if items.is_none() {
            continue;
        }
        let Some(text) = rendered_citations.next() else {
            break;
        };
        let start = range.start.to_offset(&snapshot);
        let end = range.end.to_offset(&snapshot);
        // The group's own bracket concealments would nest inside this one.
        markers.inline.retain(|marker| {
            let marker_start = marker.range.start.to_offset(&snapshot);
            let marker_end = marker.range.end.to_offset(&snapshot);
            !(start <= marker_start && marker_end <= end)
        });
        markers.inline.push(InlineMarker {
            range: range.clone(),
            kind: InlineKind::Citation {
                rendered: SharedString::from(text),
            },
        });
    }

    let Some(heading) = markers.references_heading.clone() else {
        return;
    };
    if rendered.bibliography.is_empty() {
        return;
    }
    let items = rendered
        .bibliography
        .into_iter()
        .map(|(key, text)| (SharedString::from(key), SharedString::from(text)))
        .collect::<Vec<_>>();
    let note = style_problem.map(|problem| ReferencesNote {
        text: SharedString::from(problem.message),
        link_label: SharedString::from(problem.link_label),
        url: SharedString::from(problem.url),
    });
    if let Some(marker) = markers
        .blocks
        .iter_mut()
        .find(|block| block.range == heading)
    {
        marker.height_estimate = 2 + items.len() as u32 * 3 + u32::from(note.is_some());
        marker.kind = BlockRenderKind::References { items, note };
    }
}

/// Reading a pandoc citation group into its items.
mod citation_group {
    pub struct Item {
        pub key: String,
        pub locator: Option<(citations::Locator, String)>,
        pub form: citations::CiteForm,
    }

    /// `[@a, p. 3; -@b]` or a bare `@a`. `None` when any part is not
    /// `[-]@key[, locator]`, e.g. a prefix like `[see @a]`, which the
    /// renderer has no slot for.
    pub fn parse(text: &str, bracketed: bool) -> Option<Vec<Item>> {
        let inner = if bracketed {
            text.strip_prefix('[')?.strip_suffix(']')?
        } else {
            text
        };
        let mut items = Vec::new();
        for part in inner.split(';') {
            let part = part.trim();
            let (form, rest) = match part.strip_prefix('-') {
                Some(rest) => (citations::CiteForm::YearOnly, rest),
                None if bracketed => (citations::CiteForm::Normal, part),
                None => (citations::CiteForm::Prose, part),
            };
            let rest = rest.strip_prefix('@')?;
            let key_end = rest
                .find(|character: char| {
                    !(character.is_ascii_alphanumeric()
                        || matches!(
                            character,
                            '_' | ':'
                                | '.'
                                | '#'
                                | '$'
                                | '%'
                                | '&'
                                | '-'
                                | '+'
                                | '?'
                                | '<'
                                | '>'
                                | '~'
                                | '/'
                        ))
                })
                .unwrap_or(rest.len());
            let key = rest[..key_end].trim_end_matches([
                ':', '.', '#', '$', '%', '&', '+', '?', '<', '>', '~', '/', '-',
            ]);
            if key.is_empty() {
                return None;
            }
            let locator = match citations::parse_cite_suffix(&rest[key.len()..]) {
                citations::CiteSuffix::None => None,
                citations::CiteSuffix::Locator(kind, value) => Some((kind, value)),
                citations::CiteSuffix::Unsupported => return None,
            };
            items.push(Item {
                key: key.to_string(),
                locator,
                form,
            });
        }
        (!items.is_empty()).then_some(items)
    }
}

/// How much of the buffer's head is scanned for a frontmatter `csl:` key.
const FRONTMATTER_SCAN_BYTES: usize = 4096;

fn heading_level(node: tree_sitter::Node) -> u32 {
    for index in 0..node.child_count() {
        if let Some(child) = node.child(index) {
            match child.kind() {
                "atx_h1_marker" => return 1,
                "atx_h2_marker" => return 2,
                "atx_h3_marker" => return 3,
                "atx_h4_marker" => return 4,
                "atx_h5_marker" => return 5,
                "atx_h6_marker" => return 6,
                _ => {}
            }
        }
    }
    6
}

mod aim;
mod ask_again;
mod before_edit;
mod beside;
mod book_picture;
mod callout_title;
mod cell_bars;
mod cell_steps;
mod cell_text;
mod column;
mod comments;
mod copied_cells;
mod deleting;
mod diagram_tab;
mod display_lines;
mod empty_rows;
mod equation_numbers;
mod field_source;
mod formula_ink;
mod formula_text;
mod found_piece;
mod frames_page;
mod heights;
mod held_space;
mod level_text;
mod line_break;
mod line_pictures;
mod list_hang;
mod math_rows;
mod missing_links;
mod note_files;
mod note_menu;
mod number_check;
mod open_row;
mod other_views;
mod page;
mod page_layer;
mod pdf_page;
mod question_strip;
mod quiet_letter;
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
