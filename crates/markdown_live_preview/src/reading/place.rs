//! Where the text of a note is on the screen, through the callouts that draw a part of it, and
//! the way to keep it there while everything around it is drawn anew.

use std::{iter, ops::Range};

use editor::{
    DisplayPoint, Editor, MeasuredPage, RowExt as _,
    display_map::{BlockId, DisplayRow, DisplaySnapshot, ToDisplayPoint as _},
};
use gpui::{App, Context, Entity, EntityId, Pixels, WeakEntity, Window, WindowId, px};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use text::{Bias, Point};

use super::{book, is_reading, journey::Spot, page::Look};
use crate::{
    LivePreviewAddon,
    blocks::AppliedBlock,
    callout_block::{BodyMapping, CalloutParent, unfold_callouts_around},
    diagram_tab,
    markers::BlockRenderKind,
    note_style::block_markdown_style,
    page::{self, Thing},
    page_layer, question_strip,
};

/// A text on the screen.
#[derive(Clone)]
pub(super) struct Place {
    text: Anchor,
    /// From the top of the window. The editor itself moves when the bars above it go.
    y: Pixels,
    /// Where the widget starts that draws the text, when it is not at the start of one.
    widget_top: Option<Pixels>,
}

impl Place {
    /// The first line of text on the screen, or `None` at the very top of the note, which stays
    /// the top.
    pub(super) fn take(
        editor: &mut Editor,
        window: &Window,
        cx: &mut Context<Editor>,
    ) -> Option<Self> {
        if editor.scroll_position(cx).y <= 0. {
            return None;
        }
        first_text(editor, Wanted::Anything, window, cx)
    }
}

/// Makes a change to a note that nobody has asked for, as when its formulas are typeset, and has
/// the text at the top of its page stay where it is.
pub(crate) fn hold_page(
    note: &Entity<Editor>,
    cx: &mut App,
    change: impl FnOnce(&mut Editor, &mut Context<Editor>),
) {
    let window = held_in(note.read(cx)).and_then(|id| {
        cx.windows()
            .into_iter()
            .find(|window| window.window_id() == id)
    });
    let mut change = Some(change);
    if let Some(window) = window {
        window
            .update(cx, |_, window, cx| {
                note.update(cx, |editor, cx| {
                    let place = Place::take(editor, window, cx);
                    if let Some(change) = change.take() {
                        change(editor, cx);
                    }
                    if place.is_some() && !editor.has_scroll_goal() {
                        keep(place, editor, false, cx);
                    }
                });
            })
            .ok();
    }
    // It is in no window, or that is busy.
    if let Some(change) = change {
        note.update(cx, change);
    }
}

/// The window of a page that stands still. The editor itself sees to a place it was opened at,
/// which it knows from when the page was whole, and to a line it holds while text comes in.
fn held_in(note: &Editor) -> Option<WindowId> {
    let reading = &note.addon::<LivePreviewAddon>()?.reading;
    let is_moving = reading.glide.is_some() || reading.edge.travel.purpose().is_some();
    let is_held = note.has_scroll_goal();
    let stands = is_reading(note) && !is_moving && !is_held;
    reading.window.filter(|_| stands)
}

/// Keep the same line across a change of look. A formula beside its reason
/// takes its offset from the current step each time it is measured.
pub(super) fn keep(
    place: Option<Place>,
    editor: &mut Editor,
    show_cursor: bool,
    cx: &mut Context<Editor>,
) {
    if !editor.holds_line() {
        editor.hold_page_at(place.map(|place| (place.text, place.y)), show_cursor, cx);
    }
}

pub(crate) fn line_height(editor: &mut Editor, window: &Window, cx: &Context<Editor>) -> Pixels {
    editor
        .style(cx)
        .text
        .line_height_in_pixels(window.rem_size())
}

/// Where the line of the text at `position` is, from the top of the window, as it was drawn last.
/// It is the whole row in a table. A widget that is not drawn line by line, or is folded, stands
/// for all that is in it, with a line at its start.
pub(crate) fn screen_y(
    editor: &mut Editor,
    position: Anchor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<Range<Pixels>> {
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    if let Some((body, position)) = position_in_body(editor, position.to_point(snapshot), snapshot)
        && let Some(y) = body.update(cx, |body, cx| {
            let snapshot = body.buffer().read(cx).snapshot(cx);
            let position = snapshot.anchor_after(snapshot.clip_point(position, Bias::Left));
            screen_y(body, position, window, cx)
        })
    {
        return Some(y);
    }
    let point = position.to_point(snapshot);
    if let Some(y) = row_in_widget(editor, cx.entity_id(), point, snapshot, window, cx) {
        return Some(y);
    }
    let formula = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| widget_at(addon, point, snapshot))
        .filter(|widget| matches!(widget.kind, BlockRenderKind::Math { .. }))
        .map(|widget| widget.range.start);
    if let Some(formula) = formula
        && let Some(y) = book::window_y(editor, &formula, window, cx)
    {
        return Some(y);
    }
    let is_in_widget = editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| widget_at(addon, point, snapshot).is_some());
    let mut y = editor.window_y_of_text(position, &map, window, cx)?;
    if is_in_widget {
        y.end = y.end.min(y.start + line_height(editor, window, cx));
    }
    Some(y)
}

/// Where the row of a table or a formula or the line of code is that has the text at `position`. `None` for the
/// very start of the widget, which stands for all of it, and until the widget is drawn.
fn row_in_widget(
    editor: &Editor,
    editor_id: EntityId,
    position: Point,
    snapshot: &MultiBufferSnapshot,
    window: &Window,
    cx: &App,
) -> Option<Range<Pixels>> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    let widget = widget_at(addon, position, snapshot)?;
    drawn_row(
        editor, editor_id, addon, widget, position, snapshot, window, cx,
    )
}

fn drawn_row(
    editor: &Editor,
    editor_id: EntityId,
    addon: &LivePreviewAddon,
    widget: &AppliedBlock,
    position: Point,
    snapshot: &MultiBufferSnapshot,
    window: &Window,
    cx: &App,
) -> Option<Range<Pixels>> {
    let start = widget.range.start.to_point(snapshot);
    if position <= start {
        return None;
    }
    let row = (position.row - start.row) as usize;
    match &widget.kind {
        BlockRenderKind::Table(_) => {
            // Nothing is drawn for the line of dashes under the header.
            page::drawn_table_row(editor_id, addon, widget.block_id, row.saturating_sub(1))
        }
        BlockRenderKind::Markdown => {
            let block = page::drawn_block(editor_id, addon, widget.block_id)?;
            let (above, line_height) = lines_of_code(widget, Look::of(editor), window, cx)?;
            // After the line that opens the block.
            let line = row.checked_sub(1)?;
            let start = (block.top() + above + line_height * line as f32).min(block.bottom());
            Some(start..(start + line_height).min(block.bottom()))
        }
        BlockRenderKind::Math { .. } => {
            page::drawn_formula_row(editor_id, editor, widget, position, cx)
        }
        _ => None,
    }
}

/// How far below the top of a code block its first line starts, and how high each line is. They are
/// not wrapped unless the reader asks for it with the button of the block, and then a line can be
/// further down. `None` for anything else.
fn lines_of_code(
    widget: &AppliedBlock,
    look: Look,
    window: &Window,
    cx: &App,
) -> Option<(Pixels, Pixels)> {
    let is_code = ["```", "~~~"]
        .iter()
        .any(|fence| widget.source.trim_start().starts_with(fence));
    if !is_code || diagram_tab::mermaid_diagram_source(&widget.source).is_some() {
        return None;
    }
    let rem_size = window.rem_size();
    let code = block_markdown_style(look, window, cx).code_block;
    let border = code.border_widths.top?.to_pixels(rem_size);
    let padding = code.padding.top?.to_pixels(px(0.).into(), rem_size);
    let font_size = code.text.font_size?.to_pixels(rem_size);
    let line_height = code.text.line_height?.to_pixels(font_size.into(), rem_size);
    Some((border + padding, window.pixel_snap(line_height)))
}

/// Whether all of the line at `position` can be seen.
fn is_on_screen(
    editor: &mut Editor,
    position: Anchor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> bool {
    screen_y(editor, position, window, cx)
        .and_then(|y| past_edge_of(editor, y))
        .is_some_and(|distance| distance.abs() <= px(1.))
}

/// How many lines the page has to move for all lines of a row that can be chosen.
pub(super) fn lines_to_row(
    editor: &mut Editor,
    row: &Thing,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<f64> {
    let map = editor.display_snapshot(cx);
    let page = MeasuredPage {
        map: &map,
        window,
        bounds: editor.last_bounds().copied()?,
        line_height: line_height(editor, window, cx),
        scrolled: map.visual_y_for_row(editor.scroll_position(cx).y),
        bar_moved: px(0.),
    };
    let mut span = |at| editor.text_span(at, None, &map, page.line_height, window, cx);
    let row = span(row.range.start).start..span(row.range.end).end;
    let (above, below) = (
        question_strip::covered(editor),
        page_layer::covered_foot(editor),
    );
    Some(page.fit(row, above, below) - page.scrolled)
}

fn past_edge_of(editor: &Editor, y: Range<Pixels>) -> Option<Pixels> {
    let bounds = editor.last_bounds().copied()?;
    let top = bounds.top() + question_strip::covered(editor);
    let bottom = (bounds.bottom() - page_layer::covered_foot(editor)).max(top);
    let start = y.start;
    // The start of a row that is higher than the page.
    let end = start + (y.end - y.start).min(bottom - top);
    Some(if start < top {
        start - top
    } else {
        (end - bottom).max(px(0.))
    })
}

/// Scrolls until the text at `position` can be read, however deep in a callout it is.
pub(super) fn bring_into_view(
    editor: &mut Editor,
    position: Anchor,
    _window: &Window,
    cx: &mut Context<Editor>,
) {
    super::uncover(editor, position..position, cx);
    super::chosen_row::moved_otherwise(editor);
    show_line(editor, position, None, cx);
}

/// The cursor, a search result or the open field. Undo can point away from the cursor.
pub(crate) fn show_line(
    editor: &mut Editor,
    position: Anchor,
    field: Option<EntityId>,
    cx: &mut Context<Editor>,
) {
    show_line_keeping_room(editor, position, field, false, cx);
}

/// The caret after a paste keeps the room under it that typing keeps, so the next letter moves nothing.
pub(crate) fn show_pasted_caret(editor: &mut Editor, caret: Anchor, cx: &mut Context<Editor>) {
    show_line_keeping_room(editor, caret, None, true, cx);
}

fn show_line_keeping_room(
    editor: &mut Editor,
    position: Anchor,
    field: Option<EntityId>,
    typing_room: bool,
    cx: &mut Context<Editor>,
) {
    let keep = is_reading(editor) && field.is_none();
    let cursor = editor.selections.newest_anchor().head();
    let arrived = std::cell::Cell::new(None);
    editor.hold_measured::<Place>(position, cx, move |editor, page, cx| {
        if let Some(field) = field {
            crate::field_source::current(editor).filter(|open| open.entity_id() == field)?;
        } else if cursor != editor.selections.newest_anchor().head() {
            return None;
        }
        let inside = field.map(|id| (id, position));
        let span = editor.text_span(
            position,
            inside,
            page.map,
            page.line_height,
            page.window,
            cx,
        );
        let covered = question_strip::covered_at(
            editor,
            page.map.row_for_visual_y(span.start),
            page.line_height,
            cx,
        );
        let foot = page_layer::covered_foot(editor);
        // Keep the text clear of the layer's top rule.
        let mut below = if foot > px(0.) { foot + px(1.) } else { foot };
        if typing_room {
            let (_, room) =
                editor.fit_autoscroll_margins(page.lines(page.bounds.size.height), 1., 0);
            below += page.line_height * room as f32;
        }
        // Find the match with the least scroll. If the lines wrap again,
        // keep those same words at the height where the reader found them.
        let top = span.start;
        let from = arrived.get().map_or(page.scrolled, |y: Pixels| {
            top - page.lines(y - page.bar_moved)
        });
        let to = page.fit_at(from, span, covered, below);
        if keep {
            arrived.set(Some(page.line_height * (top - to) as f32));
        }
        // A table row includes the padding around its text. If only that
        // padding is clipped, a search hit is already fully in sight.
        if to != page.scrolled && is_reading(editor) {
            let buffer = page.map.buffer_snapshot();
            let addon = editor.addon::<LivePreviewAddon>()?;
            if widget_at(addon, position.to_point(buffer), buffer)
                .is_some_and(|block| matches!(block.kind, BlockRenderKind::Table(_)))
                && (to - page.scrolled).abs()
                    <= page.lines(super::measures::Measures::new(cx).cell_padding().1)
            {
                return Some(page.scrolled);
            }
        }
        Some(to)
    });
}

/// Where a reader was in a note, to come back to from another part of it.
#[derive(Clone)]
pub struct WayBack(Option<Place>);

impl WayBack {
    pub fn visit(
        editor: &mut Editor,
        position: Anchor,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Self {
        let way_back = Self(Place::take(editor, window, cx));
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let row = position.to_point(&snapshot).row;
        unfold_callouts_around(editor, row, false, window, cx);
        bring_into_view(editor, position, window, cx);
        way_back
    }

    pub fn follow(self, editor: &mut Editor, _window: &Window, cx: &mut Context<Editor>) {
        super::chosen_row::moved_otherwise(editor);
        keep(self.0, editor, !is_reading(editor), cx);
    }
}

/// Scrolls a note that is being read until the text at `position` is in sight, if it is not.
pub fn show_text(editor: &mut Editor, position: Anchor, window: &Window, cx: &mut Context<Editor>) {
    bring_into_view(editor, position, window, cx);
}

/// For `editor::Addon`: a note that is left in the middle of a callout, or while it is read, is
/// found there again.
pub(crate) fn first_text_on_screen(
    editor: &mut Editor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<(Anchor, Pixels)> {
    let place = first_text(editor, Wanted::Anything, window, cx)?;
    (place.widget_top.is_some() || is_reading(editor)).then_some((place.text, place.y))
}

/// Walk the boxes measured by P2, even before any of them has a hitbox.
pub(crate) fn measured_text(
    editor: &Editor,
    text: Anchor,
    inside: Option<(EntityId, Anchor)>,
    map: &DisplaySnapshot,
    height: Pixels,
    window: &Window,
    cx: &mut App,
) -> Option<Range<f64>> {
    let snapshot = map.buffer_snapshot();
    let position = text.to_point(snapshot);
    let addon = editor.addon::<LivePreviewAddon>()?;
    let block = widget_at(addon, position, snapshot)?;
    if let Some((line, offset, size)) = book::beside(editor, &block.range.start, cx) {
        let row = line.to_display_point(map).row();
        let top = map.visual_y_for_row(row.as_f64())
            + f64::from(map.row_space(row).above)
            + f64::from(offset / height);
        return Some(top..top + f64::from((size / height).max(1.)));
    }
    let row = block.range.start.to_display_point(map).row();
    let top = map.visual_y_for_row(row.as_f64());
    let start = block.range.start.to_point(snapshot);
    // A field asks for its own words, even beside a much taller cell.
    // Undo asks for the whole row, including its padding.
    let in_field = inside.is_some_and(|(id, _)| {
        crate::field_source::current(editor).is_some_and(|field| field.entity_id() == id)
    });
    if (in_field || matches!(block.kind, BlockRenderKind::Math { .. }))
        && let Some(open) = addon.heights.measured_row(block.block_id, None)
    {
        return Some(top + f64::from(open.start / height)..top + f64::from(open.end / height));
    }
    if position > start {
        let line = (position.row - start.row) as usize;
        let part = match block.kind {
            BlockRenderKind::Math { .. } => {
                let rows = map.rows_of(&map.block_for_id(BlockId::Custom(block.block_id))?);
                Some(page::measured_formula_row(
                    addon,
                    block,
                    position,
                    snapshot,
                    height * rows as f32,
                    cx,
                ))
            }
            BlockRenderKind::Table(_) => addon
                .heights
                .measured_row(block.block_id, Some(line.saturating_sub(1))),
            BlockRenderKind::Markdown => {
                lines_of_code(block, Look::of(editor), window, cx).map(|(above, height)| {
                    let y = above + height * line.saturating_sub(1) as f32;
                    y..y + height
                })
            }
            _ => None,
        };
        if let Some(part) = part {
            return Some(top + f64::from(part.start / height)..top + f64::from(part.end / height));
        }
    }
    let (body, inset) = addon.heights.body(block.block_id)?;
    let parent = body
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .callout
        .as_ref()?;
    let local = inside.filter(|(id, _)| *id == body.entity_id());
    let at = parent.body_position(position, snapshot);
    let top = top + f64::from(inset / height);
    body.update(cx, |body, cx| {
        let map = body.display_snapshot(cx);
        let snapshot = map.buffer_snapshot();
        let text = match local {
            Some((_, text)) if text.is_valid(snapshot) => text,
            _ => snapshot.anchor_after(snapshot.clip_point(at?, Bias::Left)),
        };
        let own = line_height(body, window, cx);
        let span = body.text_span(text, inside, &map, own, window, cx);
        let scale = f64::from(own / height);
        Some(top + span.start * scale..top + span.end * scale)
    })
}

/// Puts the cursor into the first text on the screen unless it is on the screen already. While
/// a note is read nobody sees the cursor, so it stays behind when the page moves.
pub(super) fn settle_cursor(
    editor: &mut Editor,
    wanted: Wanted,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let head = editor.selections.newest_anchor().head();
    if is_on_screen(editor, head, window, cx) {
        return;
    }
    // There may be nothing but a widget on the screen.
    let place = first_text(editor, wanted, window, cx)
        .or_else(|| first_text(editor, Wanted::Anything, window, cx));
    if let Some(place) = place {
        super::behaviour::put_cursor(editor, place.text, window, cx);
    }
}

/// Before the note is written again: a click on the page may have left the cursor in a formula or
/// a callout, where it would open the source. It goes to the line beside that. One that was there
/// before the note was read stays. Returns whether to bring it into view.
pub(super) fn leave_widget(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let head = editor.selections.newest_anchor().head();
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return true;
    };
    if addon.reading.written_at == Some(head) {
        return true;
    }
    let Some(widget) = widget_at(addon, head.to_point(&snapshot), &snapshot) else {
        return true;
    };
    let has_own_text = matches!(
        widget.kind,
        BlockRenderKind::Callout { .. } | BlockRenderKind::Quote
    );
    let start = matches!(
        widget.kind,
        BlockRenderKind::Table(_) | BlockRenderKind::Math { .. }
    )
    .then_some(widget.range.start);
    let after = widget.range.end.to_point(&snapshot).row + 1;
    let before = widget.range.start.to_point(&snapshot).row.checked_sub(1);
    let beside = [Some(after), before]
        .into_iter()
        .flatten()
        .map(|row| Point::new(row, 0))
        .filter(|point| {
            *point <= snapshot.max_point() && widget_at(addon, *point, &snapshot).is_none()
        })
        .map(|point| snapshot.anchor_after(point))
        .collect::<Vec<_>>();
    // If a single example fills the screen, the nearest line beside
    // it may be just outside. Typing in its fence would break the example.
    let nearest = beside
        .into_iter()
        .filter_map(|line| {
            let span = screen_y(editor, line, window, cx)?;
            Some((past_edge_of(editor, span)?.abs(), line))
        })
        .min_by_key(|(distance, _)| *distance);
    let place = nearest
        .filter(|(distance, _)| *distance <= px(1.))
        .map(|(_, line)| line)
        .or_else(|| first_text(editor, Wanted::Paragraph, window, cx).map(|p| p.text));
    if let Some(place) = place {
        super::behaviour::put_cursor(editor, place, window, cx);
    } else if !has_own_text && let Some((_, line)) = nearest {
        // A box has a cursor in its own text. Code, a table and a formula have none. Park
        // the cursor beside them until the reader actually types.
        super::behaviour::put_cursor(editor, line, window, cx);
        return false;
    } else if let Some(start) = start {
        // There is no line beside it. A letter in one of its rows would change what that says.
        super::behaviour::put_cursor(editor, start, window, cx);
        return false;
    }
    true
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Wanted {
    Anything,
    /// Not what a widget draws. A cursor there would open its source, which nobody has asked for.
    Paragraph,
}

fn first_text(
    editor: &mut Editor,
    wanted: Wanted,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<Place> {
    let bounds = editor.last_bounds().copied()?;
    let top = bounds.top() + question_strip::covered(editor);
    first_text_within(editor, &(top - px(1.)..bounds.bottom()), wanted, window, cx)
}

/// The first line that starts within `screen`, in `editor` or in a widget in it.
fn first_text_within(
    editor: &mut Editor,
    screen: &Range<Pixels>,
    wanted: Wanted,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<Place> {
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    let last_row = map.max_point().row().0;
    let mut row = editor.scroll_position(cx).y.max(0.) as u32;
    // Only when there is nothing else, as in a table taller than the screen.
    let mut second_choice = None;
    while row <= last_row {
        let at_row = map
            .blocks_in_range(DisplayRow(row)..DisplayRow(row + 1))
            .filter(|(_, block)| block.height() > 0)
            .map(|(start, block)| (block.id(), start.0 + block.height()))
            .next();
        if let Some((id, end)) = at_row {
            row = end.max(row + 1);
            let Some(range) = replaced_by(editor, id) else {
                continue;
            };
            let y = match book::window_y(editor, &range.start, window, cx) {
                Some(y) => y.start,
                None => {
                    editor
                        .window_y_of_text(range.start, &map, window, cx)?
                        .start
                }
            };
            if y >= screen.end {
                break;
            }
            if wanted == Wanted::Paragraph {
                continue;
            }
            let widget = Place {
                text: range.start,
                y,
                widget_top: None,
            };
            if y >= screen.start {
                return Some(widget);
            }
            let start = range.start.to_offset(snapshot);
            // A row is higher or lower in the other look. Anchor one that is in sight, not the
            // top of the code, the table or the formula.
            let addon = editor.addon::<LivePreviewAddon>()?;
            let first = range.start.to_point(snapshot).row + 1;
            let mut rows = first..range.end.to_point(snapshot).row + 1;
            let in_sight =
                widget_at(addon, Point::new(first - 1, 0), snapshot).and_then(|block| match &block
                    .kind
                {
                    BlockRenderKind::Markdown => {
                        let (above, height) = lines_of_code(block, Look::of(editor), window, cx)?;
                        let index = ((screen.start - y - above) / height).ceil().max(0.) as u32;
                        let line = y + above + height * index as f32;
                        Some((first + index, line))
                    }
                    BlockRenderKind::Table(_) | BlockRenderKind::Math { .. } => {
                        rows.find_map(|row| {
                            let at = Point::new(row, 0);
                            let id = cx.entity_id();
                            let line =
                                drawn_row(editor, id, addon, block, at, snapshot, window, cx)?;
                            (line.start >= screen.start).then_some((row, line.start))
                        })
                    }
                    _ => None,
                });
            if let Some((row, line)) = in_sight
                && row <= range.end.to_point(snapshot).row
                && line < screen.end
            {
                return Some(Place {
                    text: snapshot.anchor_after(Point::new(row, 0)),
                    y: line,
                    widget_top: Some(y),
                });
            }
            let inside = body_at(editor, start, snapshot).and_then(|(parent, body)| {
                body.update(cx, |body, cx| {
                    let place = first_text_within(body, screen, Wanted::Anything, window, cx)?;
                    let body_snapshot = body.buffer().read(cx).snapshot(cx);
                    let point = parent.position(place.text.to_point(&body_snapshot), snapshot);
                    Some(Place {
                        text: snapshot.anchor_after(point),
                        y: place.y,
                        widget_top: Some(y),
                    })
                })
            });
            if inside.is_some() {
                return inside;
            }
            second_choice.get_or_insert(widget);
            continue;
        }
        let start = DisplayPoint::new(DisplayRow(row), 0).to_offset(&map, Bias::Left);
        let text = snapshot.anchor_after(start);
        let y = editor.window_y_of_text(text, &map, window, cx)?.start;
        if y >= screen.end {
            break;
        }
        if y >= screen.start && !is_blank(&map, DisplayRow(row)) {
            return Some(Place {
                text,
                y,
                widget_top: None,
            });
        }
        row += 1;
    }
    second_choice
}

pub(super) fn is_blank(map: &DisplaySnapshot, row: DisplayRow) -> bool {
    map.text_chunks(row)
        .flat_map(str::chars)
        .take_while(|character| *character != '\n')
        // An empty line in the source of a callout has only its mark.
        .all(|character| character.is_whitespace() || character == '>')
}

/// What the block stands in for, if it stands in for anything.
fn replaced_by(editor: &Editor, id: BlockId) -> Option<Range<Anchor>> {
    editor
        .addon::<LivePreviewAddon>()?
        .applied_blocks
        .iter()
        .find(|block| !block.below && BlockId::Custom(block.block_id) == id)
        .map(|block| block.range.clone())
}

/// The editor that draws the text of the widget that starts at `start`, if that is on the page. An
/// embedded note is another file's text.
fn body_at(
    editor: &Editor,
    start: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Option<(CalloutParent, Entity<Editor>)> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    let (parent, body) = addon.callout_bodies.iter().find_map(|body| {
        let state = body.state.lock();
        (state.parent.range.start.to_offset(snapshot) == start
            && !matches!(state.parent.mapping, BodyMapping::Embed))
        .then(|| Some((state.parent.clone(), state.editor.clone()?)))
        .flatten()
    })?;
    page::is_drawn(addon, &body).then_some((parent, body))
}

/// The widget that is drawn in place of the line at `position`.
fn widget_at<'a>(
    addon: &'a LivePreviewAddon,
    position: Point,
    snapshot: &MultiBufferSnapshot,
) -> Option<&'a AppliedBlock> {
    addon.applied_blocks.iter().find(|block| {
        !block.below
            && block.range.start.to_point(snapshot).row <= position.row
            && position.row <= block.range.end.to_point(snapshot).row
    })
}

/// Where a position of `editor` is in the body that draws it.
fn position_in_body(
    editor: &Editor,
    position: Point,
    snapshot: &MultiBufferSnapshot,
) -> Option<(Entity<Editor>, Point)> {
    let widget = widget_at(editor.addon::<LivePreviewAddon>()?, position, snapshot)?;
    if widget.collapsed {
        return None;
    }
    let (parent, body) = body_at(editor, widget.range.start.to_offset(snapshot), snapshot)?;
    Some((body, position_in(&parent, position, snapshot)?))
}

/// Where a position of the editor a body is drawn in is in the body, or `None` above its text.
pub(super) fn position_in(
    parent: &CalloutParent,
    position: Point,
    snapshot: &MultiBufferSnapshot,
) -> Option<Point> {
    let first_row = parent.position(Point::zero(), snapshot).row;
    let row = position.row.checked_sub(first_row)?;
    let line_start = parent.position(Point::new(row, 0), snapshot).column;
    Some(Point::new(row, position.column.saturating_sub(line_start)))
}

/// Record what can be seen now for later changes to the height of the box.
/// No layout or movement is requested here.
pub(crate) fn remember_top(editor: &Entity<Editor>, window: &Window, cx: &mut App) -> Option<()> {
    let note = editor.read(cx);
    let addon = note.addon::<LivePreviewAddon>()?;
    // A turn knows how many rows of a tall box to pass. Once there,
    // keep the actual words, even if they wrap at a different width.
    if note.has_scroll_goal()
        && (!note.held_by::<Spot>() || addon.reading.edge.travel.purpose().is_some())
    {
        return None;
    }
    let bounds = note.last_bounds()?;
    let top = bounds.top() + question_strip::covered(note);
    let is_at_top = |body: &&WeakEntity<Editor>| {
        let bounds = body
            .upgrade()
            .filter(|body| page::is_drawn(addon, body))
            .and_then(|body| body.read(cx).last_bounds().copied());
        bounds.is_some_and(|bounds| bounds.top() < top && top < bounds.bottom())
    };
    let bodies = crate::page::drawn_bodies(note);
    let body_in = |outer| bodies.get(&outer)?.iter().find(is_at_top);
    // One callout can stand in another.
    let innermost = iter::successors(body_in(editor.entity_id()), |body| {
        body_in(body.entity_id())
    });
    // A name in the outer note identifies an embed, not a row within
    // it. Keep the text in the embedded file, including its own boxes.
    let mut body = None;
    let mut embedded = false;
    for drawn in innermost {
        body = Some(drawn.clone());
        if crate::callout_block::callout_parent(drawn, cx)
            .is_some_and(|parent| matches!(parent.mapping, BodyMapping::Embed))
        {
            embedded = true;
            break;
        }
    }
    let body = body?;
    let screen = top - px(1.)..window.viewport_size().height;
    let Place { text, y, .. } = body
        .update(cx, |body, cx| {
            first_text_within(body, &screen, Wanted::Anything, window, cx)
        })
        .ok()??;
    let (_, range) = crate::callout_block::range_in_note(&body, text..text, cx);
    editor.update(cx, |editor, cx| {
        editor.release_hold::<Spot>();
        // An embed has no source line in the outer buffer. Until its map
        // is ready, the edge of its card cannot tell us where the words go.
        let drawn = (!embedded).then_some(y);
        editor.remember_body_line(range.start, (body.entity_id(), text), drawn, window, cx);
    });
    Some(())
}
