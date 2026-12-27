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
use math_render::RowKind;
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
    // It is known only once it is drawn where on the page the cursor is.
    formula.motion.borrow_mut().scrolls_to_cursor = true;
    move_selection(
        editor,
        tail,
        head,
        SelectionEffects::no_scroll(),
        window,
        cx,
    );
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
        SelectionEffects::default()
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
    formula.motion.borrow_mut().scrolls_to_cursor = true;
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return false;
    };
    addon.open_row.add(formula, snapshot);
    editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
        selections.select_ranges([place..place]);
    });
    true
}

/// Enter: a new row under this one that begins with what this one comes to, ready to be written
/// over.
fn start_next_row(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(formula) = open(editor) else {
        return false;
    };
    // There is no row to carry on from here, and Enter only starts a line.
    if formula.cursor_splits_row_break {
        return false;
    }
    let is_unwritten = formula.unwritten_row(&snapshot) == Some(formula.open);
    let is_behind_break = is_behind_row_break(editor, formula, &snapshot);
    let from = formula.open - usize::from(is_behind_break);
    let Some(row) = formula.rows.get(from) else {
        return false;
    };
    // Nothing can be carried on from a row that is empty or does not read.
    let Some((drawing, _)) = formula
        .drawing_of(from)
        .filter(|(drawing, _)| drawing.is_certain && !is_unwritten && !row.text.trim().is_empty())
    else {
        return true;
    };
    // Its row break was typed as the last thing in the formula.
    let is_last_row = is_behind_break
        && from + 2 == formula.rows.len()
        && formula.rows[formula.open].text.trim().is_empty();
    let text = row.text.trim_end();
    let relation = drawing.relation().map(|(sign, _)| sign);
    let after = |sign: usize| {
        let rest = text.get(sign..).unwrap_or_default();
        sign + rest.len() - rest.trim_start().len()
    };
    let ampersand = first_ampersand(text).filter(|_| formula.kind == RowKind::Aligned);
    // What the new row says, and from where it is to be written over.
    let (carried, written_over) = match (formula.kind, ampersand, &relation) {
        (RowKind::Gathered, _, Some(sign)) => {
            (text[sign.start..].to_string(), after(sign.end) - sign.start)
        }
        (RowKind::Gathered, _, None) => (format!("= {text}"), "= ".len()),
        (_, Some(ampersand), Some(sign)) if sign.start >= ampersand => {
            (text[ampersand..].to_string(), after(sign.end) - ampersand)
        }
        (_, Some(ampersand), _) => (
            format!("&= {}", text[ampersand + 1..].trim_start()),
            "&= ".len(),
        ),
        (_, None, Some(sign)) => (
            format!("&{}", &text[sign.start..]),
            after(sign.end) - sign.start + 1,
        ),
        (_, None, None) => (format!("&= {text}"), "&= ".len()),
    };

    let start = formula.offset_in_note(from, 0, &snapshot);
    let line = snapshot.offset_to_point(MultiBufferOffset(start)).row;
    let prefix = snapshot
        .text_for_range(
            Point::new(line, 0)..Point::new(line, snapshot.line_len(MultiBufferRow(line))),
        )
        .collect::<String>();
    let prefix = &prefix[..prefix.len() - prefix.trim_start_matches([' ', '\t', '>']).len()];

    let (replaced, inserted, carried_at) = if formula.kind == RowKind::Single {
        let first = match &relation {
            Some(sign) => format!("{}&{}", &text[..sign.start], &text[sign.start..]),
            None => text.to_string(),
        };
        let before = format!("\\begin{{aligned}}\n{prefix}{first} \\\\\n{prefix}");
        let whole = format!("{before}{carried}\n{prefix}\\end{{aligned}}");
        (start..start + row.text.len(), whole, before.len())
    } else if row.line_break.is_empty() {
        let before = format!(" \\\\\n{prefix}");
        let end = start + text.len();
        (
            end..start + row.text.len(),
            format!("{before}{carried}"),
            before.len(),
        )
    } else if is_last_row {
        let before = format!("\n{prefix}");
        let end = row.cell.end.to_offset(&snapshot).0 + row.line_break.len();
        (end..end, format!("{before}{carried}"), before.len())
    } else {
        let before = format!("\n{prefix}");
        let end = row.cell.end.to_offset(&snapshot).0 + row.line_break.len();
        (end..end, format!("{before}{carried} \\\\"), before.len())
    };
    let scroll = editor.scroll_position(cx);
    let inserted_at = replaced.start;
    let replaced = MultiBufferOffset(replaced.start)..MultiBufferOffset(replaced.end);
    let replaced_text = snapshot.text_for_range(replaced.clone()).collect();
    let environment = match formula.kind {
        RowKind::Single => "aligned".to_string(),
        RowKind::Aligned | RowKind::Gathered => {
            let source: String = snapshot.text_for_range(formula.source.clone()).collect();
            source
                .split_once("\\begin{")
                .and_then(|(_, rest)| rest.split_once('}'))
                .map(|(name, _)| name.to_string())
                .unwrap_or_default()
        }
    };

    // Undo takes the row away in a step of its own, and not what was typed before it along.
    editor.finalize_last_transaction(cx);
    let transaction = editor.transact(window, cx, |editor, window, cx| {
        editor.edit([(replaced, inserted.clone())], cx);
        let from = inserted_at + carried_at;
        let selected =
            MultiBufferOffset(from + written_over)..MultiBufferOffset(from + carried.len());
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([selected]);
        });
    });
    editor.finalize_last_transaction(cx);
    // A next row often starts with a bracket, which would otherwise be put around the text
    // instead of replacing it.
    editor.suspend_auto_surround();

    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let offer = Offer {
        start: inserted_at,
        written: inserted,
        replaced: replaced_text,
        signs: carried_at..carried_at + written_over,
        end: carried_at + carried.len(),
        environment,
        transaction,
    };
    let Some(next_row) = NextRow::new(offer, editor, cx) else {
        return true;
    };
    let Some(formula) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.open_row.open_mut())
    else {
        return true;
    };
    formula.motion.get_mut().scrolls_to_cursor = true;
    formula.carried = Some(Carried {
        next_row,
        text_start: snapshot.anchor_before(MultiBufferOffset(inserted_at + carried_at)),
        signs: carried[..written_over].to_string(),
        text: carried,
        scroll,
    });
    true
}

/// Whether the cursor stands behind the `\\` of the row above, at the end of its line. To a
/// formula that is in the next row already, and to a person still at the end of this one.
fn is_behind_row_break(
    editor: &Editor,
    formula: &OpenFormula,
    snapshot: &MultiBufferSnapshot,
) -> bool {
    let Some(above) = formula
        .open
        .checked_sub(1)
        .and_then(|above| formula.rows.get(above))
    else {
        return false;
    };
    let selection = editor.selections.newest_anchor();
    let cursor = selection.head().to_offset(snapshot);
    if selection.tail().to_offset(snapshot) != cursor {
        return false;
    }
    let line_break_end = above.cell.end.to_offset(snapshot).0 + above.line_break.len();
    let point = snapshot.offset_to_point(cursor);
    let line_end = Point::new(point.row, snapshot.line_len(MultiBufferRow(point.row)));
    MultiBufferOffset(line_break_end) <= cursor
        && snapshot
            .text_for_range(MultiBufferOffset(line_break_end)..cursor)
            .chain(snapshot.text_for_range(point..line_end))
            .all(|text| {
                text.chars()
                    .all(|character| matches!(character, ' ' | '\t'))
            })
}

/// Lets what Enter wrote give way to `typed`, if that has to stand in its place.
fn write_over_carried(
    editor: &mut Editor,
    typed: &str,
    write: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>),
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(formula) = open(editor) else {
        return false;
    };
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

fn first_ampersand(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, sign) in text.char_indices() {
        if !matches!(sign, '{' | '}' | '&') || is_escaped(text, index) {
            continue;
        }
        match sign {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            '&' if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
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
    if row.text[..head].ends_with('{')
        && row.text[head..].starts_with('}')
        && !is_escaped(&row.text, head - 1)
    {
        let at = formula.offset_in_note(formula.open, head, &snapshot);
        delete_range(editor, at - 1..at + 1, window, cx);
        return true;
    }
    editor.backspace(&Backspace, window, cx);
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

/// See [`editor::Addon::typed_text`]. A few keys do in a formula what one means by them there. Any
/// other is typed as it always is.
pub(crate) fn type_in_row(
    editor: &mut Editor,
    text: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(typed) = text else {
        return false;
    };
    let write = |editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>| {
        editor.handle_input(typed, window, cx)
    };
    if write_over_carried(editor, typed, write, window, cx) {
        return true;
    }
    if editor.marked_text_range(window, cx).is_some() {
        return false;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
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
    /// How much at the cursor, which is at `at` in the note, is a closing sign that gives way to
    /// `typed`, the closing sign somebody types themselves. It does if it closes what is open before
    /// the cursor, and the typed one beside it would be one too many: the row wrote it for that very
    /// pair, or the row has nothing left open without what is typed. Else it stays, and `typed` is
    /// written, because it is missing.
    ///
    /// The editor steps over only what it closed itself, and it no longer knows that after a dead
    /// key.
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
        let is_written_for_it = after.starts_with(written)
            && self.written.iter().any(|pair| {
                pair.opener.to_offset(snapshot).0 == opener
                    && pair.closer.start.to_offset(snapshot).0 == at
                    && pair.closer.end.to_offset(snapshot).0 == at + written.len()
            });
        if is_written_for_it {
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
