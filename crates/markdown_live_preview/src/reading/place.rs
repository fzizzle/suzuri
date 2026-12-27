//! Where the text of a note is on the screen, through the callouts that draw a part of it, and
//! the way to keep it there while everything around it is drawn anew.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use editor::{
    DisplayPoint, Editor,
    display_map::{BlockId, DisplayRow, DisplaySnapshot},
};
use gpui::{App, Context, Entity, EntityId, Pixels, Window, WindowId, px};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use text::{Bias, Point};

use super::{book, is_reading, page::Look};
use crate::{
    LivePreviewAddon,
    blocks::AppliedBlock,
    callout_block::{BodyMapping, CalloutParent},
    diagram_tab,
    markers::BlockRenderKind,
    note_style::block_markdown_style,
    page,
    page::{Page, Thing},
    page_layer, question_strip,
};

/// Widgets are measured while they are drawn, so where a text ends up is only known after a frame
/// or two.
const FRAMES_TO_SETTLE: usize = 5;

/// A note that is being opened has to be parsed first, and the pictures in it are read from the
/// disk, which can take a while after everything else has come to rest. It is looked after for
/// this long, or until the student does something in it.
const TIME_TO_OPEN: Duration = Duration::from_secs(4);
/// Until then the cursor is put to its own place too.
const TIME_TO_PUT_CURSOR: Duration = Duration::from_secs(1);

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

    /// Puts the text back to where it was.
    pub(super) fn restore(
        self,
        editor: &mut Editor,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) {
        if let Some((line, below)) = book::line_beside(editor, &self.text, cx) {
            editor.scroll_text_to_window_y(line, self.y - below, cx);
            return;
        }
        let inside_widget = self.widget_top.and_then(|widget_top| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let point = self.text.to_point(&snapshot);
            position_in_body(editor, point, &snapshot)?;
            Some(screen_y(editor, self.text, window, cx)?.start - widget_top)
        });
        let y = self.y - inside_widget.unwrap_or_default();
        // The editor puts nothing above its top, where the widget begins that the text is in.
        let is_above = editor.last_bounds().is_some_and(|bounds| y < bounds.top());
        let map = editor.display_snapshot(cx);
        if inside_widget.is_some()
            && is_above
            && let Some(widget) = editor.window_y_of_text(self.text, &map, window, cx)
        {
            scroll_by(editor, widget.start - y, window, cx);
            return;
        }
        editor.scroll_text_to_window_y(self.text, y, cx);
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
                    // Formulas come in batches, and the page may still be on its way back.
                    let held = editor.addon::<LivePreviewAddon>().and_then(|addon| {
                        let (movement, place) = addon.reading.held.as_ref()?;
                        (*movement == addon.reading.movements).then(|| place.clone())
                    });
                    let place = held.or_else(|| Place::take(editor, window, cx));
                    let rows = editor.display_snapshot(cx).rows_id();
                    if let Some(change) = change.take() {
                        change(editor, cx);
                    }
                    if let Some(place) = place {
                        // What is measured later is seen to by `keep`.
                        if editor.display_snapshot(cx).rows_id() != rows {
                            place.clone().restore(editor, window, cx);
                        }
                        keep(Some(place.clone()), editor, window, cx);
                        hold(place, editor, window, cx);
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

/// Until `keep` is done.
fn hold(place: Place, editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let movement = addon.reading.movements;
    addon.reading.held = Some((movement, place));
    after_frame(FRAMES_TO_SETTLE, window, cx, move |left, editor, _, _| {
        if left <= 1
            && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
        {
            addon.reading.held.take_if(|(held, _)| *held == movement);
        }
    });
}

/// The window of a page that stands still. The editor itself sees to a place it was opened at,
/// which it knows from when the page was whole, and to a line it holds while text comes in.
fn held_in(note: &Editor) -> Option<WindowId> {
    let reading = &note.addon::<LivePreviewAddon>()?.reading;
    let is_moving = reading.glide.is_some() || reading.edge.travel.purpose().is_some();
    let is_held = note.opened_text().is_some() || note.holds_line();
    let stands = is_reading(note) && !is_moving && !is_held;
    reading.window.filter(|_| stands)
}

/// Goes on putting `place` back while the widgets around it are measured. `None` is the very top of
/// the note. For someone who goes on writing the line of the cursor is in view as well: the lines
/// are not as high as on the page, and the cursor may have been at the edge of that.
pub(super) fn keep(
    place: Option<Place>,
    editor: &mut Editor,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    over_frames(editor, window, cx, move |editor, window, cx| {
        // Text has come in meanwhile, and the editor sees to the page.
        if editor.holds_line() {
            return;
        }
        let Some(bounds) = editor.last_bounds().copied() else {
            return;
        };
        let distance = match &place {
            // Not under the bars that are above the editor now.
            Some(place) => screen_y(editor, place.text, window, cx)
                .map(|y| y.start - place.y.max(bounds.top())),
            None => {
                let scrolled = super::behaviour::scrolled(editor, cx);
                Some(line_height(editor, window, cx) * -scrolled as f32)
            }
        };
        let Some(mut distance) = distance else {
            return;
        };
        if !is_reading(editor) {
            let cursor = editor.selections.newest_anchor().head();
            distance += past_edge(editor, cursor, distance, window, cx).unwrap_or_default();
        }
        if distance.abs() > px(1.) {
            scroll_by(editor, distance, window, cx);
        }
    });
}

/// Calls `act` after each of the next frames that are drawn, unless the reader moves the page
/// meanwhile or it is to be somewhere else.
pub(super) fn over_frames(
    editor: &mut Editor,
    window: &Window,
    cx: &mut Context<Editor>,
    act: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.reading.movements += 1;
    let movement = addon.reading.movements;
    editor.leave_opened_place();
    after_frame(
        FRAMES_TO_SETTLE,
        window,
        cx,
        move |left, editor, window, cx| {
            let is_current = editor
                .addon::<LivePreviewAddon>()
                .is_some_and(|addon| addon.reading.movements == movement);
            // The callbacks of a frame run before it is drawn, so the first one finds nothing new.
            if is_current && left < FRAMES_TO_SETTLE {
                act(editor, window, cx);
            }
        },
    );
}

fn after_frame(
    left: usize,
    window: &Window,
    cx: &mut Context<Editor>,
    act: impl Fn(usize, &mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) {
    let editor = cx.weak_entity();
    window.on_next_frame(move |window, cx| {
        editor
            .update(cx, |editor, cx| {
                act(left, editor, window, cx);
                if left > 1 {
                    after_frame(left - 1, window, cx, act);
                }
            })
            .ok();
    });
}

pub(crate) fn scroll_by(
    editor: &mut Editor,
    distance: Pixels,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let line_height = line_height(editor, window, cx);
    super::behaviour::scroll_by_lines(editor, f64::from(distance / line_height), window, cx);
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
pub(super) fn is_on_screen(
    editor: &mut Editor,
    position: Anchor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> bool {
    past_edge(editor, position, px(0.), window, cx).is_some_and(|distance| distance.abs() <= px(1.))
}

/// How far the page has to be scrolled for all of the line at `position` to be seen, once it has
/// been scrolled by `scrolled`.
fn past_edge(
    editor: &mut Editor,
    position: Anchor,
    scrolled: Pixels,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<Pixels> {
    let y = screen_y(editor, position, window, cx)?;
    past_edge_of(editor, y, scrolled)
}

/// The same for a row that can be chosen, with all its lines.
pub(super) fn past_edge_of_row(
    editor: &mut Editor,
    row: &Thing,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<Pixels> {
    let height = Page::of(cx.entity_id(), editor, cx)?.height_of_formula(row);
    let y = match height {
        Some(y) => y,
        None => {
            let first = screen_y(editor, row.range.start, window, cx)?;
            let last = screen_y(editor, row.range.end, window, cx)?;
            first.start..last.end.max(first.end)
        }
    };
    past_edge_of(editor, y, px(0.))
}

fn past_edge_of(editor: &Editor, y: Range<Pixels>, scrolled: Pixels) -> Option<Pixels> {
    let bounds = editor.last_bounds().copied()?;
    let top = bounds.top() + question_strip::covered(editor);
    let bottom = (bounds.bottom() - page_layer::covered_foot(editor)).max(top);
    let start = y.start - scrolled;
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
    window: &Window,
    cx: &mut Context<Editor>,
) {
    super::uncover(editor, position..position, cx);
    super::chosen_row::moved_otherwise(editor);
    over_frames(editor, window, cx, move |editor, window, cx| {
        let Some(bounds) = editor.last_bounds().copied() else {
            return;
        };
        if !is_on_screen(editor, position, window, cx)
            && let Some(y) = screen_y(editor, position, window, cx)
        {
            let target = bounds.top() + bounds.size.height / 4.;
            scroll_by(editor, y.start - target, window, cx);
        }
    });
}

/// Where a reader was in a note, to come back to from another part of it.
#[derive(Clone)]
pub struct WayBack(Option<Place>);

impl WayBack {
    pub fn take(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) -> Self {
        Self(Place::take(editor, window, cx))
    }

    pub fn follow(self, editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) {
        super::chosen_row::moved_otherwise(editor);
        keep(self.0, editor, window, cx);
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

/// Shows the text a note is opened at where it was on the screen. The editor sees to that for its
/// own lines, not for those that a callout draws.
pub(crate) fn settle_opened_place(_: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let opened = cx.background_executor().now();
    settle_opened_over_frames(opened, None, window, cx);
}

fn settle_opened_over_frames(
    opened: Instant,
    cursor: Option<Range<Anchor>>,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    // A note that is closed meanwhile is let go.
    after_frame(1, window, cx, move |_, editor, window, cx| {
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(opened);
        let cursor_now = editor.selections.newest_anchor().range();
        // What a click opens is not to move away from the pointer.
        let is_moved = cursor.as_ref().is_some_and(|cursor| *cursor != cursor_now);
        if elapsed >= TIME_TO_OPEN || (is_moved && elapsed >= TIME_TO_PUT_CURSOR) {
            return;
        }
        match opened_text_on_screen(editor, window, cx) {
            OpenedText::OffBy(distance) if distance.abs() > px(1.) => {
                let lines = distance / line_height(editor, window, cx);
                editor.correct_opened_place(f64::from(lines), window, cx);
            }
            OpenedText::OffBy(_) | OpenedText::NotDrawn => {}
            OpenedText::Settled => return,
        }
        settle_opened_over_frames(opened, Some(cursor_now), window, cx);
    });
}

enum OpenedText {
    NotDrawn,
    OffBy(Pixels),
    /// Somebody has moved the page, or the editor has the text where it belongs.
    Settled,
}

fn opened_text_on_screen(
    editor: &mut Editor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> OpenedText {
    let (Some(opened), Some(addon)) = (editor.opened_text(), editor.addon::<LivePreviewAddon>())
    else {
        return OpenedText::Settled;
    };
    let is_parsed = addon.markers.is_some()
        || editor
            .buffer()
            .read(cx)
            .as_singleton()
            .is_some_and(|buffer| {
                let buffer = buffer.read(cx);
                buffer.language().is_some() && !buffer.is_parsing()
            });
    let Some(bounds) = editor.last_bounds().copied().filter(|_| is_parsed) else {
        return OpenedText::NotDrawn;
    };

    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let position = opened.text.to_point(&snapshot);
    if let Some(widget) = widget_at(addon, position, &snapshot) {
        let start = widget.range.start.to_offset(&snapshot);
        let Some((parent, body)) = addon.callout_bodies.iter().find_map(|body| {
            let state = body.state.lock();
            (state.parent.range.start.to_offset(&snapshot) == start)
                .then(|| (state.parent.clone(), state.editor.clone()))
        }) else {
            return OpenedText::Settled;
        };
        let has_text = !widget.collapsed
            && !matches!(parent.mapping, BodyMapping::Embed)
            && position_in(&parent, position, &snapshot).is_some();
        if !has_text {
            return OpenedText::Settled;
        }
        if body.is_none_or(|body| body.read(cx).last_bounds().is_none()) {
            return OpenedText::NotDrawn;
        }
    } else if opened.is_top_line {
        return OpenedText::Settled;
    }

    let target = bounds.top() + line_height(editor, window, cx) * opened.lines as f32;
    match screen_y(editor, opened.text, window, cx) {
        Some(y) => OpenedText::OffBy(y.start - target),
        None => OpenedText::NotDrawn,
    }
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
/// before the note was read stays.
pub(super) fn leave_widget(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let head = editor.selections.newest_anchor().head();
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    if addon.reading.written_at == Some(head) {
        return;
    }
    let Some(widget) = widget_at(addon, head.to_point(&snapshot), &snapshot) else {
        return;
    };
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
    let place = beside
        .into_iter()
        .find(|place| is_on_screen(editor, *place, window, cx))
        .or_else(|| Some(first_text(editor, Wanted::Paragraph, window, cx)?.text));
    if let Some(place) = place {
        super::behaviour::put_cursor(editor, place, window, cx);
    }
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

/// The editor that draws the text of the widget that starts at `start`. An embedded note is
/// another file's text.
pub(super) fn body_at(
    editor: &Editor,
    start: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Option<(CalloutParent, Entity<Editor>)> {
    editor
        .addon::<LivePreviewAddon>()?
        .callout_bodies
        .iter()
        .find_map(|body| {
            let state = body.state.lock();
            (state.parent.range.start.to_offset(snapshot) == start
                && !matches!(state.parent.mapping, BodyMapping::Embed))
            .then(|| Some((state.parent.clone(), state.editor.clone()?)))
            .flatten()
        })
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
pub(super) fn position_in_body(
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
