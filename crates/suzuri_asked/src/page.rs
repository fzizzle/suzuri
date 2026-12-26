//! Where the lines of a note and their signs are in the window.

use std::ops::Range;

use editor::{Editor, display_map::ToDisplayPoint as _};
use gpui::{App, Bounds, Entity, Pixels, Point, px};
use markdown_live_preview::{Thing, ThingKind, bounds_of, formulas_on_page, thing_containing};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};

use crate::read::{Reading, Sign};

/// A row of a formula, or a line of text as it is wrapped on the page.
#[derive(Clone)]
pub(crate) struct Line {
    /// Where it was asked, in the text that was read and in the note.
    pub at: usize,
    pub anchor: Anchor,
    /// `None` for a line of the note's own text.
    thing: Option<Thing>,
    pub signs: Vec<Sign>,
}

impl Line {
    /// Where it is now, or `None` out of sight.
    pub fn bounds(&self, editor: &Entity<Editor>, cx: &App) -> Option<Bounds<Pixels>> {
        match &self.thing {
            Some(thing) => bounds_of(editor, thing, cx),
            None => text_row(editor, &self.anchor, cx),
        }
    }
}

pub(crate) fn anchor(snapshot: &MultiBufferSnapshot, at: usize) -> Anchor {
    snapshot.anchor_after(MultiBufferOffset(at.min(snapshot.len().0)))
}

/// The thing of the note that is written in a range.
pub(crate) fn thing_in(editor: &Entity<Editor>, range: &Range<usize>, cx: &App) -> Option<Thing> {
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let range = anchor(&snapshot, range.start)..anchor(&snapshot, range.end);
    thing_containing(editor, range, cx)
}

fn text_row(editor: &Entity<Editor>, anchor: &Anchor, cx: &App) -> Option<Bounds<Pixels>> {
    let (editor, anchor) = markdown_live_preview::drawn_in(editor, *anchor, cx);
    let drawn = editor.read(cx).drawn_text()?;
    let row = anchor.to_display_point(drawn.snapshot()).row();
    drawn.row_bounds(row)
}

/// The lines in sight that have signs.
pub(crate) fn lines_in_sight(
    reading: &Reading,
    editor: &Entity<Editor>,
    cx: &App,
) -> Vec<(Line, Bounds<Pixels>)> {
    let Some(drawn) = editor.read(cx).drawn_text() else {
        return Vec::new();
    };
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let formulas = formulas_on_page(editor, cx)
        .into_iter()
        .map(|drawn| {
            drawn.range.start.to_offset(&snapshot).0..drawn.range.end.to_offset(&snapshot).0
        })
        .collect::<Vec<_>>();
    let rows = drawn.visible_rows();
    let place_of = |row| {
        let start = editor::DisplayPoint::new(row, 0);
        let point = drawn
            .snapshot()
            .display_point_to_point(start, text::Bias::Left);
        drawn.snapshot().buffer_snapshot().point_to_offset(point).0
    };
    let last = drawn.snapshot().max_point().row();
    let from = place_of(rows.start);
    let to = if rows.end > last {
        snapshot.len().0
    } else {
        place_of(rows.end)
    };

    let mut lines: Vec<(Line, Bounds<Pixels>)> = Vec::new();
    for row in &reading.rows {
        let Some(first) = row.signs.first() else {
            continue;
        };
        let is_display = reading.study.formulas[row.formula].display;
        let is_drawn = if is_display {
            formulas
                .iter()
                .any(|drawn| drawn.start <= row.range.start && row.range.end <= drawn.end)
        } else {
            (from..=to).contains(&row.range.start)
        };
        if !is_drawn {
            continue;
        }
        let at = first.range.start;
        let mut line = Line {
            at,
            anchor: anchor(&snapshot, at),
            thing: None,
            signs: row.signs.clone(),
        };
        let mut bounds = None;
        if !is_display {
            bounds = text_row(editor, &line.anchor, cx);
        }
        if bounds.is_none() {
            line.thing = thing_in(editor, &row.range, cx);
            bounds = line.bounds(editor, cx);
        }
        let Some(bounds) = bounds else {
            continue;
        };
        let is_same = |(other, there): &&mut (Line, Bounds<Pixels>)| {
            !is_display && !has_formula(other) && there.top() == bounds.top()
        };
        match lines.iter_mut().rev().find(is_same) {
            Some((other, _)) => other.signs.append(&mut line.signs),
            None => lines.push((line, bounds)),
        }
    }
    lines
}

/// The line of a row that is meant, with all the signs that are written in it. A paragraph has those
/// of all its lines.
pub(crate) fn line_of(reading: &Reading, editor: &Entity<Editor>, row: &Thing, cx: &App) -> Line {
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let range = row.range.start.to_offset(&snapshot).0..row.range.end.to_offset(&snapshot).0;
    let signs = reading
        .rows
        .iter()
        .flat_map(|row| &row.signs)
        .filter(|sign| range.start <= sign.range.start && sign.range.end <= range.end)
        .cloned()
        .collect::<Vec<_>>();
    let at = signs.first().map_or_else(
        || {
            // Inside of the dollars, so that it is known to be in a formula.
            let formula = reading.formula_in(&range);
            formula.map_or(range.start, |formula| {
                range.start.max(reading.study.formulas[formula].range.start)
            })
        },
        |first| first.range.start,
    );
    Line {
        at,
        anchor: anchor(&snapshot, at),
        // In a long paragraph the question stands at the line of the first sign.
        thing: (row.kind != ThingKind::Text).then(|| row.clone()),
        signs,
    }
}

/// Whether the line is a row of a formula on lines of its own.
fn has_formula(line: &Line) -> bool {
    line.thing.as_ref().is_some_and(|thing| {
        matches!(
            thing.kind,
            ThingKind::Formula | ThingKind::FormulaRow { .. }
        )
    })
}

/// The line one is at: the one at this height, or the nearest that has signs. A
/// line that was pointed at is meant also when it has none.
pub(crate) fn line_at(
    reading: &Reading,
    editor: &Entity<Editor>,
    position: Point<Pixels>,
    is_pointed: bool,
    line_height: Pixels,
    cx: &App,
) -> Option<Line> {
    let y = position.y;
    let away = |bounds: &Bounds<Pixels>| {
        let outside = (bounds.top() - y).max(y - bounds.bottom()).max(px(0.));
        (outside, (bounds.center().y - y).abs())
    };
    let nearest = lines_in_sight(reading, editor, cx)
        .into_iter()
        .map(|(line, bounds)| (line, away(&bounds)))
        .min_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let is_near = |away: Pixels| !is_pointed || away <= line_height * 0.6;
    if let Some((line, (outside, _))) = nearest
        && is_near(outside)
    {
        return Some(line);
    }
    let drawn = editor.read(cx).drawn_text()?;
    let row = drawn.row_at(y)?;
    drawn.row_bounds(row)?;
    let snapshot = drawn.snapshot();
    let start =
        snapshot.display_point_to_point(editor::DisplayPoint::new(row, 0), text::Bias::Right);
    let at = snapshot.buffer_snapshot().point_to_offset(start).0;
    Some(Line {
        at,
        anchor: anchor(snapshot.buffer_snapshot(), at),
        thing: None,
        signs: Vec::new(),
    })
}

/// Use the actual line, with each picture at its drawn width. Laying out
/// the text again measures the placeholders instead.
pub(crate) fn formula_in_text(
    editor: &Entity<Editor>,
    range: &Range<usize>,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let buffer = editor.read(cx).buffer().read(cx).snapshot(cx);
    let start = anchor(&buffer, range.start.checked_sub(1)?);
    let end = buffer.anchor_before(MultiBufferOffset(range.end + 1));
    let rows = markdown_live_preview::text_on_page(editor, &(start..end), cx);
    let [row] = rows.as_slice() else {
        return None;
    };
    Some(row.words.bounds)
}
