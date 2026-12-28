//! Finds rows and stops on the page. Interaction stays in look.rs.

use super::*;
use multi_buffer::ToOffset as _;

/// What a look is at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Line {
    Row(RowAt),
    /// A line of text: that of this place in [`Study::leans`], the first one of it.
    Text(usize),
    /// A line that begins at this byte of the note, of which its own file says nothing.
    Elsewhere(usize),
}

impl Line {
    pub(super) fn row(self) -> Option<RowAt> {
        match self {
            Line::Row(at) => Some(at),
            Line::Text(_) | Line::Elsewhere(_) => None,
        }
    }

    /// Where it starts in the note.
    pub(super) fn start(self, study: &Study) -> usize {
        let place = match self {
            Line::Row(at) => crate::Place::Row(at),
            Line::Text(lean) => match study.leans.get(lean) {
                Some(lean) => lean.line.clone(),
                None => return 0,
            },
            Line::Elsewhere(start) => return start,
        };
        place.range(&study.formulas).start
    }
}

/// A line there is something to look at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stop {
    pub(super) line: Line,
    /// The move that ends in it.
    pub(super) step: Option<usize>,
    /// There are words for it that no move goes with.
    pub(super) words: bool,
    /// It leans on something.
    pub(super) leans: bool,
    /// It has signs with names.
    pub(super) names: bool,
    /// It needs something from another place, which is ready.
    pub(super) elsewhere: bool,
}

impl Stop {
    /// Its words are all there is. Most formulas have some, so they only count for a row that is
    /// meant, or where nothing else is near. Tab passes them by.
    pub(super) fn is_words_alone(&self) -> bool {
        self.words && self.step.is_none() && !self.leans && !self.names && !self.elsewhere
    }
}

/// Whether a line of the list has anything to say about its sign.
pub(super) fn says(name: &crate::Name) -> bool {
    !name.means.is_empty() || name.value.is_some() || name.sub.is_some() || name.fig.is_some()
}

/// The lines of the list that have something to say in a line of the note, each once.
pub(super) fn entries_at(study: &Study, line: Line) -> Vec<usize> {
    line.row().map_or_else(Vec::new, |at| entries_of(study, at))
}

/// The lines of the list that have something to say in a row, each once.
pub(super) fn entries_of(study: &Study, at: RowAt) -> Vec<usize> {
    let mut entries = study
        .formulas
        .get(at.formula)
        .and_then(|formula| formula.rows.get(at.row))
        .into_iter()
        .flat_map(|row| &row.marks)
        .filter_map(|mark| mark.entry)
        .filter(|&entry| study.names.get(entry).is_some_and(says))
        .collect::<Vec<_>>();
    entries.sort_unstable();
    entries.dedup();
    entries
}

/// Whether a second file gives anything to look at.
pub(crate) fn has_anything(study: &Study) -> bool {
    !study.steps.is_empty()
        || !study.leans.is_empty()
        || study.formulas.iter().enumerate().any(|(formula, read)| {
            (0..read.rows.len()).any(|row| {
                let at = RowAt { formula, row };
                !entries_of(study, at).is_empty() || words::has_words(study, at)
            })
        })
}

/// The part of a figure that each of these lines of the list speaks of. One that two of them claim
/// is quiet.
pub(crate) fn part_ids(study: &Study, entries: &[usize]) -> HashMap<usize, String> {
    let claimed = entries
        .iter()
        .filter_map(|&entry| Some((entry, study.names.get(entry)?.fig.clone()?)))
        .collect::<Vec<_>>();
    claimed
        .iter()
        .filter(|(_, id)| claimed.iter().filter(|(_, other)| other == id).count() == 1)
        .cloned()
        .collect()
}

/// Where the rows of a note's formulas are on the page.
pub(super) struct Page {
    pub(super) formulas: Vec<FormulaOnPage>,
    pub(super) rows: HashMap<RowAt, RowPlace>,
    pub(super) seen: Bounds<Pixels>,
}

#[derive(Clone, Copy)]
pub(super) struct RowPlace {
    /// In [`Page::formulas`].
    pub(super) formula: usize,
    /// Which of the rows of that picture it is.
    pub(super) index: usize,
    pub(super) bounds: Bounds<Pixels>,
}

impl Page {
    pub(super) fn new(study: &Study, editor: &Entity<Editor>, cx: &App) -> Self {
        let formulas = formulas_on_page(editor, cx);
        let seen = page_in_sight(editor, cx).unwrap_or_default();
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let mut rows = HashMap::new();
        for (at, drawn) in formulas.iter().enumerate() {
            let fences =
                drawn.range.start.to_offset(&snapshot).0..drawn.range.end.to_offset(&snapshot).0;
            let Some((formula, read)) = study.formulas.iter().enumerate().find(|(_, read)| {
                read.display && fences.start <= read.range.start && read.range.end <= fences.end
            }) else {
                continue;
            };
            let written = read
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| !row.range.is_empty())
                .map(|(row, _)| RowAt { formula, row })
                .collect::<Vec<_>>();
            if drawn.rows.is_empty() {
                if let [only] = written.as_slice() {
                    let place = RowPlace {
                        formula: at,
                        index: 0,
                        bounds: drawn.picture,
                    };
                    rows.insert(*only, place);
                }
                continue;
            }
            // Which row of the picture is which is only sure when there are as many.
            if drawn.rows.len() != written.len() {
                continue;
            }
            let em = drawn.picture.size.width / drawn.width_em;
            for (index, (row, place)) in written.iter().zip(drawn.rows.iter()).enumerate() {
                if index >= drawn.rows_shown {
                    break;
                }
                let bounds = Bounds::from_corners(
                    point(
                        drawn.picture.left(),
                        drawn.picture.top() + em * place.top_em,
                    ),
                    point(
                        drawn.picture.right(),
                        drawn.picture.top() + em * place.bottom_em,
                    ),
                );
                rows.insert(
                    *row,
                    RowPlace {
                        formula: at,
                        index,
                        bounds,
                    },
                );
            }
        }
        Self {
            formulas,
            rows,
            seen,
        }
    }

    pub(super) fn is_in_sight(&self, row: RowAt) -> bool {
        self.rows.get(&row).is_some_and(|row| {
            row.bounds.top() >= self.seen.top() - px(0.5)
                && row.bounds.bottom() <= self.seen.bottom() + px(0.5)
        })
    }

    /// The rows wholly in sight that there is something to look at, in the order of the note. A
    /// move is only shown when the row it comes from is in sight too.
    pub(super) fn rows_to_look_at(&self, study: &Study) -> Vec<(RowAt, Stop)> {
        let mut stops = self
            .rows
            .keys()
            .copied()
            .filter(|&at| self.is_in_sight(at))
            .filter_map(|at| {
                let step = study
                    .steps
                    .iter()
                    .position(|step| step.to == at && self.is_in_sight(step.from));
                let stop = Stop {
                    line: Line::Row(at),
                    step,
                    words: words::has_words(study, at),
                    leans: leans::is_leaning(study, at),
                    names: !entries_of(study, at).is_empty(),
                    elsewhere: false,
                };
                (step.is_some() || stop.words || stop.leans || stop.names).then_some((at, stop))
            })
            .collect::<Vec<_>>();
        stops.sort_by_key(|(at, _)| *at);
        stops
    }

    /// The row at `y` or nearest to it that there is something to look at, with how far it is.
    /// Either of those that have only words, or of the others.
    pub(super) fn row_near(
        &self,
        study: &Study,
        y: Pixels,
        reach: Pixels,
        is_words_alone: bool,
    ) -> Option<(Stop, (f32, f32))> {
        let distance = |bounds: Bounds<Pixels>| distance(bounds, y);
        let nearest_formula = self
            .formulas
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| nearer(distance(a.picture), distance(b.picture)))
            .map(|(index, _)| index)?;
        let mut stops = self
            .rows_to_look_at(study)
            .into_iter()
            .filter(|(_, stop)| stop.is_words_alone() == is_words_alone)
            .filter_map(|(at, stop)| {
                let row = self.rows.get(&at)?;
                Some((stop, row.formula, distance(row.bounds)))
            })
            .collect::<Vec<_>>();
        stops.sort_by(|a, b| nearer(a.2, b.2));
        let in_nearest = stops.iter().find(|stop| stop.1 == nearest_formula);
        in_nearest
            .or_else(|| stops.iter().find(|stop| stop.2.0 <= reach.as_f32()))
            .map(|stop| (stop.0, stop.2))
    }

    /// The line at `y` or nearest to it that there is something to look at.
    pub(super) fn stop_near(
        &self,
        study: &Study,
        editor: &Entity<Editor>,
        y: Pixels,
        reach: Pixels,
        cx: &App,
    ) -> Option<Stop> {
        let row = self.row_near(study, y, reach, false);
        let text = leans::text_in_sight(study, editor, self.seen, cx)
            .into_iter()
            .map(|(stop, bounds)| (stop, distance(bounds, y)))
            .filter(|(_, distance)| distance.0 <= reach.as_f32())
            .min_by(|a, b| nearer(a.1, b.1));
        match (row, text) {
            (Some(row), Some(text)) if nearer(text.1, row.1).is_lt() => Some(text.0),
            (Some((stop, _)), _) | (None, Some((stop, _))) => Some(stop),
            (None, None) => Some(self.row_near(study, y, reach, true)?.0),
        }
    }

    /// All that there is to look at in sight, in the order of the note.
    pub(super) fn stops_in_sight(
        &self,
        study: &Study,
        editor: &Entity<Editor>,
        cx: &App,
    ) -> Vec<Stop> {
        let rows = self.rows_to_look_at(study);
        let text = leans::text_in_sight(study, editor, self.seen, cx);
        let mut stops = rows
            .into_iter()
            .map(|(_, stop)| stop)
            .chain(text.into_iter().map(|(stop, _)| stop))
            .collect::<Vec<_>>();
        stops.sort_by_key(|stop| stop.line.start(study));
        stops
    }
}

/// How far a box is from a height, and of two that are as near, how far its middle is.
pub(super) fn distance(bounds: Bounds<Pixels>, y: Pixels) -> (f32, f32) {
    let outside = (bounds.top() - y).max(y - bounds.bottom()).max(px(0.));
    (outside.as_f32(), (bounds.center().y - y).abs().as_f32())
}

pub(super) fn nearer(a: (f32, f32), b: (f32, f32)) -> Ordering {
    a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
}
