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
use gpui::{Context, Window};
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot, ToPoint as _};
use text::Point;

use super::{
    journey::Spot,
    page::room_above,
    place::{is_blank, line_height},
};
use crate::{BlockRenderKind, LivePreviewAddon, MarkerSet, page_layer, question_strip};

/// What stays free above the first line of a screen, and below the last one.
pub(super) const ABOVE: f64 = 1.6;
const BELOW: f64 = 0.75;
/// What two parts of a widget have in common, so that a line cut on one is whole on the next.
const PARTS_SHARE: f64 = 2.;
/// How much of a screen the first part of a widget takes, so that what leads to it fits as well.
const FIRST_PART: f64 = 0.7;
/// For two places to be the same.
pub(super) const NEAR: f64 = 0.05;

/// Something that is not cut: a line of text, a widget, or a part of one that is too high.
#[derive(Clone, Debug, Default)]
struct Row {
    /// Where it is in the note.
    at: Point,
    top: f64,
    bottom: f64,
    /// What a question pinned to the top covers of a screen that begins here.
    covered: f64,
    kind: Kind,
    /// No screen should end with it.
    stays_with_next: bool,
    /// It is better if no screen ends with it.
    leans_on_next: bool,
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

/// The screens of a note, for one way it was laid out.
pub(super) struct Screens {
    rows: RowsId,
    room: Room,
    pub(super) list: Vec<Screen>,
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
            let rows = rows(editor, &map, &room, line_height, cx);
            let kept = known.map_or(Vec::new(), |known| {
                kept(&known, y, &rows, map.buffer_snapshot())
            });
            Screens {
                rows: rows_id,
                room,
                list: cut(&rows, &kept, &room)
                    .into_iter()
                    .map(|range| screen(&rows, range, &room, map.buffer_snapshot()))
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
    Some(edge.screens.insert(screens))
}

/// The first rows of the screens up to the one the page stands on, or nothing when it stands on
/// none, or one of them begins elsewhere now.
fn kept(known: &Screens, y: f64, rows: &[Row], snapshot: &MultiBufferSnapshot) -> Vec<usize> {
    let mut starts = Vec::new();
    for screen in &known.list {
        let at = screen.start.to_point(snapshot);
        let first = rows.partition_point(|row| row.at < at);
        let start = (first..rows.len())
            .take_while(|index| rows[*index].at == at)
            .find(|index| (rows[*index].top - rows[first].top - screen.into).abs() < NEAR);
        let Some(start) = start else {
            return Vec::new();
        };
        starts.push(start);
        // Heights above may have changed as well, so the page is found by the line at its top.
        if (rows[start].top - screen.top + screen.scroll - y).abs() < NEAR {
            return starts;
        }
    }
    Vec::new()
}

pub(super) fn y_of(position: Anchor, map: &DisplaySnapshot) -> f64 {
    let row = position.to_display_point(map).row();
    map.visual_y_for_row(f64::from(row.0)) + f64::from(map.row_space(row).above)
}

fn screen(
    rows: &[Row],
    range: Range<usize>,
    room: &Room,
    snapshot: &MultiBufferSnapshot,
) -> Screen {
    let first = &rows[range.start];
    let last = &rows[range.end - 1];
    let begins = rows[..=range.start]
        .iter()
        .rev()
        .take_while(|row| row.at == first.at)
        .last()
        .map_or(first.top, |row| row.top);
    let own = (
        range
            .start
            .checked_sub(1)
            .map(|before| match (&rows[before], first) {
                // Parts have lines in common.
                (_, first) if first.kind == Kind::FurtherPart => first.top,
                (before, first) => (before.bottom + first.top) / 2.,
            }),
        rows.get(range.end).map(|after| match after.kind {
            Kind::FurtherPart => last.bottom,
            _ => (last.bottom + after.top) / 2.,
        }),
    );
    Screen {
        start: snapshot.anchor_before(first.at),
        last: snapshot.anchor_before(last.at),
        into: first.top - begins,
        top: first.top,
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
        room.above + row.covered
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

/// All that is on the page, from its top to its end.
fn rows(
    editor: &mut Editor,
    map: &DisplaySnapshot,
    room: &Room,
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
        .filter(|(start, end)| start.column == 0 && end.column == 0 && start.row < end.row)
        .map(|(start, end)| (start.row, end.row))
        .collect::<HashMap<_, _>>();
    let widgets = addon
        .applied_blocks
        .iter()
        .map(|block| (block.block_id, block))
        .collect::<HashMap<_, _>>();

    let mut rows: Vec<Row> = Vec::new();
    // Where each row begins that is not the rest of a wrapped line. To ask for every row by itself
    // would take most of the time.
    let mut infos = map.row_infos(DisplayRow(0));
    let mut infos_from = 0;
    let mut paragraphs = 0;
    let mut follows_blank = true;
    let mut row = 0;
    let end = map.max_point().row().0 + 1;
    let y = |row: u32| map.visual_y_for_row(f64::from(row));
    let mut blocks = map
        .blocks_in_range(DisplayRow(0)..DisplayRow(end))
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
            let widget = Row {
                at: widget.range.start.to_point(snapshot),
                top: y(start.0) + f64::from(room_above(editor, custom.id)),
                bottom: y(row),
                kind: match &widget.kind {
                    BlockRenderKind::Math { .. } => Kind::Formula,
                    BlockRenderKind::Image { .. }
                    | BlockRenderKind::PdfPage { .. }
                    | BlockRenderKind::SliderPage(_) => Kind::Figure,
                    _ => Kind::Widget,
                },
                ..Row::default()
            };
            push_widget(&mut rows, widget, room);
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
                MultiBufferRow(line)
            });
        infos_from = row + 1;
        let is_blank = line.is_some_and(|line| snapshot.is_line_blank(line))
            || match map.line_len(display_row) {
                0 => true,
                // It may have nothing but spaces.
                1..=8 => is_blank(map, display_row),
                _ => false,
            };
        if is_blank {
            follows_blank = true;
            row += 1;
            continue;
        }
        let at = match line {
            Some(line) => Point::new(line.0, 0),
            None => DisplayPoint::new(display_row, 0).to_point(map),
        };
        let before = rows.last().map(|row| (row.kind, row.at.row));
        let begins_line = before.is_none_or(|(_, line)| line != at.row);
        let kind = match (headings.get(&at.row), before) {
            (Some(level), _) if begins_line && Some(*level) == chapter => Kind::Chapter,
            (Some(_), _) => Kind::Heading,
            (None, Some((Kind::Text(_), _)))
                if !follows_blank && !(begins_line && items.contains(&at.row)) =>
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
            at,
            top: y(display_row.0) + f64::from(space.above),
            bottom: y(row) - f64::from(space.below),
            kind,
            ..Row::default()
        });
        follows_blank = false;
    }
    keep_together(&mut rows, snapshot);

    if question_strip::is_pinned(editor, cx) {
        for row in &mut rows {
            let top_row = row.at.to_display_point(map).row();
            let covered = question_strip::covered_at(editor, f64::from(top_row.0), line_height, cx);
            row.covered = f64::from(covered / line_height);
        }
    }
    rows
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
fn keep_together(rows: &mut [Row], snapshot: &MultiBufferSnapshot) {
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
        let next = rows.get(end).map(|row| (row.kind, row.at));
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
