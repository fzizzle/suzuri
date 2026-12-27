//! A note cut into whole screens, always at the same lines. A chapter begins a screen where it
//! can, a formula stays with the sentence that leads to it, and no line or widget is cut that fits
//! on a screen. What is higher than a screen goes on by parts.
//!
//! All heights are in lines of text, as the editor counts them.

use std::ops::Range;

use collections::{HashMap, HashSet};
use editor::{
    DisplayPoint, Editor,
    display_map::{Block, DisplayRow, DisplaySnapshot, RowsId, ToDisplayPoint as _},
};
use gpui::{Context, Pixels, Window};
use multi_buffer::{Anchor, MultiBufferSnapshot, ToPoint as _};
use text::Point;

use super::{
    behaviour::scrolled,
    book,
    journey::Spot,
    page::room_above,
    place::{is_blank, line_height},
};
use crate::{
    LivePreviewAddon,
    markers::{BlockRenderKind, MarkerSet},
    page::Page,
    page_layer, question_strip,
};

/// What stays free above the first line of a screen, and below the last one.
pub(super) const ABOVE: f64 = 1.6;
const BELOW: f64 = 0.75;
/// What two parts of a widget have in common, so that a line cut on one is whole on the next.
pub(super) const PARTS_SHARE: f64 = 2.;
/// How much of a screen the first part of a widget takes, so that what leads to it fits as well.
const FIRST_PART: f64 = 0.7;
/// For two places to be the same.
pub(super) const NEAR: f64 = 0.05;

/// Something that is not cut: a line of text, a widget, or a part of one that is too high.
#[derive(Clone, Debug, Default)]
pub(super) struct Row {
    /// On the page, and the line of the note it belongs to.
    pub(super) row: u32,
    line: u32,
    /// Where it is in the note, unless it is the rest of a wrapped line. To know that of every row
    /// would take most of the time.
    at: Option<Point>,
    pub(super) top: f64,
    pub(super) bottom: f64,
    /// What a question pinned to the top covers of a screen that begins here.
    pub(super) covered: f64,
    kind: Kind,
    split: bool,
    overlap: f64,
    /// No screen should end with it.
    stays_with_next: bool,
    /// It is better if no screen ends with it.
    leans_on_next: bool,
}

impl Row {
    fn at(&self, map: &DisplaySnapshot) -> Point {
        self.at
            .unwrap_or_else(|| DisplayPoint::new(DisplayRow(self.row), 0).to_point(map))
    }

    /// `y`, which goes with it.
    pub(super) fn spot(&self, y: f64, map: &DisplaySnapshot) -> Spot {
        Spot::beside(map.buffer_snapshot().anchor_before(self.at(map)), y, map)
    }

    pub(super) fn is_text(&self) -> bool {
        matches!(self.kind, Kind::Text(_) | Kind::Heading | Kind::Chapter)
    }

    /// Of a widget that is higher than a page, and not its beginning.
    pub(super) fn is_further_part(&self) -> bool {
        self.kind == Kind::FurtherPart
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Kind {
    /// In the paragraph with this number.
    Text(usize),
    Heading,
    Chapter,
    Formula,
    Figure,
    #[default]
    Widget,
    /// Of a widget that began on a screen before.
    FurtherPart,
}

/// How much a screen has room for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Room {
    /// The window without what is drawn over its foot.
    height: f64,
    above: f64,
    below: f64,
}

impl Room {
    fn new(height: f64) -> Self {
        // A very low window has no lines to give away.
        let share = (height / 12.).min(1.);
        Self {
            height,
            above: ABOVE * share,
            below: BELOW * share,
        }
    }

    /// Between what is free above and below.
    fn between(&self, above: f64) -> f64 {
        (self.height - above - self.below).max(1.)
    }
}

#[derive(Clone, Debug)]
pub(super) struct Screen {
    /// The lines it begins and ends with.
    pub(super) start: Anchor,
    last: Anchor,
    /// How far into that it begins, for a further part of a widget.
    into: f64,
    /// From there to the line in the widget that it begins with, once that is known.
    moved: f64,
    /// Where its first line is, from the top of the note.
    top: f64,
    #[cfg(test)]
    bottom: f64,
    /// Where the page is scrolled to when it stands there.
    pub(super) scroll: f64,
    /// What is above and below this, from the top of the note, belongs to other screens. Nothing
    /// is above the first one and below the last.
    own: (Option<f64>, Option<f64>),
}

impl Screen {
    fn move_beginning(&mut self, moved: f64) {
        let by = moved - self.moved;
        self.moved = moved;
        self.top += by;
        if let Some(begins) = &mut self.own.0 {
            *begins += by;
        }
    }

    pub(super) fn spot(&self, map: &DisplaySnapshot) -> Spot {
        Spot::beside(self.start, self.scroll, map)
    }

    pub(super) fn begins(&self, map: &DisplaySnapshot) -> Option<Spot> {
        Some(Spot::beside(self.start, self.own.0?, map))
    }

    pub(super) fn ends(&self, map: &DisplaySnapshot) -> Option<Spot> {
        Some(Spot::beside(self.last, self.own.1?, map))
    }
}

/// The line that a further part of a widget begins with. Only the widget itself knows its lines, and
/// only while it is drawn, so this is found when the page is turned to that part, and kept.
pub(super) struct BeginsWith {
    start: Anchor,
    into: f64,
    moved: f64,
}

/// The screens of a note, for one way it was laid out.
pub(super) struct Screens {
    pub(super) rows: RowsId,
    room: Room,
    pub(super) list: Vec<Screen>,
    /// Where the names at the edge lead: each chapter at the same height near the top, whether or
    /// not it begins a screen. All that the window has room for below it is seen.
    pub(super) chapters: Vec<Screen>,
    /// The scroll positions that show all of a figure, coming from above and coming from below.
    pub(super) figures: Vec<[f64; 2]>,
}

impl Screens {
    /// The one that a line at `y` is on.
    pub(super) fn containing(&self, y: f64) -> usize {
        self.list
            .partition_point(|screen| screen.top <= y + NEAR)
            .saturating_sub(1)
    }

    /// Where the name of the chapter leads whose heading is at `y`.
    pub(super) fn chapter_at(&self, y: f64) -> Option<&Screen> {
        self.chapters
            .iter()
            .find(|chapter| (chapter.top - y).abs() < NEAR)
    }

    /// The one that the page stands on when it is scrolled to `y`.
    pub(super) fn standing_at(&self, y: f64) -> Option<usize> {
        self.list
            .iter()
            .position(|screen| (screen.scroll - y).abs() < NEAR)
    }

    /// The one that begins with this line, and the one next to `y` of those that a widget goes on
    /// over.
    pub(super) fn beginning_with(&self, line: Anchor, y: f64) -> Option<usize> {
        let distance = |index: &usize| (self.list[*index].scroll - y).abs();
        (0..self.list.len())
            .filter(|index| self.list[*index].start == line)
            .min_by(|left, right| distance(left).total_cmp(&distance(right)))
    }
}

/// Brings the screens of a note up to date and returns them. When only heights became known further
/// down, those up to the one the page stands on at `y` stay as they are.
pub(super) fn screens<'a>(
    editor: &'a mut Editor,
    y: f64,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<&'a Screens> {
    let line_height = line_height(editor, window, cx);
    let covered = f64::from(page_layer::covered_foot(editor) / line_height);
    let room = Room::new(editor.visible_line_count()? - covered);
    let map = editor.display_snapshot(cx);
    let rows_id = map.rows_id();
    let known = editor
        .addon_mut::<LivePreviewAddon>()?
        .reading
        .edge
        .screens
        .take();
    let known = known.filter(|known| known.room == room);
    let screens = match known {
        Some(known) if known.rows == rows_id => known,
        known => {
            let mut rows = rows(editor, &map, &room, f64::MIN..f64::MAX, line_height, cx);
            let kept = known
                .as_ref()
                .map_or(Vec::new(), |known| kept(known, y, &rows, &map));
            // The strip may just have been measured more closely. The
            // pages already visited must still start at the same height.
            if let Some(known) = &known {
                for (&index, screen) in kept.iter().zip(&known.list) {
                    let row = &mut rows[index];
                    row.covered = (screen.top - screen.moved - screen.scroll - room.above).max(0.);
                }
            }
            Screens {
                rows: rows_id,
                room,
                list: cut(&rows, &kept, &room)
                    .into_iter()
                    .map(|range| screen(&rows, range, &room, &map))
                    .collect(),
                chapters: (0..rows.len())
                    .filter(|index| rows[*index].kind == Kind::Chapter)
                    .map(|index| {
                        let mut chapter = screen(&rows, index..index + 1, &room, &map);
                        chapter.own.1 = None;
                        chapter
                    })
                    .collect(),
                figures: rows
                    .iter()
                    .filter(|row| row.kind == Kind::Figure)
                    .map(|row| {
                        [
                            row.bottom + room.below - room.height,
                            row.top - room.above / 2.,
                        ]
                    })
                    .collect(),
            }
        }
    };
    let edge = &mut editor.addon_mut::<LivePreviewAddon>()?.reading.edge;
    let screens = edge.screens.insert(screens);
    if !edge.begin_with.is_empty() {
        for screen in screens.list.iter_mut().filter(|screen| screen.into > NEAR) {
            let known = edge
                .begin_with
                .iter()
                .find(|part| part.start == screen.start && (part.into - screen.into).abs() < NEAR);
            if let Some(known) = known {
                screen.move_beginning(known.moved);
            }
        }
    }
    Some(screens)
}

/// Has the screen with this number begin with a whole line, if it is a further part of a widget.
/// The page stands on the screen before, which shows that line too.
pub(super) fn begin_with_line(
    editor: &mut Editor,
    index: usize,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    if let Some(part) = line_to_begin_with(editor, index, window, cx)
        && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
    {
        let edge = &mut addon.reading.edge;
        if let Some(screens) = &mut edge.screens {
            screens.list[index].move_beginning(part.moved);
        }
        edge.begin_with
            .retain(|known| known.start != part.start || (known.into - part.into).abs() >= NEAR);
        edge.begin_with.push(part);
    }
}

fn line_to_begin_with(
    editor: &mut Editor,
    index: usize,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<BeginsWith> {
    let line_height = line_height(editor, window, cx);
    let scrolled = scrolled(editor, cx);
    let window_top = editor.last_bounds()?.top();
    let screens = editor
        .addon::<LivePreviewAddon>()?
        .reading
        .edge
        .screens
        .as_ref()?;
    let screen = screens
        .list
        .get(index)
        .filter(|screen| screen.into > NEAR)?;
    let foot = scrolled + screens.room.height;
    let before = &screens.list[index.checked_sub(1)?];
    let seen_until = before.own.1.map_or(foot, |ends| ends.min(foot));

    let top = screen.top - screen.moved;
    let line = Page::of(cx.entity_id(), editor, cx)?
        .line_at(window_top + line_height * (top - scrolled) as f32)?;
    let in_lines = |y: Pixels| scrolled + f64::from((y - window_top) / line_height);
    let (begins, ends) = (in_lines(line.start), in_lines(line.end));
    let moved = if ends <= seen_until + NEAR {
        // It has been seen, and the next one has not been missed.
        ends - top
    } else if top - begins <= PARTS_SHARE {
        begins - top
    } else {
        0.
    };
    Some(BeginsWith {
        start: screen.start,
        into: screen.into,
        moved,
    })
}

/// What a note that is written has on its pages, which are `height` lines high and leave nothing
/// free above and below. Only what is near a page that is scrolled to `near`, or all of it.
pub(super) fn rows_to_turn(
    editor: &mut Editor,
    near: Option<f64>,
    height: f64,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Vec<Row> {
    let line_height = line_height(editor, window, cx);
    let map = editor.display_snapshot(cx);
    let room = Room {
        height,
        above: 0.,
        below: 0.,
    };
    let within = near.map_or(f64::MIN..f64::MAX, |top| {
        top - height * 2.0..top + height * 3.
    });
    rows(editor, &map, &room, within, line_height, cx)
}

/// The first rows of the screens up to the one the page stands on, or nothing when it stands on
/// none, or one of them begins elsewhere now.
fn kept(known: &Screens, y: f64, rows: &[Row], map: &DisplaySnapshot) -> Vec<usize> {
    let mut starts = Vec::new();
    for screen in &known.list {
        let at = screen.start.to_point(map.buffer_snapshot());
        let of_line = rows.partition_point(|row| row.line < at.row);
        let first = (of_line..rows.len())
            .take_while(|index| rows[*index].line == at.row)
            .find(|index| rows[*index].at(map) == at);
        let start = first.and_then(|first| {
            (first..rows.len())
                .take_while(|index| rows[*index].row == rows[first].row)
                .find(|index| (rows[*index].top - rows[first].top - screen.into).abs() < NEAR)
        });
        let Some(start) = start else {
            return Vec::new();
        };
        starts.push(start);
        // Heights above may have changed as well, so the page is found by the line at its top.
        if (rows[start].top - rows[start].overlap + screen.moved - screen.top + screen.scroll - y)
            .abs()
            < NEAR
        {
            return starts;
        }
    }
    Vec::new()
}

pub(super) fn y_of(position: Anchor, map: &DisplaySnapshot) -> f64 {
    let row = position.to_display_point(map).row();
    map.visual_y_for_row(f64::from(row.0)) + f64::from(map.row_space(row).above)
}

fn screen(rows: &[Row], range: Range<usize>, room: &Room, map: &DisplaySnapshot) -> Screen {
    let snapshot = map.buffer_snapshot();
    let first = &rows[range.start];
    let last = &rows[range.end - 1];
    let begins = rows[..=range.start]
        .iter()
        .rev()
        .take_while(|row| row.row == first.row)
        .last()
        .map_or(first.top, |row| row.top);
    let top = first.top - first.overlap;
    let own = (
        range
            .start
            .checked_sub(1)
            .map(|before| match (&rows[before], first) {
                // Parts have lines in common.
                (_, first) if first.kind == Kind::FurtherPart => top,
                (before, first) => (before.bottom + first.top) / 2.,
            }),
        rows.get(range.end).map(|after| match after.kind {
            Kind::FurtherPart => last.bottom,
            _ => (last.bottom + after.top) / 2.,
        }),
    );
    Screen {
        start: snapshot.anchor_before(first.at(map)),
        last: snapshot.anchor_before(last.at(map)),
        into: first.top - begins,
        moved: 0.,
        top,
        #[cfg(test)]
        bottom: last.bottom,
        scroll: (first.top - above(rows, range.start, room)).max(0.),
        own,
    }
}

/// What is free above a screen that begins with this row. Above the first one it is what the note
/// has there.
fn above(rows: &[Row], index: usize, room: &Room) -> f64 {
    let row = &rows[index];
    if index == 0 {
        row.top.max(row.covered)
    } else {
        room.above + row.covered + row.overlap
    }
}

/// Of all the ways to cut the note, the one that leaves the least emptiness. `kept` are the rows
/// the first screens begin with.
fn cut(rows: &[Row], kept: &[usize], room: &Room) -> Vec<Range<usize>> {
    /// The cost of all that follows, and where the next screen begins.
    #[derive(Clone, Copy)]
    struct Best {
        cost: f64,
        next: usize,
    }
    let end = rows.len();
    let mut best = vec![
        Best {
            cost: 0.,
            next: end
        };
        end + 1
    ];
    let begin = kept.last().copied().unwrap_or(0);
    for start in (begin..end).rev() {
        let full = room.between(above(rows, start, room));
        let mut cheapest: Option<Best> = None;
        let mut chapters = 0.;
        for next in start + 1..=end {
            let last = &rows[next - 1];
            let height = last.bottom - rows[start].top;
            let is_only_row = next == start + 1;
            if height > full + NEAR && !is_only_row {
                break;
            }
            if !is_only_row && last.kind == Kind::Chapter {
                let above = (last.top - rows[start].top) / full;
                chapters += 0.2 + 1.1 * (above - 0.45).max(0.);
            }
            let empty = (1. - height / full).max(0.);
            let mut cost = 1. + best[next].cost + chapters;
            match rows.get(next) {
                Some(row) => {
                    cost += 3.2 * empty * empty;
                    // Start a long box on this page if moving it would
                    // leave more than a quarter of the page empty.
                    if empty > 0.25 && row.bottom - rows[start].top <= full + NEAR {
                        cost += 20. + 10. * empty;
                    }
                    if row.kind == Kind::FurtherPart {
                        cost += 1.5;
                    }
                    if last.stays_with_next {
                        cost += 12.;
                    } else if last.leans_on_next {
                        cost += 6.;
                    }
                    match row.kind {
                        Kind::Chapter => cost -= 0.55 * (1. - empty),
                        Kind::Figure => cost += 0.25,
                        Kind::Text(_) if row.kind == last.kind => cost += 0.4,
                        _ => {}
                    }
                }
                None => cost += 0.64 * empty * empty,
            }
            if cheapest.is_none_or(|cheapest| cost < cheapest.cost) {
                cheapest = Some(Best { cost, next });
            }
        }
        if let Some(cheapest) = cheapest {
            best[start] = cheapest;
        }
    }

    let mut screens = kept
        .windows(2)
        .map(|starts| starts[0]..starts[1])
        .collect::<Vec<_>>();
    let mut start = begin;
    while start < end {
        let next = best[start].next;
        screens.push(start..next);
        start = next;
    }
    screens
}

/// All that is on the page, from its top to its end, or what of it is `within` these heights.
fn rows(
    editor: &mut Editor,
    map: &DisplaySnapshot,
    room: &Room,
    within: Range<f64>,
    line_height: gpui::Pixels,
    cx: &mut Context<Editor>,
) -> Vec<Row> {
    let snapshot = map.buffer_snapshot();
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return Vec::new();
    };
    let Some(markers) = addon.markers.clone() else {
        return Vec::new();
    };
    let chapter = chapter_level(&markers);
    let headings = markers
        .blocks
        .iter()
        .filter_map(|block| match block.kind {
            BlockRenderKind::Heading { level } => {
                Some((block.range.start.to_point(snapshot).row, level))
            }
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let items = markers
        .list_items
        .iter()
        .map(|item| item.words_start().to_point(snapshot).row)
        .collect::<HashSet<_>>();
    // Comments that fill their lines are in front of the line below, in its row.
    let hidden = markers
        .hidden
        .iter()
        .map(|range| (range.start.to_point(snapshot), range.end.to_point(snapshot)))
        .collect::<Vec<_>>();
    let mut looks = looks(snapshot);
    for (start, end) in &hidden {
        for line in start.row..=end.row {
            if let Some(look @ LineLook::Text) = looks.get_mut(line as usize) {
                *look = LineLook::MayBeBlank;
            }
        }
    }
    let hidden = hidden
        .into_iter()
        .filter(|(start, end)| start.column == 0 && end.column == 0 && start.row < end.row)
        .map(|(start, end)| (start.row, end.row))
        .collect::<HashMap<_, _>>();
    let widgets = addon
        .applied_blocks
        .iter()
        .map(|block| (block.block_id, block))
        .collect::<HashMap<_, _>>();

    // A step of a derivation is one thing with the reason beside it, whose lines are above it.
    let beside_reason = |widget: Row, at: Point, rows: &mut Vec<Row>| {
        let formula = snapshot.anchor_before(at);
        let Some((reason, higher)) = book::above_reason(&addon.reading.book, &formula, snapshot)
        else {
            return widget;
        };
        let first = rows
            .iter()
            .rposition(|row| row.at == Some(reason))
            .filter(|first| {
                let lines = &rows[*first..];
                lines.iter().all(|row| matches!(row.kind, Kind::Text(_)))
            });
        let Some(first) = first else {
            return widget;
        };
        let lines = rows.split_off(first);
        Row {
            row: lines[0].row,
            line: lines[0].line,
            at: lines[0].at,
            top: lines[0].top - f64::from(higher / line_height),
            bottom: lines
                .iter()
                .map(|row| row.bottom)
                .fold(widget.bottom, f64::max),
            ..widget
        }
    };

    let mut rows: Vec<Row> = Vec::new();
    let last = map.max_point().row().0;
    let row_at = |y: f64| (map.row_for_visual_y(y.max(0.)) as u32).min(last);
    let mut row = if within.start > 0. {
        row_at(within.start)
    } else {
        0
    };
    let end = if within.end < map.visual_y_for_row(f64::from(last)) {
        row_at(within.end) + 1
    } else {
        last + 1
    };
    let mut infos = map.row_infos(DisplayRow(row));
    let mut infos_from = row;
    let mut paragraphs = 0;
    let mut follows_blank = true;
    let y = |row: u32| map.visual_y_for_row(f64::from(row));
    let mut blocks = map
        .blocks_in_range(DisplayRow(row)..DisplayRow(end))
        .filter(|(_, block)| block.height() > 0)
        .peekable();
    while row < end {
        if let Some((start, block)) = blocks.next_if(|(start, _)| start.0 <= row) {
            row = row.max(start.0 + block.height());
            follows_blank = true;
            let Block::Custom(custom) = block else {
                continue;
            };
            let Some(widget) = widgets.get(&custom.id) else {
                continue;
            };
            let at = widget.range.start.to_point(snapshot);
            let widget = Row {
                row: start.0,
                line: at.row,
                at: Some(at),
                top: y(start.0) + f64::from(room_above(editor, custom.id)),
                bottom: y(row),
                split: matches!(
                    &widget.kind,
                    BlockRenderKind::Table(_)
                        | BlockRenderKind::Quote
                        | BlockRenderKind::Callout { .. }
                ),
                kind: match &widget.kind {
                    BlockRenderKind::Math { .. } => Kind::Formula,
                    BlockRenderKind::Image { .. }
                    | BlockRenderKind::Svg
                    | BlockRenderKind::PdfPage { .. }
                    | BlockRenderKind::SliderPage(_) => Kind::Figure,
                    _ => Kind::Widget,
                },
                ..Row::default()
            };
            let widget = beside_reason(widget, at, &mut rows);
            if room.above == 0. {
                push_widget(&mut rows, widget, room);
            } else if widget.bottom > widget.top + NEAR {
                rows.push(widget);
            }
            continue;
        }
        let display_row = DisplayRow(row);
        let line = infos
            .nth((row - infos_from) as usize)
            .and_then(|info| info.multibuffer_row)
            .map(|line| {
                let mut line = line.0;
                while let Some(below) = hidden.get(&line) {
                    line = *below;
                }
                line
            });
        infos_from = row + 1;
        let look = line.map_or(LineLook::Text, |line| looks[line as usize]);
        let is_blank = match look {
            LineLook::Blank => true,
            LineLook::MayBeBlank => is_blank(map, display_row),
            LineLook::Text => false,
        };
        if is_blank {
            follows_blank = true;
            row += 1;
            continue;
        }
        let before = rows.last().map(|row| (row.kind, row.line));
        let begins_line = line.is_some();
        let at = line.map(|line| Point::new(line, 0));
        let line = line.or(before.map(|(_, line)| line)).unwrap_or_default();
        let kind = match (headings.get(&line), before) {
            (Some(level), _) if begins_line && Some(*level) == chapter => Kind::Chapter,
            (Some(_), _) => Kind::Heading,
            (None, Some((Kind::Text(_), _)))
                if !follows_blank && !(begins_line && items.contains(&line)) =>
            {
                Kind::Text(paragraphs)
            }
            (None, _) => {
                paragraphs += 1;
                Kind::Text(paragraphs)
            }
        };
        let space = map.row_space(display_row);
        row += 1;
        rows.push(Row {
            row: display_row.0,
            line,
            at,
            top: y(display_row.0) + f64::from(space.above),
            bottom: y(row) - f64::from(space.below),
            kind,
            ..Row::default()
        });
        follows_blank = false;
    }
    keep_together(&mut rows, map);

    if question_strip::is_pinned(editor, cx) {
        for row in &mut rows {
            let covered = question_strip::covered_at(editor, f64::from(row.row), line_height, cx);
            row.covered = f64::from(covered / line_height);
        }
    }
    if room.above == 0. {
        return rows;
    }
    // The lines inside a box are known only once it is drawn. Offer
    // possible breaks a line apart and fit them to the drawn lines later.
    let mut parts = Vec::with_capacity(rows.len());
    for row in rows {
        let full = room.between(room.above + row.covered);
        let height = row.bottom - row.top;
        if row.is_text() || (!row.split && height <= full + NEAR) || height <= 3. {
            parts.push(row);
            continue;
        }
        let mut part = row.clone();
        let share = PARTS_SHARE.min(full / 4.);
        part.bottom = (row.top + share + 1.).min(row.bottom);
        loop {
            let next = part.bottom;
            parts.push(part.clone());
            if next >= row.bottom {
                break;
            }
            part.kind = Kind::FurtherPart;
            part.overlap = share;
            part.top = next;
            part.bottom = (next + 1.).min(row.bottom);
        }
    }
    parts
}

#[derive(Clone, Copy, PartialEq)]
enum LineLook {
    Blank,
    /// It is short, or something in it is hidden.
    MayBeBlank,
    Text,
}

/// Of every line of the note, read in one go.
fn looks(snapshot: &MultiBufferSnapshot) -> Vec<LineLook> {
    let mut looks = Vec::new();
    let mut letters = 0;
    let look = |letters: usize| match letters {
        0 => LineLook::Blank,
        1..=8 => LineLook::MayBeBlank,
        _ => LineLook::Text,
    };
    for chunk in snapshot.text_for_range(Point::zero()..snapshot.max_point()) {
        for (index, part) in chunk.split('\n').enumerate() {
            if index > 0 {
                looks.push(look(std::mem::take(&mut letters)));
            }
            letters += part.trim().len();
        }
    }
    looks.push(look(letters));
    looks
}

/// One that is higher than a screen becomes several rows, each as high as one.
fn push_widget(rows: &mut Vec<Row>, widget: Row, room: &Room) {
    let height = widget.bottom - widget.top;
    let full = room.between(room.above);
    if height <= full + NEAR || full <= PARTS_SHARE * 2. {
        if height > NEAR {
            rows.push(widget);
        }
        return;
    }
    let mut top = widget.top;
    let mut bottom = top + full * FIRST_PART;
    rows.push(Row { bottom, ..widget });
    while bottom < widget.bottom - NEAR {
        top = bottom - PARTS_SHARE;
        bottom = (top + full).min(widget.bottom);
        rows.push(Row {
            top,
            bottom,
            kind: Kind::FurtherPart,
            ..widget
        });
    }
}

/// Marks what a screen should not end with: a heading, a line of a paragraph that is alone then,
/// the sentence that leads to a formula, and a formula that is explained below it.
fn keep_together(rows: &mut [Row], map: &DisplaySnapshot) {
    let snapshot = map.buffer_snapshot();
    let mut start = 0;
    while start < rows.len() {
        let kind = rows[start].kind;
        let lines = match kind {
            Kind::Text(_) => rows[start..]
                .iter()
                .take_while(|row| row.kind == kind)
                .count(),
            _ => 1,
        };
        let end = start + lines;
        let next = rows.get(end).map(|row| (row.kind, row.at(map)));
        match kind {
            Kind::Heading | Kind::Chapter => rows[start].stays_with_next = true,
            Kind::Formula => {
                rows[start].leans_on_next = matches!(next, Some((Kind::Text(_), _)));
            }
            Kind::Text(_) => {
                let ending = next.and_then(|(_, below)| {
                    snapshot
                        .reversed_chars_at(below)
                        .find(|character| !character.is_whitespace())
                });
                let leads_on = match next {
                    Some((Kind::Formula, _)) => ending != Some('.'),
                    Some(_) => ending == Some(':'),
                    None => false,
                };
                let explains = start
                    .checked_sub(1)
                    .is_some_and(|before| rows[before].kind == Kind::Formula);
                for (index, row) in rows[start..end].iter_mut().enumerate() {
                    let left = lines - 1 - index;
                    row.stays_with_next = (index == 0 && lines > 1)
                        || (left == 1 && lines > 2)
                        || (left <= 1 && leads_on);
                    row.leans_on_next = explains && lines < 5 && left > 0;
                }
            }
            Kind::Figure | Kind::Widget | Kind::FurtherPart => {}
        }
        start = end;
    }
}

/// The headings that chapters begin with are the highest of which there are several. The one above
/// them is the title of the note.
pub(super) fn chapter_level(markers: &MarkerSet) -> Option<u8> {
    let mut counts = [0; 7];
    for block in &markers.blocks {
        if let BlockRenderKind::Heading { level } = block.kind {
            counts[usize::from(level.min(6))] += 1;
        }
    }
    (1..=6).find(|level| counts[usize::from(*level)] > 1)
}

/// A screen as the tests see it.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TestScreen {
    pub(crate) line: Point,
    pub(crate) scroll: f64,
    pub(crate) top: f64,
    pub(crate) bottom: f64,
    /// Where the next one begins.
    pub(crate) next: Option<f64>,
}

#[cfg(test)]
pub(crate) fn test_screens(
    editor: &mut Editor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Vec<TestScreen> {
    let y = super::behaviour::scrolled(editor, cx);
    let snapshot = editor.display_snapshot(cx);
    let list = screens(editor, y, window, cx)
        .expect("the note is drawn")
        .list
        .clone();
    list.iter()
        .enumerate()
        .map(|(index, screen)| {
            let next = list.get(index + 1).map(|next| next.top);
            TestScreen {
                line: screen.start.to_point(snapshot.buffer_snapshot()),
                scroll: screen.scroll,
                top: screen.top,
                bottom: screen.bottom,
                next,
            }
        })
        .collect()
}
