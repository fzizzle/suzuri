//! What the keys do in the open row. All that is not here goes on to the editor.

use editor::{
    Editor, SelectionEffects,
    actions::{
        Backspace, Backtab, Cancel, Delete, MoveLeft, MoveRight, MoveToBeginningOfLine,
        MoveToEndOfLine, MoveToNextWordEnd, MoveToPreviousWordStart, Newline, Paste, SelectLeft,
        SelectRight, SelectToBeginningOfLine, SelectToEndOfLine, SelectToNextWordEnd,
        SelectToPreviousWordStart, Tab,
    },
    display_map::ToDisplayPoint as _,
    movement,
};
use gpui::{Action, Context, EntityInputHandler as _, Subscription, Window};
use markdown_writing::{NextRow, Offer};
use math_render::RowEdit;
use multi_buffer::{
    MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use text::{Point, Selection, SelectionGoal};
use zed_actions::editor::{MoveDown, MoveUp};

use super::{Carried, OpenFormula, PlaceInNote, Selected, WrittenPair, is_on, selected};
use crate::{LivePreviewAddon, markers::BlockRenderKind};

/// The listeners that come before all others of the note.
pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> Vec<Subscription> {
    vec![
        on_move::<MoveLeft>(editor, cx, |editor, window, cx| {
            step(editor, Step::Sign, false, false, window, cx)
        }),
        on_move::<MoveRight>(editor, cx, |editor, window, cx| {
            step(editor, Step::Sign, true, false, window, cx)
        }),
        on_move::<SelectLeft>(editor, cx, |editor, window, cx| {
            step(editor, Step::Sign, false, true, window, cx)
        }),
        on_move::<SelectRight>(editor, cx, |editor, window, cx| {
            step(editor, Step::Sign, true, true, window, cx)
        }),
        on_move::<MoveToPreviousWordStart>(editor, cx, |editor, window, cx| {
            step(editor, Step::Term, false, false, window, cx)
        }),
        on_move::<MoveToNextWordEnd>(editor, cx, |editor, window, cx| {
            step(editor, Step::Term, true, false, window, cx)
        }),
        on_move::<SelectToPreviousWordStart>(editor, cx, |editor, window, cx| {
            step(editor, Step::Term, false, true, window, cx)
        }),
        on_move::<SelectToNextWordEnd>(editor, cx, |editor, window, cx| {
            step(editor, Step::Term, true, true, window, cx)
        }),
        on_move::<MoveToBeginningOfLine>(editor, cx, |editor, window, cx| {
            step(editor, Step::Row, false, false, window, cx)
        }),
        on_move::<MoveToEndOfLine>(editor, cx, |editor, window, cx| {
            step(editor, Step::Row, true, false, window, cx)
        }),
        on_move::<SelectToBeginningOfLine>(editor, cx, |editor, window, cx| {
            step(editor, Step::Row, false, true, window, cx)
        }),
        on_move::<SelectToEndOfLine>(editor, cx, |editor, window, cx| {
            step(editor, Step::Row, true, true, window, cx)
        }),
        on_move::<MoveUp>(editor, cx, |editor, window, cx| {
            go_to_row_beside(editor, false, window, cx)
                || enter_from_text(editor, false, window, cx)
        }),
        on_move::<MoveDown>(editor, cx, |editor, window, cx| {
            go_to_row_beside(editor, true, window, cx) || enter_from_text(editor, true, window, cx)
        }),
        on_edit::<Tab>(editor, cx, |editor, window, cx| {
            go_along_rows(editor, true, window, cx)
        }),
        on_edit::<Backtab>(editor, cx, |editor, window, cx| {
            go_along_rows(editor, false, window, cx)
        }),
        on_edit::<Newline>(editor, cx, start_next_row),
        on_edit::<Paste>(editor, cx, paste_over_carried),
        on_edit::<Backspace>(editor, cx, delete_back),
        on_edit::<Delete>(editor, cx, delete_onward),
        {
            let weak_editor = cx.weak_entity();
            editor.register_action::<Cancel>(move |_, window, cx| {
                let left = weak_editor
                    .update(cx, |editor, cx| {
                        // A list of completions is over the row, and closed first.
                        crate::keys::table(editor).is_none()
                            && !editor.context_menu_visible()
                            && leave(editor, window, cx)
                    })
                    .unwrap_or(false);
                if !left {
                    cx.propagate();
                }
            })
        },
    ]
}

type Handler = fn(&mut Editor, &mut Window, &mut Context<Editor>) -> bool;

fn on_move<A: Action>(
    editor: &mut Editor,
    cx: &mut Context<Editor>,
    handler: Handler,
) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<A>(move |_, window, cx| {
        let moved = weak_editor
            .update(cx, |editor, cx| {
                let moved = handler(editor, window, cx);
                if moved {
                    // A step within one row may send no selection event.
                    crate::keys::set(editor, crate::keys::KeysAt::Note, cx);
                }
                moved
            })
            .unwrap_or(false);
        if !moved {
            cx.propagate();
        }
    })
}

fn on_edit<A: Action>(
    editor: &mut Editor,
    cx: &mut Context<Editor>,
    handler: Handler,
) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<A>(move |action, window, cx| {
        let edited = weak_editor
            .update(cx, |editor, cx| {
                !editor.refuses_command(action, window, cx) && handler(editor, window, cx)
            })
            .unwrap_or(false);
        if !edited {
            cx.propagate();
        }
    })
}

fn open(editor: &Editor) -> Option<&OpenFormula> {
    editor.addon::<LivePreviewAddon>()?.open_row.open()
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Sign,
    Term,
    Row,
}

/// Puts the cursor in a row, and keeps what was selected if `extends`.
fn go_to(
    editor: &mut Editor,
    row: usize,
    offset: usize,
    extends: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(formula) = open(editor) else {
        return;
    };
    let head = MultiBufferOffset(formula.offset_in_note(row, offset, &snapshot));
    let tail = if extends {
        MultiBufferOffset(formula.offset_in_note(formula.open, formula.tail, &snapshot))
    } else {
        head
    };
    move_selection(
        editor,
        tail,
        head,
        SelectionEffects::no_scroll(),
        window,
        cx,
    );
    show_open_row(editor, cx);
}

fn show_open_row(editor: &mut Editor, cx: &mut Context<Editor>) {
    let cursor = editor.selections.newest_anchor().head();
    crate::reading::show_line(editor, cursor, None, cx);
}

/// Moves the one selection without making another of it: the editor keeps the brackets it closed
/// itself by the selection they were typed with, and would write them a second time. It is set also
/// where its offset stays, or it could stay tied to text that was deleted, and the mark of a dead
/// key would not be replaced.
fn move_selection(
    editor: &mut Editor,
    tail: MultiBufferOffset,
    head: MultiBufferOffset,
    effects: SelectionEffects,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    editor.change_selections(effects, window, cx, |selections| {
        let id = selections.newest_anchor().id;
        selections.select(vec![Selection {
            id,
            start: tail.min(head),
            end: tail.max(head),
            reversed: head < tail,
            goal: SelectionGoal::None,
        }]);
    });
}

fn step(
    editor: &mut Editor,
    step: Step,
    is_onward: bool,
    extends: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(formula) = open(editor) else {
        return false;
    };
    let Some(row) = formula.rows.get(formula.open) else {
        return false;
    };
    let (head, tail) = (formula.head, formula.tail);
    if step == Step::Sign && !extends && head != tail {
        let edge = if is_onward {
            head.max(tail)
        } else {
            head.min(tail)
        };
        go_to(editor, formula.open, edge, false, window, cx);
        return true;
    }
    let stops = match (step, row.certain_drawing()) {
        (Step::Row, _) => vec![0, row.text.trim_end().len()],
        (Step::Sign, Some(drawing)) => drawing.stops(),
        (Step::Term, Some(drawing)) => {
            let mut stops = vec![0];
            stops.extend(drawing.relation().map(|(sign, _)| sign.end));
            stops.extend(drawing.term_signs().into_iter().map(|sign| sign.end));
            stops.push(row.text.trim_end().len());
            stops.sort_unstable();
            stops.dedup();
            stops
        }
        // Letter by letter through what is not drawn.
        (_, None) => row
            .text
            .char_indices()
            .map(|(offset, _)| offset)
            .chain([row.text.len()])
            .collect(),
    };
    let next = if is_onward {
        stops.into_iter().find(|stop| *stop > head)
    } else {
        stops.into_iter().rfind(|stop| *stop < head)
    };
    let open = formula.open;
    let last = formula.rows.len().saturating_sub(1);
    let end_above = open
        .checked_sub(1)
        .and_then(|above| formula.rows.get(above))
        .map(|row| row.text.len());
    match next {
        Some(offset) => go_to(editor, open, offset, extends, window, cx),
        // Beyond the end of a row is the next one, as in any text.
        None if extends || step == Step::Row => {}
        None if is_onward && open < last => go_to(editor, open + 1, 0, false, window, cx),
        None if is_onward => return leave_to(editor, true, window, cx),
        None => match end_above {
            Some(end) => go_to(editor, open - 1, end, false, window, cx),
            None => return leave_to(editor, false, window, cx),
        },
    }
    true
}

fn go_to_row_beside(
    editor: &mut Editor,
    is_down: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(formula) = open(editor) else {
        return false;
    };
    let target = if is_down {
        Some(formula.open + 1).filter(|row| *row < formula.rows.len())
    } else {
        formula.open.checked_sub(1)
    };
    let Some(target) = target else {
        return leave_by_line(editor, is_down, window, cx);
    };
    let offset = formula.offset_beside(target);
    go_to(editor, target, offset, false, window, cx);
    true
}

/// Tab and Shift+Tab: to the end of the row below or above, and from the last row or the first out
/// into the text, as from the cells of a table. Nothing is written.
fn go_along_rows(
    editor: &mut Editor,
    is_down: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(formula) = open(editor) else {
        return false;
    };
    let target = if is_down {
        Some(formula.open + 1)
    } else {
        formula.open.checked_sub(1)
    };
    let beside = target.and_then(|target| Some((target, formula.rows.get(target)?.text.len())));
    match beside {
        Some((row, end)) => {
            go_to(editor, row, end, false, window, cx);
            true
        }
        None => leave_to(editor, is_down, window, cx),
    }
}

impl OpenFormula {
    /// Where in the row `target` the cursor comes to stand when it goes there from the open one.
    fn offset_beside(&self, target: usize) -> usize {
        let (Some(from), Some(to)) = (self.rows.get(self.open), self.rows.get(target)) else {
            return 0;
        };
        let Some(above) = from.drawing.as_deref() else {
            return to.text.len();
        };
        let x = above
            .caret(self.head)
            .map(|caret| caret.x_em)
            .unwrap_or(above.right_em)
            + from.x_em;
        match self.drawing_of(target) {
            Some((drawing, left)) => drawing.place_beside(above, self.head, x - left),
            None => to.text.len(),
        }
    }
}

/// Up from the first row or down from the last: into the text, straight above or below.
fn leave_by_line(
    editor: &mut Editor,
    is_down: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(formula) = open(editor) else {
        return false;
    };
    let range = formula.widget.clone();
    let cursor_x = formula.motion.borrow().cursor_in_text;
    let scroll = formula.scroll_before_unwritten(editor, cx);
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    let details = editor.text_layout_details(window, cx);
    let goal = cursor_x.map_or(SelectionGoal::None, |x| {
        SelectionGoal::HorizontalPosition(f64::from(x).max(0.))
    });
    let (to, goal) = if is_down {
        let end = range.end.to_display_point(&map);
        movement::down(&map, end, goal, false, &details)
    } else {
        let start = range.start.to_display_point(&map);
        movement::up(&map, start, goal, false, &details)
    };
    let place = to.to_offset(&map, text::Bias::Left);
    let is_inside =
        range.start.to_offset(snapshot) <= place && place <= range.end.to_offset(snapshot);
    if is_inside {
        return leave_to(editor, is_down, window, cx);
    }
    editor.change_selections(Default::default(), window, cx, |selections| {
        selections.move_with(&mut |_, selection| selection.collapse_to(to, goal));
    });
    restore_scroll(editor, scroll, window, cx);
    true
}

/// Escape: the row closes, and the cursor is in the text behind the formula.
fn leave(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    open(editor).is_some() && leave_to(editor, true, window, cx)
}

/// Puts the cursor on the line behind the formula, or before it. If there is none on that side it
/// is the other one, and if there is none at all it is behind the closing dollars.
fn leave_to(
    editor: &mut Editor,
    is_onward: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(formula) = open(editor) else {
        return false;
    };
    let scroll = formula.scroll_before_unwritten(editor, cx);
    let first = formula.widget.start.to_point(&snapshot).row;
    let last = formula.widget.end.to_point(&snapshot).row;
    let behind = (last < snapshot.max_point().row).then(|| Point::new(last + 1, 0));
    let before = first
        .checked_sub(1)
        .map(|row| Point::new(row, snapshot.line_len(MultiBufferRow(row))));
    let place = if is_onward {
        behind.or(before)
    } else {
        before.or(behind)
    };
    let place = place.unwrap_or_else(|| formula.range.end.to_point(&snapshot));
    let effects = if scroll.is_some() {
        SelectionEffects::no_scroll()
    } else {
        crate::clicked_in_sight()
    };
    editor.change_selections(effects, window, cx, |selections| {
        selections.select_ranges([place..place]);
    });
    restore_scroll(editor, scroll, window, cx);
    true
}

impl OpenFormula {
    /// Where the page was before Enter, if the row it made goes again.
    fn scroll_before_unwritten(&self, editor: &Editor, cx: &gpui::App) -> Option<gpui::Point<f64>> {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        self.unwritten_row(&snapshot)?;
        self.carried.as_ref().map(|carried| carried.scroll)
    }
}

fn restore_scroll(
    editor: &mut Editor,
    scroll: Option<gpui::Point<f64>>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if let Some(scroll) = scroll
        && scroll != editor.scroll_position(cx)
    {
        editor.set_scroll_position(scroll, window, cx);
    }
}

/// Down from the line above a formula opens its first row, and up from the line below its last.
fn enter_from_text(
    editor: &mut Editor,
    is_down: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if !is_on(editor, cx) {
        return false;
    }
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    let Some(Selected { tail, head }) = selected(editor, snapshot, cx) else {
        return false;
    };
    if tail != head {
        return false;
    }
    let cursor = MultiBufferOffset(head);
    let row = cursor.to_point(snapshot).row;
    let beside = if is_down {
        row.checked_add(1)
    } else {
        row.checked_sub(1)
    };
    let Some(beside) = beside else {
        return false;
    };
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return false;
    };
    let found = addon.applied_blocks.iter().find_map(|block| {
        let BlockRenderKind::Math { source } = &block.kind else {
            return None;
        };
        let edge = if is_down {
            block.range.start.to_point(snapshot).row
        } else {
            block.range.end.to_point(snapshot).row
        };
        (!block.below && !block.held && edge == beside)
            .then(|| (block.range.clone(), source.clone()))
    });
    let Some((range, source)) = found else {
        return false;
    };
    // On another line of a long paragraph the step stays in it.
    let line_edge = if is_down {
        Point::new(row, snapshot.line_len(MultiBufferRow(row)))
    } else {
        Point::new(row, 0)
    };
    if cursor.to_display_point(&map).row() != line_edge.to_display_point(&map).row() {
        return false;
    }
    let place = PlaceInNote::of(&range);
    let formula = OpenFormula::read(&place, &source.into(), snapshot, cx, |rows, _, _| {
        Some(if is_down { 0 } else { rows.len() - 1 })
    });
    let Some(formula) = formula else {
        return false;
    };
    let end = formula.rows[formula.open].text.len();
    let place = MultiBufferOffset(formula.offset_in_note(formula.open, end, snapshot));
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return false;
    };
    addon.open_row.add(formula, snapshot);
    editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
        selections.select_ranges([place..place]);
    });
    show_open_row(editor, cx);
    true
}

/// Only an unbroken run of signs supplied by the editor or the open row can
/// move Enter to the end. The cursor itself stays put until the edit begins.
pub(crate) fn after_closers(
    editor: &Editor,
    snapshot: &MultiBufferSnapshot,
    id: usize,
    cursor: MultiBufferOffset,
    end: MultiBufferOffset,
) -> MultiBufferOffset {
    let mut at = cursor;
    while at < end {
        if let Some((_, sign)) =
            open(editor).and_then(|formula| formula.written_pair(at.0, snapshot))
        {
            at += sign.len();
        } else if matches!(snapshot.chars_at(at).next(), Some('}' | ')' | ']'))
            && editor.auto_close_start(id, at, snapshot).is_some()
        {
            at += 1;
        } else {
            return cursor;
        }
    }
    if at == end { end } else { cursor }
}

/// Enter: a new row under this one that begins with what this one comes to, ready to be written
/// over.
fn start_next_row(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(formula) = open(editor) else {
        return crate::before_edit::newline_after_pair(editor, &snapshot, window, cx);
    };
    let selection = editor.selections.newest_anchor();
    let cursor = selection.head().to_offset(&snapshot);
    if selection.tail().to_offset(&snapshot) != cursor
        || formula.unwritten_row(&snapshot) == Some(formula.open)
    {
        return true;
    }
    let row = &formula.rows[formula.open];
    let end = row.text_start.to_offset(&snapshot) + row.text.len();
    let cursor = after_closers(editor, &snapshot, selection.id, cursor, end);
    let start = formula.source.start.to_offset(&snapshot).0;
    let Some(at) = cursor.0.checked_sub(start) else {
        return true;
    };
    let written: String = snapshot.text_for_range(formula.source.clone()).collect();
    let source = super::with_blank_quote_marks(&written, formula.quote_depth);
    let point = cursor.to_point(&snapshot);
    let line: String = snapshot
        .text_for_range(Point::new(point.row, 0)..point)
        .collect();
    let body = super::question_strip::unquoted(&line, formula.quote_depth)
        .1
        .trim_start_matches([' ', '\t']);
    let prefix = &line[..line.len() - body.len()];
    let Some(edit) = math_render::next_open_row(&source, at, prefix) else {
        return true;
    };
    editor.finalize_last_transaction(cx);
    let RowEdit::Carry {
        replace,
        insert,
        signs,
        end,
        environment,
    } = edit
    else {
        let newline = format!("\n{prefix}");
        let place = cursor.0..cursor.0;
        replace_range(editor, place, &newline, newline.len(), window, cx);
        editor.finalize_last_transaction(cx);
        return true;
    };
    let scroll = editor.scroll_position(cx);
    let inserted_at = start + replace.start;
    let replaced = MultiBufferOffset(inserted_at)..MultiBufferOffset(start + replace.end);
    let carried = insert[signs.start..end].to_string();
    let carried_signs = insert[signs.clone()].to_string();
    let carried_at = inserted_at + signs.start;

    let transaction = editor.transact(window, cx, |editor, window, cx| {
        editor.edit([(replaced, insert.as_str())], cx);
        let selected =
            MultiBufferOffset(inserted_at + signs.end)..MultiBufferOffset(inserted_at + end);
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([selected]);
        });
    });
    editor.finalize_last_transaction(cx);
    // A next row often starts with a bracket, which would otherwise be put around the text
    // instead of replacing it.
    editor.suspend_auto_surround();

    let offer = Offer {
        start: inserted_at,
        written: insert,
        replaced: written[replace].to_string(),
        signs,
        end,
        environment: environment.to_string(),
        transaction,
    };
    let Some(next_row) = NextRow::new(offer, editor, cx) else {
        return true;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(formula) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.open_row.open_mut())
    else {
        return true;
    };
    formula.carried = Some(Carried {
        next_row,
        text_start: snapshot.anchor_before(MultiBufferOffset(carried_at)),
        signs: carried_signs,
        text: carried,
        scroll,
    });
    show_open_row(editor, cx);
    true
}

/// Lets what Enter wrote give way to `typed`, if that has to stand in its place.
fn write_over_carried(
    editor: &mut Editor,
    typed: &str,
    write: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>),
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(formula) = open(editor) else {
        return false;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some((row, carried)) = formula.rows.get(formula.open).zip(formula.carried.as_ref()) else {
        return false;
    };
    let note_offset = |offset| formula.offset_in_note(formula.open, offset, &snapshot);
    let (start, end) = (note_offset(0), note_offset(row.text.len()));
    if !(start..=end).contains(&carried.next_row.own_start(&snapshot)) {
        return false;
    }
    let selected =
        note_offset(formula.tail.min(formula.head))..note_offset(formula.tail.max(formula.head));
    let next_row = carried.next_row.clone();
    next_row.make_way(typed, selected, end, write, editor, window, cx)
}

fn paste_over_carried(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    if open(editor).is_none_or(|formula| formula.carried.is_none()) {
        return false;
    }
    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        return false;
    };
    let write = |editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
        editor.paste(&Paste, window, cx)
    };
    write_over_carried(editor, &text, write, window, cx)
}

/// Whether an odd number of backslashes is before `index`.
fn is_escaped(text: &str, index: usize) -> bool {
    let before = &text[..index];
    (before.len() - before.trim_end_matches('\\').len()) % 2 == 1
}

fn delete_back(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(formula) = open(editor) else {
        return false;
    };
    let Some(row) = formula.rows.get(formula.open) else {
        return false;
    };
    let head = formula.head;
    if head != formula.tail {
        editor.backspace(&Backspace, window, cx);
        return true;
    }
    // A relation alone can be the reader's work.
    let is_nearly_empty = row.text.is_empty()
        || (formula.unwritten_row(&snapshot) == Some(formula.open)
            && matches!(row.text.trim(), "" | "=" | "&=" | "&"));
    if is_nearly_empty && head == row.text.len() {
        // The row goes with the row break before it.
        let above = formula
            .open
            .checked_sub(1)
            .and_then(|above| formula.rows.get(above));
        if let Some(above) = above {
            let from = above.text_start.to_offset(&snapshot).0 + above.text.len();
            let to = formula.offset_in_note(formula.open, row.text.len(), &snapshot);
            delete_range(editor, from..to, window, cx);
        } else if !row.text.is_empty() {
            editor.backspace(&Backspace, window, cx);
        }
        return true;
    }
    // Before the row is the break to the one above it.
    if head == 0 {
        return true;
    }
    let at = formula.offset_in_note(formula.open, head, &snapshot);
    if row.text[..head].ends_with('{') && formula.written_pair(at, &snapshot) == Some((at - 1, "}"))
    {
        delete_range(editor, at - 1..at + 1, window, cx);
    } else if row.text[..head].ends_with(r"\left(")
        && formula.written_pair(at, &snapshot) == Some((at - r"\left(".len(), WRITTEN_RIGHT))
    {
        delete_range(editor, at - 1..at + WRITTEN_RIGHT.len(), window, cx);
    } else {
        editor.backspace(&Backspace, window, cx);
    }
    true
}

fn delete_onward(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let Some(formula) = open(editor) else {
        return false;
    };
    let Some(row) = formula.rows.get(formula.open) else {
        return false;
    };
    // Behind the row is the break to the next one.
    if formula.head != formula.tail || formula.head < row.text.len() {
        editor.delete(&Delete, window, cx);
    }
    true
}

fn delete_range(
    editor: &mut Editor,
    range: std::ops::Range<usize>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    replace_range(editor, range, "", 0, window, cx);
}

/// Writes `text` there, with the cursor so far into it.
fn replace_range(
    editor: &mut Editor,
    range: std::ops::Range<usize>,
    text: &str,
    cursor: usize,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let place = MultiBufferOffset(range.start + cursor);
    editor.transact(window, cx, |editor, window, cx| {
        editor.edit(
            [(
                MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                text,
            )],
            cx,
        );
        move_selection(editor, place, place, Default::default(), window, cx);
    });
}

/// Only an automatic sign can give way to an interval end. In ]a, b[ neither sign opens a pair.
fn interval_end(
    editor: &Editor,
    typed: &str,
    snapshot: &MultiBufferSnapshot,
) -> Option<std::ops::Range<usize>> {
    let cursor = editor.selections.newest_anchor();
    let at = cursor.head().to_offset(snapshot);
    if editor.selections.count() != 1 || cursor.tail().to_offset(snapshot) != at {
        return None;
    }
    let inside = editor.auto_close_start(cursor.id, at, snapshot);
    if typed != "[" && inside.is_none() {
        return None;
    }
    let point = at.to_point(snapshot);
    let start = at - point.column as usize;
    let before: String = snapshot.text_for_range(start..at).collect();
    let (bounds, take) = if typed == "["
        && let Some((prefix, bounds)) = before.rsplit_once(']')
        && (prefix.ends_with(r"\left") || !prefix.ends_with(char::is_alphanumeric))
        && !prefix.ends_with([']', ')', '}', '\\'])
    {
        (bounds, 0)
    } else {
        let (prefix, bounds) = before.split_at_checked(inside?.0.checked_sub(start.0)?)?;
        let opener = if typed == "]" { '(' } else { '[' };
        if prefix.strip_suffix(opener)?.ends_with('\\') {
            return None;
        }
        (bounds, 1)
    };
    let (mut depth, mut commas) = (0usize, 0);
    for token in tex_tokens(bounds) {
        match token {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.checked_sub(1)?,
            "," if depth == 0 => commas += 1,
            _ => {}
        }
    }
    let end = start + snapshot.line_len(MultiBufferRow(point.row)) as usize;
    if depth != 0 || commas != 1 || bounds.trim_end().ends_with(',') {
        return None;
    }
    crate::before_edit::in_formula(at, end, snapshot, Some(typed)).then_some(at.0..at.0 + take)
}

/// See [`editor::Addon::typed_text`]. A few keys do in a formula what one means by them there. Any
/// other is typed as it always is.
pub(crate) fn type_in_formula(
    editor: &mut Editor,
    text: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(typed) = text else {
        return false;
    };
    let bracket = matches!(typed, "]" | ")" | "[") && markdown_writing::is_markdown(editor, cx);
    if !bracket && open(editor).is_none() {
        return false;
    }
    let write = |editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
        editor.handle_input(typed, window, cx)
    };
    if write_over_carried(editor, typed, write, window, cx) {
        return true;
    }
    if editor.read_only(cx) || editor.marked_text_range(window, cx).is_some() {
        return false;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    if bracket && let Some(range) = interval_end(editor, typed, &snapshot) {
        replace_range(editor, range, typed, 1, window, cx);
        return true;
    }
    let Some(formula) = open(editor) else {
        return false;
    };
    let Some(row) = formula.rows.get(formula.open) else {
        return false;
    };
    let (start, end) = (
        formula.tail.min(formula.head),
        formula.tail.max(formula.head),
    );
    let (before, after) = (&row.text[..start], &row.text[end..]);
    let at = formula.offset_in_note(formula.open, start, &snapshot);
    let selected = end - start;
    if selected == 0
        && let Some(standing) = formula.standing_closer(typed, before, after, at, &snapshot)
    {
        // Nothing is written where the very same stands already, so Undo has no step of it.
        if after[..standing] == *typed {
            replace_range(editor, at..at, "", standing, window, cx);
        } else {
            replace_range(editor, at..at + standing, typed, typed.len(), window, cx);
        }
        return true;
    }
    if is_in_text_command(before) {
        return false;
    }
    match typed {
        // On a plus or a minus, another one takes its place.
        "+" | "-"
            if selected == 0
                && before.ends_with(['+', '-'])
                && !is_escaped(&row.text, start - 1) =>
        {
            replace_range(editor, at - 1..at, typed, typed.len(), window, cx);
        }
        // The row begins with one already.
        "=" if matches!(before.trim(), "=" | "&=") => {
            replace_range(editor, at..at + selected, "", 0, window, cx);
        }
        "{" if selected == 0
            && [r"\frac", r"\dfrac", r"\tfrac"]
                .iter()
                .any(|command| before.ends_with(command))
            && !after.trim_start().starts_with('{') =>
        {
            let pairs = [(at, at + 1..at + 2), (at + 2, at + 3..at + 4)];
            write_pairs(editor, at, "{}{}", &pairs, window, cx);
        }
        // From the first argument, which is closed, into the second.
        "{" if selected == 0 && before.trim_end().ends_with('}') && after.starts_with("{}") => {
            replace_range(editor, at..at, "", 1, window, cx);
        }
        // Not where its `\right` still stands, as after the bracket alone was deleted.
        "(" if selected == 0
            && before.ends_with(r"\left")
            && !unclosed(&[before, typed, after].concat(), r"\left", r"\right").is_empty() =>
        {
            let opener = at - r"\left".len();
            let pairs = [(opener, at + 1..at + 1 + WRITTEN_RIGHT.len())];
            write_pairs(editor, at, &format!("({WRITTEN_RIGHT}"), &pairs, window, cx);
        }
        _ => return false,
    }
    true
}

/// What the row writes to close `\left(`.
const WRITTEN_RIGHT: &str = r"\right)";

/// Writes what closes a pair without being asked, with the cursor behind the first sign of `text`,
/// and keeps where each of the `pairs` opens and what closes it.
fn write_pairs(
    editor: &mut Editor,
    at: usize,
    text: &str,
    pairs: &[(usize, std::ops::Range<usize>)],
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    replace_range(editor, at..at, text, 1, window, cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let written = pairs.iter().map(|(opener, closer)| WrittenPair {
        opener: snapshot.anchor_after(MultiBufferOffset(*opener)),
        closer: snapshot.anchor_after(MultiBufferOffset(closer.start))
            ..snapshot.anchor_before(MultiBufferOffset(closer.end)),
    });
    if let Some(formula) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.open_row.open_mut())
    {
        formula.written.extend(written);
    }
}

impl OpenFormula {
    /// Where the pair opens and what the row supplied at `at`, if it still stands there.
    fn written_pair(
        &self,
        at: usize,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<(usize, &'static str)> {
        let sign = ["}", WRITTEN_RIGHT]
            .into_iter()
            .find(|sign| snapshot.contains_str_at(MultiBufferOffset(at), sign))?;
        self.written
            .iter()
            .find(|pair| {
                pair.closer.start.to_offset(snapshot).0 == at
                    && pair.closer.end.to_offset(snapshot).0 == at + sign.len()
            })
            .map(|pair| (pair.opener.to_offset(snapshot).0, sign))
    }

    /// How much at the cursor, which is at `at` in the note, is a closing sign that gives way to
    /// `typed`, the closing sign somebody types themselves. It does if it closes what is open before
    /// the cursor, and the typed one beside it would be one too many: the row wrote it for that very
    /// pair, or the row has nothing left open without what is typed. Else it stays, and `typed` is
    /// written, because it is missing.
    fn standing_closer(
        &self,
        typed: &str,
        before: &str,
        after: &str,
        at: usize,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<usize> {
        // Each closing sign with what it closes, what the row writes of it, and what one of
        // another's has in front of its sign.
        let (open, close, before, written, lead) = if typed == "}" {
            if is_escaped(before, before.len()) {
                return None;
            }
            ("{", "}", before, "}", "")
        } else {
            // The sign of `\right`. A letter is the rest of a longer word, as in `\rightarrow`.
            let sign = typed.chars().next()?;
            let before = before.trim_end();
            if sign.is_alphanumeric()
                || sign.is_whitespace()
                || tex_tokens(before).last() != Some(r"\right")
            {
                return None;
            }
            let before = &before[..before.len() - r"\right".len()];
            (r"\left", r"\right", before, WRITTEN_RIGHT, r"\right")
        };
        let opener = self.offset_in_note(self.open, unclosed(before, open, close).pop()?, snapshot);
        // What the row wrote gives way to any sign, as in `(0, 1]`.
        if after.starts_with(written) && self.written_pair(at, snapshot) == Some((opener, written))
        {
            return Some(written.len());
        }
        // Another's gives way only to the very same sign. One such as `\}` or `\rangle` is not known
        // at its `\`, which is typed as any other letter.
        let is_same = after
            .strip_prefix(lead)
            .is_some_and(|sign| tex_tokens(sign).next() == Some(typed));
        let is_complete = || unclosed(&[before, after].concat(), open, close).is_empty();
        (is_same && is_complete()).then_some(lead.len() + typed.len())
    }
}

/// Where each `open` of `text` is that nothing closes, the innermost last.
fn unclosed(text: &str, open: &str, close: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut offset = 0;
    for token in tex_tokens(text) {
        if token == open {
            found.push(offset);
        } else if token == close {
            found.pop();
        }
        offset += token.len();
    }
    found
}

/// The commands, such as `\left` or `\{`, and the single signs of `text`.
fn tex_tokens(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let mut characters = text.chars();
        let first = characters.next()?;
        let mut length = first.len_utf8();
        if first == '\\' {
            let rest = characters.as_str();
            let name = rest.len()
                - rest
                    .trim_start_matches(|c: char| c.is_ascii_alphabetic())
                    .len();
            length += match name {
                0 => characters.next().map_or(0, char::len_utf8),
                _ => name,
            };
        }
        let (token, rest) = text.split_at(length);
        text = rest;
        Some(token)
    })
}

/// Whether what is written next is words, as in `\text{…}`.
fn is_in_text_command(before: &str) -> bool {
    let mut depth = 0usize;
    for (index, character) in before.char_indices().rev() {
        if is_escaped(before, index) {
            continue;
        }
        match character {
            '}' => depth += 1,
            '{' if depth > 0 => depth -= 1,
            '{' => {
                let command = before[..index].trim_end();
                let name = command.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                if name.ends_with('\\')
                    && (command[name.len()..].starts_with("text")
                        || matches!(&command[name.len()..], "mbox" | "hbox" | "operatorname"))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}
