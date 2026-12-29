//! A run that is a row of the table in `page_stays.rs`. It is asked after each step, and not only at
//! the first thing that is wrong: where the text that a person looks at stood in every frame until
//! the page came to rest, where it stood before the step, and what the frames took.

use std::{collections::BTreeMap, time::Duration};

use editor::{Bias, DisplayPoint, display_map::ToDisplayPoint as _, page_counts};
use gpui::{Bounds, Pixels, px, size};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};

use super::{Drawn, Find, Run, VSYNC, Widget, World};
use crate::tests::any_note::{Kind, Seen, Stays, Step};

/// A page that still asks for frames after so many does not come to rest.
const RESTLESS: usize = 120;
/// Nobody sees less.
const SAME: Pixels = px(1.);

#[derive(Default)]
pub(super) struct Watched {
    is_on: bool,
    switching_views: bool,
    /// For each input of this step, each frame after it. A step such as leaving has a few inputs.
    inputs: Vec<Vec<Drawn>>,
    before: Option<Drawn>,
    /// Before the step before this one.
    long_before: Option<Drawn>,
    part_before: Option<Bounds<Pixels>>,
    asked_frames: usize,
    last_frame: Duration,
    first_frame: Option<Duration>,
    /// What the run itself found.
    pub moved: Vec<String>,
    pub seen: Vec<Seen>,
}

impl Watched {
    pub fn begin_input(&mut self) {
        if self.is_on {
            self.inputs.push(Vec::new());
        }
    }

    pub fn keep(&mut self, drawn: Option<&Drawn>) {
        if self.is_on
            && let Some(drawn) = drawn
            && let Some(frames) = self.inputs.last_mut()
        {
            frames.push(drawn.clone());
        }
    }

    pub fn on_frame(&mut self, asked: usize, taken: Duration) {
        self.asked_frames += usize::from(asked > 0);
        if !taken.is_zero() {
            self.last_frame = taken;
        }
    }

    /// The first after an input counts, of an input that is the first of its step.
    pub fn on_first_frame(&mut self, taken: Duration) {
        self.first_frame.get_or_insert(taken);
    }
}

/// How far the page went to the match of a search, for the lines that are kept free around it.
pub(super) enum WentToMatch {
    AsFarAsNeeded,
    LessFar,
}

impl Drawn {
    fn row_top(&self, text: Anchor) -> Pixels {
        let map = &self.text.snapshot().display_snapshot;
        self.text
            .height_of_row(text.to_display_point(map).row())
            .start
    }

    fn is_on_screen(&self, text: Anchor) -> bool {
        let map = &self.text.snapshot().display_snapshot;
        let height = self.text.height_of_row(text.to_display_point(map).row());
        height.start >= self.bounds.top() - SAME && height.start < self.bounds.bottom()
    }

    /// The line that is written, or else the first one that is whole on the screen.
    fn looked_at(&self) -> Option<Anchor> {
        if !self.is_reading && self.is_on_screen(self.cursor) {
            return Some(self.cursor);
        }
        let first = self
            .rows
            .iter()
            .find(|(_, at)| at.y >= self.bounds.top() - SAME);
        first.map(|(offset, _)| self.at(*offset))
    }

    fn at(&self, offset: usize) -> Anchor {
        let text = self.text.snapshot().buffer_snapshot();
        text.anchor_before(MultiBufferOffset(offset))
    }

    /// Where each line on the screen begins. How a line is wrapped is not asked.
    fn lines(&self) -> Vec<Anchor> {
        let map = &self.text.snapshot().display_snapshot;
        let starts = self
            .rows
            .iter()
            .map(|(offset, _)| *offset)
            .filter(|offset| {
                let point = map
                    .buffer_snapshot()
                    .offset_to_point(MultiBufferOffset(*offset));
                point.column == 0
            });
        starts.map(|offset| self.at(offset)).collect()
    }

    /// The words at a place, for a message.
    fn words(&self, text: Anchor) -> String {
        let snapshot = self.text.snapshot();
        let map = &snapshot.display_snapshot;
        let row = text.to_display_point(map).row();
        let start = DisplayPoint::new(row, 0).to_offset(map, Bias::Left);
        let start = start.min(text.to_offset(snapshot.buffer_snapshot()));
        let words = snapshot
            .buffer_snapshot()
            .text_for_range(start..snapshot.buffer_snapshot().len());
        let words = words.flat_map(str::chars).take(40);
        format!("{:?}", words.collect::<String>())
    }

    /// Whether from this frame to the next the page only went to the match of a search. Who searches
    /// wants to see a few lines around it, so it goes as far as those need, and no further. Where
    /// the page ends it cannot go as far, so less is told apart. In a note that is read it shows the
    /// match alone.
    pub(super) fn went_to_match(&self, next: &Drawn, room: Pixels) -> Option<WentToMatch> {
        let is_asked = !next.is_reading && self.bounds == next.bounds;
        let found = next.at(next.found.filter(|_| is_asked)?);
        let by = next.row_top(found) - self.row_top(found);
        let least = next.had_to_move_for_room(by, None, room);
        let beyond = by - by.clamp(least.min(px(0.)), least.max(px(0.)));
        let mut rows = self.rows.iter().filter_map(|(offset, at)| {
            let (_, then) = next.rows.iter().find(|(other, _)| other == offset)?;
            Some((then.x - at.x, then.y - at.y - by))
        });
        let is_all = beyond.abs() < SAME && rows.all(|(x, y)| x.abs() < SAME && y.abs() < SAME);
        is_all.then(|| match (by - least).abs() < SAME {
            true => WentToMatch::AsFarAsNeeded,
            false => WentToMatch::LessFar,
        })
    }

    /// How far a page that was moved by so much had to be moved at the least, for the line of the
    /// cursor and, on F7, the instructions at the edge of the sheet to be whole on the screen.
    fn had_to_move(&self, by: Pixels, hint_bottom: Option<Pixels>) -> Pixels {
        self.had_to_move_for_room(by, hint_bottom, px(0.))
    }

    /// The same with so much room above and below that line.
    fn had_to_move_for_room(
        &self,
        by: Pixels,
        hint_bottom: Option<Pixels>,
        room: Pixels,
    ) -> Pixels {
        let map = &self.text.snapshot().display_snapshot;
        let line = self
            .text
            .height_of_row(self.cursor.to_display_point(map).row());
        let to_top = self.bounds.top() - (line.start - room - by);
        let bottom = hint_bottom.map_or(line.end, |hint| hint.max(line.end));
        let to_bottom = self.bounds.bottom() - (bottom + room - by);
        // A line that is higher than the screen shows its beginning.
        to_bottom.min(px(0.)).max(to_top)
    }

    /// Which of these lines stand elsewhere in the next frame, but for what it took to show the
    /// line of the cursor.
    fn moved_lines(
        &self,
        lines: &[Anchor],
        next: &Drawn,
        hint_bottom: Option<Pixels>,
    ) -> Vec<String> {
        let moved = lines.iter().filter_map(|line| {
            let (was, is) = (self.row_top(*line), next.row_top(*line));
            let least = next.had_to_move(is - was, hint_bottom);
            let words = self.words(*line);
            let beyond = (is - was) - (is - was).clamp(least.min(px(0.)), least.max(px(0.)));
            (beyond.abs() >= SAME)
                .then(|| format!("{words} went from {was:?} to {is:?}, where {least:?} was enough"))
        });
        moved.collect()
    }
}

/// Where the text that is looked at in the first frame stood in each of them, if that is not where
/// it stands in the last.
fn moves_until_rest(frames: &[Drawn]) -> Option<String> {
    let last = frames.last()?;
    // A second column is another view of the note, and a search finds its match by a task.
    let frames = frames
        .iter()
        .filter(|frame| frame.editor == last.editor && frame.found == last.found)
        .collect::<Vec<_>>();
    let first = frames.first()?;
    let held = first.looked_at()?;
    let tops = frames
        .iter()
        .map(|frame| frame.row_top(held))
        .collect::<Vec<_>>();
    let end = last.row_top(held);
    let is_still = tops.iter().all(|top| (*top - end).abs() < SAME);
    (!is_still).then(|| {
        let changes = frames.windows(2).zip(tops.windows(2)).enumerate();
        let changes = changes.filter(|(_, (_, tops))| (tops[0] - tops[1]).abs() >= SAME);
        let changes = changes.map(|(index, (frames, _))| {
            let changed = frames[0].changed_widgets(frames[1]);
            let heights = frames[0].heights(frames[1], &changed);
            format!("after frame {}: [{heights}]", index + 1)
        });
        let changes = changes.collect::<Vec<_>>().join(", ");
        let words = first.words(held);
        format!("{words} stood at {tops:?}; widgets that changed {changes}")
    })
}

/// The new last line is the place of this undo. Compare every frame
/// against where it was before the notice. Spare room costs no movement.
fn undo_at_end(frames: &[Drawn], notice: Option<Bounds<Pixels>>) -> Option<String> {
    let first = frames.first()?;
    let Some(notice) = notice else {
        return Some("the kept-version notice never appeared".into());
    };
    let bottom = first.bounds.bottom();
    let foot = frames.last()?.bounds.bottom();
    if (bottom - foot - notice.size.height).abs() >= SAME {
        return Some(format!(
            "the foot changed from {bottom:?} to {foot:?} for {notice:?}"
        ));
    }
    let line = |frame: &Drawn| {
        frame
            .text
            .height_of_row(frame.text.snapshot().max_point().row())
    };
    let was = line(first);
    let held = first.looked_at()?;
    for frame in frames {
        let least = (frame.bounds.bottom() - was.end).min(px(0.));
        let by = frame.row_top(held) - first.row_top(held);
        let now = line(frame);
        if (by - least).abs() >= SAME
            || (now.start - was.start - least).abs() >= SAME
            || now.end > frame.bounds.bottom() + SAME
            || now.start < frame.bounds.top() - SAME
        {
            return Some(format!(
                "undo moved {by:?} from {was:?} to {now:?} at {:?}, needed {least:?}",
                frame.bounds
            ));
        }
    }
    None
}

/// How many widgets were not yet as high in the first frame as in the last, of the same text.
fn changed_widgets(frames: &[Drawn]) -> usize {
    let Some((first, last)) = frames.first().zip(frames.last()) else {
        return 0;
    };
    if first.editor != last.editor || first.edits != last.edits {
        return 0;
    }
    let is_in_both = |widget: &&&Widget| {
        let is_in = |drawn: &Drawn| drawn.widgets.iter().any(|it| it.start == widget.start);
        is_in(first) && is_in(last)
    };
    let changed = first.changed_widgets(last);
    changed.iter().filter(is_in_both).count()
}

/// The first and last frames alone miss a block that takes two heights in turn.
fn resized_twice(frames: &[Drawn]) -> Option<usize> {
    let mut heights = BTreeMap::new();
    for frame in frames {
        for widget in &frame.widgets {
            let at = (frame.editor, frame.edits, widget.start);
            let (last, changed) = heights.entry(at).or_insert((widget, false));
            if !last.is_as_high_as(widget) {
                if *changed {
                    return Some(widget.start);
                }
                *last = widget;
                *changed = true;
            }
        }
    }
    None
}

impl World {
    /// Before the step.
    pub(super) fn watch(&mut self, run: &Run, step: usize) {
        let Some(stays) = run.watched.as_ref().and_then(|stays| stays.get(step)) else {
            return;
        };
        let before = self.now();
        let part_before = match stays {
            Stays::LinesAnd(name) | Stays::LinesAndHeightOf(name) => {
                let part = self.desk.cx.debug_bounds(name);
                Some(part.unwrap_or_else(|| panic!("{name} is not on the screen")))
            }
            _ => None,
        };
        let seen = std::mem::take(&mut self.watched.seen);
        self.watched = Watched {
            is_on: true,
            switching_views: run.steps[step] == Step::Reading,
            long_before: self.watched.before.take(),
            before,
            part_before,
            seen,
            ..Watched::default()
        };
        page_counts::take();
    }

    /// Include intermediate draws while waiting for the new view to settle.
    pub(super) fn wait_frame(&mut self) -> usize {
        let asked = self.desk.frame();
        if self.watched.switching_views {
            let frame = self.now();
            self.watched.keep(frame.as_ref());
        }
        asked
    }

    /// After the step, with nothing on its way any more.
    pub(super) fn has_watched(&mut self, run: &Run, step: usize) -> Result<(), Find> {
        let Some(stays) = run.watched.as_ref().and_then(|stays| stays.get(step)) else {
            // The random runs do not collect a table, but they exercise
            // the same rule as the recorded steps. Include nested editors.
            let late: usize = page_counts::take()
                .values()
                .map(|counts| counts.new_heights)
                .sum();
            if late != 0 {
                return Err(Find {
                    kind: Kind::Jump,
                    step,
                    message: format!("{late} widget heights changed in layout"),
                    moved: None,
                });
            }
            return Ok(());
        };
        let mut moved = std::mem::take(&mut self.watched.moved);
        if *stays == Stays::Glides {
            moved.clear();
        }
        let mut frames = self.watched.asked_frames;
        while self.wait_frame() > 0 {
            frames += 1;
            if frames > RESTLESS {
                moved.push("the page does not come to rest".into());
                break;
            }
            self.desk.cx.executor().advance_clock(VSYNC);
        }
        let now = self.now();
        self.watched.keep(now.as_ref());
        if *stays == Stays::LastLine {
            let notice = self.desk.cx.debug_bounds("suzuri-kept");
            moved.extend(
                self.watched
                    .inputs
                    .iter()
                    .filter_map(|frames| undo_at_end(frames, notice)),
            );
        } else if *stays != Stays::Glides {
            let inputs = &self.watched.inputs;
            moved.extend(inputs.iter().filter_map(|frames| moves_until_rest(frames)));
        }
        if self.watched.switching_views
            && let Some(byte) = self
                .watched
                .inputs
                .iter()
                .find_map(|input| resized_twice(input))
        {
            return Err(Find {
                kind: Kind::Jump,
                step,
                message: format!(
                    "the widget at byte {byte} changed height twice while switching views"
                ),
                moved: None,
            });
        }
        let before = match stays {
            Stays::LinesOfTheStepBefore => &self.watched.long_before,
            _ => &self.watched.before,
        };
        // A page that does not scroll at all would pass for one that stands still.
        if *stays == Stays::Held
            && run.steps[step] == Step::Undo
            && let Some(now) = now.as_ref()
            && !now.is_on_screen(now.cursor)
        {
            moved.push("undo did not bring the cursor in sight".into());
        }
        let mut has_to_scroll = false;
        if let Some((before, now)) = before.as_ref().zip(now.as_ref()) {
            let lines = match stays {
                Stays::Nothing | Stays::Glides | Stays::LastLine => Vec::new(),
                Stays::Held => before.looked_at().into_iter().collect(),
                Stays::LinesAbove => {
                    let written = before.row_top(before.cursor).min(now.row_top(now.cursor));
                    let mut lines = before.lines();
                    lines.retain(|line| before.row_top(*line) < written);
                    lines
                }
                Stays::LinesOfTheStepBefore | Stays::LinesAnd(_) | Stays::LinesAndHeightOf(_) => {
                    before.lines()
                }
            };
            let hint_bottom = if run.steps[step] == Step::Cover {
                self.desk
                    .cx
                    .debug_bounds("sheet-hint")
                    .map(|hint| hint.bottom())
            } else {
                None
            };
            // Another cell can have the name on a page that had to scroll.
            has_to_scroll = lines.first().is_some_and(|line| {
                let by = now.row_top(*line) - before.row_top(*line);
                now.had_to_move(by, hint_bottom).abs() >= SAME
            });
            let lines = before.moved_lines(&lines, now, hint_bottom);
            if let Some(first) = lines.first() {
                let count = lines.len();
                moved.push(format!(
                    "{count} lines since before the step, the first: {first}"
                ));
            }
        }
        if let (Some(was), Stays::LinesAnd(name) | Stays::LinesAndHeightOf(name)) =
            (self.watched.part_before, stays)
        {
            let is = self.desk.cx.debug_bounds(name);
            let is_there = is.is_some_and(|is| {
                let goes_sideways = matches!(stays, Stays::LinesAndHeightOf(_));
                (is.top() - was.top()).abs() < SAME
                    && (goes_sideways || (is.left() - was.left()).abs() < SAME)
            });
            if !is_there && !has_to_scroll {
                moved.push(format!("{name} was drawn at {was:?}, then at {is:?}"));
            }
        }
        let editor = self.shown().map(|editor| editor.entity_id());
        let counts = page_counts::take();
        // One more frame, that nothing asks for.
        self.drawn().map_err(|(kind, message)| Find {
            kind,
            step,
            message,
            moved: None,
        })?;
        let at_rest = page_counts::take();
        let of_note = editor.and_then(|editor| counts.get(&editor).copied());
        let rest_of_note = editor.and_then(|editor| at_rest.get(&editor).copied());
        let inputs = &self.watched.inputs;
        let mut awaited = inputs
            .iter()
            .filter_map(|frames| frames.first())
            .flat_map(|first| first.awaits.iter().copied())
            .collect::<Vec<_>>();
        awaited.sort();
        awaited.dedup();
        let changed_widgets = inputs.iter().map(|frames| changed_widgets(frames)).sum();
        self.watched.seen.push(Seen {
            moved,
            changed_widgets,
            awaited,
            counts: of_note.unwrap_or_default(),
            new_heights: counts.values().map(|counts| counts.new_heights).sum(),
            asked_frames: frames,
            layouts_at_rest: rest_of_note.unwrap_or_default().layouts,
            first_frame: self.watched.first_frame.unwrap_or_default(),
            at_rest: self.watched.last_frame,
        });
        self.watched.is_on = false;
        Ok(())
    }

    /// The window becomes a third narrower. The platform tells the window, and GPUI draws at once, so
    /// the first frame that is kept is the one after that drawing.
    pub(super) fn make_narrower(&mut self) {
        page_counts::input_begins();
        self.watched.begin_input();
        self.desk.cx.simulate_resize(size(px(880.), px(800.)));
        page_counts::first_frame_begins();
        let now = self.now();
        self.watched.keep(now.as_ref());
    }
}
