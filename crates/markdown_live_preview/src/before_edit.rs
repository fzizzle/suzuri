//! Puts source back on the page while a command edits or copies the note.
//!
//! The editor works out what a command changes from the rows on screen. A
//! hidden line is on the row of the line beside it, and all the lines of a
//! widget are in one place, so an edit beside either would take it along.
//!
//! A command can do that several times over for one key, so nothing is drawn
//! anew for it: the same widgets go back where they were.

use std::{
    any::TypeId,
    cell::Cell,
    ops::{Range, RangeInclusive},
    sync::Arc,
};

use collections::HashSet;
use editor::{
    Editor, RowMotion,
    actions::{
        Copy, CopyAndTrim, DuplicateLineDown, DuplicateLineUp, MoveLineDown, MoveLineUp, Redo,
        RedoSelection, SelectAllMatches, SelectNext, SelectPrevious, Undo, UndoSelection,
    },
    display_map::{BlockId, Concealment, CustomBlockId, DisplaySnapshot},
};
use gpui::{Action, Context, Subscription, Window};
use language::Selection;
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use text::Point;
use util::ResultExt as _;

use crate::{
    LivePreviewAddon, LivePreviewFoldTag,
    block_edge::{blocks_reached_by, motion_head},
    blocks::{
        AppliedBlock, apply_decorations, rows_intersect, selection_offset_ranges,
        selection_row_ranges,
    },
    comments, folds,
    markers::BlockRenderKind,
    sheet, still_page,
};

/// What of the page is source for now, until the command is done.
#[derive(Default)]
pub(crate) struct SourceForCommand {
    /// Which of [`LivePreviewAddon::applied_blocks`] are not on the page.
    taken_off: HashSet<CustomBlockId>,
    /// Which of [`crate::markers::MarkerSet::hidden`] show.
    shown: HashSet<Range<Anchor>>,
    are_concealments_changed: bool,
    is_restore_scheduled: bool,
    /// The row motion Vim is about to make, for its operator if it has one.
    motion: Cell<Option<RowMotion>>,
    /// The widgets that motion ends in. A command opens more than one
    /// transaction, and the first is before the motion.
    landed_on: Option<HashSet<CustomBlockId>>,
    /// The selections before a match or selection history command on a note with a card.
    pub(super) before_property_selection: Option<Arc<[Selection<Anchor>]>>,
    /// The selections before a command started choosing others in the source.
    before_choosing: Option<Arc<[Selection<Anchor>]>>,
    /// The selections the last command chose there. News of a selection can
    /// come long after it was made, so this stays until the next choice.
    chosen: Option<Arc<[Selection<Anchor>]>>,
}

impl SourceForCommand {
    /// Whether a pass has something to put back.
    pub(crate) fn is_on_the_page(&self) -> bool {
        !self.taken_off.is_empty() || !self.shown.is_empty() || self.are_concealments_changed
    }

    /// Whether a command chose `selections` with the source showing.
    fn is_choice(&self, selections: &[Selection<Anchor>]) -> bool {
        self.chosen.as_deref() == Some(selections)
            || self
                .before_choosing
                .as_deref()
                .is_some_and(|before| before != selections)
    }
}

/// How far from the selections a command can work.
enum Reach {
    /// These rows and what is hidden between them.
    Rows(Vec<Range<u32>>),
    /// The selections, and what their ends are in. The text that is typed
    /// over no selection stays on its line.
    Selections,
    /// Vim works out the motion of an operator later on.
    Page,
}

/// See [`editor::Addon::before_edit`]. Typing gets here too, for every key.
pub(crate) fn prepare_edit(
    editor: &mut Editor,
    command: Option<&dyn Action>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    sheet::prepare_edit(editor, window, cx);
    let Some(command) = command else {
        let reach = if editor.input_enabled() {
            Reach::Selections
        } else {
            Reach::Page
        };
        show_hidden_text(editor, &reach, false, cx);
        take_widgets_off(editor, &reach, cx);
        return;
    };
    let key = command;
    let command = key.as_any();
    let moves_lines = command.is::<MoveLineUp>() || command.is::<MoveLineDown>();
    if moves_lines || command.is::<DuplicateLineUp>() || command.is::<DuplicateLineDown>() {
        folds::leave_at_cursors(editor, window, cx);
    } else if !command.is::<Undo>() && !command.is::<Redo>() {
        // Those two can change the note at another place.
        folds::open_at_cursors(editor, Some(key), cx);
    }
    let reach = Reach::Rows(rows_in_reach_of_selections(editor, cx));
    show_hidden_text(editor, &reach, false, cx);
    if moves_lines {
        // A line moves past all of a widget, and takes one the cursor is on
        // along. Selected lines can still end where the next widget starts.
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let ends = selection_offset_ranges(editor, &snapshot)
            .into_iter()
            .filter(|selection| !selection.is_empty())
            .map(|selection| selection.end)
            .collect::<Vec<_>>();
        remove_widgets(
            editor,
            |block| ends.contains(&block.range.start.to_offset(&snapshot).0),
            cx,
        );
    } else {
        take_widgets_off(editor, &reach, cx);
    }
}

/// See [`editor::Addon::before_selection`]. Vim's visual mode selects source,
/// or a character would be all of a widget. It is no edit, so the sheet stays
/// where it is.
pub(crate) fn prepare_selection(editor: &mut Editor, cx: &mut Context<Editor>) {
    show_hidden_text(editor, &Reach::Page, true, cx);
    take_widgets_off(editor, &Reach::Page, cx);

    let selections = editor.selections.disjoint_anchors_arc();
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        let source = &mut addon.source_for_command;
        // Of a widget the motion ends in, the reader selects all.
        if source.landed_on.as_ref().is_none_or(HashSet::is_empty) {
            source.before_choosing.get_or_insert(selections);
        }
    }
    restore_page_after_command(editor, cx);
}

/// A selection can end inside the source of a table even though the
/// whole table is highlighted. Settle its anchors before a drag, an edit or
/// Copy can remove the widget and see a shorter range.
pub(crate) fn include_drawn_blocks(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if editor.selections.pending_anchor().is_some()
        || editor.selection_is_from_search()
        || editor
            .selections
            .disjoint_anchors()
            .iter()
            .all(|selection| selection.start == selection.end)
    {
        return;
    }
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    if addon.reading.on || addon.applied_blocks.is_empty() {
        return;
    }
    if addon
        .source_for_command
        .is_choice(editor.selections.disjoint_anchors())
    {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let mut selections = editor
        .selections
        .disjoint_anchors()
        .iter()
        .map(|selection| selection.map(|anchor| anchor.to_offset(&snapshot)))
        .collect::<Vec<_>>();
    let mut changed = false;
    for block in &addon.applied_blocks {
        if block.below || !block.kind.stays_drawn_when_selected() {
            continue;
        }
        let start = block.range.start.to_offset(&snapshot);
        let end = block.range.end.to_offset(&snapshot);
        for selection in &mut selections {
            if selection.is_empty() || selection.end <= start || selection.start >= end {
                continue;
            }
            // Two ends inside the same widget are one display point.
            // A character of its hidden source does not select the widget.
            if selection.start >= start && selection.end <= end {
                continue;
            }
            if selection.start > start || selection.end < end {
                selection.start = selection.start.min(start);
                selection.end = selection.end.max(end);
                changed = true;
            }
        }
    }
    if changed {
        editor.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
            s.select(selections)
        });
    }
}

pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> Vec<Subscription> {
    vec![
        show_source_before::<Copy>(editor, cx),
        show_source_before::<CopyAndTrim>(editor, cx),
        choosing_text::<SelectNext>(editor, cx),
        choosing_text::<SelectPrevious>(editor, cx),
        choosing_text::<SelectAllMatches>(editor, cx),
        choosing_text::<UndoSelection>(editor, cx),
        choosing_text::<RedoSelection>(editor, cx),
    ]
}

/// Matches and selection history choose exact text, even a single dash
/// at the edge of a drawn property card. Neither needs the page taken off.
fn choosing_text<A: Action>(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<A>(move |_, _, cx| {
        weak_editor
            .update(cx, |editor, cx| {
                let before = editor.selections.disjoint_anchors_arc();
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                    && addon
                        .applied_blocks
                        .iter()
                        .any(|block| matches!(block.kind, BlockRenderKind::Frontmatter))
                {
                    addon.source_for_command.before_property_selection = Some(before);
                    restore_page_after_command(editor, cx);
                }
            })
            .log_err();
        cx.propagate();
    })
}

fn show_source_before<A: Action>(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<A>(move |_, _, cx| {
        weak_editor
            .update(cx, |editor, cx| {
                // On a page a selected line inside a drawing means the whole
                // drawing. Leave it in place for the editor to include it.
                if editor.is_page() && editor.selections.line_mode() {
                    return;
                }
                let reach = Reach::Rows(rows_in_reach_of_selections(editor, cx));
                show_hidden_text(editor, &reach, true, cx);
                take_widgets_off(editor, &reach, cx);
            })
            .log_err();
        cx.propagate();
    })
}

/// Vim tells of a row motion before it knows what the motion is for.
pub(crate) fn remember_motion(
    addon: &LivePreviewAddon,
    motion: RowMotion,
    cx: &mut Context<Editor>,
) {
    addon.source_for_command.motion.set(Some(motion));
    let editor = cx.weak_entity();
    cx.defer(move |cx| {
        editor
            .update(cx, |editor, _| {
                if let Some(addon) = editor.addon::<LivePreviewAddon>() {
                    addon.source_for_command.motion.take();
                }
            })
            // The editor was closed by the command.
            .ok();
    });
}

fn take_widgets_off(editor: &mut Editor, reach: &Reach, cx: &mut Context<Editor>) {
    if editor
        .addon::<LivePreviewAddon>()
        .is_none_or(|addon| addon.applied_blocks.is_empty())
    {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    match reach {
        Reach::Rows(reached) => {
            let is_reached = |block: &AppliedBlock| {
                rows_intersect(
                    reached,
                    block.range.start.to_point(&snapshot).row,
                    block.range.end.to_point(&snapshot).row,
                )
            };
            remove_widgets(editor, is_reached, cx);
        }
        Reach::Selections => {
            let ends = selection_offset_ranges(editor, &snapshot)
                .into_iter()
                .flat_map(|selection| [selection.start, selection.end])
                .collect::<Vec<_>>();
            let holds_an_end = |block: &AppliedBlock| {
                let start = block.range.start.to_offset(&snapshot).0;
                let end = block.range.end.to_offset(&snapshot).0;
                !block.below && ends.iter().any(|offset| (start..=end).contains(offset))
            };
            remove_widgets(editor, holds_an_end, cx);
        }
        Reach::Page => {
            let landed_on = editor
                .addon::<LivePreviewAddon>()
                .and_then(|addon| addon.source_for_command.landed_on.clone())
                .unwrap_or_else(|| widgets_landed_on(editor, cx));
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.source_for_command.landed_on = Some(landed_on.clone());
            }
            restore_page_after_command(editor, cx);
            remove_widgets(editor, |block| !landed_on.contains(&block.block_id), cx);
        }
    }
}

/// The widgets the motion of Vim's operator ends in. To the reader each is the
/// next row, so the operator gets all of it.
fn widgets_landed_on(editor: &Editor, cx: &mut Context<Editor>) -> HashSet<CustomBlockId> {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return HashSet::default();
    };
    let motion = match addon.source_for_command.motion.get() {
        // The row after the last one is where the line break leads.
        Some(RowMotion::Linewise { rows }) => RowMotion::Linewise {
            rows: rows.saturating_sub(1),
        },
        Some(motion) => motion,
        None => return HashSet::default(),
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let selects_lines = editor.selections.line_mode();
    let selections = match motion {
        RowMotion::Vertical {
            row_delta,
            inclusive_selection: true,
            ..
        } => editor
            .selections
            .disjoint_anchors()
            .iter()
            .map(|selection| selection.map(|anchor| anchor.to_point(&snapshot)))
            .map(|selection| {
                let head = motion_head(&selection, true, &snapshot).row;
                (head, selection.tail().row, row_delta > 0)
            })
            .collect(),
        _ => Vec::new(),
    };
    // Drawn, a widget is one row, so a selection could not go on from one line
    // of it to the next, nor down out of it.
    let is_inside = |rows: &RangeInclusive<u32>| {
        selections.iter().any(|(head, tail, goes_down)| {
            rows.contains(head) && (*goes_down || (!selects_lines && rows.contains(tail)))
        })
    };
    let widgets = addon
        .applied_blocks
        .iter()
        .filter(|block| !block.below)
        .filter(|block| {
            let start = block.range.start.to_point(&snapshot).row;
            let rows = start..=block.range.end.to_point(&snapshot).row;
            // One line is one row either way.
            rows.end() > rows.start() && !is_inside(&rows)
        })
        .map(|block| (block.range.clone(), block.block_id))
        .collect();
    blocks_reached_by(motion, widgets, editor, cx)
        .into_iter()
        .collect()
}

fn remove_widgets(
    editor: &mut Editor,
    is_in_reach: impl Fn(&AppliedBlock) -> bool,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let in_reach = addon
        .applied_blocks
        .iter()
        .filter(|block| is_in_reach(block))
        .map(|block| block.block_id)
        .collect::<HashSet<_>>();
    if in_reach.is_empty() {
        return;
    }
    let display_snapshot = editor.display_snapshot(cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let mut widgets = HashSet::default();
    for block in &mut addon.applied_blocks {
        if in_reach.contains(&block.block_id)
            && let Some(on_page) = display_snapshot.block_for_id(BlockId::Custom(block.block_id))
        {
            // It was measured since it was made.
            block.properties.height = Some(on_page.height());
            widgets.insert(block.block_id);
        }
    }
    if widgets.is_empty() {
        return;
    }
    addon
        .source_for_command
        .taken_off
        .extend(widgets.iter().copied());
    editor.remove_blocks(widgets, None, cx);
    restore_page_after_command(editor, cx);
}

/// The next pass does this first, so that it finds the widgets it made.
pub(crate) fn put_widgets_back(editor: &mut Editor, cx: &mut Context<Editor>) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.source_for_command.shown.clear();
    let taken_off = std::mem::take(&mut addon.source_for_command.taken_off);
    if taken_off.is_empty() {
        return;
    }
    let (indices, properties): (Vec<_>, Vec<_>) = addon
        .applied_blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| {
            taken_off.contains(&block.block_id)
                // Nothing is left of one that was deleted.
                && block.range.start.to_offset(&snapshot) < block.range.end.to_offset(&snapshot)
        })
        .map(|(index, block)| (index, block.properties.clone()))
        .unzip();
    let block_ids = editor.insert_blocks(properties, None, cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    for (index, block_id) in indices.into_iter().zip(block_ids) {
        if let Some(block) = addon.applied_blocks.get_mut(index) {
            block.block_id = block_id;
        }
    }
}

/// With `uncovers_line_break`, the line break the sheet covers first shows as
/// well. All that is covered is otherwise at the end of the last line showing.
fn show_hidden_text(
    editor: &mut Editor,
    reach: &Reach,
    uncovers_line_break: bool,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let Some(markers) = addon.markers.clone() else {
        return;
    };
    let sheet = addon.sheet.clone().filter(|_| uncovers_line_break);
    if markers.hidden.is_empty() && sheet.is_none() {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let selected_rows;
    let reached = match reach {
        Reach::Rows(reached) => Some(reached),
        Reach::Selections => {
            if selection_offset_ranges(editor, &snapshot)
                .iter()
                .all(|selection| selection.is_empty())
            {
                return;
            }
            selected_rows = rows_in_reach_of_selections(editor, cx);
            Some(&selected_rows)
        }
        Reach::Page => None,
    };
    let shown = markers
        .hidden
        .iter()
        .filter(|range| {
            reached.is_none_or(|reached| {
                rows_intersect(
                    reached,
                    range.start.to_point(&snapshot).row,
                    range.end.to_point(&snapshot).row,
                )
            })
        })
        .cloned()
        .collect::<HashSet<_>>();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if addon.source_for_command.shown == shown && sheet.is_none() {
        return;
    }
    let mut concealments = addon
        .concealments
        .iter()
        .filter(|concealment| !shown.contains(&concealment.range))
        .cloned()
        .collect::<Vec<Concealment>>();
    addon.source_for_command.shown = shown;
    addon.source_for_command.are_concealments_changed = true;
    if let Some(sheet) = sheet
        && let Some(cover) = concealments
            .iter_mut()
            .find(|concealment| concealment.range.start == sheet.from)
    {
        let from = MultiBufferOffset(sheet.from.to_offset(&snapshot).0 + '\n'.len_utf8());
        cover.range.start = snapshot.anchor_after(from.min(snapshot.len()));
    }
    editor.set_concealments(TypeId::of::<LivePreviewFoldTag>(), concealments, cx);
    restore_page_after_command(editor, cx);
}

fn rows_in_reach_of_selections(editor: &Editor, cx: &mut Context<Editor>) -> Vec<Range<u32>> {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let hidden = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.markers.as_ref())
        .map(|markers| markers.hidden_offsets(&snapshot))
        .unwrap_or_default();
    let display_snapshot = editor.display_snapshot(cx);
    selection_row_ranges(editor, &snapshot)
        .into_iter()
        .map(|rows| {
            let rows = with_folded_rows(rows, &display_snapshot, &snapshot);
            rows_in_reach(rows, &hidden, &snapshot)
        })
        .collect()
}

/// What the reader folded away is on the row of the line before it.
fn with_folded_rows(
    rows: Range<u32>,
    display_snapshot: &DisplaySnapshot,
    snapshot: &MultiBufferSnapshot,
) -> Range<u32> {
    let end = Point::new(rows.end, snapshot.line_len(MultiBufferRow(rows.end)));
    display_snapshot
        .folds_in_range(Point::new(rows.start, 0)..end)
        .fold(rows, |rows, fold| {
            rows.start.min(fold.range.start.to_point(snapshot).row)
                ..rows.end.max(fold.range.end.to_point(snapshot).row)
        })
}

/// The first and last row a command can reach from `rows`. No command goes
/// further than the line beside the cursor's, but what is hidden beyond that
/// one is on its row.
fn rows_in_reach(
    rows: Range<u32>,
    hidden: &[Range<usize>],
    snapshot: &MultiBufferSnapshot,
) -> Range<u32> {
    let shows_something = |row: &u32| {
        let start = Point::new(*row, 0);
        let end = Point::new(*row, snapshot.line_len(MultiBufferRow(*row)));
        let line = snapshot.text_for_range(start..end).collect::<String>();
        let start = snapshot.point_to_offset(start).0;
        !comments::without_ranges(&line, start, hidden)
            .trim()
            .is_empty()
    };
    let last_row = snapshot.max_point().row;
    let above = (0..rows.start).rev().filter(shows_something).nth(1);
    let below = (rows.end + 1..=last_row).filter(shows_something).nth(1);
    above.map_or(0, |row| row + 1)..below.map_or(last_row, |row| row - 1)
}

/// Before the next frame is drawn. A command that turns out to have nothing to
/// do causes no pass of its own.
fn restore_page_after_command(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if std::mem::replace(&mut addon.source_for_command.is_restore_scheduled, true) {
        return;
    }
    let editor = cx.weak_entity();
    cx.defer(move |cx| {
        editor
            .update(cx, |editor, cx| {
                let selections = editor.selections.disjoint_anchors_arc();
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                    let source = &mut addon.source_for_command;
                    source.is_restore_scheduled = false;
                    if source.is_choice(&selections) {
                        source.chosen = Some(selections);
                    }
                    source.before_choosing = None;
                    source.shown.clear();
                    source.landed_on = None;
                    if std::mem::take(&mut source.are_concealments_changed) {
                        let owner = TypeId::of::<LivePreviewFoldTag>();
                        let concealments = addon.concealments.clone();
                        editor.set_concealments(owner, concealments, cx);
                    }
                }
                // Putting a widget back gives it a new block id. Even a
                // copy that leaves the selection alone must register its
                // reading inset and height under that id before drawing.
                let putting_back = editor
                    .addon::<LivePreviewAddon>()
                    .is_some_and(|addon| !addon.source_for_command.taken_off.is_empty());
                if putting_back || still_page::selections_need_a_pass(editor, cx) {
                    apply_decorations(editor, cx);
                }
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                    addon.source_for_command.before_property_selection = None;
                }
            })
            // The editor was closed by the command.
            .ok();
    });
}

/// Enter in source, outside the closing signs of a link or display formula.
pub(super) fn newline_after_pair(
    editor: &mut Editor,
    snapshot: &MultiBufferSnapshot,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if editor.read_only(cx)
        || editor.selections.pending_anchor().is_some()
        || !still_page::selections_open_source(editor)
        || !markdown_writing::is_markdown(editor, cx)
    {
        return false;
    }
    let mut selections = editor
        .selections
        .disjoint_anchors()
        .iter()
        .map(|selection| selection.map(|anchor| anchor.to_offset(snapshot)))
        .collect::<Vec<_>>();
    let mut moved = false;
    for selection in &mut selections {
        if !selection.is_empty() {
            continue;
        }
        let at = selection.head();
        let Some(inside) = editor.auto_close_start(selection.id, at, snapshot) else {
            continue;
        };
        let row = at.to_point(snapshot).row;
        let end = Point::new(row, snapshot.line_len(MultiBufferRow(row))).to_offset(snapshot);
        let has_label = inside.0 >= 2 && inside < at;
        let wiki = has_label
            && end == at + 2usize
            && snapshot.contains_str_at(inside - 2, "[[")
            && snapshot.contains_str_at(at, "]]")
            && editor.auto_close_start(selection.id, at + 1usize, snapshot) == Some(inside - 1);
        let link = has_label
            && end == at + 1usize
            && snapshot.contains_str_at(inside - 2, "](")
            && snapshot.contains_str_at(at, ")");
        if wiki
            || link
            || (crate::open_row::after_closers(editor, snapshot, selection.id, at, end) == end
                && in_formula(at, end, snapshot, None))
        {
            selection.collapse_to(end, language::SelectionGoal::None);
            moved = true;
        }
    }
    if moved {
        editor.finalize_last_transaction(cx);
        editor.transact(window, cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |s| s.select(selections));
            if !markdown_writing::newline(editor, window, cx) {
                editor.newline(&editor::actions::Newline, window, cx);
            }
        });
        editor.finalize_last_transaction(cx);
    }
    moved
}

pub(super) fn in_formula(
    at: MultiBufferOffset,
    end: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
    interval_end: Option<&str>,
) -> bool {
    let mut node = snapshot.syntax_ancestor(at..at).map(|(node, _)| node);
    while let Some(here) = node {
        if matches!(
            here.kind(),
            "fenced_code_block" | "indented_code_block" | "html_block" | "code_span"
        ) {
            return false;
        }
        node = here.parent();
    }
    let point = at.to_point(snapshot);
    let mut first = point.row;
    while first > 0 && snapshot.line_len(MultiBufferRow(first - 1)) > 0 {
        first -= 1;
    }
    let lines: String = snapshot
        .text_for_range(Point::new(first, 0)..end.to_point(snapshot))
        .collect();
    if !crate::display_lines::unclosed_displays(&lines).is_empty() {
        return true;
    }
    let line = lines.rsplit('\n').next().unwrap_or_default();
    let column = point.column as usize;
    let inside = |line: &str| {
        crate::tables::cell_math_ranges(line)
            .iter()
            .any(|(span, _)| span.contains(&column))
    };
    // The interval may be typed before the sign that closes the inline formula.
    inside(line)
        || interval_end.is_some_and(|sign| {
            let (before, after) = line.split_at(column);
            ["$", r"\)"]
                .into_iter()
                .any(|close| inside(&format!("{before}{sign}{close}{after}")))
        })
}
