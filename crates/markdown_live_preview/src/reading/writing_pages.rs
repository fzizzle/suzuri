//! Page Down and Page Up while a note is written. The editor goes by lines, as many as the window
//! has room for, and the widgets of a note are higher than their lines: a page began in the middle
//! of a formula, and a drawing was cut on one page and on the next. Here a page begins with the
//! first line or widget that was not seen as a whole on the page before.

use editor::{
    DisplayPoint, Editor, SelectionEffects, actions as keys,
    display_map::{DisplayRow, DisplaySnapshot},
};
use gpui::{Context, Pixels, Subscription, Window, px};
use multi_buffer::Anchor;

use super::{
    arrival::arrive_with,
    behaviour::{put_cursor, scrolled},
    is_note, is_reading,
    journey::Spot,
    place::line_height,
    screens::{NEAR, PARTS_SHARE, Row, rows_to_turn},
};
use crate::{LivePreviewAddon, page::Page, page_layer, question_strip};

/// The page still stands where a key led when it is no further from there, in lines. A pinned
/// question that comes or goes moves it a little.
const STILL_THERE: f64 = 4.;

/// The way back through the pages that Page Down has turned.
#[derive(Default)]
pub(super) struct TurnedPages(Vec<TurnedPage>);

struct TurnedPage {
    from: Spot,
    to: Spot,
    cursor: Anchor,
}

/// What a page is to show at its top.
#[derive(Clone, Copy)]
enum Top {
    /// Below a question that is pinned there.
    InSight(Spot),
    AtEdge(Spot),
}

/// What is seen of the page now, in lines of text.
struct Seen {
    /// Where the page is scrolled to.
    top: f64,
    /// How much of its top a pinned question covers.
    covered: f64,
    /// Without what covers its foot.
    height: f64,
    line_height: Pixels,
}

impl Seen {
    fn foot(&self) -> f64 {
        self.top + self.height
    }

    /// For what is higher than a page.
    fn nearly_a_page(&self) -> f64 {
        (self.height - self.covered - PARTS_SHARE).max(1.)
    }
}

pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> [Subscription; 2] {
    let weak_editor = cx.weak_entity();
    let down = editor.register_action::<keys::MovePageDown>({
        let weak_editor = weak_editor.clone();
        move |action, window, cx| {
            let is_done = weak_editor.update(cx, |editor, cx| {
                *action == keys::MovePageDown::default()
                    && takes_key(editor, window)
                    && turn_on(editor, window, cx)
            });
            if !is_done.unwrap_or(false) {
                cx.propagate();
            }
        }
    });
    let up = editor.register_action::<keys::MovePageUp>(move |action, window, cx| {
        let is_done = weak_editor.update(cx, |editor, cx| {
            *action == keys::MovePageUp::default()
                && takes_key(editor, window)
                && turn_back(editor, window, cx)
        });
        if !is_done.unwrap_or(false) {
            cx.propagate();
        }
    });
    [down, up]
}

/// Whether the keys turn the page. They have another meaning in a menu, and with several cursors
/// each of them moves.
fn takes_key(editor: &Editor, window: &Window) -> bool {
    let is_written_note = editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| is_note(addon) && !is_reading(editor));
    is_written_note
        && editor.is_focused(window)
        && editor.selections.count() == 1
        && !editor.context_menu_visible()
        && editor.pending_rename().is_none()
}

fn look(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) -> Option<Seen> {
    let line_height = line_height(editor, window, cx);
    let covered_foot = f64::from(page_layer::covered_foot(editor) / line_height);
    Some(Seen {
        top: scrolled(editor, cx),
        covered: f64::from(question_strip::covered(editor) / line_height),
        height: (editor.visible_line_count()? - covered_foot).max(1.),
        line_height,
    })
}

fn turn_on(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let Some(seen) = look(editor, window, cx) else {
        return false;
    };
    let mut rows = rows_to_turn(editor, Some(seen.top), seen.height, window, cx);
    let is_unseen = |row: &Row| row.bottom > seen.foot() + NEAR;
    if !rows.iter().any(is_unseen) {
        // Below many empty lines there can be more.
        rows = rows_to_turn(editor, None, seen.height, window, cx);
    }
    let map = editor.display_snapshot(cx);
    let Some(next) = rows.iter().find(|row| is_unseen(row)) else {
        // A widget at the end has no line below it for the cursor. Moving to its source
        // would scroll a tall table back to its first row.
        let last = map.max_point();
        if map.is_block_line(last.row()) {
            return true;
        }
        let end = last.to_point(&map);
        // Fitting the cursor adds a margin below it, which can push the
        // first formula under the strip. Only scroll if the end itself
        // is out of sight, for instance after many blank lines.
        let row = f64::from(last.row().0);
        let effects = if map.visual_y_for_row(row) >= seen.top + seen.covered - NEAR
            && map.visual_y_for_row(row + 1.) <= seen.foot() + NEAR
        {
            SelectionEffects::no_scroll()
        } else {
            SelectionEffects::default()
        };
        editor.change_selections(effects, window, cx, |selections| {
            selections.select_ranges([end..end]);
        });
        return true;
    };
    let begins = match cut_in_widget(editor, next, &seen, cx) {
        Some(cut) => cut,
        None => next.top,
    };
    // What is higher than the page is at its top already.
    let top = if begins - next.covered > seen.top + NEAR && begins > seen.top + seen.covered + NEAR
    {
        Top::InSight(next.spot(begins, &map))
    } else {
        Top::AtEdge(Spot::at(seen.top + seen.nearly_a_page(), &map))
    };
    let (Top::InSight(to) | Top::AtEdge(to)) = top;
    let turned = TurnedPage {
        from: Spot::at(seen.top, &map),
        to,
        cursor: editor.selections.newest_anchor().head(),
    };
    let stands = still_stands(editor, &seen, &map);
    if let Some(TurnedPages(pages)) = turned_pages(editor) {
        if !stands {
            pages.clear();
        }
        pages.push(turned);
    }
    show(editor, top, &rows, &seen, window, cx);
    true
}

fn turn_back(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let Some(seen) = look(editor, window, cx) else {
        return false;
    };
    let map = editor.display_snapshot(cx);
    let stands = still_stands(editor, &seen, &map);
    if let Some(TurnedPages(pages)) = turned_pages(editor) {
        if !stands {
            pages.clear();
        }
        if let Some(page) = pages.pop() {
            put_cursor(editor, page.cursor, window, cx);
            go_to(editor, Top::AtEdge(page.from), window, cx);
            return true;
        }
    }
    if seen.top <= NEAR {
        let start = map.buffer_snapshot().anchor_before(text::Point::zero());
        put_cursor(editor, start, window, cx);
        return true;
    }

    // The page ends with what was cut at its top now, or not seen.
    let above = |rows: &[Row]| rows.partition_point(|row| row.top < seen.top + seen.covered - NEAR);
    let mut rows = rows_to_turn(editor, Some(seen.top), seen.height, window, cx);
    if above(&rows) == 0 {
        rows = rows_to_turn(editor, None, seen.height, window, cx);
    }
    let whole = above(&rows);
    let last = whole.checked_sub(1).and_then(|last| rows.get(last));
    let first = last.and_then(|last| {
        rows[..whole]
            .iter()
            .find(|row| last.bottom - row.top + row.covered <= seen.height + NEAR)
            .filter(|row| row.top < seen.top + seen.covered - NEAR)
    });
    let top = match (last, first) {
        (None, _) => Top::AtEdge(Spot::at(0., &map)),
        (Some(last), _) if last.bottom <= seen.height => Top::AtEdge(Spot::at(0., &map)),
        (Some(_), Some(first)) => Top::InSight(first.spot(first.top, &map)),
        (Some(_), None) => Top::AtEdge(Spot::at((seen.top - seen.nearly_a_page()).max(0.), &map)),
    };
    show(editor, top, &rows, &seen, window, cx);
    true
}

fn turned_pages(editor: &mut Editor) -> Option<&mut TurnedPages> {
    Some(&mut editor.addon_mut::<LivePreviewAddon>()?.reading.turned_pages)
}

/// Whether the page is still where Page Down led last.
fn still_stands(editor: &Editor, seen: &Seen, map: &DisplaySnapshot) -> bool {
    let last = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.reading.turned_pages.0.last());
    last.is_some_and(|page| (seen.top + seen.covered - page.to.y(map)).abs() < STILL_THERE)
}

/// Where the line begins that the foot of the page cuts in a widget that is higher than a page.
/// `None` where it cuts none, and for anything else.
fn cut_in_widget(
    editor: &Editor,
    next: &Row,
    seen: &Seen,
    cx: &mut Context<Editor>,
) -> Option<f64> {
    if !next.is_further_part() {
        return None;
    }
    let bounds = editor.last_bounds()?;
    let foot = bounds.top() + seen.line_height * seen.height as f32;
    let line = Page::of(cx.entity_id(), editor, cx)?.line_at(foot)?;
    let is_cut = line.start < foot - px(1.);
    let above = if is_cut { foot - line.start } else { px(0.) };
    Some(seen.foot() - f64::from(above / seen.line_height))
}

/// Turns to a page, and has the cursor as far down on it as it was on the one before.
fn show(
    editor: &mut Editor,
    top: Top,
    rows: &[Row],
    seen: &Seen,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let map = editor.display_snapshot(cx);
    let (Top::InSight(spot) | Top::AtEdge(spot)) = top;
    let begins = spot.y(&map);
    let ends = begins + seen.height - seen.covered;
    let cursor = editor.selections.newest_display(&map).head().row();
    let cursor = map.visual_y_for_row(f64::from(cursor.0));
    let down = (cursor - seen.top - seen.covered).clamp(0., seen.height);
    let line = rows
        .iter()
        // A cursor in a widget would open its source, which nobody has asked for.
        .filter(|row| row.is_text() && row.top >= begins - NEAR && row.bottom <= ends + NEAR)
        .min_by(|left, right| {
            let far = |row: &Row| (row.top - begins - down).abs();
            far(left).total_cmp(&far(right))
        });
    if let Some(line) = line {
        let start = DisplayPoint::new(DisplayRow(line.row), 0).to_point(&map);
        let start = map.buffer_snapshot().anchor_before(start);
        put_cursor(editor, start, window, cx);
    }
    go_to(editor, top, window, cx);
}

/// Scrolls there, and again while the source that was open closes, the widgets are measured and
/// the question at the top is drawn.
fn go_to(editor: &mut Editor, top: Top, window: &mut Window, cx: &mut Context<Editor>) {
    let line_height = line_height(editor, window, cx);
    let guessed = match top {
        Top::InSight(spot) => {
            let map = editor.display_snapshot(cx);
            let row = map.row_for_visual_y(spot.y(&map)).max(0.);
            question_strip::covered_at(editor, row, line_height, cx)
        }
        Top::AtEdge(_) => px(0.),
    };
    scroll_to(editor, top, guessed, window, cx);
    // Once it was there it keeps its room, or the page would go up and down.
    let most = std::cell::Cell::new(px(0.));
    arrive_with(editor, window, cx, move |editor, window, cx| {
        most.set(most.get().max(question_strip::covered(editor)));
        scroll_to(editor, top, most.get(), window, cx);
    });
}

fn scroll_to(
    editor: &mut Editor,
    top: Top,
    covered: Pixels,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let line_height = line_height(editor, window, cx);
    let map = editor.display_snapshot(cx);
    let y = match top {
        Top::InSight(spot) => spot.y(&map) - f64::from(covered / line_height),
        Top::AtEdge(spot) => spot.y(&map),
    };
    let mut position = editor.scroll_position(cx);
    let is_there = (map.visual_y_for_row(position.y) - y).abs() * f64::from(line_height) < 0.5;
    if !is_there {
        position.y = map.row_for_visual_y(y.max(0.));
        editor.set_scroll_position(position, window, cx);
    }
}
