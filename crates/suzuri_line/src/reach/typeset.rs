//! A formula in parts: broken before its "=" where a column is too narrow for it, and with the
//! parts that have a name apart from each other.

use std::{ops::Range, sync::Arc};

use markdown_live_preview::FormulaOnPage;
use math_render::{Area, MathStyle, MathTheme, Pieces, cut};
use suzuri_study::{Mark, Study, places_in};

/// A part of a formula that the second file of its note has a name for.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    /// May hold `$…$`.
    pub means: String,
}

#[derive(Clone)]
pub struct Typeset {
    /// How wide that picture is.
    pub page_width: f32,
    pub whole: Row,
    /// Without an "=" of its own a formula stays in one piece.
    pub broken: Option<[Row; 2]>,
}

/// All lengths are in em.
#[derive(Clone)]
pub struct Row {
    /// Where it is in the picture that the page has of the whole formula.
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    /// The signs of each part, and those of none, as SVG of the size of the row.
    pub drawings: Vec<(Arc<[u8]>, Option<usize>)>,
    pub spans: Vec<Span>,
}

/// How far a part goes in its row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub part: usize,
    pub left: f32,
    pub right: f32,
    /// Whether it stands before the "=".
    pub is_before: bool,
}

/// What the second file says about one formula.
pub struct Marked {
    source: String,
    /// In the source, in the order of the formula, none inside another.
    marks: Vec<(Range<usize>, Part)>,
    equals: Option<Range<usize>>,
}

pub fn is_partly_covered(drawn: &FormulaOnPage) -> bool {
    drawn.rows_shown < drawn.rows.len()
}

impl Marked {
    /// The formula in `$$` that stands in a block of the note. `drawn` is what the page shows for
    /// it: a derivation that is set like a page of a book may have it cut into rows, and then the
    /// signs are looked for there.
    pub fn of(study: &Study, block: &Range<usize>, drawn: Option<&FormulaOnPage>) -> Option<Self> {
        let formula = study.formulas.iter().find(|formula| {
            formula.display && block.start <= formula.range.start && formula.range.end <= block.end
        })?;
        let part = |mark: &Mark| {
            let name = study.names.get(mark.entry?)?;
            // The signs of the list have names too. Those are for a look at the formula itself.
            let is_part = name.written.starts_with('@') && !name.means.is_empty();
            (is_part && mark.inside.is_none()).then(|| {
                let part = Part {
                    name: mark.name.clone(),
                    means: name.means.clone(),
                };
                (mark.range.clone(), part)
            })
        };
        let parts = formula.rows.iter().flat_map(|row| &row.marks);
        let parts = parts.filter_map(part);
        if let Some(drawn) = drawn.filter(|drawn| drawn.redrawn.is_some()) {
            let places = places_in(formula, drawn)?;
            let mut marks = parts
                .flat_map(|(range, part)| {
                    let places = places(&range).into_iter();
                    places.map(move |place| (place, part.clone()))
                })
                .collect::<Vec<_>>();
            marks.sort_by_key(|(place, _)| place.start);
            return Some(Self {
                source: drawn.source.to_string(),
                marks,
                // Its rows stay as they are on the page.
                equals: None,
            });
        }
        // Its other rows are under the sheet.
        if let Some(drawn) = drawn.filter(|drawn| is_partly_covered(drawn)) {
            return Some(Self {
                source: drawn.source.to_string(),
                marks: Vec::new(),
                equals: None,
            });
        }
        let equals = match formula.rows.as_slice() {
            [row] => row.equals.as_ref().map(|equals| formula.in_source(equals)),
            _ => None,
        };
        Some(Self {
            source: formula.source.clone(),
            marks: parts
                .map(|(range, part)| (formula.in_source(&range), part))
                .collect(),
            equals,
        })
    }

    pub fn parts(&self) -> Vec<Part> {
        let mut parts: Vec<Part> = Vec::new();
        for (_, part) in &self.marks {
            if !parts.contains(part) {
                parts.push(part.clone());
            }
        }
        parts
    }

    /// None if it cannot be drawn. Of `parts`, those that it has are told by their name.
    pub fn typeset(&self, parts: &[Part]) -> Option<Typeset> {
        let marks = self.marks.iter().filter_map(|(range, part)| {
            let part = parts.iter().position(|other| other.name == part.name)?;
            Some((range.clone(), part))
        });
        let marks = marks.collect::<Vec<_>>();
        typeset(&self.source, &marks, self.equals.as_ref())
    }
}

fn typeset(
    source: &str,
    marks: &[(Range<usize>, usize)],
    equals: Option<&Range<usize>>,
) -> Option<Typeset> {
    // Colours may change the layout of a formula, which then has none.
    let ways = [(marks, equals), (&[], equals), (&[], None)];
    ways.into_iter().find_map(|(marks, equals)| {
        let ranges = marks
            .iter()
            .map(|(range, _)| range)
            .chain(equals)
            .cloned()
            .collect::<Vec<_>>();
        let theme = MathTheme::default();
        let cut = cut(source, MathStyle::Display, &theme, &ranges)?;
        let of_equals = equals.map(|_| marks.len());
        let middle = |area: Area| (area.left_em + area.right_em) / 2.;
        let equals = cut
            .signs
            .iter()
            .find(|sign| of_equals.is_some() && sign.mark == of_equals)
            .map(|sign| middle(sign.area));
        let is_before = |sign: usize| {
            let at = middle(cut.signs[sign].area);
            equals.is_some_and(|equals| at < equals - 0.01)
        };
        let all = (0..cut.signs.len()).collect::<Vec<_>>();
        let (before, after) = all
            .iter()
            .copied()
            .partition::<Vec<_>, _>(|sign| is_before(*sign));
        let row = |signs: &[usize]| row(&cut, signs, marks, &is_before);
        Some(Typeset {
            page_width: cut.width_em,
            whole: row(&all)?,
            broken: equals.and_then(|_| Some([row(&before)?, row(&after)?])),
        })
    })
}

fn row(
    cut: &Pieces,
    signs: &[usize],
    marks: &[(Range<usize>, usize)],
    is_before: &impl Fn(usize) -> bool,
) -> Option<Row> {
    let around = |signs: &[usize]| {
        let areas = signs.iter().map(|sign| cut.signs[*sign].area);
        areas.reduce(Area::union)
    };
    let frame = around(signs)?;
    let part_of = |sign: usize| {
        let mark = cut.signs[sign].mark?;
        marks.get(mark).map(|(_, part)| *part)
    };
    let mut drawings = Vec::new();
    let mut spans = Vec::new();
    let most = marks.iter().map(|(_, part)| *part).max();
    for part in std::iter::once(None).chain((0..=most.unwrap_or(0)).map(Some)) {
        let own = signs
            .iter()
            .copied()
            .filter(|sign| part_of(*sign) == part)
            .collect::<Vec<_>>();
        if own.is_empty() {
            continue;
        }
        drawings.push((Arc::from(cut.svg(&own, frame).into_bytes()), part));
        let Some(part) = part else {
            continue;
        };
        for is_first in [true, false] {
            let side = own
                .iter()
                .copied()
                .filter(|sign| is_before(*sign) == is_first)
                .collect::<Vec<_>>();
            spans.extend(around(&side).map(|area| Span {
                part,
                left: area.left_em - frame.left_em,
                right: area.right_em - frame.left_em,
                is_before: is_first,
            }));
        }
    }
    spans.sort_by(|one, other| one.left.total_cmp(&other.left));
    Some(Row {
        left: frame.left_em,
        top: frame.top_em,
        width: frame.right_em - frame.left_em,
        height: frame.bottom_em - frame.top_em,
        drawings,
        spans,
    })
}

#[cfg(test)]
mod tests {
    use super::super::invented::{BOOK, BOOK_STUDY, NOTE, NOTE_STUDY};
    use super::*;

    fn formula(note: &str, file: &str, starts: &str) -> Marked {
        let study = suzuri_study::read(note, file);
        let start = note.find(starts).expect("the note has this formula");
        Marked::of(&study, &(start - 2..note.len()), None).expect("the formula is read")
    }

    #[test]
    fn test_a_formula_is_broken_before_its_equals_sign() {
        let book = formula(BOOK, BOOK_STUDY, r"\rho c");
        let parts = book.parts();
        let names = parts.iter().map(|part| part.name.as_str());
        assert_eq!(names.collect::<Vec<_>>(), ["kept", "spread", "made"]);

        let typeset = book.typeset(&parts).expect("it can be drawn");
        let sides = |row: &Row| {
            let spans = row.spans.iter();
            spans
                .map(|span| (span.part, span.is_before))
                .collect::<Vec<_>>()
        };
        assert_eq!(sides(&typeset.whole), [(0, true), (1, false), (2, false)]);
        let [first, second] = typeset.broken.expect("it has two sides");
        assert_eq!(sides(&first), [(0, true)]);
        assert_eq!(sides(&second), [(1, false), (2, false)]);
        assert!(first.width + second.width < typeset.whole.width + 0.6);
        assert!(first.width < typeset.whole.width * 0.6);

        // The note has the same parts, and says nothing of their names itself.
        let own = formula(NOTE, "{}", r"\rho c");
        assert!(own.parts().is_empty());
        let own = own.typeset(&parts).expect("it can be drawn");
        assert!(own.whole.spans.is_empty());
        assert!(own.broken.is_some());

        // With names of its own it is told apart in the parts of the book.
        let own = formula(NOTE, NOTE_STUDY, r"\rho c");
        let own = own.typeset(&parts).expect("it can be drawn");
        assert_eq!(sides(&own.whole), [(0, true), (1, false), (2, false)]);
    }
}
