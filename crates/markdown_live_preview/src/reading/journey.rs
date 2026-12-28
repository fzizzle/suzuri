//! The page on its way to a place: another whole screen, a chapter, or back. A new journey takes
//! the place of the one before.
//!
//! What belongs to other screens is covered where the page stands. How much of the cover is seen is
//! a matter of the way and not of time: nothing shows through before the page really moves, and the
//! next place is covered before the page stands.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use editor::{
    DisplayPoint, Editor, RowExt as _,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint as _},
};
use gpui::{Bounds, Context, Pixels, Window, point, px, size};
use multi_buffer::Anchor;

use super::{
    behaviour::{FIRST_FRAME, scrolled},
    edge,
    place::line_height,
    screens::{NEAR, Screen, begin_with_line, screens, y_of},
};
use crate::LivePreviewAddon;

const TURN: Duration = Duration::from_millis(420);
/// How far from a whole screen the page has to be for the key to lead there and not past it.
const APART: Pixels = px(64.);
/// The page moves this far before anything beside its screen shows through, and it is all there
/// after this much more.
const STILL: Pixels = px(12.);
const OPEN: Pixels = px(40.);

/// A place on the page that stays with its line, whatever becomes known of the heights above it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Spot {
    pub(super) line: Anchor,
    /// In lines of text, down the page.
    from_line: f64,
}

impl Spot {
    pub(super) fn at(y: f64, map: &DisplaySnapshot) -> Self {
        let row = (map.row_for_visual_y(y).max(0.) as u32).min(map.max_point().row().0);
        let point = DisplayPoint::new(DisplayRow(row), 0).to_point(map);
        Self::beside(map.buffer_snapshot().anchor_before(point), y, map)
    }

    /// At `y`, but it goes with `line`.
    pub(super) fn beside(line: Anchor, y: f64, map: &DisplaySnapshot) -> Self {
        Self {
            line,
            from_line: y - y_of(line, map),
        }
    }

    /// Of the line itself.
    pub(super) fn of_line(&self, map: &DisplaySnapshot) -> Self {
        Self::beside(self.line, y_of(self.line, map), map)
    }

    pub(super) fn y(&self, map: &DisplaySnapshot) -> f64 {
        y_of(self.line, map) + self.from_line
    }
}

/// Why the page is on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    /// A key turned it.
    Turn,
    /// It was let go.
    Settle,
    /// A name at the edge was chosen.
    Name,
    /// It follows the thumb at the edge.
    Thumb,
    /// Back to where it was before.
    Back,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Pace {
    /// Quick at once, and slow at the end. For a page that already moves, or follows the hand.
    Out,
    InOut,
}

impl Pace {
    /// From the share of the time to the share of the way.
    fn way(self, time: f64) -> f64 {
        match self {
            Self::Out => 1. - (1. - time).powi(3),
            Self::InOut if time < 0.5 => 4. * time.powi(3),
            Self::InOut => 1. - 4. * (1. - time).powi(3),
        }
    }
}

struct Journey {
    from: Spot,
    to: Spot,
    began: Instant,
    takes: Duration,
    pace: Pace,
    purpose: Purpose,
    /// Where Escape leads back to.
    home: Option<Spot>,
    /// The count in [`NoteReading`](super::NoteReading) when it began.
    movement: usize,
}

/// What of the window belongs to other screens while the page stands at a place.
#[derive(Clone, Debug)]
struct Cover {
    at: Spot,
    /// Where the screen begins and ends. Nothing is before the first one and after the last.
    begins: Option<Spot>,
    ends: Option<Spot>,
    /// The page was led to a chapter and not to a whole screen.
    is_chapter: bool,
    /// How much of it is seen.
    share: f32,
    still: Pixels,
    open: Pixels,
}

impl Cover {
    fn new(screen: &Screen, map: &DisplaySnapshot) -> Self {
        Self {
            at: screen.spot(map),
            begins: screen.begins(map),
            ends: screen.ends(map),
            is_chapter: false,
            share: 1.,
            still: STILL,
            open: OPEN,
        }
    }

    /// On a short way everything happens sooner.
    fn shorten(&mut self, way: Pixels) {
        self.still = STILL.min(way * 0.1);
        self.open = OPEN.min(way * 0.38).max(px(1.));
    }

    fn share_at(&self, distance: Pixels) -> f32 {
        (1. - (distance.abs() - self.still) / self.open).clamp(0., 1.)
    }
}

/// What is covered now, from the top of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Covered {
    pub(super) above: Pixels,
    pub(super) below: Pixels,
    pub(super) share: f32,
}

impl Covered {
    /// Rather than that something shows through.
    pub(super) fn hides(&self) -> bool {
        self.share > 0.5
    }

    /// At the top and at the foot of the page.
    pub(super) fn areas(&self, page: Bounds<Pixels>) -> [Bounds<Pixels>; 2] {
        let above = size(page.size.width, self.above.min(page.size.height));
        let below = size(page.size.width, self.below.min(page.size.height));
        [
            Bounds::new(page.origin, above),
            Bounds::new(point(page.left(), page.bottom() - below.height), below),
        ]
    }
}

#[derive(Default)]
pub(super) struct Travel {
    journey: Option<Journey>,
    /// The cover of the place that the page left last, or stands at.
    left: Option<Cover>,
    /// The cover of the place that it goes to.
    ahead: Option<Cover>,
}

impl Travel {
    pub(super) fn purpose(&self) -> Option<Purpose> {
        self.journey.as_ref().map(|journey| journey.purpose)
    }

    pub(super) fn home(&self) -> Option<Spot> {
        self.journey.as_ref()?.home
    }

    fn aim(&self) -> Option<Spot> {
        self.journey.as_ref().map(|journey| journey.to)
    }

    /// Stops the page where it is. What still covers something goes on thinning out with the way.
    pub(super) fn halt(&mut self) {
        self.journey = None;
        if let Some(ahead) = self.ahead.take()
            && self
                .left
                .as_ref()
                .is_none_or(|left| ahead.share >= left.share)
        {
            self.left = Some(ahead);
        }
    }

    /// Call it for every frame, since a cover stays open once the page was further away.
    pub(super) fn covered(
        &mut self,
        y: f64,
        height: Pixels,
        line_height: Pixels,
        map: &DisplaySnapshot,
    ) -> Option<Covered> {
        let distance = |cover: &Cover| line_height * (y - cover.at.y(map)) as f32;
        if let Some(left) = &mut self.left {
            left.share = left.share.min(left.share_at(distance(left)));
        }
        if let Some(ahead) = &mut self.ahead {
            ahead.share = ahead.share_at(distance(ahead));
        }
        if self.left.as_ref().is_some_and(|left| left.share == 0.) {
            self.left = None;
        }
        let cover = match (&self.left, &self.ahead) {
            (Some(left), Some(ahead)) if ahead.share < left.share => left,
            (_, Some(ahead)) => ahead,
            (Some(left), None) => left,
            (None, None) => return None,
        };
        let on_screen =
            |spot: &Option<Spot>| Some(line_height * (spot.as_ref()?.y(map) - y) as f32);
        let above = on_screen(&cover.begins).map_or(px(0.), |begins| begins.max(px(0.)));
        let below = on_screen(&cover.ends).map_or(px(0.), |ends| (height - ends).max(px(0.)));
        (cover.share > 0. && (above > px(0.) || below > px(0.))).then_some(Covered {
            above,
            below,
            share: cover.share,
        })
    }
}

/// While a note is read, lines at the edge of a whole screen can be covered although the window has
/// room for them. Call this for text that is to be seen now: it uncovers them if any of `range` is
/// drawn there. It does not scroll.
pub fn uncover(editor: &mut Editor, range: Range<Anchor>, cx: &mut Context<Editor>) {
    let has_cover = editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        let travel = &addon.reading.edge.travel;
        travel.left.is_some() || travel.ahead.is_some()
    });
    if !has_cover {
        return;
    }
    let map = editor.display_snapshot(cx);
    let last = range.end.to_display_point(&map).row();
    // A widget is drawn over several rows.
    let after = map
        .blocks_in_range(last..last.next_row())
        .map(|(row, block)| row.0 + block.height())
        .fold(last.0 + 1, u32::max);
    let top = y_of(range.start, &map);
    let bottom = map.visual_y_for_row(f64::from(after)) - f64::from(map.row_space(last).below);
    let covers = |cover: &mut Cover| {
        let begins = cover.begins.as_ref().map(|begins| begins.y(&map));
        let ends = cover.ends.as_ref().map(|ends| ends.y(&map));
        begins.is_some_and(|begins| top < begins - NEAR)
            || ends.is_some_and(|ends| bottom > ends + NEAR)
    };
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        let travel = &mut addon.reading.edge.travel;
        let left = travel.left.take_if(covers).is_some();
        if travel.ahead.take_if(covers).is_some() || left {
            cx.notify();
        }
    }
}

#[cfg(test)]
pub(crate) fn covers_lines(editor: &Editor) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.reading.edge.travel.left.is_some())
}

/// Whether the page is still on its way somewhere, as after a key turned it. What is drawn then
/// is not yet what will be read.
pub fn is_page_on_its_way(editor: &Editor) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.reading.edge.travel.journey.is_some())
}

/// Where the page is, or will be when it has arrived.
pub(super) fn bound_for(editor: &Editor, cx: &mut Context<Editor>) -> f64 {
    let aim = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.reading.edge.travel.aim());
    match aim {
        Some(aim) => aim.y(&editor.display_snapshot(cx)),
        None => scrolled(editor, cx),
    }
}

/// The screen that the page stands on at `y` or goes to. That is known by its line: what a pinned
/// question covers, for one, is known only when the page is there, and then the screen is said to
/// be a little higher or lower.
fn stands_on(editor: &mut Editor, y: f64, cx: &mut Context<Editor>) -> Option<Spot> {
    let map = editor.display_snapshot(cx);
    let edge = &editor.addon::<LivePreviewAddon>()?.reading.edge;
    let ahead = edge.travel.ahead.as_ref().map(|cover| cover.at);
    ahead
        .or(edge.stands_on)
        .filter(|spot| (spot.y(&map) - y).abs() < NEAR)
}

/// The first line chosen for this screen, and the part of the page it owns, in lines.
pub(crate) fn turned_page(
    editor: &Editor,
    map: &DisplaySnapshot,
    y: f64,
    height: f64,
) -> Option<(Anchor, Range<f64>)> {
    let edge = &editor.addon::<LivePreviewAddon>()?.reading.edge;
    let cover = edge.travel.left.as_ref()?;
    if edge.travel.journey.is_some() || (cover.at.y(map) - y).abs() > NEAR {
        return None;
    }
    let top = cover.begins.map_or(y, |spot| spot.y(map).max(y));
    let end = cover
        .ends
        .map_or(y + height, |spot| spot.y(map).min(y + height));
    Some((cover.begins.unwrap_or(cover.at).line, top..end))
}

/// A drawing may have grown while the page was on its way. Use the
/// same break for the cover at the foot and the next press of Page Down.
pub(super) fn refresh_cover(
    editor: &mut Editor,
    y: f64,
    map: &DisplaySnapshot,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<()> {
    let edge = &editor.addon::<LivePreviewAddon>()?.reading.edge;
    if edge.travel.journey.is_some()
        || edge.travel.left.as_ref().is_none_or(|left| left.is_chapter)
        || edge.screens.as_ref()?.rows == map.rows_id()
    {
        return None;
    }
    let at = edge.stands_on?;
    let screens = screens(editor, y, window, cx)?;
    let index = screens
        .standing_at(y)
        .or_else(|| screens.beginning_with(at.line, y))?;
    let screen = &screens.list[index];
    let mut cover = Cover::new(screen, map);
    cover.at = at;
    editor
        .addon_mut::<LivePreviewAddon>()?
        .reading
        .edge
        .travel
        .left = Some(cover);
    Some(())
}

/// To the next whole screen, or the one before. Always the same ones, in both directions.
pub(super) fn turn_page(
    editor: &mut Editor,
    forward: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let is_moving = is_page_on_its_way(editor);
    let from = bound_for(editor, cx);
    let apart = f64::from(APART / line_height(editor, window, cx));
    let stands_on = stands_on(editor, from, cx);
    edge::end_movement(editor, cx);
    edge::hide(editor, window, cx);
    let Some(screens) = screens(editor, from, window, cx) else {
        return;
    };
    let last = screens.list.len().saturating_sub(1);
    let standing = screens
        .standing_at(from)
        .or_else(|| screens.beginning_with(stands_on?.line, from));
    let index = match (standing, forward) {
        (Some(index), true) => (index + 1).min(last),
        (Some(index), false) => index.saturating_sub(1),
        (None, true) => screens
            .list
            .iter()
            .position(|screen| screen.scroll > from + apart)
            .unwrap_or(last),
        (None, false) => screens
            .list
            .iter()
            .rposition(|screen| screen.scroll < from - apart)
            .unwrap_or(0),
    };
    // The page can stand further down than the last screen begins, as with a sheet laid, which
    // ends it. What goes on then stays where it is.
    let is_back = screens
        .list
        .get(index)
        .is_some_and(|screen| screen.scroll < from - apart);
    if forward && is_back {
        return;
    }
    if forward && standing.is_some() && !is_moving {
        begin_with_line(editor, index, window, cx);
    }
    let pace = if is_moving { Pace::Out } else { Pace::InOut };
    go_to_screen(editor, index, TURN, pace, Purpose::Turn, window, cx);
}

/// To the screen with this number in the list that is known now.
pub(super) fn go_to_screen(
    editor: &mut Editor,
    index: usize,
    takes: Duration,
    pace: Pace,
    purpose: Purpose,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let map = editor.display_snapshot(cx);
    let cover = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.reading.edge.screens.as_ref()?.list.get(index))
        .map(|screen| Cover::new(screen, &map));
    if let Some(cover) = cover {
        let to = cover.at;
        set_out(editor, to, Some(cover), takes, pace, purpose, window, cx);
    }
}

/// To the chapter whose heading is at `y`, always at the same height in the window. Nobody turns the
/// page with a key then, so what belongs to the next screen is not covered: that would only be a
/// blank foot. Returns whether there is such a chapter.
pub(super) fn go_to_chapter(
    editor: &mut Editor,
    y: f64,
    takes: Duration,
    pace: Pace,
    purpose: Purpose,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let map = editor.display_snapshot(cx);
    let cover = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.reading.edge.screens.as_ref()?.chapter_at(y))
        .map(|chapter| Cover {
            is_chapter: true,
            ..Cover::new(chapter, &map)
        });
    let Some(cover) = cover else {
        return false;
    };
    let to = cover.at;
    set_out(editor, to, Some(cover), takes, pace, purpose, window, cx);
    true
}

/// To a place that may be between two screens, where nothing is covered.
pub(super) fn go_to(
    editor: &mut Editor,
    to: Spot,
    takes: Duration,
    pace: Pace,
    purpose: Purpose,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let map = editor.display_snapshot(cx);
    let y = to.y(&map);
    let cover = (purpose != Purpose::Thumb)
        .then(|| editor.addon::<LivePreviewAddon>())
        .flatten()
        .and_then(|addon| addon.reading.edge.screens.as_ref())
        .and_then(|screens| Some(&screens.list[screens.standing_at(y)?]))
        .map(|screen| Cover::new(screen, &map));
    set_out(editor, to, cover, takes, pace, purpose, window, cx);
}

fn set_out(
    editor: &mut Editor,
    to: Spot,
    cover: Option<Cover>,
    takes: Duration,
    pace: Pace,
    purpose: Purpose,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    super::behaviour::stop(editor);
    let line_height = line_height(editor, window, cx);
    let map = editor.display_snapshot(cx);
    let y = scrolled(editor, cx);
    let from = Spot::at(y, &map);
    let way = (line_height * (to.y(&map) - y) as f32).abs();
    let is_at_once = way < px(1.) || cx.reduce_motion();
    let now = cx.background_executor().now();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let movement = addon.reading.movements;
    let travel = &mut addon.reading.edge.travel;
    travel.ahead = cover;
    for cover in travel.left.iter_mut().chain(&mut travel.ahead) {
        cover.shorten(way);
    }
    travel.journey = Some(Journey {
        from,
        to,
        began: now.checked_sub(FIRST_FRAME).unwrap_or(now),
        takes: if is_at_once { Duration::ZERO } else { takes },
        pace,
        purpose,
        home: None,
        movement,
    });
    editor.hold_measured::<Journey>(to.line, cx, move |editor, page, cx| {
        let reading = &editor.addon::<LivePreviewAddon>()?.reading;
        if reading.movements != movement {
            return None;
        }
        let end = to.y(page.map);
        let Some(journey) = &reading.edge.travel.journey else {
            return Some(end);
        };
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(journey.began);
        if elapsed >= journey.takes {
            return Some(end);
        }
        let from = journey.from.y(page.map);
        let share = journey
            .pace
            .way(elapsed.as_secs_f64() / journey.takes.as_secs_f64());
        Some(from + (end - from) * share)
    });
    if advance(editor, cx) {
        edge::ask_for_frame(editor, window, cx);
    }
    cx.notify();
}

/// Escape leads back to `home` as long as the page is on this way.
pub(super) fn set_home(editor: &mut Editor, home: Spot) {
    if let Some(journey) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.reading.edge.travel.journey.as_mut())
    {
        journey.home = Some(home);
    }
}

/// Keep the edge moving until the page reaches its destination.
pub(super) fn advance(editor: &mut Editor, cx: &mut Context<Editor>) -> bool {
    let now = cx.background_executor().now();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return false;
    };
    let movements = addon.reading.movements;
    let edge = &mut addon.reading.edge;
    let travel = &mut edge.travel;
    let Some(journey) = &travel.journey else {
        return false;
    };
    if journey.movement != movements {
        // Something else has moved the page since.
        travel.halt();
        return false;
    }
    if now.saturating_duration_since(journey.began) < journey.takes {
        return true;
    }
    travel.journey = None;
    if let Some(mut cover) = travel.ahead.take() {
        cover.share = 1.;
        cover.still = STILL;
        cover.open = OPEN;
        edge.stands_on = Some(cover.at);
        travel.left = Some(cover);
    }
    false
}
