//! A press beside something that is drawn in place of text: a table, the properties, a picture, a
//! callout. To the editor all of the drawing is one place, the start of that text, where a letter
//! would go before the first `|` of a table. Beside text a press goes to the line it is next to,
//! and so it does here. A table and the properties are written in where they are drawn, so letting
//! go opens the first or the last cell of that line.
//!
//! The keys can bring the cursor to either end of such a drawing too, and a click below the last one
//! of a note does. What is typed there gets a line of its own.

use std::ops::Range;

use editor::{
    Editor,
    display_map::{BlockContext, BlockId, CustomBlockId},
};
use gpui::{
    App, Context, Entity, Hitbox, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    WeakEntity, Window,
};
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use text::Point as TextPoint;

use crate::{
    LivePreviewAddon,
    blocks::AppliedBlock,
    cells::{active_cell_editor, start_cell_edit},
    column::TextRoom,
    markers::BlockRenderKind,
    page,
    property_card::{FrontmatterValue, parse_frontmatter_properties, start_property_edit},
    reading::is_reading,
    still_page::selections_open_source,
    tables::{exclude_math_pipes, fresh_table_at, unescaped_table_pipes},
};

/// A drawing and the room beside it, in this frame.
pub(crate) struct Beside {
    editor: WeakEntity<Editor>,
    widget: CustomBlockId,
    /// Where the text of the note has its left and right edge in the window.
    text: Range<Pixels>,
    /// The right edge of the editor.
    pub(crate) right: Pixels,
    /// The lower edge of the editor, for what the note ends with: below that is no line to press.
    pub(crate) foot: Option<Pixels>,
}

impl Beside {
    /// `None` where nothing is written.
    pub(crate) fn new(
        editor: &WeakEntity<Editor>,
        indent_columns: u32,
        block_cx: &BlockContext,
    ) -> Option<Self> {
        let BlockId::Custom(widget) = block_cx.block_id else {
            return None;
        };
        let room = TextRoom::of(editor, indent_columns, block_cx);
        let entity = editor.upgrade()?;
        let note = entity.read(block_cx.app);
        let bounds = note.last_bounds().filter(|_| !is_reading(note))?;
        let snapshot = note.buffer().read(block_cx.app).snapshot(block_cx.app);
        let is_last = find_widget(note, widget)
            .is_some_and(|applied| applied.range.end.to_offset(&snapshot) == snapshot.len());
        Some(Self {
            editor: editor.clone(),
            widget,
            text: bounds.left() + room.left..bounds.left() + room.right(),
            right: bounds.right(),
            foot: is_last.then(|| bounds.bottom()),
        })
    }

    /// Goes before the drawing is painted, so that it hears first of a press that is its own. The
    /// drawing ends at `bottom`, and what the note ends with has the room below it too.
    pub(crate) fn listen(self, hitbox: Hitbox, bottom: Pixels, window: &mut Window) {
        let Self {
            editor,
            widget,
            text,
            ..
        } = self;
        let middle_editor = editor.clone();
        let middle_hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase.bubble()
                && event.button == MouseButton::Middle
                && middle_hitbox.is_hovered(window)
                && stays_drawn(&middle_editor, widget, cx)
            {
                cx.stop_propagation();
            }
        });
        let middle_editor = editor.clone();
        let middle_hitbox = hitbox.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase.bubble()
                && event.button == MouseButton::Middle
                && middle_hitbox.is_hovered(window)
                && stays_drawn(&middle_editor, widget, cx)
            {
                keep_from_pasting(&middle_editor, window, cx);
            }
        });
        let pressed_editor = editor.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase.bubble()
                && event.button == MouseButton::Left
                && !event.modifiers.modified()
                && !window.default_prevented()
                && hitbox.is_hovered(window)
            {
                pressed_editor
                    .update(cx, |editor, cx| {
                        aim(editor, widget, &text, bottom, event.position, cx);
                    })
                    // The editor was closed.
                    .ok();
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase.bubble()
                && event.button == MouseButton::Left
                && let Some(editor) = editor.upgrade()
                && let Some(line) = written_line(editor.read(cx), widget, bottom, cx)
            {
                // First the editor hears of it too, and ends its press.
                window.defer(cx, move |window, cx| open_field(&editor, line, window, cx));
            }
        });
    }
}

fn find_widget(editor: &Editor, widget: CustomBlockId) -> Option<&AppliedBlock> {
    editor
        .addon::<LivePreviewAddon>()?
        .applied_blocks
        .iter()
        .find(|applied| applied.block_id == widget && !applied.below)
}

fn stays_drawn(editor: &WeakEntity<Editor>, widget: CustomBlockId, cx: &App) -> bool {
    editor.upgrade().is_some_and(|editor| {
        find_widget(editor.read(cx), widget)
            .is_some_and(|applied| applied.kind.stays_drawn_when_selected())
    })
}

/// The middle button pastes where it is let go. The editor knows no place in a drawing, so it would
/// paste before the first sign of its source.
fn keep_from_pasting(editor: &WeakEntity<Editor>, window: &mut Window, cx: &mut App) {
    editor
        .update(cx, |editor, cx| {
            // Text was selected with the button, and the editor pastes nothing then.
            if editor.has_pending_nonempty_selection() {
                return;
            }
            if editor.has_pending_selection() {
                editor.end_unheard_press(window, cx);
            }
            cx.stop_propagation();
        })
        // The editor was closed.
        .ok();
}

/// Aims a press that nothing in the drawing took at the line it is beside.
fn aim(
    editor: &mut Editor,
    widget: CustomBlockId,
    text: &Range<Pixels>,
    bottom: Pixels,
    at: Point<Pixels>,
    cx: &mut Context<Editor>,
) {
    let is_aimed = editor
        .aimed_press()
        .is_some_and(|(aimed_at, _)| aimed_at == at);
    if is_aimed {
        return;
    }
    if let Some(place) = place_beside(editor, widget, text, bottom, at, cx) {
        editor.aim_press(at, place);
    }
}

fn place_beside(
    editor: &Editor,
    widget: CustomBlockId,
    text: &Range<Pixels>,
    bottom: Pixels,
    at: Point<Pixels>,
    cx: &Context<Editor>,
) -> Option<Anchor> {
    let applied = find_widget(editor, widget)?;
    if !applied.kind.stays_drawn_when_selected() && !selections_open_source(editor) {
        return None;
    }
    if at.y >= bottom {
        return Some(applied.range.end);
    }
    let editor_id = cx.entity_id();
    let ink = page::drawn_ink(editor_id, editor.addon::<LivePreviewAddon>()?, widget);
    let drawing = match &applied.kind {
        BlockRenderKind::Table(_)
        | BlockRenderKind::Image { .. }
        | BlockRenderKind::Svg
        | BlockRenderKind::Frontmatter
        | BlockRenderKind::Math { .. } => {
            ink.map_or_else(|| text.clone(), |ink| ink.left()..ink.right())
        }
        _ => text.clone(),
    };
    // On the others a press has a meaning of its own.
    if !applied.kind.stays_drawn_when_selected() && drawing.contains(&at.x) {
        return None;
    }
    let is_start = at.x < drawing.start + (drawing.end - drawing.start) / 2.;
    let place = page::end_of_line(editor_id, editor, applied, at.y, is_start, cx)?;
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    Some(snapshot.anchor_before(place))
}

/// A line of a table or of the properties.
struct WrittenLine {
    /// Of all of the table.
    range: Range<Anchor>,
    is_table: bool,
    /// The end of the line that the press was at.
    place: Anchor,
}

/// The line that the press now ending was beside. A press that selected text opens nothing, and
/// neither does one below the drawing.
fn written_line(
    editor: &Editor,
    widget: CustomBlockId,
    bottom: Pixels,
    cx: &App,
) -> Option<WrittenLine> {
    let (_, place) = editor.aimed_press().filter(|(at, _)| at.y < bottom)?;
    let applied = find_widget(editor, widget)?;
    let is_table = match applied.kind {
        BlockRenderKind::Table(_) => true,
        BlockRenderKind::Frontmatter => false,
        _ => return None,
    };
    if editor.read_only(cx) {
        return None;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let offset = place.to_offset(&snapshot);
    let is_inside = applied.range.start.to_offset(&snapshot) <= offset
        && offset <= applied.range.end.to_offset(&snapshot);
    is_inside.then(|| WrittenLine {
        range: applied.range.clone(),
        is_table,
        place,
    })
}

/// What can be written in at an end of a line.
enum Field {
    Cell(Range<Anchor>),
    Property(String),
    /// A property that is written in its source.
    Source,
}

fn open_field(editor: &Entity<Editor>, line: WrittenLine, window: &mut Window, cx: &mut App) {
    let Some((field, at_end)) = field_at(editor.read(cx), &line, cx) else {
        return;
    };
    let field_editor = match field {
        Field::Cell(cell) => {
            start_cell_edit(editor.downgrade(), cell, None, window, cx);
            active_cell_editor(editor.read(cx))
        }
        Field::Property(key) => {
            start_property_edit(editor.downgrade(), line.range, Some(key), window, cx);
            let addon = editor.read(cx).addon::<LivePreviewAddon>();
            addon
                .and_then(|addon| addon.active_property.as_ref())
                .map(|active| active.editor.clone())
        }
        Field::Source => {
            editor.update(cx, |editor, cx| {
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                    addon.source_revealed = Some(line.range);
                }
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let place = line.place.to_offset(&snapshot);
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([place..place]);
                });
            });
            None
        }
    };
    if let Some(field_editor) = field_editor {
        put_cursor_at_end(&field_editor, at_end, window, cx);
    }
}

/// The field at the start or the end of a line, and whether it is the end.
fn field_at(editor: &Editor, line: &WrittenLine, cx: &App) -> Option<(Field, bool)> {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let place = line.place.to_point(&snapshot);
    let start = line.range.start.to_point(&snapshot);
    let index = place.row.checked_sub(start.row)?;
    if line.is_table {
        let (_, structure) = fresh_table_at(editor, &line.range, cx)?;
        // Below the header is the line that is not drawn.
        let cells = match index.checked_sub(2) {
            None => &structure.header,
            Some(row) => structure.rows.get(row as usize)?,
        };
        // One that the source leaves out has no place.
        let mut cells = cells
            .iter()
            .filter(|cell| **cell != (Anchor::Min..Anchor::Min));
        let first = cells.next()?;
        let at_end = first.start.to_point(&snapshot) < place;
        let cell = if at_end {
            cells.next_back().unwrap_or(first)
        } else {
            first
        };
        return Some((Field::Cell(cell.clone()), at_end));
    }
    let source: String = snapshot.text_for_range(line.range.clone()).collect();
    let property = parse_frontmatter_properties(&source)
        .into_iter()
        .find(|property| {
            let before = &source[..property.value_span.start];
            before.matches('\n').count() == index as usize
        })?;
    let field = match property.value {
        FrontmatterValue::Scalar(_) => Field::Property(property.key),
        FrontmatterValue::List(_) | FrontmatterValue::Mapping(_) => Field::Source,
    };
    Some((field, place.column > 0))
}

pub(crate) fn put_cursor_at_end(
    field: &Entity<Editor>,
    at_end: bool,
    window: &mut Window,
    cx: &mut App,
) {
    field.update(cx, |field, cx| {
        let end = field.buffer().read(cx).snapshot(cx).len();
        let place = if at_end { end } else { MultiBufferOffset(0) };
        field.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([place..place]);
        });
    });
}

/// Whether a letter before or after the source of a drawing breaks it, as one before the first `|`
/// of a table does. The cursor does not show there.
pub(crate) fn has_ends_of_its_own(kind: &BlockRenderKind) -> bool {
    matches!(
        kind,
        BlockRenderKind::Table(_) | BlockRenderKind::Frontmatter
    )
}

/// Room for text at an end of a table or of the properties.
pub(crate) struct Room {
    at: TextPoint,
    /// The lines that go in at that place.
    lines: String,
    /// Where between those lines the text goes.
    text_at: usize,
    /// Whether it is the line under a table, where a table that is written by hand goes on.
    pub(crate) is_below: bool,
}

impl Room {
    pub(crate) fn make(self, editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
        editor.transact(window, cx, |editor, window, cx| {
            let at = self.at.to_offset(&editor.buffer().read(cx).snapshot(cx));
            let cursor = at + self.text_at;
            editor.edit([(at..at, self.lines)], cx);
            crate::field_source::put_cursor(editor, cursor, window, cx);
            // The drawing can still reach this cursor until the note is parsed again.
            // Only the first letter needs a paragraph.
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.after_field = None;
            }
        });
    }
}

/// See [`editor::Addon::typed_text`]. The text goes to the cursor as always, which has a line of its
/// own by then. A table that is typed by hand goes on where it ends, with a space or a `|`.
pub(crate) fn type_beside_widget(
    editor: &mut Editor,
    text: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if text != Some("")
        && (!text.is_some_and(goes_on) || after_field(editor))
        && let Some(room) = room_at_cursor(editor, cx)
    {
        room.make(editor, window, cx);
    }
    false
}

pub(crate) fn goes_on(text: &str) -> bool {
    text.is_empty() || text.starts_with(|sign: char| sign.is_whitespace() || sign == '|')
}

// Even a space after leaving a field belongs to the paragraph, including when
// the last row still has room for a cell.
fn after_field(editor: &Editor) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.after_field)
        .is_some_and(|[end, _]| editor.selections.newest_anchor().head() == end)
}

/// `None` where the cursor is not at an end of a drawn table or of the properties.
pub(crate) fn room_at_cursor(editor: &Editor, cx: &App) -> Option<Room> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    if editor.selections.count() != 1 || editor.read_only(cx) {
        return None;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let selection = editor.selections.newest_anchor();
    let cursor = selection.head().to_point(&snapshot);
    if selection.tail().to_point(&snapshot) != cursor {
        return None;
    }
    let from_field = after_field(editor);
    addon
        .applied_blocks
        .iter()
        .filter(|applied| !applied.below)
        .find_map(|applied| room_at(applied, cursor, from_field, &snapshot))
}

fn room_at(
    applied: &AppliedBlock,
    cursor: TextPoint,
    from_field: bool,
    snapshot: &MultiBufferSnapshot,
) -> Option<Room> {
    let start = applied.range.start.to_point(snapshot);
    let end = applied.range.end.to_point(snapshot);
    let line_end = TextPoint::new(cursor.row, snapshot.line_len(MultiBufferRow(cursor.row)));
    let text_of = |range: Range<TextPoint>| snapshot.text_for_range(range).collect::<String>();
    let is_blank = |row| {
        let end = TextPoint::new(row, snapshot.line_len(MultiBufferRow(row)));
        text_of(TextPoint::new(row, 0)..end).trim().is_empty()
    };
    // A table needs a blank line before the paragraph. Keep one after
    // it too if the following line is already in use.
    let after = |at: TextPoint, text_at: usize| {
        let is_below = at.row > end.row;
        let occupied =
            (is_below || from_field) && at.row < snapshot.max_point().row && !is_blank(at.row + 1);
        Room {
            at,
            lines: "\n".repeat(text_at + usize::from(occupied)),
            text_at,
            is_below,
        }
    };
    if matches!(applied.kind, BlockRenderKind::Table(_))
        && cursor.row == end.row + 1
        && is_blank(cursor.row)
    {
        return Some(after(cursor, 1));
    }
    if cursor.row != start.row && cursor.row != end.row {
        return None;
    }
    let before = text_of(TextPoint::new(cursor.row, 0)..cursor);
    let is_at_start = cursor.row == start.row && before.trim().is_empty();
    let is_at_end = cursor.row == end.row && text_of(cursor..line_end).trim().is_empty();
    match &applied.kind {
        BlockRenderKind::Table(_) if is_at_start => Some(Room {
            at: cursor,
            lines: format!("\n\n{before}"),
            text_at: 0,
            is_below: false,
        }),
        BlockRenderKind::Table(table) if is_at_end => {
            (from_field || is_full_row(&before, table.alignments.len())).then(|| after(cursor, 2))
        }
        // Nothing can be written above the properties. Until they are read again, the line that was
        // just begun below them counts as theirs.
        BlockRenderKind::Frontmatter
            if is_at_start || is_at_end && matches!(before.trim(), "---" | "+++") =>
        {
            Some(after(end, 1))
        }
        _ => None,
    }
}

/// Whether a row of a table has all its cells and is closed. Until then, what is typed after it is
/// the text of the next cell.
fn is_full_row(row: &str, columns: usize) -> bool {
    let row = row.trim();
    let mut pipes = unescaped_table_pipes(row);
    exclude_math_pipes(row, &mut pipes);
    pipes.last() == Some(&(row.len().saturating_sub(1)))
        && pipes.len() >= columns + usize::from(row.starts_with('|'))
}
