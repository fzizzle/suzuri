//! Where the text of a note is on the screen, through the callouts that draw a part of it, and
//! the way to keep it there while everything around it is drawn anew.

use std::ops::Range;

use editor::{
    DisplayPoint, Editor,
    display_map::{BlockId, DisplayRow, DisplaySnapshot},
};
use gpui::{Context, Entity, Pixels, Window, px};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use text::{Bias, Point};

use crate::{BodyMapping, CalloutParent, LivePreviewAddon, question_strip};

/// Widgets are measured while they are drawn, so where a text ends up is only known after a frame
/// or two.
const FRAMES_TO_SETTLE: usize = 5;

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
    pub(super) fn restore(self, editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) {
        let inside_widget = self.widget_top.and_then(|widget_top| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let point = self.text.to_point(&snapshot);
            position_in_body(editor, point, &snapshot)?;
            Some(screen_y(editor, self.text, window, cx)?.start - widget_top)
        });
        editor.scroll_text_to_window_y(self.text, self.y - inside_widget.unwrap_or_default(), cx);
    }

    /// Goes on putting it back while the widgets around it are measured.
    pub(super) fn keep(self, editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) {
        over_frames(editor, window, cx, move |editor, window, cx| {
            let Some(bounds) = editor.last_bounds().copied() else {
                return;
            };
            // Not under the bars that are above the editor now.
            let target = self.y.max(bounds.top());
            if let Some(y) = screen_y(editor, self.text, window, cx)
                && (y.start - target).abs() > px(1.)
            {
                scroll_by(editor, y.start - target, window, cx);
            }
        });
    }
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

fn scroll_by(editor: &mut Editor, distance: Pixels, window: &mut Window, cx: &mut Context<Editor>) {
    let line_height = line_height(editor, window, cx);
    super::behaviour::scroll_by_lines(editor, f64::from(distance / line_height), window, cx);
}

pub(super) fn line_height(editor: &mut Editor, window: &Window, cx: &Context<Editor>) -> Pixels {
    editor
        .style(cx)
        .text
        .line_height_in_pixels(window.rem_size())
}

/// Where the text at `position` is, from the top of the window, as it was drawn last. A folded
/// callout stands for all that is in it.
pub(super) fn screen_y(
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
    editor.window_y_of_text(position, &map, window, cx)
}

/// Whether all of the line at `position` can be seen.
pub(super) fn is_on_screen(
    editor: &mut Editor,
    position: Anchor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(bounds) = editor.last_bounds().copied() else {
        return false;
    };
    let top = bounds.top() + question_strip::covered(editor);
    screen_y(editor, position, window, cx).is_some_and(|y| {
        let end = y.end.min(y.start + line_height(editor, window, cx));
        y.start >= top - px(1.) && end <= bounds.bottom() + px(1.)
    })
}

/// Scrolls until the text at `position` can be read, however deep in a callout it is.
pub(super) fn bring_into_view(
    editor: &mut Editor,
    position: Anchor,
    window: &Window,
    cx: &mut Context<Editor>,
) {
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
    if let Some(place) = first_text(editor, wanted, window, cx) {
        super::behaviour::put_cursor(editor, place.text, window, cx);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Wanted {
    Anything,
    /// Not what a widget draws, unless there is nothing else. A cursor there would open its source,
    /// which nobody has asked for.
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
            let y = editor
                .window_y_of_text(range.start, &map, window, cx)?
                .start;
            if y >= screen.end {
                break;
            }
            let widget = Place {
                text: range.start,
                y,
                widget_top: None,
            };
            if y >= screen.start && wanted == Wanted::Anything {
                return Some(widget);
            }
            if wanted == Wanted::Paragraph {
                second_choice.get_or_insert(widget);
                continue;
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

fn is_blank(map: &DisplaySnapshot, row: DisplayRow) -> bool {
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

/// Where a position of `editor` is in the body that draws it.
pub(super) fn position_in_body(
    editor: &Editor,
    position: Point,
    snapshot: &MultiBufferSnapshot,
) -> Option<(Entity<Editor>, Point)> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    let widget = addon.applied_blocks.iter().find(|block| {
        !block.below
            && block.range.start.to_point(snapshot).row <= position.row
            && position.row <= block.range.end.to_point(snapshot).row
    })?;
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
