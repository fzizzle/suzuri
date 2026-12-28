//! What an arrow key, Backspace or Delete does at the edge of a drawn block.

use crate::{
    LivePreviewAddon,
    blocks::selection_offset_ranges,
    cell_steps,
    field_source::Asks,
    keys::{self, KeysAt},
    markers::BlockRenderKind,
    table_arrows,
    tables::parse_table_at,
};
use collections::HashSet;
use editor::{Editor, RowMotion, display_map::BlockId, display_map::CustomBlockId};
use gpui::{Action, App, Context, Subscription, WeakEntity, Window};
use language::{Selection, SelectionGoal};
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use std::{any::TypeId, ops::Range};
use text::Point;
use util::ResultExt as _;

pub(super) fn reveal_editable_blocks_toward(
    editor: &mut Editor,
    upward: bool,
    cx: &mut Context<Editor>,
) {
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
pub(super) struct Step {
    onward: bool,
    extends_selection: bool,
}

impl Step {
    pub(super) const ONWARD: Self = Self {
        onward: true,
        extends_selection: false,
    };
    pub(super) const BACK: Self = Self {
        onward: false,
        extends_selection: false,
    };

    pub(super) fn extending(self) -> Self {
        Self {
            extends_selection: true,
            ..self
        }
    }
}

pub(super) fn return_keys_on<A: Action>(
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> Subscription {
    let weak = cx.weak_entity();
    editor.register_action::<A>(move |_, _, cx| {
        weak.update(cx, |editor, cx| keys::set(editor, KeysAt::Note, cx))
            .log_err();
        cx.propagate();
    })
}

pub(super) fn step_past_edge_widget_on<A: Action>(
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
                keys::set(editor, KeysAt::Note, cx);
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
pub(super) fn motion_head(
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
pub(super) fn blocks_reached_by(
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
pub(super) fn delete_adjacent_to_block(
    weak_editor: &WeakEntity<Editor>,
    forward: bool,
    cx: &mut App,
) -> bool {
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
                    .filter(|block| !block.below)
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
        // The top of the window can be partway through a single tall
        // display row. Measure from there, including its fractional part.
        if selections.len() == 1
            && let Some(height) = editor.visible_line_count()
        {
            use editor::display_map::ToDisplayPoint as _;
            let map = editor.display_snapshot(cx);
            let cursor = editor
                .selections
                .newest_anchor()
                .head()
                .to_display_point(&map);
            let y = map.visual_y_for_row(cursor.row().0 as f64)
                - map.visual_y_for_row(editor.scroll_position(cx).y);
            if y + 1. <= 0. || y >= height {
                editor.request_autoscroll(editor::scroll::Autoscroll::fit(), cx);
                return true;
            }
        }
        cell_steps::change_note(editor, Asks::Control, cx, |note| {
            note.replace(deletions.into_iter().map(|deletion| {
                (
                    MultiBufferOffset(deletion.start)..MultiBufferOffset(deletion.end),
                    "",
                )
            }));
        })
        .ok();
        true
    })
}

/// Deletes a whole bracketed citation group when a single caret backspaces
/// at its end or forward-deletes at its start. A citation arrives as one
/// token through completion, so it should leave the same way; editing a key
/// letter by letter stays available by moving the cursor inside the group.
/// Returns false when no caret borders a group so the caller can propagate.
pub(super) fn delete_adjacent_citation(
    weak_editor: &WeakEntity<Editor>,
    forward: bool,
    cx: &mut App,
) -> bool {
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
        cell_steps::change_note(editor, Asks::Control, cx, |note| {
            note.replace([(deletion, "")]);
        })
        .ok();
        true
    })
}
