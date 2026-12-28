//! The right-click menu of a note. The editor's own is for code: definitions, references, calls.
//! This one has cut, copy and paste, then what fits the thing under the mouse, and at its end the
//! ways on from the note: so nobody who only has a mouse is stuck in it.

use std::ops::Range;

use editor::{
    DisplayPoint, Editor, SelectionEffects,
    actions::{Copy, Cut, Paste, Redo, Undo},
};
use gpui::{
    Action, App, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable as _,
    MouseDownEvent, SharedString, WeakEntity, Window, point, px, size,
};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use text::Bias;
use ui::{ContextMenu, prelude::*};
use util::ResultExt as _;
use workspace::GoToItemBefore;

use crate::{
    LivePreviewAddon, MARKDOWN, ToggleSheet,
    ask_again::{self, AskMeLater},
    beside,
    blocks::AppliedBlock,
    callout_block::{note_editor, range_in_note, refocus_main_editor},
    cells::{
        TableStructuralChange, TableUnitSelection, add_and_edit, copy_selected_in_table,
        cut_selected_in_table, delete_unit, table_cell_source,
    },
    copied_cells,
    field_source::{self, Asks, refusal},
    keys::{self, KeysAt},
    links::{RENDERED_WIKILINK_SCHEME, open_link_in},
    markers::{BlockRenderKind, InlineKind, LinkDestination, MarkerSet},
    note_files::OpenIn,
    reading, sheet,
    tables::{TableCellPosition, TableUnit, fresh_table_at},
};

/// What was clicked.
pub(crate) enum Thing {
    Link(LinkDestination),
    Formula {
        source: SharedString,
        /// Where it is written, with its `$$`, when it is not a part of a sentence.
        block: Option<Range<MultiBufferOffset>>,
    },
    Line,
    /// A table or the properties, which start here. The editor cannot tell what in them was
    /// clicked, and a command that works at the cursor would take their first line. A cell of a
    /// table has a menu of its own, see [`open_for_cell`].
    Widget(Anchor),
}

impl Thing {
    pub(crate) fn drawn_link(url: &str) -> Self {
        Self::Link(match url.strip_prefix(RENDERED_WIKILINK_SCHEME) {
            Some(target) => LinkDestination::Wikilink(target.to_string().into()),
            None => LinkDestination::Markdown(url.to_string().into()),
        })
    }

    pub(crate) fn drawn_formula(source: SharedString) -> Self {
        Self::Formula {
            source,
            block: None,
        }
    }
}

/// `None` for an editor that is no note, which has the editor's own menu.
pub(crate) fn build(
    editor: &mut Editor,
    point: DisplayPoint,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<Entity<ContextMenu>> {
    let is_markdown = editor
        .buffer()
        .read(cx)
        .as_singleton()?
        .read(cx)
        .language()
        .is_some_and(|language| language.name().as_ref() == MARKDOWN);
    if !is_markdown {
        return None;
    }
    let addon = editor.addon::<LivePreviewAddon>()?;
    let is_body = addon.callout.is_some();
    // A cell of a notebook.
    if !is_body && !editor.mode().is_full() {
        return None;
    }

    let map = editor.display_snapshot(cx);
    // A press on what is drawn may know its place, as one on the title of a callout does.
    let aimed = editor.take_aimed_place(window.mouse_position());
    let offset = match aimed {
        Some(place) => place.to_offset(map.buffer_snapshot()),
        None => point.to_offset(&map, Bias::Left),
    };
    build_at(editor, offset, aimed, window, cx)
}

/// The menu for the place at `offset`, which is in the text of the editor. A display point inside
/// a drawn block would be moved to the start of it, so a place that is not drawn is given by its
/// offset.
fn build_at(
    editor: &mut Editor,
    offset: MultiBufferOffset,
    aimed: Option<Anchor>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<Entity<ContextMenu>> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    let markers = addon.markers.clone();
    let has_sheet = addon.sheet.is_some();
    let is_body = addon.callout.is_some();

    let map = editor.display_snapshot(cx);
    let is_selected = is_selected(editor, offset, aimed.is_some(), cx);
    // The empty page there is no part of the drawing, so nothing is done to that.
    let is_below = aimed.is_some_and(|place| {
        beside::is_below_drawing(editor, place, window.mouse_position().y, cx)
    });
    // With the cursor in it a formula has its text beside it, or a row of it is open.
    let drawn = editor
        .addon::<LivePreviewAddon>()
        .filter(|_| !is_selected)
        .and_then(|addon| drawn_at(addon, offset, map.buffer_snapshot()))
        .filter(|block| {
            block.kind.stays_drawn_when_selected()
                || !has_cursor_in(editor, &offsets(&block.range, map.buffer_snapshot()), cx)
        });
    let thing = match (drawn, &markers) {
        (Some(block), _) if !is_below && is_widget(block) => Thing::Widget(block.range.start),
        (_, Some(markers)) if !is_below => thing_at(markers, offset, map.buffer_snapshot()),
        _ => Thing::Line,
    };
    // Below the last visible row the editor reports the end of that row. Even on
    // the row itself, copying a whole formula could give away its covered steps.
    if let Some(sheet) = editor.addon::<LivePreviewAddon>()?.sheet.as_ref() {
        let edge = sheet.first_covered(map.buffer_snapshot());
        let on_sheet = editor
            .drawn_text()
            .is_some_and(|text| text.row_at(window.mouse_position().y).is_none());
        let partly_hidden = matches!(&thing, Thing::Formula {block: Some(block), ..}
            if block.end.0 > edge || (block.end.0 == edge && sheet.shown_rows.is_some()));
        if on_sheet || offset.0 > edge || partly_hidden {
            let ways_on = WaysOn::new(editor, cx);
            let note = cx.weak_entity();
            let focus = editor.focus_handle(cx);
            return Some(ContextMenu::build(window, cx, move |menu, _, _| {
                ways_on.lines(cover_line(menu.context(focus), true, None, note))
            }));
        }
    }
    let is_widget = matches!(thing, Thing::Widget(_));
    let is_read = reading::is_reading(editor);
    // With the cursor in it a drawing is shown as it is written, which can be a lot longer, and
    // the page would move away from the mouse.
    let is_drawn = is_widget || !is_read && drawn.is_some();
    let snapshot = map.buffer_snapshot();
    // The start of a line goes along when another is written above it.
    let is_start = snapshot.offset_to_point(offset).column == 0;
    let place = snapshot.anchor_at(offset, if is_start { Bias::Right } else { Bias::Left });
    // The text of a callout is a copy, whose cursor and selection are the note's. So is its menu.
    if is_body && (is_selected || is_widget || matches!(thing, Thing::Line)) {
        open_in_note(place, window, cx);
        return None;
    }
    // Keep the drawing under the menu until Escape. The key that opens a menu presses nothing, but
    // it opens none in the text of a callout.
    let resume = aimed
        .or_else(|| is_body.then_some(place))
        .filter(|_| !is_read && !is_selected && (is_body || is_drawn))
        .map(|place| {
            let line = drawn
                .filter(|_| !is_below)
                .and_then(|drawn| beside::line_at(editor, drawn, place, cx));
            (place, line)
        });
    if is_drawn {
        if !close_field(editor, window, cx)? {
            crate::leave_formula_cursor(editor, cx);
        }
    } else if !is_body {
        keys::set(editor, KeysAt::Note, cx);
    }
    if !is_body && !is_selected && !is_drawn {
        // What the menu does is done at the cursor.
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([offset..offset]);
        });
    }

    // On a page the cursor has no line to copy.
    let can_copy = !is_body
        && if is_read {
            reading::has_selected_text(editor, cx)
        } else {
            !is_widget && !is_below
        };
    let can_paste = !is_body && !is_read && !is_widget && !editor.read_only(cx);
    // The empty page below what a note ends with has no line of its own.
    let can_cut = can_paste && !is_below;
    // What cut, copy and paste are about when that is not the line of the cursor or what is selected.
    // That line would be only the first `$$` of a formula.
    let at = match &thing {
        Thing::Formula {
            block: Some(block), ..
        } if !is_selected => {
            Some(snapshot.anchor_after(block.start)..snapshot.anchor_before(block.end))
        }
        _ if is_drawn && !is_widget => Some(place..place),
        _ => None,
    }
    .filter(|_| !is_body && !is_read)
    .map(|range| {
        (
            range.clone(),
            snapshot.text_for_range(range).collect::<String>(),
        )
    });
    let place = match thing {
        Thing::Widget(start) => start,
        _ if is_drawn => place,
        _ => editor.selections.newest_anchor().head(),
    };
    let can_cover = has_sheet || sheet::sheet_below(editor, place, cx).is_some();
    let ask = match thing {
        Thing::Widget(_) => None,
        _ if is_below => None,
        _ if is_drawn => ask_again::line_to_ask_about_at(editor, place, cx),
        _ => ask_again::line_to_ask_about(editor, cx),
    };
    let row = row_of_mouse(editor, window, cx);
    let ways_on = WaysOn::new(editor, cx);
    let weak_editor = cx.weak_entity();
    let focus_handle = editor.focus_handle(cx);
    let menu = ContextMenu::build(window, cx, move |menu, _, _| {
        let menu = menu.context(focus_handle.clone());
        let menu = match at {
            Some((range, text)) => {
                let place = range.start..range.start;
                let cut = act_on(range, Box::new(Cut), &weak_editor, &focus_handle);
                let copy = act_on(place.clone(), Box::new(Copy), &weak_editor, &focus_handle);
                let paste = act_on(place, Box::new(Paste), &weak_editor, &focus_handle);
                menu.when(can_cut, |menu| menu.entry("Cut", Some(Box::new(Cut)), cut))
                    .when(can_copy, |menu| {
                        menu.entry("Copy", Some(Box::new(Copy)), move |window, cx| {
                            if text.is_empty() {
                                copy(window, cx);
                            } else {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            }
                        })
                    })
                    .when(can_paste, |menu| {
                        menu.entry("Paste", Some(Box::new(Paste)), paste)
                    })
            }
            None => menu
                .when(can_cut, |menu| menu.action("Cut", Box::new(Cut)))
                .when(can_copy, |menu| menu.action("Copy", Box::new(Copy)))
                .when(can_paste, |menu| menu.action("Paste", Box::new(Paste))),
        };
        let is_of_a_line = matches!(thing, Thing::Line | Thing::Widget(_));
        let has_things = !is_of_a_line || can_cover || ask.is_some();
        let has_edits = can_copy || can_paste;
        let menu = menu.when(!has_edits && !has_things, |menu| {
            menu.action_disabled_when(true, "Copy", Box::new(Copy))
        });
        let menu = menu.when(has_edits && has_things, |menu| menu.separator());
        let below = is_drawn.then_some(place);
        let menu = match thing {
            Thing::Link(destination) => link_lines(menu, destination, weak_editor),
            Thing::Formula { source, .. } => formula_lines(menu, source),
            Thing::Line | Thing::Widget(_) => menu
                .when(can_cover, |menu| {
                    cover_line(menu, has_sheet, below, weak_editor.clone())
                })
                .when_some(ask, |menu, line| {
                    if is_drawn {
                        ask_line(menu, line, row, weak_editor)
                    } else {
                        menu.action(ASK, Box::new(AskMeLater))
                    }
                }),
        };
        ways_on.lines(menu)
    });
    if let Some((place, line)) = resume {
        go_on_escape(editor, &menu, place, line, cx);
    }
    Some(menu)
}

/// Escape puts the cursor where the press was that opened the menu. Choosing a command has its own
/// destination, as does a click that closes the menu.
pub(crate) fn go_on_escape(
    editor: &mut Editor,
    menu: &Entity<ContextMenu>,
    place: Anchor,
    line: Option<beside::WrittenLine>,
    cx: &mut Context<Editor>,
) {
    on_escape(editor, menu, cx, move |note, window, cx| {
        note.update(cx, |editor, cx| select(editor, place..place, window, cx));
        if let Some(line) = line.clone() {
            beside::open_field(note, line, window, cx);
        }
    });
}

/// Whether a cursor stands in `range` or at an end of it, or a selection reaches into it.
fn has_cursor_in(editor: &Editor, range: &Range<MultiBufferOffset>, cx: &mut App) -> bool {
    let map = editor.display_snapshot(cx);
    editor
        .selections
        .all::<MultiBufferOffset>(&map)
        .iter()
        .any(|selection| selection.start <= range.end && range.start <= selection.end)
}

fn select(
    editor: &mut Editor,
    range: Range<Anchor>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    keys::set(editor, KeysAt::Note, cx);
    editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
        selections.select_ranges([range]);
    });
}

/// Does `action` in the note as if `range` were selected in it, unless its text has gone meanwhile.
fn act_on(
    range: Range<Anchor>,
    action: Box<dyn Action>,
    editor: &WeakEntity<Editor>,
    focus_handle: &FocusHandle,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let editor = editor.clone();
    let focus_handle = focus_handle.clone();
    move |window, cx| {
        let Some(editor) = editor.upgrade() else {
            return;
        };
        window.focus(&focus_handle, cx);
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        if range.start.is_valid(&snapshot) && range.end.is_valid(&snapshot) {
            editor.update(cx, |editor, cx| select(editor, range.clone(), window, cx));
            window.dispatch_action(action.boxed_clone(), cx);
        }
    }
}

/// The last lines of the menu, which are about the note as a whole. Everything in a note that has a
/// menu of its own ends it with them too.
pub(crate) struct WaysOn {
    can_undo: bool,
    can_redo: bool,
    is_read: bool,
    /// Whether another note was open here before this one.
    has_note_before: bool,
    /// Opens the line, which finds notes and has all commands. It is in a crate that depends on
    /// this one.
    find: Option<Box<dyn Action>>,
}

impl WaysOn {
    /// For the menu of `editor`, which can also be the text of a callout.
    pub(crate) fn new(editor: &Editor, cx: &Context<Editor>) -> Self {
        let is_read = reading::is_reading(editor);
        // The editor itself is being changed, so only the one around it can be asked.
        let around = editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.callout.as_ref())
            .map(|callout| note_editor(&callout.editor, cx));
        let written = (!is_read && around.is_none() && !editor.read_only(cx))
            .then(|| editor.buffer().read(cx).as_singleton())
            .flatten();
        let written = written.as_ref().map(|buffer| buffer.read(cx));
        let (note, workspace) = match around.and_then(|around| around.upgrade()) {
            Some(note) => (note.entity_id(), note.read(cx).workspace()),
            None => (cx.entity_id(), editor.workspace()),
        };
        let pane = workspace.and_then(|workspace| workspace.read(cx).pane_for_item_id(note));
        Self {
            can_undo: written.is_some_and(|buffer| buffer.peek_undo_stack().is_some()),
            can_redo: written.is_some_and(|buffer| buffer.peek_redo_stack().is_some()),
            is_read,
            has_note_before: pane.is_some_and(|pane| pane.read(cx).has_item_before()),
            find: cx.build_action("the_line::Open", None).ok(),
        }
    }

    pub(crate) fn lines(self, menu: ContextMenu) -> ContextMenu {
        let other_view = if self.is_read { "Write" } else { "Read" };
        menu.separator()
            // It keeps its line when nothing is left to undo. "Redo" would come under the mouse
            // there, and take back what the last click did.
            .when(self.can_undo || self.can_redo, |menu| {
                menu.action_disabled_when(!self.can_undo, "Undo", Box::new(Undo))
            })
            .when(self.can_redo, |menu| menu.action("Redo", Box::new(Redo)))
            .action(other_view, Box::new(reading::ToggleReadingMode))
            .when(self.has_note_before, |menu| {
                menu.action("Back", Box::new(GoToItemBefore))
            })
            .when_some(self.find, |menu, find| menu.action("Find or Do…", find))
    }
}

const ASK: &str = "Ask Me About This Line…";

/// Asks about a line that is drawn, where the cursor is not.
fn ask_line(
    menu: ContextMenu,
    line: Anchor,
    row: Bounds<Pixels>,
    editor: WeakEntity<Editor>,
) -> ContextMenu {
    menu.entry(ASK, Some(Box::new(AskMeLater)), move |window, cx| {
        if let Some(editor) = editor.upgrade() {
            ask_again::ask_about(editor, line, row, window, cx);
        }
    })
}

/// One line of text at the height of the mouse, for the box of a question to stand under.
fn row_of_mouse(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) -> Bounds<Pixels> {
    let mouse = window.mouse_position();
    let line_height = editor
        .style(cx)
        .text
        .line_height_in_pixels(window.rem_size());
    Bounds::new(
        point(
            editor.window_x_of_lines().unwrap_or(mouse.x),
            mouse.y - line_height / 2.,
        ),
        size(px(0.), line_height),
    )
}

/// Opens the menu of the note for a place in the text of one of its callouts, as if the note had
/// been clicked there.
fn open_in_note(place: Anchor, window: &mut Window, cx: &mut Context<Editor>) {
    let body = cx.weak_entity();
    let mouse = window.mouse_position();
    // The note asks its callouts what is selected in them, and this is one.
    window.defer(cx, move |window, cx| {
        let (note, range) = range_in_note(&body, place..place, cx);
        note.update(cx, |note, cx| {
            let offset = range.start.to_offset(&note.buffer().read(cx).snapshot(cx));
            if let Some(menu) = build_at(note, offset, Some(range.start), window, cx) {
                note.deploy_mouse_context_menu(mouse, menu, window, cx);
                cx.notify();
            }
        })
        .log_err();
    });
}

/// Where in a table a right click was.
#[derive(Clone)]
pub(crate) struct PlaceInTable {
    pub(crate) table: Range<Anchor>,
    pub(crate) part: PartOfTable,
}

#[derive(Clone, Copy)]
pub(crate) enum PartOfTable {
    Cell(TableCellPosition),
    /// The handle of a row or a column.
    Unit(TableUnit),
}

/// Choose where typing resumes before the menu takes note of the selection.
/// A menu over a drawing does not place the cursor as a click in text does.
pub(super) fn close_field(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<bool> {
    let left = field_source::retire(editor, field_source::Exit::Command, window, cx)?;
    Some(left.at.is_some())
}

/// The menu of a right click in a cell of a table, which knows what the editor does not: which
/// cell it was, and what is drawn there.
pub(crate) fn open_for_cell(
    editor: &WeakEntity<Editor>,
    cell: &Range<Anchor>,
    place: PlaceInTable,
    drawn: Option<Thing>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    editor
        .update(cx, |editor, cx| {
            let Some(addon) = editor.addon::<LivePreviewAddon>() else {
                return;
            };
            let is_body = addon.callout.is_some();
            let has_sheet = addon.sheet.is_some();
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let is_read = reading::is_reading(editor);
            // Of a notebook, or selected along with the text around it, which the editor's menu
            // is for.
            if !is_body && !editor.mode().is_full() || is_in_selection(editor, cell.start, cx) {
                return;
            }
            cx.stop_propagation();
            // The text of a callout is a copy.
            if is_body && drawn.is_none() {
                open_in_note(cell.start, window, cx);
                return;
            }
            let has_table_lines = !is_body && refusal(editor, Asks::Control, cx).is_none();
            let resume = addon
                .open_cell()
                .filter(|open| {
                    has_table_lines
                        && matches!(place.part, PartOfTable::Cell(_))
                        && open.cell_range.start.to_offset(&snapshot)
                            == cell.start.to_offset(&snapshot)
                })
                .map(|open| {
                    let field = open.editor.read(cx);
                    let text = field.buffer().read(cx).snapshot(cx);
                    let selection = field.selections.newest_anchor();
                    (
                        open.cell_range.clone(),
                        selection.tail().to_offset(&text)..selection.head().to_offset(&text),
                    )
                });
            let (chosen_words, moved_cursor) = if has_table_lines {
                let Some(closed) = close_cell(editor, &place, window, cx) else {
                    return;
                };
                closed
            } else {
                (None, false)
            };
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            if !is_read && !moved_cursor && keys::table(editor).is_none() {
                keys::beside_table(editor, &place.table, window, cx);
            }
            let is_of_this_table = |table: &Range<Anchor>| {
                let start = cell.start.to_offset(&snapshot);
                !is_body
                    && (table.start.to_offset(&snapshot)..=table.end.to_offset(&snapshot))
                        .contains(&start)
            };
            // Cells that the mouse was dragged over, or a row or a column selected by its handle.
            let has_cells = keys::selected_cells(editor)
                .is_some_and(|cells| is_of_this_table(&cells.table_range));
            let unit = keys::selected_unit(editor)
                .filter(|selected| is_of_this_table(&selected.table_range));
            let has_selected = has_cells || unit.is_some();
            // What is selected as a whole has lines for that alone.
            let table_lines = (has_table_lines && !has_cells)
                .then(|| {
                    let part = unit.map_or(place.part, |unit| PartOfTable::Unit(unit.unit));
                    TableLines::new(editor, place.table.clone(), part, chosen_words, cx)
                })
                .flatten();
            // The only column of a table cannot be deleted.
            let can_cut = has_table_lines
                && (has_cells
                    || unit.is_some_and(|selected| {
                        matches!(selected.unit, TableUnit::Row(_))
                            || fresh_table_at(editor, &selected.table_range, cx)
                                .is_some_and(|(_, table)| table.header.len() > 1)
                    }));
            let can_copy =
                has_selected || !is_body && is_read && reading::has_selected_text(editor, cx);
            let has_first_lines = can_copy || table_lines.is_some();
            let is_plain = drawn.is_none();
            let can_cover =
                is_plain && (has_sheet || sheet::sheet_below(editor, cell.start, cx).is_some());
            let row = row_of_mouse(editor, window, cx);
            let ask = ask_again::line_to_ask_about_at(editor, cell.start, cx).filter(|_| is_plain);
            let ways_on = WaysOn::new(editor, cx);

            let below = cell.start;
            let weak_editor = cx.weak_entity();
            let focus_handle = editor.focus_handle(cx);
            let edits = snapshot.edit_count();
            let menu = ContextMenu::build(window, cx, move |menu, _, _| {
                let menu = menu
                    .context(focus_handle)
                    .when(has_selected, |menu| {
                        lines_for_selected(menu, can_cut, weak_editor.clone(), edits)
                    })
                    .when(can_copy && !has_selected, |menu| {
                        menu.action("Copy", Box::new(Copy))
                    })
                    .when_some(table_lines, |menu, table| table.lines(menu))
                    .when(
                        has_first_lines && (!is_plain || can_cover || ask.is_some()),
                        |menu| menu.separator(),
                    );
                let menu = match drawn {
                    Some(Thing::Link(destination)) => link_lines(menu, destination, weak_editor),
                    Some(Thing::Formula { source, .. }) => formula_lines(menu, source),
                    Some(Thing::Line | Thing::Widget(_)) | None => menu
                        .when(can_cover, |menu| {
                            cover_line(menu, has_sheet, Some(below), weak_editor.clone())
                        })
                        .when_some(ask, |menu, line| ask_line(menu, line, row, weak_editor)),
                };
                ways_on.lines(menu)
            });
            if let Some((cell, selection)) = resume {
                on_escape(editor, &menu, cx, move |note, window, cx| {
                    crate::cells::start_cell_edit(note.downgrade(), cell.clone(), None, window, cx);
                    if let Some(field) = crate::cells::active_cell_editor(note.read(cx)) {
                        field.update(cx, |field, cx| {
                            field.change_selections(Default::default(), window, cx, |selections| {
                                selections.select_ranges([selection.clone()]);
                            })
                        });
                    }
                });
            }
            editor.deploy_mouse_context_menu(event.position, menu, window, cx);
            cx.notify();
        })
        .log_err();
}

/// Escape gives the keys back. Choosing a command or clicking outside
/// the menu has its own destination.
fn on_escape(
    editor: &mut Editor,
    menu: &Entity<ContextMenu>,
    cx: &mut Context<Editor>,
    resume: impl Fn(&Entity<Editor>, &mut Window, &mut App) + 'static,
) {
    let edits = editor.buffer().read(cx).read(cx).edit_count();
    let focus = menu.focus_handle(cx);
    let resume = std::rc::Rc::new(resume);
    let listener = editor.register_action_renderer(move |_, window, cx| {
        let note = cx.weak_entity();
        let focus = focus.clone();
        let resume = resume.clone();
        window.on_action(
            std::any::TypeId::of::<menu::Cancel>(),
            move |_, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture && focus.is_focused(window) {
                    let resume = resume.clone();
                    let note = note.clone();
                    window.defer(cx, move |window, cx| {
                        if note_is_current(&note, edits, cx)
                            && let Some(note) = note.upgrade()
                        {
                            resume(&note, window, cx);
                        }
                    });
                }
            },
        );
    });
    menu.update(cx, |_, cx| {
        cx.on_release(move |_, _| drop(listener)).detach()
    });
}

/// The menu takes the keys from the open cell, so what is in it is written first. Returns the words
/// that are selected in it, if it is the cell that was clicked. A handle that was clicked selects
/// its row or column.
fn close_cell(
    editor: &mut Editor,
    place: &PlaceInTable,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<(Option<String>, bool)> {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let addon = editor.addon::<LivePreviewAddon>()?;
    let active = addon.open_cell().map(|active| {
        let start = active.cell_range.start.to_offset(&snapshot);
        (active.editor.clone(), start)
    });
    let words = active.zip(match place.part {
        PartOfTable::Cell(position) => fresh_table_at(editor, &place.table, cx)
            .and_then(|(_, table)| Some(table.cell_at(position)?.start.to_offset(&snapshot))),
        PartOfTable::Unit(_) => None,
    });
    let words = words.filter(|((_, open), clicked)| open == clicked);
    let words = words.and_then(|((field, _), _)| {
        let field = field.read(cx);
        let snapshot = field.buffer().read(cx).snapshot(cx);
        let selection = field.selections.newest_anchor();
        let words: String = snapshot
            .text_for_range(selection.start..selection.end)
            .collect();
        (!words.is_empty()).then_some(words)
    });
    let moved_cursor = if let PartOfTable::Unit(unit) = place.part {
        // The grip chooses the destination. Moving the note's cursor would
        // clear that selection before the menu can copy or cut it.
        field_source::leave(editor, field_source::Exit::Move, cx)?;
        let selection = TableUnitSelection::new(editor, place.table.clone(), unit, cx);
        keys::set(editor, KeysAt::Unit(selection), cx);
        false
    } else {
        close_field(editor, window, cx)?
    };
    refocus_main_editor(editor, window, cx);
    cx.notify();
    Some((words, moved_cursor))
}

/// What the menu can do to the table it was opened in.
struct TableLines {
    editor: WeakEntity<Editor>,
    table: Range<Anchor>,
    edits: usize,
    /// What "Copy" copies, if nothing in the table is selected.
    copied: Option<Copied>,
    /// The row to change, counted with the header, if there is one.
    row: Option<usize>,
    column: Option<usize>,
    can_delete_column: bool,
}

enum Copied {
    Words(String),
    Cell(String),
}

impl TableLines {
    fn new(
        editor: &Editor,
        table: Range<Anchor>,
        part: PartOfTable,
        words: Option<String>,
        cx: &Context<Editor>,
    ) -> Option<Self> {
        let (_, structure) = fresh_table_at(editor, &table, cx)?;
        let (row, column) = match part {
            PartOfTable::Cell((row, column)) => (Some(row), Some(column)),
            PartOfTable::Unit(TableUnit::Row(row)) => (Some(row + 1), None),
            PartOfTable::Unit(TableUnit::Column(column)) => (None, Some(column)),
        };
        let cell = row
            .zip(column)
            .filter(|position| structure.has_cell_at(*position))
            .and_then(|position| structure.cell_at(position))
            .map(|cell| table_cell_source(cell, &editor.buffer().read(cx).snapshot(cx)));
        Some(Self {
            editor: cx.weak_entity(),
            table,
            edits: editor.buffer().read(cx).read(cx).edit_count(),
            copied: words.map(Copied::Words).or(cell.map(Copied::Cell)),
            row,
            column,
            can_delete_column: structure.header.len() > 1,
        })
    }

    fn lines(self, menu: ContextMenu) -> ContextMenu {
        let Self {
            editor,
            table,
            edits,
            copied,
            row,
            column,
            can_delete_column,
        } = self;
        let change = move |change: TableStructuralChange| {
            let (editor, table) = (editor.clone(), table.clone());
            move |window: &mut Window, cx: &mut App| {
                change_table(&editor, &table, edits, change, window, cx)
            }
        };
        let change_row = change.clone();
        menu.when_some(copied, |menu, copied| {
            menu.entry("Copy", Some(Box::new(Copy)), move |_, cx| match &copied {
                Copied::Words(words) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(words.clone()))
                }
                Copied::Cell(source) => copied_cells::copy(vec![vec![source.clone()]], cx),
            })
        })
        .when_some(row, |menu, row| {
            menu.submenu("Row", move |menu, _, _| {
                // The header is no row of the table's own, and has none above it.
                let above = row.checked_sub(1);
                menu.when_some(above, |menu, index| {
                    let add = change_row(TableStructuralChange::InsertRow(index));
                    menu.entry("Add Above", None, add)
                })
                .entry(
                    "Add Below",
                    None,
                    change_row(TableStructuralChange::InsertRow(row)),
                )
                .when_some(above, |menu, index| {
                    let delete = change_row(TableStructuralChange::DeleteRow(index));
                    menu.entry("Delete", None, delete)
                })
            })
        })
        .when_some(column, |menu, column| {
            menu.submenu("Column", move |menu, _, _| {
                let before = change(TableStructuralChange::InsertColumn(column));
                let after = change(TableStructuralChange::InsertColumn(column + 1));
                menu.entry("Add Before", None, before)
                    .entry("Add After", None, after)
                    .when(can_delete_column, |menu| {
                        let delete = change(TableStructuralChange::DeleteColumn(column));
                        menu.entry("Delete", None, delete)
                    })
            })
        })
    }
}

/// Rows and columns were counted when the menu opened. A change meanwhile
/// can put another cell at the same place.
fn note_is_current(editor: &WeakEntity<Editor>, edits: usize, cx: &App) -> bool {
    editor
        .read_with(cx, |editor, cx| {
            editor.buffer().read(cx).read(cx).edit_count() == edits
        })
        .unwrap_or(false)
}

/// A new row or column gets the cursor.
fn change_table(
    editor: &WeakEntity<Editor>,
    table: &Range<Anchor>,
    edits: usize,
    change: TableStructuralChange,
    window: &mut Window,
    cx: &mut App,
) {
    if !note_is_current(editor, edits, cx) {
        return;
    }
    if matches!(
        change,
        TableStructuralChange::InsertRow(_) | TableStructuralChange::InsertColumn(_)
    ) {
        add_and_edit(editor, table, change, window, cx);
        return;
    }
    editor
        .update(cx, |editor, cx| {
            delete_unit(editor, table, change, window, cx);
        })
        .log_err();
}

/// For the selected cells, row or column of a table.
fn lines_for_selected(
    menu: ContextMenu,
    can_cut: bool,
    editor: WeakEntity<Editor>,
    edits: usize,
) -> ContextMenu {
    let cut_editor = editor.clone();
    menu.when(can_cut, |menu| {
        menu.entry("Cut", Some(Box::new(Cut)), move |window, cx| {
            // Cut copies first. A late lock must leave the clipboard alone too.
            if note_is_current(&cut_editor, edits, cx)
                && cut_editor
                    .read_with(cx, |editor, cx| {
                        refusal(editor, Asks::Control, cx).is_none()
                    })
                    .unwrap_or(false)
            {
                cut_selected_in_table(&cut_editor, window, cx);
            }
        })
    })
    .entry("Copy", Some(Box::new(Copy)), move |_, cx| {
        copy_selected_in_table(&editor, cx);
    })
}

/// Whether what is drawn at `place` is selected along with the text around it, which the menu of
/// the note is for.
pub(crate) fn is_in_selection(editor: &Editor, place: Anchor, cx: &mut Context<Editor>) -> bool {
    let offset = place.to_offset(&editor.buffer().read(cx).snapshot(cx));
    is_selected(editor, offset, false, cx)
        && (!reading::is_reading(editor) || reading::has_selected_text(editor, cx))
}

fn is_selected(
    editor: &Editor,
    offset: MultiBufferOffset,
    include_end: bool,
    cx: &mut App,
) -> bool {
    let map = editor.display_snapshot(cx);
    // A click beside a drawn table leaves an empty selection inside it.
    // Going through display points would expand it to the whole table.
    let snapshot = map.buffer_snapshot();
    editor.selections.all_anchors(&map).iter().any(|selection| {
        let start = selection.start.to_offset(snapshot);
        let end = selection.end.to_offset(snapshot);
        // The right margin of a selected drawing can aim exactly at its end.
        (start..end).contains(&offset) || include_end && start < end && offset == end
    })
}

fn link_lines(
    menu: ContextMenu,
    destination: LinkDestination,
    editor: WeakEntity<Editor>,
) -> ContextMenu {
    let can_open_beside = leads_to_a_file(&destination);
    let open = move |place: OpenIn| {
        let editor = editor.clone();
        let destination = destination.clone();
        move |window: &mut Window, cx: &mut App| {
            open_link_in(place, &editor, &destination, window, cx)
        }
    };
    menu.entry("Open", None, open(OpenIn::Place))
        .when(can_open_beside, |menu| {
            menu.entry("Open Beside", None, open(OpenIn::Beside))
        })
}

fn formula_lines(menu: ContextMenu, source: SharedString) -> ContextMenu {
    menu.entry("Copy LaTeX", None, move |_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(source.trim().to_string()));
    })
}

/// Covers below the cursor when it is not told where.
fn cover_line(
    menu: ContextMenu,
    has_sheet: bool,
    below: Option<Anchor>,
    editor: WeakEntity<Editor>,
) -> ContextMenu {
    let label = if has_sheet {
        "Uncover the Page"
    } else {
        "Cover the Page Below"
    };
    // The command itself is first of all for a question that is asked again.
    menu.entry(label, Some(Box::new(ToggleSheet)), move |window, cx| {
        editor
            .update(cx, |editor, cx| match below {
                Some(below) if !sheet::is_laid(editor) => {
                    sheet::cover_below(editor, below, window, cx)
                }
                _ => sheet::toggle(editor, None, window, cx),
            })
            .log_err();
    })
}

/// What is drawn at `offset` in place of its text.
fn drawn_at<'a>(
    addon: &'a LivePreviewAddon,
    offset: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Option<&'a AppliedBlock> {
    addon.applied_blocks.iter().find(|block| {
        let range = offsets(&block.range, snapshot);
        !block.below
            && !matches!(block.kind, BlockRenderKind::Heading { .. })
            && (range.start..=range.end).contains(&offset)
    })
}

fn offsets(range: &Range<Anchor>, snapshot: &MultiBufferSnapshot) -> Range<MultiBufferOffset> {
    range.start.to_offset(snapshot)..range.end.to_offset(snapshot)
}

/// A table, the properties or a diagram. See [`Thing::Widget`].
fn is_widget(block: &AppliedBlock) -> bool {
    matches!(
        block.kind,
        BlockRenderKind::Table(_) | BlockRenderKind::Frontmatter
    ) || beside::is_diagram(block)
}

fn thing_at(
    markers: &MarkerSet,
    offset: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Thing {
    let offsets = |range| offsets(range, snapshot);
    let drawn = |marker: &crate::markers::InlineMarker| match &marker.kind {
        InlineKind::Link { destination, .. } => Some(Thing::Link(destination.clone())),
        InlineKind::Math { source, .. } => Some(Thing::Formula {
            source: source.clone(),
            block: None,
        }),
        _ => None,
    };
    // A click on the right half of what is drawn is at the end of its source.
    let around = |range: Range<MultiBufferOffset>| range.start <= offset && offset <= range.end;
    markers
        .inline
        .iter()
        .filter(|marker| offsets(&marker.range).contains(&offset))
        .find_map(drawn)
        .or_else(|| {
            markers
                .inline
                .iter()
                .filter(|marker| around(offsets(&marker.range)))
                .find_map(drawn)
        })
        .or_else(|| reading::link_in_text(markers, offset, snapshot).map(Thing::Link))
        .or_else(|| {
            markers
                .blocks
                .iter()
                .filter(|block| around(offsets(&block.range)))
                .find_map(|block| match &block.kind {
                    BlockRenderKind::Math { source } => Some(Thing::Formula {
                        source: source.clone().into(),
                        block: Some(offsets(&block.range)),
                    }),
                    _ => None,
                })
        })
        .unwrap_or(Thing::Line)
}

/// Whether a link leads out of this note and not to the web, so that what it opens can be put
/// beside it.
fn leads_to_a_file(destination: &LinkDestination) -> bool {
    let (LinkDestination::Wikilink(target) | LinkDestination::Markdown(target)) = destination;
    let target = target.trim();
    let is_address = target.contains("://") || target.starts_with("mailto:");
    !is_address && !target.starts_with('#') && !target.is_empty()
}
