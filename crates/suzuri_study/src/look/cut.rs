//! Cuts formulas and maps their parts onto the page. Interaction stays in look.rs.

use super::*;

pub(super) struct Cutting {
    pub(super) source: SharedString,
    /// `None` while it is being cut.
    pub(super) cut: Option<Option<Arc<Cut>>>,
    pub(super) _task: Task<()>,
}

/// Tells where a range of the note is in the LaTeX that the page drew the formula from, which may
/// have other spaces: at one place, or at several when the page has cut it in its middle. `None`
/// when that is not the text the file was read from. Whoever looks for a sign on the page asks this,
/// and does not look in the text of the note.
pub fn places_in<'a>(
    formula: &'a Formula,
    drawn: &'a FormulaOnPage,
) -> Option<impl Fn(&Range<usize>) -> Vec<Range<usize>> + use<'a>> {
    let redrawn = drawn.redrawn.as_deref();
    let text = redrawn.map_or(&drawn.source, |_| &drawn.written);
    let place = place_in(formula, text)?;
    Some(move |range: &Range<usize>| match (place(range), redrawn) {
        (Some(range), Some(redrawn)) => redrawn.places_of(&range),
        (range, _) => range.into_iter().collect(),
    })
}

/// The same for the text of the note, spaces aside.
pub(super) fn place_in<'a>(
    formula: &'a Formula,
    text: &str,
) -> Option<impl Fn(&Range<usize>) -> Option<Range<usize>> + use<'a>> {
    let solid = |text: &str| {
        text.char_indices()
            .filter(|(_, character)| !character.is_whitespace())
            .collect::<Vec<_>>()
    };
    let (read, shown) = (solid(&formula.source), solid(text));
    if !read.iter().map(|c| c.1).eq(shown.iter().map(|c| c.1)) {
        return None;
    }
    Some(move |range: &Range<usize>| {
        let range = formula.in_source(range);
        let first = read.partition_point(|(at, _)| *at < range.start);
        let end = read.partition_point(|(at, _)| *at < range.end);
        let last = end.checked_sub(1).filter(|last| *last >= first)?;
        let &(start, _) = shown.get(first)?;
        let &(end, character) = shown.get(last)?;
        Some(start..end + character.len_utf8())
    })
}

/// What a formula is cut at: the names of the second file, the relation of each row, and the words
/// that are `cited` in it. `None` when what the page drew is not the text the file was read from.
pub(super) fn marks_of(
    formula: &Formula,
    cited: &[Range<usize>],
    drawn: &FormulaOnPage,
) -> Option<Vec<Mark>> {
    let places = places_in(formula, drawn)?;
    let mut marks: Vec<Mark> = Vec::new();
    for row in &formula.rows {
        for mark in &row.marks {
            // A sign that the list's tokens found is not written in the file's copy of the row,
            // and does not move.
            let tie = if mark.found {
                Tie::Sign
            } else {
                Tie::Name(mark.name.clone())
            };
            for range in places(&mark.range) {
                // Two steps can name exactly the same piece differently.
                // Keep both names so it can arrive by one and leave by the other.
                match marks.iter_mut().find(|other| {
                    other.range == range
                        && !matches!((&other.tie, &tie),
                        (Tie::Name(a), Tie::Name(b)) if a != b)
                }) {
                    Some(other) => {
                        other.entry = other.entry.or(mark.entry);
                        if matches!(tie, Tie::Name(_)) {
                            other.tie = tie.clone();
                        }
                    }
                    None => marks.push(Mark {
                        tie: tie.clone(),
                        range,
                        entry: mark.entry,
                    }),
                }
            }
        }
        let equals = row.equals.iter().flat_map(&places);
        marks.extend(equals.map(|range| Mark {
            tie: Tie::Equals,
            range,
            entry: None,
        }));
    }
    for range in cited.iter().flat_map(&places) {
        if !marks.iter().any(|other| other.range == range) {
            marks.push(Mark {
                tie: Tie::Cited,
                range,
                entry: None,
            });
        }
    }
    Some(marks)
}

/// `is_one_row`: the rows it is drawn in are one row of the note.
pub(crate) fn cut(source: &str, is_one_row: bool, mut marks: Vec<Mark>) -> Option<Cut> {
    let theme = MathTheme {
        text_color: gpui::black(),
        font_size: 64.,
    };
    let at = |marks: &[Mark]| {
        let ranges = marks
            .iter()
            .map(|mark| mark.range.clone())
            .collect::<Vec<_>>();
        math_render::cut(source, MathStyle::Display, &theme, &ranges)
    };
    // What cannot be told apart is given up bit by bit: first the words that point somewhere, then
    // the relation, then the signs that only have names, then everything.
    let mut pieces = at(&marks);
    for keep in [
        (|mark: &Mark| mark.tie != Tie::Cited) as fn(&Mark) -> bool,
        |mark| mark.tie != Tie::Equals,
        |mark| mark.tie != Tie::Sign,
        |_| false,
    ] {
        if pieces.is_some() {
            break;
        }
        marks.retain(keep);
        pieces = at(&marks);
    }
    let mut pieces = pieces?;
    let lines = if is_one_row {
        std::mem::take(&mut pieces.rows)
    } else {
        Vec::new()
    };
    Some(Cut {
        pieces,
        marks,
        lines,
    })
}

/// The reason with its formulas told apart from its words.
pub(super) fn parts(why: &str) -> Vec<TextPart> {
    why.split('$')
        .enumerate()
        .filter(|(_, part)| !part.is_empty())
        .map(|(index, part)| {
            let part = SharedString::from(part.to_string());
            if index % 2 == 0 {
                TextPart::Text(part)
            } else {
                TextPart::Formula(part)
            }
        })
        .collect()
}

/// The formula as it was cut, `Some(None)` when it cannot be, and `None` until that is known.
pub(super) fn cut_of(
    cuts: &HashMap<usize, Cutting>,
    formula: usize,
    source: &SharedString,
) -> Option<Option<Arc<Cut>>> {
    let cutting = cuts
        .get(&formula)
        .filter(|cutting| cutting.source == *source)?;
    cutting.cut.clone()
}

impl NoteStudy {
    /// A formula is cut when it is first looked at, and kept while the note stays as it is.
    pub(super) fn start_cut(
        &mut self,
        formula: usize,
        drawn: &FormulaOnPage,
        cx: &mut Context<Self>,
    ) {
        let source = drawn.source.clone();
        if self
            .cuts
            .get(&formula)
            .is_some_and(|cutting| cutting.source == source)
        {
            return;
        }
        let marks = self.study.as_ref().and_then(|study| {
            let cited = leans::cited_in(study, formula);
            marks_of(study.formulas.get(formula)?, &cited, drawn)
        });
        let Some(marks) = marks else {
            return;
        };
        let is_one_row = drawn.rows.is_empty();
        let cutting = cx.background_spawn({
            let source = source.clone();
            async move { cut(&source, is_one_row, marks).map(Arc::new) }
        });
        let task = cx.spawn(async move |note, cx| {
            let cut = cutting.await;
            note.update(cx, |note, cx| {
                if let Some(cutting) = note.cuts.get_mut(&formula) {
                    cutting.cut = Some(cut);
                    note.redraw(cx);
                }
            })
            .ok();
        });
        self.cuts.insert(
            formula,
            Cutting {
                source,
                cut: None,
                _task: task,
            },
        );
    }
}
