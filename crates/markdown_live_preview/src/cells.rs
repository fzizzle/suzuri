//! Writing in a table: its cells, its rows and columns, and which of them are selected.

use crate::{
    LivePreviewAddon,
    aim::PressedSign,
    beside,
    callout_block::{callout_parent, refocus_main_editor},
    cell_bars, cell_steps, copied_cells,
    field_source::{self, Asks, Written},
    formulas::MathKey,
    found_piece::PieceFormulas,
    keys::{self, KeysAt},
    markers::BlockRenderKind,
    reading::{self, page::Look},
    table_arrows,
    tables::{
        CellAlignment, TableBoundary, TableCellPosition, TableStructure, TableUnit,
        bar_before_empty_cell, cell_math_ranges, fresh_table_at, parse_table_at, row_edge,
        table_in, table_line,
    },
};
use collections::HashSet;
use editor::{Editor, EditorEvent};
use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, FontWeight, Subscription, WeakEntity,
    Window,
};
use language::language_settings::SoftWrap;
use math_render::MathStyle;
use multi_buffer::{
    Anchor, MultiBuffer, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use settings::Settings as _;
use std::{ops::Range, rc::Rc};
use util::ResultExt as _;

/// Blanks around a cell's words are spaces and tabs; a no-break space is a word.
pub(super) fn trim_blanks(text: &str) -> &str {
    text.trim_matches([' ', '\t'])
}

pub(super) struct TableUnitSelection {
    pub(super) edits: usize,
    pub(super) table_range: Range<Anchor>,
    pub(super) unit: TableUnit,
}

impl TableUnitSelection {
    pub(super) fn new(
        editor: &Editor,
        table_range: Range<Anchor>,
        unit: TableUnit,
        cx: &App,
    ) -> Self {
        Self {
            edits: editor.buffer().read(cx).read(cx).edit_count(),
            table_range,
            unit,
        }
    }
}

/// A rectangle of cells selected by dragging across them, Notion-style.
#[derive(Clone)]
pub(super) struct TableCellSelection {
    pub(super) edits: usize,
    pub(super) table_range: Range<Anchor>,
    pub(super) anchor: TableCellPosition,
    pub(super) head: TableCellPosition,
}

impl TableCellSelection {
    pub(super) fn grid_rows(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.0.min(self.head.0)..=self.anchor.0.max(self.head.0)
    }

    pub(super) fn columns(&self) -> std::ops::RangeInclusive<usize> {
        self.anchor.1.min(self.head.1)..=self.anchor.1.max(self.head.1)
    }
}

/// The single-line editor mounted over a table cell.
pub(super) struct ActiveTableCell {
    pub(super) bars: cell_bars::OriginalBars,
    pub(super) cell_range: Range<Anchor>,
    pub(super) editor: Entity<Editor>,
    pub(super) source: field_source::FieldSource,
    pub(super) checked_at: usize,
    /// Undo of Tab or typing over a rectangle reopens the cell where it began.
    pub(super) came_from: Option<(text::TransactionId, Range<Anchor>)>,
    _subscriptions: Vec<Subscription>,
}

/// Starts editing a table cell: mounts a focused editor over it, in the
/// note's own letter and wrapping at the cell's width, committing on
/// enter/tab/blur and cancelling on escape.
///
/// The cursor goes to the sign of a formula that was `pressed` in it.
pub(super) fn start_cell_edit(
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
    if !field_source::begin(&main_editor, cell_range.start, cx) {
        return;
    }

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
        let field = trim_blanks(&text).replace(r"\|", "|");
        fill_field(&mut editor, &field, window, cx);
        if let Some(place) = pressed.and_then(|pressed| pressed.place_in(&field)) {
            let place = MultiBufferOffset(place);
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([place..place]);
            });
        }
        editor
    });

    let bars = cell_bars::OriginalBars::new(trim_blanks(&text), cell_editor.read(cx), cx);
    let mut subscriptions = Vec::new();
    main_editor.update(cx, |editor, cx| {
        subscriptions.extend(field_source::watch(
            editor,
            &cell_editor,
            cell_range.start,
            window,
            cx,
        ));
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
            move |editor, blurred, event: &EditorEvent, _, cx| {
                // The column grows with what is written, so the table is
                // drawn again at each letter.
                if matches!(event, EditorEvent::BufferEdited) {
                    let Some(cell) = editor
                        .addon::<LivePreviewAddon>()
                        .and_then(LivePreviewAddon::open_cell)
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
                    cx.notify();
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
        subscriptions.extend(cell_steps::register(&weak_editor, editor));
        let weak = weak_editor.clone();
        subscriptions.push(editor.register_action::<editor::actions::Newline>(
            move |_, window, cx| {
                weak.update(cx, |editor, cx| {
                    field_source::retire(editor, field_source::Exit::Submit, window, cx);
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
                    if !keys::cancel_cell_press(editor, window, cx) {
                        field_source::retire(editor, field_source::Exit::Cancel, window, cx);
                    }
                })
                .log_err();
            },
        ));
    });

    let focus_handle = cell_editor.read(cx).focus_handle(cx);
    window.focus(&focus_handle, cx);

    main_editor.update(cx, |editor, cx| {
        let source = field_source::FieldSource::new(&snapshot, start..end);
        keys::set(editor, KeysAt::Field, cx);
        let at = cell_range.start;
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.open = Some(field_source::OpenField::Cell(ActiveTableCell {
                bars,
                cell_range,
                source,
                editor: cell_editor,
                checked_at: snapshot.edit_count(),
                came_from: None,
                _subscriptions: subscriptions,
            }));
        }
        crate::heights::invalidate_table_at(editor, at, cx);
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
    start_cell_edit(weak_editor.clone(), cell, None, window, cx);
}

/// Puts what is to be changed in a field. Undo in the field does not take it away: an empty field
/// would be written into the note.
pub(super) fn fill_field(
    field: &mut Editor,
    text: &str,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let filled = field.transact(window, cx, |field, window, cx| {
        field.set_text(text, window, cx);
    });
    if let Some(filled) = filled {
        field
            .buffer()
            .update(cx, |buffer, cx| buffer.forget_transaction(filled, cx));
    }
}

pub(super) fn active_cell_editor(editor: &Editor) -> Option<Entity<Editor>> {
    let active = editor.addon::<LivePreviewAddon>()?.open_cell()?;
    Some(active.editor.clone())
}

/// A command uses the place of the field without selecting its source.
pub fn leave_note_field(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<Anchor> {
    let left = field_source::retire(editor, field_source::Exit::Command, window, cx)?;
    Some(
        left.at
            .unwrap_or_else(|| editor.selections.newest_anchor().head()),
    )
}

/// Writes text at the end of a cell, which stays open.
pub(super) fn write_in_cell(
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
pub(super) fn middle_click_text(cx: &App) -> Option<String> {
    if !editor::EditorSettings::get_global(cx).middle_click_paste {
        return None;
    }
    cx.read_from_primary()?.text()
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
pub(super) fn middle_click_text(_: &App) -> Option<String> {
    None
}

/// Drags the cell selection's head to `position` once the pointer, pressed
/// in a cell of this table, has left that cell. The cell editor the press
/// opened is committed and focus returns to the main editor, where Copy, Cut
/// and Delete act on the selection.
pub(super) fn extend_cell_selection(
    weak_editor: &WeakEntity<Editor>,
    table_range: &Range<Anchor>,
    position: TableCellPosition,
    window: &mut Window,
    cx: &mut App,
) {
    weak_editor
        .update(cx, |editor, cx| {
            let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
                return;
            };
            let Some(anchor) = addon
                .cell_press
                .as_ref()
                .filter(|(table, ..)| *table == table_range.start)
                .map(|(_, anchor, _)| *anchor)
            else {
                return;
            };
            let extending = keys::selected_cells(editor).is_some_and(|selection| {
                selection.anchor == anchor && selection.table_range.start == table_range.start
            });
            if extending {
                if keys::selected_cells(editor).is_some_and(|selection| selection.head == position)
                {
                    return;
                }
            } else if anchor == position
                || field_source::leave(editor, field_source::Exit::Move, cx).is_none()
            {
                return;
            }
            let edits = editor.buffer().read(cx).read(cx).edit_count();
            keys::set(
                editor,
                KeysAt::Cells(TableCellSelection {
                    edits,
                    table_range: table_range.clone(),
                    anchor,
                    head: position,
                }),
                cx,
            );
            if !extending {
                refocus_main_editor(editor, window, cx);
            }
            cx.notify();
        })
        .log_err();
}

pub(super) fn clear_cell_press(weak_editor: &WeakEntity<Editor>, cx: &mut App) {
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
pub(super) fn set_drop_boundary(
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
pub(super) fn record_drag_source(
    weak_editor: &WeakEntity<Editor>,
    table_range: &Range<Anchor>,
    unit: TableUnit,
    cx: &mut App,
) {
    weak_editor
        .update(cx, |editor, cx| {
            let source = TableUnitSelection::new(editor, table_range.clone(), unit, cx);
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.drag_source = Some(source);
                addon.drop_boundary = None;
            }
            cx.notify();
        })
        .log_err();
}

/// Copies the selected cells, or else the selected row or column. Returns false when there are
/// none.
pub(super) fn copy_selected_in_table(weak_editor: &WeakEntity<Editor>, cx: &mut App) -> bool {
    copy_selected_table_cells(weak_editor, cx) || copy_selected_table_unit(weak_editor, cx)
}

/// Like [`copy_selected_in_table`]. Cells are emptied, a row or a column is deleted, but nothing in
/// an editor that takes no writing.
pub(super) fn cut_selected_in_table(
    weak_editor: &WeakEntity<Editor>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let cut_cells =
        copy_selected_table_cells(weak_editor, cx) && clear_selected_table_cells(weak_editor, cx);
    cut_cells
        || copy_selected_table_unit(weak_editor, cx)
            && delete_selected_table_unit(weak_editor, window, cx)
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
    let selection = keys::selected_cells(editor)?;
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
pub(super) fn clear_selected_table_cells(weak_editor: &WeakEntity<Editor>, cx: &mut App) -> bool {
    replace_cells(weak_editor, None, cx).is_some()
}

/// An edit that leaves the words of its cell, which would still make a step to undo. The blanks
/// around them differ: a table that was written anew has one more in an empty cell.
pub(super) fn same(note: &MultiBufferSnapshot, edit: &(Range<MultiBufferOffset>, String)) -> bool {
    let old = note.text_for_range(edit.0.clone()).collect::<String>();
    trim_blanks(&old) == trim_blanks(&edit.1)
}

// A refusal still takes the key. It must not delete at the note's cursor instead.
fn replace_cells(
    weak_editor: &WeakEntity<Editor>,
    text: Option<&str>,
    cx: &mut App,
) -> Option<Result<Written, field_source::Refusal>> {
    let asks = text.map_or(Asks::Control, |_| Asks::Field);
    weak_editor.upgrade()?.update(cx, |editor, cx| {
        let Some((grid_rows, columns, structure)) = selected_cells_in_table(editor, cx) else {
            // Reading can have taken the selection since a letter was typed.
            if asks == Asks::Field
                && let Some(reason) = field_source::refusal(editor, asks, cx)
            {
                field_source::explain(editor, reason, cx);
            }
            return None;
        };
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        // Clearing and writing the first word are one step to undo.
        let word = cell_bars::escape_new(text.unwrap_or_default().trim());
        let edits = grid_rows
            .flat_map(|grid_row| columns.clone().map(move |column| (grid_row, column)))
            .filter_map(|position| structure.cell_at(position))
            .filter(|range| !(range.start == Anchor::Min && range.end == Anchor::Min))
            .enumerate()
            .map(|(index, range)| {
                let start = range.start.to_offset(&snapshot);
                let value = if index == 0 { word.as_str() } else { "" };
                let bar = bar_before_empty_cell(&snapshot, start, value);
                let range = start..range.end.to_offset(&snapshot);
                (range, format!("{bar} {value} "))
            })
            .filter(|edit| !same(&snapshot, edit))
            .collect::<Vec<_>>();
        if edits.is_empty() && field_source::refusal(editor, asks, cx).is_none() {
            return Some(Ok(Written::Already));
        }
        let written = cell_steps::change_note(editor, asks, cx, |note| note.replace(edits));
        if written.is_ok() {
            copied_cells::keep_selection(editor, cx);
            cx.notify();
        }
        Some(written.map(Written::Step))
    })
}

/// Row and column numbers can name different words after just one edit.
/// A step at this cursor also reports Edited, before or after BufferEdited.
pub(super) fn text_changed(editor: &mut Editor, from_here: bool, cx: &mut Context<Editor>) {
    if let Some((_, edits)) = keys::table(editor) {
        if edits != editor.buffer().read(cx).read(cx).edit_count() {
            keys::set(
                editor,
                if from_here {
                    KeysAt::Note
                } else {
                    KeysAt::Nowhere
                },
                cx,
            );
            cx.notify();
        }
    } else if from_here {
        keys::set(editor, KeysAt::Note, cx);
    }
}

/// Only a finished drawing of the current text can say a table gave way to source.
/// A pass at the cursor may still be using marks from before the last edit.
pub(super) fn page_drawn(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    if let Some(markers) = &addon.markers {
        let Some((table, edits)) = keys::table(editor) else {
            return;
        };
        let snapshot = editor.buffer().read(cx).read(cx);
        // A synchronous parse can finish before BufferEdited ends an old selection.
        if edits != snapshot.edit_count() || markers.edits != Some(edits) {
            return;
        }
        let start = table.start.to_offset(&snapshot);
        if addon.applied_blocks.iter().any(|block| {
            matches!(block.kind, BlockRenderKind::Table(_))
                && block.range.start.to_offset(&snapshot) == start
        }) {
            return;
        }
    }
    keys::beside(editor, None, cx);
}

/// Writes text over the selected cells, in the first of them, which opens for more. The cursor is
/// somewhere else in the note, so without this the text would go there. A selected row or column
/// takes no text, as it is deleted and not emptied by a key.
///
/// Returns whether to keep this input out of the note.
pub(super) fn type_over_selected_cells(
    editor: &mut Editor,
    text: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    keys::selection_changed(editor, cx);
    if keys::in_note(editor) {
        return false;
    }
    if matches!(keys::at(editor), KeysAt::Nowhere) && text.is_some_and(|text| !text.is_empty()) {
        field_source::say(
            editor,
            Some("Click where you want to type.".into()),
            false,
            cx,
        );
    }
    let first = selected_cells_in_table(editor, cx).and_then(|(rows, columns, structure)| {
        structure
            .cell_at((*rows.start(), *columns.start()))
            .filter(|cell| **cell != (Anchor::Min..Anchor::Min))
            .cloned()
    });
    if let Some((first, text)) = first.zip(text.filter(|text| !text.is_empty())) {
        let text = text.lines().collect::<Vec<_>>().join(" ");
        let weak_editor = cx.weak_entity();
        // Opening a cell needs the editor, which is taken here.
        window.defer(cx, move |window, cx| {
            let Some(Ok(written)) = replace_cells(&weak_editor, Some(&text), cx) else {
                return;
            };
            table_arrows::enter(&weak_editor, first.clone(), false, window, cx);
            if let Written::Step(step) = written {
                weak_editor
                    .update(cx, |editor, cx| {
                        let cell = editor.addon_mut::<LivePreviewAddon>()?.open_cell_mut()?;
                        cell.came_from = Some((step, first));
                        let field = cell.editor.entity_id();
                        cell_steps::remember(editor, step, Some(field), cx);
                        Some(())
                    })
                    .log_err();
            }
        });
    }
    true
}

/// Copies the row/column currently selected via its handle. Returns false when
/// there is no selection so the caller can propagate.
fn copy_selected_table_unit(weak_editor: &WeakEntity<Editor>, cx: &mut App) -> bool {
    let Some(editor) = weak_editor.upgrade() else {
        return false;
    };
    let Some(cells) = editor.read_with(cx, |editor, cx| {
        let selection = keys::selected_unit(editor)?;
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
pub(super) fn table_cell_source(range: &Range<Anchor>, snapshot: &MultiBufferSnapshot) -> String {
    let start = range.start.to_offset(snapshot);
    let end = range.end.to_offset(snapshot).max(start);
    let source = snapshot.text_for_range(start..end).collect::<String>();
    trim_blanks(&source).to_string()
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
pub(super) fn delete_selected_table_unit(
    weak_editor: &WeakEntity<Editor>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(editor) = weak_editor.upgrade() else {
        return false;
    };
    let Some(selection) = editor.read_with(cx, |editor, _| {
        keys::selected_unit(editor).map(|selection| (selection.table_range.clone(), selection.unit))
    }) else {
        return false;
    };
    let (table_range, unit) = selection;
    editor.update(cx, |editor, cx| {
        let change = match unit {
            TableUnit::Row(row) => TableStructuralChange::DeleteRow(row),
            TableUnit::Column(column) => TableStructuralChange::DeleteColumn(column),
        };
        delete_unit(editor, &table_range, change, window, cx);
    });
    true
}

pub(super) fn delete_unit(
    editor: &mut Editor,
    table: &Range<Anchor>,
    change: TableStructuralChange,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if apply_table_structural_change(editor, table, change, cx) {
        keys::beside_table(editor, table, window, cx);
        cx.notify();
    }
}

pub(super) fn write_active_cell(
    active: &mut ActiveTableCell,
    buffer: &Entity<MultiBuffer>,
    mut blocked: Option<field_source::Refusal>,
    cx: &mut Context<Editor>,
) -> Result<field_source::Written, field_source::Refusal> {
    let snapshot = buffer.read(cx).snapshot(cx);
    let span = active.source.offsets(&snapshot);
    let start = active.cell_range.start.to_offset(&snapshot);
    let end = active.cell_range.end.to_offset(&snapshot);
    if start < span.start || start > end || end != span.end {
        blocked = Some(field_source::Refusal::Changed);
    }
    let current = active
        .source
        .text
        .get(start.0.saturating_sub(span.start.0)..)
        .unwrap_or(&active.source.text);
    let field = active.editor.read(cx);
    let text = field.text(cx).replace('\n', " ");
    let encoded = active.bars.write(field, &text, cx);
    let value = trim_blanks(&encoded);
    if trim_blanks(current) == value {
        return Ok(field_source::Written::Already);
    }
    // Undo all the way back restores the original bars and padding too.
    let (replacement, bars) = if trim_blanks(&text)
        == trim_blanks(&active.source.original).replace(r"\|", "|")
    {
        (active.source.original.clone(), 0)
    } else {
        let mut replacement = if trim_blanks(current).is_empty() {
            format!(" {value} ")
        } else {
            let leading = &current[..current.len() - current.trim_start_matches([' ', '\t']).len()];
            let trailing = &current[current.trim_end_matches([' ', '\t']).len()..];
            format!("{leading}{value}{trailing}")
        };
        let bar = bar_before_empty_cell(&snapshot, span.start, &replacement);
        replacement.insert_str(0, bar);
        (replacement, bar.len())
    };
    let written = span.start + bars..span.start + replacement.len();
    let written_step = active
        .source
        .write(buffer, span, replacement, blocked, cx)?;
    let snapshot = buffer.read(cx).snapshot(cx);
    active.checked_at = snapshot.edit_count();
    active.cell_range = snapshot.anchor_before(written.start)..snapshot.anchor_after(written.end);
    Ok(written_step)
}

#[derive(Clone, Copy)]
pub(super) enum TableStructuralChange {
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

/// Rebuilds the whole table source with an added row or column, normalized.
/// Resolves the table fresh at call time rather than trusting the caller's
/// captured structure.
pub(super) fn apply_table_structural_change(
    editor: &mut Editor,
    stale_table_range: &Range<Anchor>,
    change: TableStructuralChange,
    cx: &mut Context<Editor>,
) -> bool {
    if cell_steps::change_note(editor, Asks::Control, cx, |note| {
        rewrite_table(note, stale_table_range, change);
    })
    .is_err()
    {
        return false;
    }
    keys::set(editor, KeysAt::Nowhere, cx);
    true
}

/// Pasting can grow the table and fill it in the same step.
pub(super) fn rewrite_table(
    note: &mut cell_steps::Change,
    table: &Range<Anchor>,
    change: TableStructuralChange,
) {
    let snapshot = note.snapshot();
    let Some((table_offsets, structure)) = table_in(&snapshot, table) else {
        return;
    };
    let cell_text = |range: &Range<Anchor>| -> String {
        let start = range.start.to_offset(&snapshot);
        let end = range.end.to_offset(&snapshot);
        let text: String = snapshot.text_for_range(start..end).collect();
        trim_blanks(&text).to_string()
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

    if table_offsets.end.0 - table_offsets.start.0 != source.len()
        || !snapshot.contains_str_at(table_offsets.start, &source)
    {
        note.replace([(table_offsets, source)]);
    }
}

/// Adds a row or a column, and puts the cursor in its first cell.
pub(super) fn add_and_edit(
    weak_editor: &WeakEntity<Editor>,
    table_range: &Range<Anchor>,
    change: TableStructuralChange,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let new_cell = weak_editor
        .update(cx, |editor, cx| {
            apply_table_structural_change(editor, table_range, change, cx).then_some(())?;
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
        true
    } else {
        false
    }
}
