//! A press beside something that is drawn in place of text: a table, the properties, a picture, a
//! callout. To the editor all of the drawing is one place, the start of that text, where a letter
//! would go before the first `|` of a table. Beside text a press goes to the line it is next to,
//! and so it does here. A table and the properties are written in where they are drawn, so letting
//! go opens the first or the last cell of that line.

use std::ops::Range;

use editor::{
    Editor,
    display_map::{BlockContext, BlockId, CustomBlockId},
};
use gpui::{
    App, Context, Entity, Hitbox, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    WeakEntity, Window,
};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _, ToPoint as _};

use crate::{
    AppliedBlock, BlockRenderKind, FrontmatterValue, LivePreviewAddon, active_cell_editor,
    column::TextRoom, fresh_table_at, page, parse_frontmatter_properties, reading::is_reading,
    start_cell_edit, start_property_edit, still_page::selections_open_source,
};

/// A drawing and the room beside it, in this frame.
pub(crate) struct Beside {
    editor: WeakEntity<Editor>,
    widget: CustomBlockId,
    /// Where the text of the note has its left and right edge in the window.
    text: Range<Pixels>,
    /// The right edge of the editor.
    pub(crate) right: Pixels,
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
        Some(Self {
            editor: editor.clone(),
            widget,
            text: bounds.left() + room.left..bounds.left() + room.right(),
            right: bounds.right(),
        })
    }

    /// Goes before the drawing is painted, so that it hears first of a press that is its own.
    pub(crate) fn listen(self, hitbox: Hitbox, window: &mut Window) {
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
                        aim(editor, widget, &text, event.position, cx);
                    })
                    // The editor was closed.
                    .ok();
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase.bubble()
                && event.button == MouseButton::Left
                && let Some(editor) = editor.upgrade()
                && let Some(line) = written_line(editor.read(cx), widget, cx)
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
    at: Point<Pixels>,
    cx: &mut Context<Editor>,
) {
    let is_aimed = editor
        .aimed_press()
        .is_some_and(|(aimed_at, _)| aimed_at == at);
    if is_aimed {
        return;
    }
    if let Some(place) = place_beside(editor, widget, text, at, cx) {
        editor.aim_press(at, place);
    }
}

fn place_beside(
    editor: &Editor,
    widget: CustomBlockId,
    text: &Range<Pixels>,
    at: Point<Pixels>,
    cx: &Context<Editor>,
) -> Option<Anchor> {
    let applied = find_widget(editor, widget)?;
    if !applied.kind.stays_drawn_when_selected() && !selections_open_source(editor) {
        return None;
    }
    let editor_id = cx.entity_id();
    let ink = page::drawn_ink(editor_id, editor.addon::<LivePreviewAddon>()?, widget);
    let drawing = match &applied.kind {
        BlockRenderKind::Table(_)
        | BlockRenderKind::Image { .. }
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

/// The line that the press now ending was beside. A press that selected text opens nothing.
fn written_line(editor: &Editor, widget: CustomBlockId, cx: &App) -> Option<WrittenLine> {
    let (_, place) = editor.aimed_press()?;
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
            start_property_edit(editor.downgrade(), line.range, key, window, cx);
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
