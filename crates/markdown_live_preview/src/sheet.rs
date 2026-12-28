//! Covers a note below the cursor, the way a sheet of paper laid on a page
//! does, and uncovers it one piece at a time.
//!
//! The covered text is one concealment that runs to the end of the note, so
//! the buffer, its folds, and what is saved never change.

use std::{any::TypeId, ops::Range, sync::Arc};

use collections::{HashMap, HashSet};

use editor::{
    DisplayPoint, Editor, EditorEvent, SavedSheet, SelectionEffects, Spot,
    display_map::{Concealment, DisplayRow, DisplaySnapshot, ToDisplayPoint as _},
    scroll::{Autoscroll, AutoscrollStrategy},
};
use gpui::{
    App, Context, DispatchPhase, Entity, EntityId, Global, SharedString, Subscription, Window,
};
use math_render::MathStyle;
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use text::{Bias, Point};
use util::ResultExt as _;
use zed_actions::editor::MoveDown;

use crate::{
    LivePreviewAddon, ToggleSheet, ask_again,
    blocks::apply_decorations,
    field_source::{self, Exit},
    folds::hidden_placeholder,
    formulas::{MathCache, MathEntry, MathKey, render_math_entry},
    highlights::apply_heading_line_styles,
    is_live_preview_enabled,
    markers::{BlockMarker, BlockRenderKind, InlineKind, MarkerSet},
    math_rows::InlineMath,
    page_layer, question_strip, reading,
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sheet {
    /// Everything from here to the end of the note is covered. It is the end
    /// of the last line showing, so the blank lines under it are covered too
    /// and the next piece is one press away.
    pub from: Anchor,
    /// How many rows show of the formula just above `from`, while some of
    /// them are still covered.
    pub shown_rows: Option<usize>,
    /// A block that crosses an uncertain boundary cannot be rendered as a single widget.
    conservative: bool,
    /// Laid by another, such as an exam, and so not kept with the note as the reader's own.
    is_lent: bool,
}

/// The words at the edge of a sheet laid by the reader or brought back with the note.
pub(crate) struct Hint {
    /// Whether the page was moved for them already.
    pub has_room: bool,
}

/// The cursor as it was put on the last piece of a note when that was
/// uncovered. Nothing is covered any more, but the piece is what the reader was
/// waiting for, so it stays drawn like the ones before it for as long as this
/// is the cursor. Setting a cursor anew changes its id, so a click on the piece
/// opens it although the cursor is there already.
#[derive(PartialEq)]
pub(crate) struct LastPiece {
    selection_id: usize,
    cursor: Range<Anchor>,
}

impl LastPiece {
    fn at_cursor(editor: &Editor) -> Self {
        let selection = editor.selections.newest_anchor();
        Self {
            selection_id: selection.id,
            cursor: selection.range(),
        }
    }
}

/// The piece uncovered last, as it was scrolled into view. It can grow after
/// that: a widget has the height it was estimated at until it has been drawn,
/// and a figure until its file has been read.
pub(crate) struct UncoveredPiece {
    cursor: Anchor,
    height: f64,
    scroll_top: f64,
}

/// Whether everything showing stays drawn, wherever the cursor is.
pub(crate) fn keeps_page_drawn(editor: &Editor) -> bool {
    editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        addon.sheet.is_some()
            || addon
                .last_piece
                .as_ref()
                .is_some_and(|last_piece| *last_piece == LastPiece::at_cursor(editor))
    })
}

/// Draws what the cursor is in like the rest of the page, instead of its source, for as long as
/// this is the cursor.
pub fn keep_drawn_at_cursor(editor: &mut Editor, cx: &mut Context<Editor>) {
    if keeps_page_drawn(editor) || !is_live_preview_enabled(editor, cx) {
        return;
    }
    let last_piece = LastPiece::at_cursor(editor);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.last_piece = Some(last_piece);
        apply_decorations(editor, cx);
    }
}

impl Sheet {
    pub(crate) fn covers(&self, position: &Anchor, snapshot: &MultiBufferSnapshot) -> bool {
        position.to_offset(snapshot) >= self.from.to_offset(snapshot)
    }

    pub(crate) fn covers_block(
        &self,
        range: &Range<Anchor>,
        snapshot: &MultiBufferSnapshot,
    ) -> bool {
        if self.covers(&range.start, snapshot) {
            return true;
        }
        let from = self.from.to_offset(snapshot);
        let end = range.end.to_offset(snapshot);
        self.conservative
            && from < end
            && snapshot
                .text_for_range(from..end)
                .any(|chunk| !chunk.trim().is_empty())
    }

    pub(crate) fn first_covered(&self, snapshot: &MultiBufferSnapshot) -> usize {
        self.from.to_offset(snapshot).0
    }

    /// Replaces what a pass would conceal under the sheet with the sheet.
    pub(crate) fn cover(
        &self,
        concealments: &mut Vec<Concealment>,
        inline_math: &mut Vec<InlineMath>,
        snapshot: &MultiBufferSnapshot,
    ) {
        concealments.retain(|concealment| !self.covers(&concealment.range.start, snapshot));
        inline_math.retain(|formula| !self.covers(&formula.range.start, snapshot));
        concealments.push(Concealment {
            range: self.from..snapshot.anchor_before(snapshot.len()),
            placeholder: hidden_placeholder(),
            content_key: 0,
        });
    }

    /// Whether only the first rows show of the formula at `range`.
    pub(crate) fn shows_part_of(
        &self,
        range: &Range<Anchor>,
        snapshot: &MultiBufferSnapshot,
    ) -> bool {
        self.shown_rows.is_some() && range.end.to_offset(snapshot) == self.from.to_offset(snapshot)
    }

    /// The LaTeX to draw instead of the formula's own when the sheet hides
    /// its last rows.
    pub(crate) fn covered_math(
        &self,
        marker: &BlockMarker,
        snapshot: &MultiBufferSnapshot,
        cx: &mut App,
    ) -> Option<SharedString> {
        let shown_rows = self.shown_rows?;
        let BlockRenderKind::Math { source } = &marker.kind else {
            return None;
        };
        if marker.range.end.to_offset(snapshot) != self.from.to_offset(snapshot) {
            return None;
        }
        typeset_covered(source, shown_rows, cx)
    }
}

/// Covers a formula's rows after the first `shown_rows` and typesets the
/// result at once. Waiting for the background render would put the LaTeX of
/// the covered rows on screen in the meantime.
///
/// `None` when the formula cannot be drawn that way.
fn typeset_covered(source: &str, shown_rows: usize, cx: &mut App) -> Option<SharedString> {
    let covered = SharedString::from(math_render::cover_rows(source, shown_rows)?);
    let key = MathKey {
        source: covered.clone(),
        style: MathStyle::Display,
    };
    let cache = cx.default_global::<MathCache>();
    if matches!(cache.entries.get(&key), None | Some(MathEntry::Pending)) {
        cache.entries.insert(key.clone(), render_math_entry(&key));
        // Until the pass that draws it subscribes, only this bounds its life.
        if !cache.readers.contains_key(&key) {
            cache.retire(&key);
        }
    }
    matches!(cache.entries.get(&key), Some(MathEntry::Ready { .. })).then_some(covered)
}

pub(crate) fn register(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Vec<Subscription> {
    let mut subscriptions = Vec::new();

    let this = cx.entity();
    subscriptions.push(cx.subscribe_in(
        &this,
        window,
        |editor, _, event: &EditorEvent, window, cx| match event {
            EditorEvent::NotePlaceOpened => restore(editor, window, cx),
            EditorEvent::BufferEdited => {
                // Both columns hear a change to their buffer. Only the one
                // where the reader wrote may uncover the rest of the note.
                if is_text_from_elsewhere(editor, cx) || shared_sheet(editor, cx) {
                    carry_sheet(editor, window, cx);
                } else {
                    put_sheet_away(editor, window, cx);
                    see_text(editor, cx);
                }
            }
            EditorEvent::SelectionsChanged { .. } => follow_selections(editor, window, cx),
            EditorEvent::ScrollPositionChanged { .. } => leave_piece_when_scrolled(editor, cx),
            _ => {}
        },
    ));
    // The Document menu greys the entry out where no listener is found, so
    // there is one only while there is a rendered page to cover.
    let weak_editor = cx.weak_entity();
    subscriptions.push(editor.register_action_renderer(move |editor, window, _| {
        if editor
            .addon::<LivePreviewAddon>()
            .is_none_or(|addon| addon.markers.is_none())
        {
            return;
        }
        let weak_editor = weak_editor.clone();
        window.on_action(TypeId::of::<ToggleSheet>(), move |_, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            // Which row is meant cannot be asked while the editor is in an update.
            let below = weak_editor
                .upgrade()
                .and_then(|editor| reading::row_meant(&editor, window, cx))
                .map(|meant| meant.row.range.start);
            weak_editor
                .update(cx, |editor, cx| toggle(editor, below, window, cx))
                .log_err();
        });
    }));

    let weak_editor = cx.weak_entity();
    subscriptions.push(editor.register_action::<MoveDown>(move |_, window, cx| {
        let uncovered = weak_editor
            .update(cx, |editor, cx| {
                sheet(editor).is_some_and(|sheet| {
                    is_on_last_row(editor, cx) || ask_again::is_above_answer(editor, &sheet, cx)
                }) && uncover_next(editor, window, cx)
            })
            .unwrap_or(false);
        if !uncovered {
            cx.propagate();
        }
    }));

    let weak_editor = cx.weak_entity();
    subscriptions.push(
        editor.register_action::<editor::actions::Cancel>(move |_, window, cx| {
            let lifted = weak_editor
                .update(cx, |editor, cx| lift_sheet(editor, window, cx))
                .unwrap_or(false);
            if !lifted {
                cx.propagate();
            }
        }),
    );

    subscriptions
}

/// Covers what is below the row at `below`, or else below the cursor. With a sheet it uncovers the
/// note.
pub(crate) fn toggle(
    editor: &mut Editor,
    below: Option<Anchor>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if !lift_sheet(editor, window, cx) {
        // What a layer keeps from view is covered already, and the keys are the layer's.
        if page_layer::is_partly_off_page(editor) {
            return;
        }
        let Some(left) = field_source::retire(editor, Exit::Command, window, cx) else {
            return;
        };
        if let Some(at) = left
            .at
            .or_else(|| crate::keys::table(editor).map(|(range, _)| range.start))
        {
            cover_below(editor, at, window, cx);
            return;
        }
        match below {
            Some(below) => reading::put_cursor(editor, below, window, cx),
            None => reading::settle_cursor(editor, window, cx),
        }
        let cursor = editor.selections.newest_anchor().head();
        cover_below(editor, cursor, window, cx);
    }
}

fn show_hint(editor: &mut Editor) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.sheet_hint = Some(Hint { has_room: false });
    }
}

/// Lays the sheet on everything after the piece that holds `below`, in place of the one that lies
/// there.
pub fn cover_below(
    editor: &mut Editor,
    below: Anchor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    lift_sheet(editor, window, cx);
    lay_sheet(editor, below, window, cx);
    if is_laid(editor) {
        show_hint(editor);
    }
}

/// Takes the sheet away. Returns whether there was one.
pub fn uncover_below(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) -> bool {
    lift_sheet(editor, window, cx)
}

/// Covers everything after the piece that holds `below`. In a formula of
/// several rows, everything after the row that holds it.
pub fn lay_sheet(
    editor: &mut Editor,
    below: Anchor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    lay(editor, below, false, window, cx);
}

fn lay(
    editor: &mut Editor,
    below: Anchor,
    is_lent: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if page_layer::is_partly_off_page(editor) {
        return;
    }
    if let Some(mut sheet) = sheet_below(editor, below, cx) {
        sheet.is_lent = is_lent;
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let from = sheet.from.to_offset(&snapshot).0;
        remember(editor, Some(&sheet), window, cx);
        set_sheet(editor, Some(sheet), None, cx);
        // Closing the question can give the note its scroll position back.
        let note = cx.entity();
        window.defer(cx, move |window, cx| {
            page_layer::prepare_for_study(&note, window, cx)
        });
        keep_selections_before(editor, from, window, cx);
        // The edge of the sheet marks the place now.
        reading::let_go_of_row(editor, cx);
    }
}

/// Shows the text at `from` at the top of the page, with the sheet on everything after the piece
/// that holds `below`. The sheet is not remembered with the note.
pub fn show_and_cover_below(
    editor: &mut Editor,
    from: Anchor,
    below: Anchor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    editor.leave_opened_place();
    let cursor = from..from;
    editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
        selections.select_anchor_ranges([cursor])
    });
    lay(editor, below, true, window, cx);
    editor.request_autoscroll(
        Autoscroll::Strategy(AutoscrollStrategy::Top, Some(from)),
        cx,
    );
}

/// `None` where there is nothing to cover.
pub(crate) fn sheet_below(
    editor: &Editor,
    below: Anchor,
    cx: &mut Context<Editor>,
) -> Option<Sheet> {
    let markers = markers(editor)?;
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let text = snapshot.text();
    let below = below.to_offset(&snapshot).0;
    let hidden = hidden_ranges(&markers, &snapshot);
    let piece = pieces(&text, &block_ranges(&markers, &snapshot))
        .into_iter()
        .rev()
        .find(|piece| piece.start <= below)?;
    let from = last_line_end(&text, &piece, &hidden);
    let shown_rows = Derivation::ending_at(from, &markers, &text, &snapshot, cx)
        .and_then(|derivation| derivation.rows_down_to(below, &text));
    if shown_rows.is_none()
        && pieces_below(from, &text, &hidden, &markers, &snapshot)
            .next()
            .is_none()
    {
        return None;
    }
    Some(Sheet {
        from: snapshot.anchor_after(MultiBufferOffset(from)),
        shown_rows,
        conservative: false,
        is_lent: false,
    })
}

/// Uncovers the next piece and puts the cursor on it. After the last one there
/// is no sheet any more. False when there was none.
pub fn uncover_next(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let Some(sheet) = sheet(editor) else {
        return false;
    };
    let Some(markers) = markers(editor) else {
        return false;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let text = snapshot.text();
    let from = sheet.from.to_offset(&snapshot).0;
    let is_lent = sheet.is_lent;

    let hidden = hidden_ranges(&markers, &snapshot);
    let mut below = pieces_below(from, &text, &hidden, &markers, &snapshot);
    let next_row = sheet.shown_rows.and_then(|shown_rows| {
        Derivation::ending_at(from, &markers, &text, &snapshot, cx)?.after(shown_rows)
    });
    let (cursor, from, shown_rows) = if let Some((row_start, shown_rows)) = next_row {
        (row_start, from, shown_rows)
    } else {
        let folds = editor
            .display_snapshot(cx)
            .folds_in_range(MultiBufferOffset(from)..snapshot.len())
            .map(|fold| {
                fold.range.start.to_offset(&snapshot).0..fold.range.end.to_offset(&snapshot).0
            })
            .collect::<Vec<_>>();
        // Uncovering a piece inside the reader's own fold shows nothing.
        let next = below.find(|piece| !is_within_any(piece, &folds));
        let Some(Range { start, end }) = next else {
            if !is_lent {
                remember(editor, None, window, cx);
            }
            set_sheet(editor, None, Some(LastPiece::at_cursor(editor)), cx);
            return true;
        };
        let shown_rows = Derivation::ending_at(end, &markers, &text, &snapshot, cx).map(|_| 1);
        (start, end, shown_rows)
    };

    let covers_something = shown_rows.is_some() || below.next().is_some();
    let sheet = covers_something.then(|| Sheet {
        from: snapshot.anchor_after(MultiBufferOffset(from)),
        shown_rows,
        conservative: false,
        is_lent,
    });
    let cursor = MultiBufferOffset(cursor);
    editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
        selections.select_ranges([cursor..cursor]);
    });
    let last_piece = sheet.is_none().then(|| LastPiece::at_cursor(editor));
    if !is_lent {
        remember(editor, sheet.as_ref(), window, cx);
    }
    set_sheet(editor, sheet, last_piece, cx);
    scroll_to_piece(editor, window, cx);
    true
}

/// Uncovers the whole note. False when there is no sheet.
pub fn lift_sheet(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) -> bool {
    let Some(laid) = sheet(editor) else {
        return false;
    };
    if !laid.is_lent {
        remember(editor, None, window, cx);
    }
    set_sheet(editor, None, None, cx);
    true
}

/// Takes the reader's sheet off the page while another covers the note, until
/// [`lay_sheet_again`]. What is remembered with the note stays. A sheet that
/// another has lent is only lifted.
pub fn put_sheet_aside(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) {
    let restoring = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.restoring_sheet.as_ref())
        .map(|(_, sheet)| sheet.clone());
    let Some(laid) = restoring.or_else(|| sheet(editor)) else {
        return;
    };
    if laid.is_lent {
        lift_sheet(editor, window, cx);
        return;
    }
    set_sheet(editor, None, None, cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.sheet_aside = Some(laid);
    }
    see_text(editor, cx);
}

/// Lays the sheet that [`put_sheet_aside`] took off the page where it was, once
/// nothing else keeps a part of the note from view.
pub fn lay_sheet_again(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if page_layer::is_partly_off_page(editor) {
        return;
    }
    let Some(aside) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.sheet_aside.take())
    else {
        return;
    };
    let from = aside
        .from
        .to_offset(&editor.buffer().read(cx).snapshot(cx))
        .0;
    set_sheet(editor, Some(aside), None, cx);
    show_hint(editor);
    keep_selections_before(editor, from, window, cx);
}

/// A control can move focus before BufferEdited, or edit several times
/// during a drag. Only the writer can discard its copy of the old text.
/// The other columns need theirs to carry the boundary to the new text.
pub(super) fn wrote_here(editor: &mut Editor) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
        && addon.sheet.is_some()
    {
        addon.sheet_text = None;
    }
}

fn shared_sheet(editor: &Editor, cx: &Context<Editor>) -> bool {
    if !editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.sheet.is_some() && addon.sheet_text.is_some())
    {
        return false;
    }
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return false;
    };
    page_layer::note_editors(cx).into_iter().any(|other| {
        other.entity_id() != cx.entity_id()
            && other.read(cx).buffer().read(cx).as_singleton().as_ref() == Some(&buffer)
    })
}

/// Leaves neither a sheet nor a last piece that stays drawn.
fn put_sheet_away(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) {
    if lift_sheet(editor, window, cx) {
        return;
    }
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.uncovered_piece = None;
    }
    if editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.last_piece.is_some())
    {
        set_sheet(editor, None, None, cx);
    }
}

/// Lifts the sheet before a command edits the note. To the editor's commands
/// the covered text is part of the last line showing, so one that deletes or
/// copies that line, or the rest of it, would take the whole note along. What a
/// widget stands in for is on one line in the same way.
pub(crate) fn prepare_edit(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    follow_selections(editor, window, cx);
    put_sheet_away(editor, window, cx);
}

/// Whether a sheet is covering part of this note.
pub fn is_laid(editor: &Editor) -> bool {
    sheet(editor).is_some()
}

fn sheet(editor: &Editor) -> Option<Sheet> {
    editor.addon::<LivePreviewAddon>()?.sheet.clone()
}

pub(crate) fn markers(editor: &Editor) -> Option<Arc<MarkerSet>> {
    editor.addon::<LivePreviewAddon>()?.markers.clone()
}

fn set_sheet(
    editor: &mut Editor,
    sheet: Option<Sheet>,
    last_piece: Option<LastPiece>,
    cx: &mut Context<Editor>,
) {
    if sheet.is_some() && field_source::leave(editor, Exit::Command, cx).is_none() {
        return;
    }
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let is_laid = sheet.is_some();
    addon.sheet = sheet;
    if !is_laid {
        addon.sheet_hint = None;
    } else if let Some(hint) = &mut addon.sheet_hint {
        hint.has_room = false;
    }
    addon.restoring_sheet = None;
    // Whoever lays or lifts one has the last word over what waits to come back.
    addon.sheet_aside = None;
    addon.last_piece = last_piece;
    addon.uncovered_piece = None;
    let markers = addon.markers.clone();
    apply_heading_line_styles(editor, markers.as_deref(), cx);
    apply_decorations(editor, cx);
    ask_again::sheet_changed(editor, cx);
    see_text(editor, cx);
    if is_laid {
        reading::follow_sheet(editor, cx);
    }
}

/// The buffers, and their versions, that text from elsewhere was last joined into.
#[derive(Default)]
struct JoinedIn(HashMap<EntityId, clock::Global>);

impl Global for JoinedIn {}

/// Says that the edit which made `version` of `buffer` was of text from somewhere else, such as
/// what another program wrote, joined into the page. A file that is read again needs no telling.
pub fn came_from_elsewhere(buffer: EntityId, version: clock::Global, cx: &mut App) {
    cx.default_global::<JoinedIn>().0.insert(buffer, version);
}

/// Whether the text of the note is as somewhere else made it, and not as the reader changed it
/// last. Then nothing that was covered may come into sight.
pub fn is_text_from_elsewhere(editor: &Editor, cx: &App) -> bool {
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return false;
    };
    let id = buffer.entity_id();
    let buffer = buffer.read(cx);
    let version = buffer.version();
    // A file that was read again is as it is on the disk.
    version == *buffer.saved_version()
        || cx
            .try_global::<JoinedIn>()
            .is_some_and(|joined| joined.0.get(&id) == Some(&version))
}

/// Keeps the text that the boundary of the sheet is found in once it has changed.
fn see_text(editor: &mut Editor, cx: &mut Context<Editor>) {
    let is_covering = editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.sheet.is_some() || addon.sheet_aside.is_some());
    let text = is_covering.then(|| editor.buffer().read(cx).snapshot(cx));
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.sheet_text = text;
    }
}

/// Whether the note has been edited since the sheet was laid on it, and that is still to be heard of.
fn is_behind(editor: &Editor, cx: &App) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.sheet_text.as_ref())
        .is_some_and(|seen| seen.edit_count() != editor.buffer().read(cx).snapshot(cx).edit_count())
}

/// Lays the sheet, or the one that is aside, on the same line of a text from elsewhere.
fn carry_sheet(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    // An editor that was closed can live on. It is shown no more, and what it would remember or
    // do to its cursor would be said of the note.
    let this = cx.entity();
    let is_closed = editor
        .workspace()
        .is_some_and(|workspace| workspace.read(cx).pane_for(&this).is_none());
    if is_closed {
        return;
    }
    let new = editor.buffer().read(cx).snapshot(cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.uncovered_piece = None;
    // A program can empty a note to write it again a moment later. All of it is covered until
    // then, and what comes next is held against the text from before.
    if new.text().trim().is_empty() {
        return;
    }
    let Some(old) = addon.sheet_text.clone() else {
        return;
    };
    let (sheet, is_aside) = match (&addon.sheet, &addon.sheet_aside) {
        (Some(sheet), _) => (sheet.clone(), false),
        (None, Some(aside)) => (aside.clone(), true),
        (None, None) => return,
    };
    let (old_text, new_text) = (old.text(), new.text());
    let from = sheet.from.to_offset(&old).0;
    // The same text again, unless it was written anew and the sheet went with what was there.
    if old_text == new_text && sheet.from.to_offset(&new).0 == from {
        see_text(editor, cx);
        return;
    }
    let (from, shown_rows) = boundary_in(&old_text, from, sheet.shown_rows, &new_text);
    let sheet = Sheet {
        from: new.anchor_after(MultiBufferOffset(from)),
        shown_rows,
        conservative: true,
        is_lent: sheet.is_lent,
    };
    remember(editor, Some(&sheet), window, cx);
    if is_aside {
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.sheet_aside = Some(sheet);
        }
        see_text(editor, cx);
    } else {
        set_sheet(editor, Some(sheet), None, cx);
        keep_selections_before(editor, from, window, cx);
    }
}

/// Where the sheet that began at `from` of `old` begins in `new`, and how many rows show of the
/// formula above it. Nothing that was covered is left above.
pub(crate) fn boundary_in(
    old: &str,
    from: usize,
    shown_rows: Option<usize>,
    new: &str,
) -> (usize, Option<usize>) {
    let old_lines = old.split('\n').collect::<Vec<_>>();
    let new_lines = new.split('\n').collect::<Vec<_>>();
    let shown = match old.get(..from) {
        Some(above) if from > 0 => above.matches('\n').count() + 1,
        _ => 0,
    };
    // How many lines of the new text show.
    let mut kept = shown as i64;
    let mut moved = 0;
    for (before, after) in language::line_diff(&format!("{old}\n"), &format!("{new}\n")) {
        let (start, end) = (before.start as usize, before.end as usize);
        if start >= shown {
            break;
        }
        if end <= shown {
            moved = after.end as i64 - end as i64;
        } else {
            // Across the boundary. Only lines that were changed each in its place are told apart.
            let is_each = before.len() == after.len();
            let shown_of_it = if is_each { shown - start } else { 0 };
            kept = after.start as i64 + shown_of_it as i64;
            moved = 0;
            break;
        }
    }
    let mut kept = ((kept + moved).max(0) as usize).min(new_lines.len());

    // A line that was covered and now stands higher takes the sheet up with it.
    let is_telling = |line: &&str| line.chars().filter(|sign| sign.is_alphanumeric()).count() > 1;
    let showed = old_lines.iter().take(shown).map(|line| line.trim());
    let showed = showed.collect::<HashSet<_>>();
    let covered = old_lines
        .iter()
        .skip(shown)
        .filter(|line| is_telling(line))
        .map(|line| line.trim())
        .filter(|line| !showed.contains(line))
        .collect::<HashSet<_>>();
    if let Some(first) = new_lines
        .iter()
        .take(kept)
        .position(|line| covered.contains(line.trim()))
    {
        kept = first;
    }
    while kept > 0 && new_lines[kept - 1].trim().is_empty() {
        kept -= 1;
    }
    let end_of = |lines: &[&str]| lines.join("\n").len();
    let mut boundary = end_of(&new_lines[..kept]);

    // Rows show of the formula only while it is the same one.
    let formula = shown_rows.and_then(|_| {
        let start = old.get(..from)?.strip_suffix("$$")?.rfind("$$")?;
        old.get(start..from)
    });
    let is_same = formula.is_some_and(|formula| new[..boundary].ends_with(formula));
    if shown_rows.is_some() && !is_same {
        let start = new[..boundary]
            .strip_suffix("$$")
            .and_then(|above| above.rfind("$$"));
        if let Some(start) = start {
            let line = new[..start].rfind('\n').unwrap_or(0);
            boundary = new[..line].trim_end().len();
        }
    }
    (boundary, shown_rows.filter(|_| is_same))
}

fn remember(editor: &mut Editor, sheet: Option<&Sheet>, window: &Window, cx: &mut Context<Editor>) {
    if sheet.is_some_and(|sheet| sheet.is_lent) {
        return;
    }
    let saved = sheet.map(|sheet| {
        let text = editor.buffer().read(cx).snapshot(cx);
        let before_formula = formula_shown_in_part(sheet, markers(editor).as_deref(), &text)
            .map(|formula| Spot::new(formula.to_point(&text), &text));
        SavedSheet {
            from: Spot::new(sheet.from.to_point(&text), &text),
            shown_rows: sheet.shown_rows,
            before_formula,
        }
    });
    editor.remember_sheet(saved, window, cx);
}

pub(crate) fn restore(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(saved) = editor.take_opened_sheet() else {
        return;
    };
    let text = editor.buffer().read(cx).snapshot(cx);
    let known = saved.from.find_cover_boundary(&text);
    let mut partial = None;
    let from = if let Some(rows) = saved.shown_rows {
        let before = saved.before_formula.as_ref();
        let start = before.and_then(|spot| spot.find_cover_boundary(&text));
        if let Some((start, end)) = start.zip(known) {
            partial = Some((
                text.anchor_before(start),
                Sheet {
                    from: text.anchor_after(end),
                    shown_rows: Some(rows),
                    conservative: false,
                    is_lent: false,
                },
            ));
        }
        start.or_else(|| before.and_then(|spot| spot.known_line_above(&text)))
    } else {
        known.or_else(|| saved.from.known_line_above(&text))
    };
    let from = from.map(|point| point.to_offset(&text).0);
    let from = match from {
        Some(0) if partial.is_some() => {
            // A formula may be the very first piece. Leave its opening character visible
            // while the saved rows are being typeset, with the derivation itself covered.
            text.chars_at(MultiBufferOffset(0))
                .next()
                .map(char::len_utf8)
        }
        None | Some(0) => first_piece_end(&text.text()),
        boundary => boundary,
    };
    let Some(from) = from.filter(|from| {
        partial.is_some()
            || text
                .chars_at(MultiBufferOffset(*from))
                .any(|ch| !ch.is_whitespace())
    }) else {
        return;
    };
    bring_back(
        editor,
        conservative_sheet(from, &text),
        partial,
        &text,
        window,
        cx,
    );
}

/// Lays `provisional` until it is known that `partial`, which shows the first rows of the formula
/// it comes with, can be drawn.
fn bring_back(
    editor: &mut Editor,
    provisional: Sheet,
    partial: Option<(Anchor, Sheet)>,
    text: &MultiBufferSnapshot,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    // What a layer keeps off the page is covered already, and the keys are the
    // layer's. The sheet waits for it to end.
    if page_layer::is_partly_off_page(editor) {
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            let sheet = partial.map(|(_, sheet)| sheet);
            addon.sheet_aside = sheet.or(Some(provisional));
        }
        see_text(editor, cx);
        return;
    }
    let from = provisional.first_covered(text);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.sheet = Some(provisional);
        addon.restoring_sheet = partial;
    }
    show_hint(editor);
    finish_restore(editor, cx);
    see_text(editor, cx);
    apply_decorations(editor, cx);
    let through = sheet(editor).map_or(from, |sheet| sheet.first_covered(text));
    if editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.restoring_sheet.is_none())
    {
        keep_selections_before(editor, through, window, cx);
    }
}

/// Lays a sheet on a view that was only just made where the most covering one lies in `views`, or
/// is aside in them. Returns whether there is one.
pub(crate) fn lay_like_in(
    editor: &mut Editor,
    views: &[Entity<Editor>],
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let text = editor.buffer().read(cx).snapshot(cx);
    let sheets = views.iter().filter_map(|view| {
        let view = view.read(cx);
        let addon = view.addon::<LivePreviewAddon>()?;
        let theirs = view.buffer().read(cx).snapshot(cx);
        let (formula, sheet) = match &addon.restoring_sheet {
            Some((formula, sheet)) => (Some(*formula), sheet),
            None => {
                let sheet = addon.sheet.as_ref().or(addon.sheet_aside.as_ref())?;
                (
                    formula_shown_in_part(sheet, addon.markers.as_deref(), &theirs),
                    sheet,
                )
            }
        };
        let laid = sheet.first_covered(&theirs);
        let (old, new) = (theirs.text(), text.text());
        let (from, shown_rows) = if old == new {
            (laid, sheet.shown_rows)
        } else {
            boundary_in(&old, laid, sheet.shown_rows, &new)
        };
        // The same formula, which ends where the sheet begins.
        let formula = formula
            .filter(|_| shown_rows.is_some())
            .map(|formula| from.saturating_sub(laid - formula.to_offset(&theirs).0));
        let is_formula_lost = shown_rows.is_some() && formula.is_none();
        let from = match is_formula_lost {
            true => first_piece_end(&new).unwrap_or(from),
            false => from,
        };
        let sheet = Sheet {
            from: text.anchor_after(MultiBufferOffset(from)),
            shown_rows: shown_rows.filter(|_| !is_formula_lost),
            ..sheet.clone()
        };
        Some((formula.unwrap_or(from), formula, sheet))
    });
    let Some((_, formula, sheet)) = sheets.min_by_key(|(from, ..)| *from) else {
        return false;
    };
    let Some(formula) = formula else {
        bring_back(editor, sheet, None, &text, window, cx);
        return true;
    };
    // As in `restore`, the first character shows of a formula at the very top.
    let from = match formula {
        0 => text
            .chars_at(MultiBufferOffset(0))
            .next()
            .map_or(0, char::len_utf8),
        from => from,
    };
    let provisional = Sheet {
        is_lent: sheet.is_lent,
        ..conservative_sheet(from, &text)
    };
    let formula = text.anchor_before(MultiBufferOffset(formula));
    bring_back(
        editor,
        provisional,
        Some((formula, sheet)),
        &text,
        window,
        cx,
    );
    true
}

/// Where the formula begins of which `sheet` shows only the first rows.
fn formula_shown_in_part(
    sheet: &Sheet,
    markers: Option<&MarkerSet>,
    text: &MultiBufferSnapshot,
) -> Option<Anchor> {
    sheet.shown_rows?;
    let from = sheet.first_covered(text);
    let formula = markers?.blocks.iter().find(|marker| {
        matches!(marker.kind, BlockRenderKind::Math { .. })
            && marker.range.end.to_offset(text).0 == from
    })?;
    Some(formula.range.start)
}

fn conservative_sheet(from: usize, text: &MultiBufferSnapshot) -> Sheet {
    Sheet {
        from: text.anchor_after(MultiBufferOffset(from)),
        shown_rows: None,
        conservative: true,
        is_lent: false,
    }
}

fn first_piece_end(text: &str) -> Option<usize> {
    use pulldown_cmark::{Event, Options, Parser, Tag};

    // The fallback is needed before the note's syntax tree or preview is ready.
    let body = crate::embeds::without_properties(text);
    let options = Options::ENABLE_TABLES | Options::ENABLE_MATH;
    let mut pieces = Parser::new_ext(body, options)
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::List(_)) => None,
            Event::Start(Tag::HtmlBlock)
                if body[range.clone()].trim_start().starts_with("<!--") =>
            {
                None
            }
            Event::Start(_) | Event::Rule => Some(range),
            _ => None,
        });
    let first = pieces.next()?;
    pieces.find(|piece| piece.start >= first.end)?;
    let first = text.len() - body.len() + first.end;
    Some(text[..first].trim_end().len())
}

/// Keeps the derivation covered until live preview can safely render the saved rows.
pub(crate) fn finish_restore(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(markers) = markers(editor) else {
        return;
    };
    let Some((start, partial)) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.restoring_sheet.take())
    else {
        return;
    };
    let text = editor.buffer().read(cx).snapshot(cx);
    let from = partial.first_covered(&text);
    let start = start.to_offset(&text);
    let proven = markers.blocks.iter().any(|marker| {
        marker.range.start.to_offset(&text) == start
            && marker.range.end.to_offset(&text).0 == from
            && !marker.held
            && partial.covered_math(marker, &text, cx).is_some()
    });
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        if proven {
            addon.sheet = Some(partial);
        } else if start.0 == 0 {
            addon.sheet = first_piece_end(&text.text()).map(|from| conservative_sheet(from, &text));
        }
    }
}

/// What live preview hides.
fn hidden_ranges(markers: &MarkerSet, snapshot: &MultiBufferSnapshot) -> Vec<Range<usize>> {
    markers
        .inline
        .iter()
        .filter(|marker| {
            matches!(
                marker.kind,
                InlineKind::Hide { .. } | InlineKind::LineBreak { .. }
            )
        })
        .map(|marker| {
            marker.range.start.to_offset(snapshot).0..marker.range.end.to_offset(snapshot).0
        })
        .collect()
}

/// The pieces that start at `from` or later, each without the lines after it
/// that show nothing. One that is hidden whole shows nothing when it is
/// uncovered, so it is left out.
fn pieces_below<'a>(
    from: usize,
    text: &'a str,
    hidden: &'a [Range<usize>],
    markers: &MarkerSet,
    snapshot: &MultiBufferSnapshot,
) -> impl Iterator<Item = Range<usize>> + use<'a> {
    pieces(text, &block_ranges(markers, snapshot))
        .into_iter()
        .filter(move |piece| piece.start >= from)
        .map(move |piece| piece.start..last_line_end(text, &piece, hidden))
        .filter(move |piece| !is_within_any(piece, hidden))
}

fn is_within_any(piece: &Range<usize>, ranges: &[Range<usize>]) -> bool {
    ranges
        .iter()
        .any(|range| range.start <= piece.start && piece.end <= range.end)
}

/// Whether moving down would go under the sheet. All the rows of a widget are
/// one stop, and clipping skips them as the motion does.
fn is_on_last_row(editor: &Editor, cx: &mut Context<Editor>) -> bool {
    let snapshot = editor.display_snapshot(cx);
    let row = editor
        .selections
        .newest::<Point>(&snapshot)
        .end
        .to_display_point(&snapshot)
        .row();
    let below = DisplayPoint::new(DisplayRow(row.0 + 1), 0);
    snapshot.clip_point(below, Bias::Right).row() <= row
}

/// The covered text is all on the far side of one display column, at the end
/// of the last line showing, so moving or clicking there can put a selection
/// at the end of the note. Typing would then write there instead of where the
/// cursor is drawn. A selection that starts among the covered text is a jump
/// to it, from a search or a link, and that asks to see it.
fn follow_selections(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if !keeps_page_drawn(editor)
        && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
    {
        // Coming back to the last piece is not uncovering it.
        addon.last_piece = None;
    }
    let cursor = editor.selections.newest_anchor().head();
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon
            .uncovered_piece
            .take_if(|piece| piece.cursor != cursor);
    }
    // A note that is written again puts its cursor back before the sheet has been carried over, and
    // until then its boundary is in a text that is gone. No reader has jumped.
    if is_behind(editor, cx) && is_text_from_elsewhere(editor, cx) {
        return;
    }
    let Some(sheet) = sheet(editor) else {
        return;
    };
    // Initial cursor restoration must not lift a provisional cover.
    if editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.restoring_sheet.is_some())
        || editor.selections.pending_anchor().is_some()
    {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let from = sheet.from.to_offset(&snapshot);
    let blank = snapshot
        .chars_at(from)
        .take_while(|character| character.is_whitespace())
        .map(char::len_utf8)
        .sum::<usize>();
    let covered = MultiBufferOffset(from.0 + blank)..snapshot.len();
    let covered_rows = sheet
        .shown_rows
        .and_then(|shown_rows| {
            let markers = markers(editor)?;
            let derivation =
                Derivation::ending_at(from.0, &markers, &snapshot.text(), &snapshot, cx)?;
            let (start, _) = derivation.after(shown_rows)?;
            Some(MultiBufferOffset(start)..from)
        })
        .unwrap_or(from..from);
    let jumped = editor
        .selections
        .disjoint_anchors()
        .iter()
        .any(|selection| {
            let start = selection.start.to_offset(&snapshot);
            // With the whole note covered, zero is the only place left for the cursor.
            let at_top = start.0 == 0 && selection.end.to_offset(&snapshot).0 == 0;
            (!at_top && covered.contains(&start)) || covered_rows.contains(&start)
        });
    if jumped {
        lift_sheet(editor, window, cx);
    } else {
        keep_selections_before(editor, from.0, window, cx);
    }
}

/// Where the first text under the sheet starts. In a derivation that shows only
/// some of its rows, that is the first of the others. `None` without a sheet.
pub fn covered_from(editor: &Editor, cx: &mut App) -> Option<Point> {
    let sheet = sheet(editor)?;
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let from = sheet.from.to_offset(&snapshot);
    let covered_row = sheet.shown_rows.and_then(|shown_rows| {
        let markers = markers(editor)?;
        let derivation = Derivation::ending_at(from.0, &markers, &snapshot.text(), &snapshot, cx)?;
        let (start, _) = derivation.after(shown_rows)?;
        Some(start)
    });
    let start = covered_row.unwrap_or_else(|| {
        let blank = snapshot
            .chars_at(from)
            .take_while(|character| character.is_whitespace())
            .map(char::len_utf8)
            .sum::<usize>();
        from.0 + blank
    });
    Some(MultiBufferOffset(start).to_point(&snapshot))
}

/// The next formula under the sheet.
#[derive(Clone, Debug)]
pub struct CoveredFormula {
    /// All of the formula, with its dollar signs.
    pub range: Range<Anchor>,
    /// Its LaTeX without them.
    pub source: SharedString,
    /// Which of its rows comes out first, for a formula that comes out row by row.
    pub row: Option<usize>,
    /// How many times [`uncover_next`] uncovers something else before it.
    pub pieces_before: usize,
}

/// `None` without a sheet, and where there is no formula left under it.
pub fn covered_formula(editor: &Editor, cx: &mut App) -> Option<CoveredFormula> {
    let sheet = sheet(editor)?;
    let markers = markers(editor)?;
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let text = snapshot.text();
    let from = sheet.from.to_offset(&snapshot).0;
    let formula = |is_wanted: &dyn Fn(&Range<usize>) -> bool| {
        markers.blocks.iter().find_map(|marker| {
            let BlockRenderKind::Math { source } = &marker.kind else {
                return None;
            };
            let range =
                marker.range.start.to_offset(&snapshot).0..marker.range.end.to_offset(&snapshot).0;
            (!marker.held && is_wanted(&range))
                .then(|| (marker.range.clone(), SharedString::from(source.clone())))
        })
    };
    if let Some(row) = sheet.shown_rows
        && let Some((range, source)) = formula(&|range| range.end == from)
    {
        return Some(CoveredFormula {
            range,
            source,
            row: Some(row),
            pieces_before: 0,
        });
    }
    let hidden = hidden_ranges(&markers, &snapshot);
    let (pieces_before, range, source) = pieces_below(from, &text, &hidden, &markers, &snapshot)
        .enumerate()
        .find_map(|(index, piece)| {
            let (range, source) = formula(&|range| *range == piece)?;
            Some((index, range, source))
        })?;
    let end = range.end.to_offset(&snapshot).0;
    let row = Derivation::ending_at(end, &markers, &text, &snapshot, cx).map(|_| 0);
    Some(CoveredFormula {
        range,
        source,
        row,
        pieces_before,
    })
}

fn keep_selections_before(
    editor: &mut Editor,
    from: usize,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let from = MultiBufferOffset(from);
    let selections = editor.selections.disjoint_anchors();
    if selections
        .iter()
        .all(|selection| selection.end.to_offset(&snapshot) <= from)
    {
        return;
    }
    let ranges = selections
        .iter()
        .map(|selection| {
            selection.tail().to_offset(&snapshot).min(from)
                ..selection.head().to_offset(&snapshot).min(from)
        })
        .collect::<Vec<_>>();
    editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
        selections.select_ranges(ranges);
    });
}

/// Scrolls as little as it takes to show the piece the cursor starts, which
/// is the last thing on the page. One taller than the window shows its top.
/// On a page that is read, what lies over its edges stays there, while it gives
/// way to the cursor of somebody who writes.
fn scroll_to_piece(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(visible_rows) = editor.visible_line_count() else {
        return;
    };
    let snapshot = editor.display_snapshot(cx);
    let Range {
        start: top,
        end: bottom,
    } = piece_at_cursor(editor, &snapshot);
    let mut position = editor.scroll_position(cx);
    let scrolled = snapshot.visual_y_for_row(position.y);
    let (mut lowest, mut highest) = (bottom - visible_rows, top);
    if reading::is_reading(editor) {
        let line_height = reading::line_height(editor, window, cx);
        let top_row = snapshot.row_for_visual_y(top);
        let covered = question_strip::covered_at(editor, top_row, line_height, cx);
        highest -= f64::from(covered / line_height);
        lowest += f64::from(page_layer::covered_foot(editor) / line_height);
    }
    let target = scrolled.max(lowest).min(highest).max(0.);
    if target != scrolled {
        position.y = snapshot.row_for_visual_y(target);
        editor.set_scroll_position(position, window, cx);
    }
    let piece = UncoveredPiece {
        cursor: editor.selections.newest_anchor().head(),
        height: bottom - top,
        scroll_top: editor.scroll_position(cx).y,
    };
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.uncovered_piece = Some(piece);
    }
}

/// From the row of the cursor to the end of the page.
fn piece_at_cursor(editor: &Editor, snapshot: &DisplaySnapshot) -> Range<f64> {
    let row = editor
        .selections
        .newest::<Point>(snapshot)
        .head()
        .to_display_point(snapshot)
        .row();
    let bottom = snapshot.visual_y_for_row(f64::from(snapshot.max_point().row().0) + 1.0);
    snapshot.visual_y_for_row(f64::from(row.0))..bottom
}

/// Scrolls again when the piece has another height than it had when it was
/// scrolled into view. What is above it can change as the reader likes, as
/// when a callout there is opened. Call it while a frame is drawn, once the widgets are
/// measured: nothing tells of a widget that gets another height there.
pub(crate) fn keep_piece_in_view(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let height_then = editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.uncovered_piece.as_ref())
            .filter(|piece| editor.selections.newest_anchor().head() == piece.cursor)
            .map(|piece| piece.height);
        let Some(height_then) = height_then else {
            return;
        };
        let piece = piece_at_cursor(editor, &editor.display_snapshot(cx));
        if (piece.end - piece.start - height_then).abs() > 0.01 {
            scroll_to_piece(editor, window, cx);
        }
    });
}

/// Where the reader has scrolled to is where the page stays.
fn leave_piece_when_scrolled(editor: &mut Editor, cx: &mut Context<Editor>) {
    let scroll_top = editor.scroll_position(cx).y;
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon
            .uncovered_piece
            .take_if(|piece| (piece.scroll_top - scroll_top).abs() > 0.01);
    }
}

/// A display formula of several rows that can be uncovered one at a time.
struct Derivation {
    /// The lines of the note the formula's widget stands in for.
    block: Range<usize>,
    /// Where each row starts in the note.
    row_starts: Vec<usize>,
}

impl Derivation {
    fn ending_at(
        end: usize,
        markers: &MarkerSet,
        text: &str,
        snapshot: &MultiBufferSnapshot,
        cx: &mut App,
    ) -> Option<Self> {
        let (block, source) = markers.blocks.iter().find_map(|marker| {
            let BlockRenderKind::Math { source } = &marker.kind else {
                return None;
            };
            // Its LaTeX shows, and a row of that is a line of the note.
            if marker.held {
                return None;
            }
            let block =
                marker.range.start.to_offset(snapshot).0..marker.range.end.to_offset(snapshot).0;
            (block.end == end).then_some((block, source))
        })?;
        let source_start = block.start + text.get(block.clone())?.find(source.as_str())?;
        let row_starts = math_render::row_starts(source)
            .into_iter()
            .map(|start| source_start + start)
            .collect::<Vec<_>>();
        // One that cannot be drawn with rows missing is uncovered whole.
        (row_starts.len() > 1 && typeset_covered(source, 1, cx).is_some())
            .then_some(Self { block, row_starts })
    }

    /// How many rows show when the one at `position` is the last, or `None`
    /// for all of them.
    fn rows_down_to(&self, position: usize, text: &str) -> Option<usize> {
        if !(self.block.start..=self.block.end).contains(&position) {
            return None;
        }
        // The indentation before a row is part of it.
        let rest = text.get(position..)?;
        let position = position + rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let shown_rows = self
            .row_starts
            .iter()
            .filter(|start| **start <= position)
            .count()
            .max(1);
        (shown_rows < self.row_starts.len()).then_some(shown_rows)
    }

    /// Where the row after the first `shown_rows` starts, and how many show
    /// once it does.
    fn after(&self, shown_rows: usize) -> Option<(usize, Option<usize>)> {
        let start = *self.row_starts.get(shown_rows)?;
        let shown_rows = shown_rows + 1;
        Some((
            start,
            (shown_rows < self.row_starts.len()).then_some(shown_rows),
        ))
    }
}

fn block_ranges(markers: &MarkerSet, snapshot: &MultiBufferSnapshot) -> Vec<Range<usize>> {
    markers
        .blocks
        .iter()
        .map(|block| block.range.start.to_offset(snapshot).0..block.range.end.to_offset(snapshot).0)
        .collect()
}

/// The end of the last line of a piece that shows something. An `^id` or a
/// comment on lines of its own can end a paragraph, and hiding it there would
/// leave an empty line at the edge of the sheet.
fn last_line_end(text: &str, piece: &Range<usize>, hidden: &[Range<usize>]) -> usize {
    let mut written = piece.start + text[piece.clone()].trim_end().len();
    while let Some(shown) = hidden
        .iter()
        .filter(|hidden| {
            (piece.start + 1..written).contains(&hidden.start) && written <= hidden.end
        })
        .find(|hidden| {
            text[..hidden.start].ends_with('\n') || text[hidden.start..].starts_with('\n')
        })
        .map(|hidden| text[piece.start..hidden.start].trim_end().len())
        .filter(|shown| *shown > 0)
    {
        written = piece.start + shown;
    }
    text[written..]
        .find('\n')
        .map_or(text.len(), |newline| written + newline)
}

/// Splits a note into what is uncovered at one press: a block of `blocks`
/// (sorted, and headings are among them), a list item with the lines nested
/// under it, or the text up to a blank line. Blank lines belong to the piece
/// before them, and frontmatter to the one after it.
pub(crate) fn pieces(text: &str, blocks: &[Range<usize>]) -> Vec<Range<usize>> {
    enum Open {
        Nothing,
        Block,
        Text,
        Item { indent: usize },
    }

    let frontmatter_end = suzuri_note_text::properties(text).map_or(0, |range| range.end);

    let mut starts = Vec::new();
    let mut open = Open::Nothing;
    let mut after_blank = true;
    let mut block_end = frontmatter_end;
    let mut blocks = blocks.iter().peekable();
    let mut line_start = 0;
    for line in text.split_inclusive('\n') {
        let start = line_start;
        line_start += line.len();
        if start < block_end {
            continue;
        }
        while blocks.next_if(|block| block.end < start).is_some() {}
        let block = blocks.next_if(|block| block.start <= start);
        if block.is_none() && line.trim().is_empty() {
            after_blank = true;
            continue;
        }
        if let Some(block) = block {
            block_end = block.end;
        }
        let indent = line
            .chars()
            .map_while(|character| match character {
                ' ' => Some(1),
                '\t' => Some(4),
                _ => None,
            })
            .sum::<usize>();
        // A block nested in an item is one of its lines.
        let nested = matches!(open, Open::Item { indent: item } if indent >= item + 2);
        let follows_text = !after_blank && matches!(open, Open::Text | Open::Item { .. });
        after_blank = false;
        if nested {
            continue;
        }
        let item = list_marker(line).filter(|marker| {
            marker.interrupts_paragraph || !follows_text || matches!(open, Open::Item { .. })
        });
        let continues = follows_text && block.is_none() && item.is_none();
        if continues {
            continue;
        }
        starts.push(start);
        open = if item.is_some() {
            Open::Item { indent }
        } else if block.is_some() {
            Open::Block
        } else {
            Open::Text
        };
    }

    // What comes before the first piece, blank lines and frontmatter, is
    // part of it.
    match starts.first_mut() {
        Some(first) => *first = 0,
        None if !text.is_empty() => starts.push(0),
        None => {}
    }
    let ends = starts
        .iter()
        .skip(1)
        .copied()
        .chain([text.len()])
        .collect::<Vec<_>>();
    starts
        .into_iter()
        .zip(ends)
        .map(|(start, end)| start..end)
        .collect()
}

pub(crate) struct ListMarker {
    /// Whether it starts a list right under a line of text. A line of prose
    /// that happens to open with `1987.` does not.
    interrupts_paragraph: bool,
}

pub(crate) fn list_marker(line: &str) -> Option<ListMarker> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix(['-', '*', '+']) {
        // `- - -` is a rule.
        let is_rule = line.starts_with(['-', '*'])
            && line
                .chars()
                .all(|character| character.is_whitespace() || line.starts_with(character));
        let is_marker = rest.is_empty() || rest.starts_with([' ', '\t']) && !is_rule;
        return is_marker.then_some(ListMarker {
            interrupts_paragraph: !rest.is_empty(),
        });
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line[digits..].strip_prefix(['.', ')'])?;
    ((1..=9).contains(&digits) && (rest.is_empty() || rest.starts_with([' ', '\t']))).then_some(
        ListMarker {
            interrupts_paragraph: &line[..digits] == "1" && !rest.is_empty(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::pieces;
    use std::ops::Range;

    /// Splits `text`, with `blocks` found by what they hold, and gives each
    /// piece's text.
    fn split<'a>(text: &'a str, blocks: &[&str]) -> Vec<&'a str> {
        let mut searched = 0;
        let blocks = blocks
            .iter()
            .map(|block| {
                let start = searched + text[searched..].find(block).expect("a block of the text");
                searched = start + block.len();
                start..searched
            })
            .collect::<Vec<Range<usize>>>();
        let ranges = pieces(text, &blocks);
        assert_eq!(ranges.first().map_or(0, |piece| piece.start), 0);
        assert_eq!(ranges.last().map_or(0, |piece| piece.end), text.len());
        assert!(ranges.windows(2).all(|pair| pair[0].end == pair[1].start));
        ranges.into_iter().map(|piece| &text[piece]).collect()
    }

    #[test]
    fn a_paragraph_runs_to_a_blank_line() {
        assert_eq!(
            split("one\ntwo\n\nthree\n\n\nfour", &[]),
            ["one\ntwo\n\n", "three\n\n\n", "four"]
        );
        assert_eq!(split("\n\none\n", &[]), ["\n\none\n"]);
        assert_eq!(split("", &[]), Vec::<&str>::new());
        assert_eq!(split("\n\n", &[]), ["\n\n"]);
    }

    #[test]
    fn a_heading_is_a_piece() {
        assert_eq!(
            split("intro\n# One\ntext\n\n## Two\n", &["# One", "## Two"]),
            ["intro\n", "# One\n", "text\n\n", "## Two\n"]
        );
    }

    #[test]
    fn a_list_item_keeps_its_nested_lines() {
        let text = "- one\n  - nested\n\n  more\n- two\nlazy\n\n1. three\n2) four\n\nafter\n";
        assert_eq!(
            split(text, &[]),
            [
                "- one\n  - nested\n\n  more\n",
                "- two\nlazy\n\n",
                "1. three\n",
                "2) four\n\n",
                "after\n"
            ]
        );
        let text = "- one\n  ```\n  code\n\n  code\n  ```\n- two\n```\ncode\n```\n";
        assert_eq!(
            split(text, &["  ```\n  code\n\n  code\n  ```", "```\ncode\n```"]),
            [
                "- one\n  ```\n  code\n\n  code\n  ```\n",
                "- two\n",
                "```\ncode\n```\n"
            ]
        );
    }

    #[test]
    fn a_list_can_start_right_under_text() {
        assert_eq!(
            split("so:\n- one\n- two\n", &[]),
            ["so:\n", "- one\n", "- two\n"]
        );
        let prose = "it was in\n1987. A year\n-5 degrees\n**bold**\n";
        assert_eq!(split(prose, &[]), [prose]);
    }

    #[test]
    fn a_block_is_a_piece_whatever_it_holds() {
        let fence = "```\n- a\n\n# b\n```";
        let callout = "> [!note] Title\n> body\n>\n> more";
        let table = "| a |\n| - |\n| 1 |";
        let rule = "* * *";
        let text = format!("text\n{fence}\n{callout}\n\n{table}\n{rule}\nend");
        assert_eq!(
            split(&text, &[fence, callout, table, rule]),
            [
                "text\n".to_string(),
                format!("{fence}\n"),
                format!("{callout}\n\n"),
                format!("{table}\n"),
                format!("{rule}\n"),
                "end".to_string(),
            ]
        );
    }

    #[test]
    fn frontmatter_belongs_to_the_first_piece() {
        let frontmatter = "---\ntitle: x\n---";
        let text = format!("{frontmatter}\n# One\n\ntext\n");
        assert_eq!(
            split(&text, &[frontmatter, "# One"]),
            [format!("{frontmatter}\n# One\n\n"), "text\n".to_string()]
        );
        // A note can open with a rule.
        assert_eq!(split("---\ntext", &["---"]), ["---\n", "text"]);
        assert_eq!(split(frontmatter, &[frontmatter]), [frontmatter]);
    }
}
