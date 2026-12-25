//! A line as it is drawn, and where in the drawing each typed letter is.

use std::ops::Range;

use gpui::{Bounds, SharedString, point, size};
use math_render::{DrawnSign, MathStyle, MathTheme, render_to_svg, sign_places};

use crate::read::{Part, Reading, SEEN_SLOT, SLOT, closed, read, relation};

/// The height of the middle of a fraction over the line it stands on.
const MIDDLE_EM: f32 = 0.25;
/// How far a slanted letter leans over its right side, where the caret stands.
const LEAN_EM: f32 = 0.06;

pub(crate) struct Typeset {
    /// A name for the picture that no other picture has.
    pub path: SharedString,
    pub svg: String,
    pub width_em: f32,
    /// From the top of the picture to the line it stands on.
    pub height_em: f32,
    pub depth_em: f32,
    /// The middle of the sign that the line is lined up by.
    pub relation_em: Option<f32>,
    line: String,
    signs: Vec<DrawnSign>,
    parts: Vec<Part>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Caret {
    pub x_em: f32,
    /// From the top of the picture to the line of the letter beside it.
    pub baseline_em: f32,
    /// The size of that letter, 1 for one that is no index.
    pub scale: f32,
}

impl Typeset {
    /// `None` for a line that stays as it was typed.
    pub(crate) fn new(line: &str) -> Option<Self> {
        let reading = read(line)?;
        if let Some(typeset) = Self::of(line, &reading) {
            return Some(typeset);
        }
        if !reading.parts.is_empty() {
            return None;
        }
        let latex = closed(&reading.latex)?;
        let parts = Vec::new();
        Self::of(line, &Reading { latex, parts })
    }

    fn of(line: &str, Reading { latex, parts }: &Reading) -> Option<Self> {
        let picture = render_to_svg(latex, MathStyle::Display, &MathTheme::default()).ok()?;
        let signs = sign_places(&latex.replace(SLOT, SEEN_SLOT), MathStyle::Display)?;
        let relation_em = relation(latex).and_then(|range| middle_of(&signs, &range));
        let mut parts = parts.clone();
        if parts.is_empty() {
            parts.extend(signs.iter().map(|sign| Part {
                typed: sign.source.clone(),
                latex: sign.source.clone(),
                is_slot: false,
            }));
            parts.sort_by_key(|part| part.typed.start);
        }
        // The line draws all of the picture, a number behind the formula too.
        let width_em = picture.picture_width_em();
        Some(Self {
            path: format!("suzuri-line:{latex}").into(),
            svg: picture.svg,
            width_em,
            height_em: picture.height_em,
            depth_em: picture.depth_em,
            relation_em,
            line: line.to_string(),
            signs,
            parts,
        })
    }

    /// Where the caret stands for a place in the typed line.
    pub(crate) fn caret(&self, at: usize) -> Caret {
        let left_of = |part: &Part| self.beside(part, 0.);
        let right_of = |part: &Part| {
            self.beside(part, 1.).map(|caret| Caret {
                x_em: caret.x_em + LEAN_EM * caret.scale,
                ..caret
            })
        };
        let slot = |part: &&Part| part.is_slot && part.typed.start == at;
        let around = |part: &Part| part.typed.start < at && at <= part.typed.end;
        let caret = if let Some(slot) = self.parts.iter().find(slot) {
            left_of(slot)
        } else if let Some(index) = self.parts.iter().rposition(around) {
            let part = &self.parts[index];
            let inside = self.parts[index + 1..]
                .iter()
                .take_while(|inner| inner.typed.end <= part.typed.end)
                .collect::<Vec<_>>();
            if at == part.typed.end {
                right_of(part)
            } else if inside.is_empty() {
                self.beside(
                    part,
                    (at - part.typed.start) as f32 / part.typed.len() as f32,
                )
            } else if let Some(next) = inside.iter().find(|inner| inner.typed.start == at) {
                left_of(next)
            } else {
                let last = inside.iter().filter(|inner| inner.typed.end <= at);
                last.max_by_key(|inner| inner.typed.end)
                    .map_or_else(|| left_of(part), |last| right_of(last))
            }
        } else {
            let before = self.parts.iter().filter(|part| part.typed.end < at);
            let last_end = before.clone().map(|part| part.typed.end).max();
            match before.clone().find(|part| Some(part.typed.end) == last_end) {
                Some(last) => right_of(last).map(|caret| Caret {
                    x_em: caret.x_em + 0.15,
                    ..caret
                }),
                None => self.parts.first().and_then(left_of),
            }
        };
        caret.unwrap_or(Caret {
            x_em: self.width_em,
            baseline_em: self.height_em,
            scale: 1.,
        })
    }

    /// The place in the typed line for a point of the picture.
    pub(crate) fn place_at(&self, x_em: f32, y_em: f32) -> usize {
        let line = &self.line;
        let places = line.char_indices().map(|(index, _)| index);
        let distance = |at: usize| {
            let caret = self.caret(at);
            let middle = caret.baseline_em - MIDDLE_EM * caret.scale;
            (caret.x_em - x_em).hypot(middle - y_em)
        };
        places
            .chain([line.len()])
            .map(|at| (at, distance(at)))
            .min_by(|(_, one), (_, other)| one.total_cmp(other))
            .map_or(line.len(), |(at, _)| at)
    }

    /// What is drawn for a stretch of the typed line, in em from the top left of the picture.
    pub(crate) fn bounds_of(&self, typed: Range<usize>) -> Option<Bounds<f32>> {
        let is_whole =
            |part: &&Part| typed.start <= part.typed.start && part.typed.end <= typed.end;
        self.parts
            .iter()
            .filter(is_whole)
            .filter_map(|part| self.drawn(part))
            .reduce(|bounds, other| bounds.union(&other))
    }

    fn signs_of<'a>(&'a self, part: &'a Part) -> impl Iterator<Item = &'a DrawnSign> {
        self.signs.iter().filter(|sign| {
            part.latex.start <= sign.source.start && sign.source.end <= part.latex.end
        })
    }

    fn drawn(&self, part: &Part) -> Option<Bounds<f32>> {
        self.signs_of(part)
            .map(|sign| {
                Bounds::new(
                    point(sign.left_em, sign.top_em),
                    size(sign.right_em - sign.left_em, sign.bottom_em - sign.top_em),
                )
            })
            .reduce(|bounds, other| bounds.union(&other))
    }

    /// `share` is how far along the part it is, from its left to its right.
    fn beside(&self, part: &Part, share: f32) -> Option<Caret> {
        let bounds = self.drawn(part)?;
        // A fraction is the height of its bar, and anything else that of its first letter.
        let is_bar =
            |sign: &&DrawnSign| sign.letter.is_none() && sign.bottom_em - sign.top_em < 0.1;
        let is_fraction = part.latex.len() > 5;
        let bar = self.signs_of(part).find(is_bar).filter(|_| is_fraction);
        let sign = bar.or_else(|| {
            let mut signs = self.signs_of(part);
            signs.find(|sign| sign.letter.is_some())
        });
        let sign = sign.or_else(|| self.signs_of(part).next())?;
        let scale = match sign.letter {
            Some(letter) => letter.scale,
            None => self
                .signs_of(part)
                .filter_map(|sign| sign.letter)
                .map(|letter| if letter.scale < 0.65 { 0.7 } else { 1. })
                .fold(0.7, f32::max),
        };
        let baseline_em = match sign.letter {
            Some(letter) if sign.bottom_em - sign.top_em < 1.1 * scale => letter.baseline_em,
            // A tall sign hangs around the middle of the line.
            _ => (sign.top_em + sign.bottom_em) / 2. + MIDDLE_EM * scale,
        };
        Some(Caret {
            x_em: bounds.left() + bounds.size.width * share,
            baseline_em,
            scale,
        })
    }
}

/// The sign that a worked formula, or one row of it, is lined up by.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Relation {
    /// Its middle, from the left of the picture.
    pub at_em: f32,
    pub width_em: f32,
    pub is_equals: bool,
}

impl Relation {
    pub(crate) fn of(latex: &str, row: Option<usize>) -> Option<Self> {
        let picture = render_to_svg(latex, MathStyle::Display, &MathTheme::default()).ok()?;
        let row = match row {
            Some(row) => {
                let starts = math_render::row_starts(latex);
                *starts.get(row)?..starts.get(row + 1).copied().unwrap_or(latex.len())
            }
            None => 0..latex.len(),
        };
        let found = relation(&latex[row.clone()])?;
        let found = row.start + found.start..row.start + found.end;
        let signs = sign_places(latex, MathStyle::Display)?;
        Some(Self {
            at_em: middle_of(&signs, &found)?,
            width_em: picture.width_em,
            is_equals: &latex[found] == "=",
        })
    }
}

fn middle_of(signs: &[DrawnSign], source: &Range<usize>) -> Option<f32> {
    let is_it =
        |sign: &&DrawnSign| source.start <= sign.source.start && sign.source.end <= source.end;
    let sign = signs.iter().find(is_it)?;
    Some((sign.left_em + sign.right_em) / 2.)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Going through a line from left to right, the caret goes the way the line is read.
    #[test]
    fn the_caret_is_beside_the_letter_that_was_typed() {
        let line = "k3 = E S / L + a";
        let typeset = Typeset::new(line).expect("it is drawn");
        let caret = |typed: &str| typeset.caret(typed.len());
        assert!(caret("k3").scale < 1. && caret("k3").baseline_em > typeset.height_em);
        assert!(caret("k3 ").x_em > caret("k").x_em);
        assert!(caret("k3 = E S").baseline_em < typeset.height_em);
        assert!(caret("k3 = E S / L").baseline_em > typeset.height_em);
        assert!(caret("k3 = E S / L").x_em < caret("k3 = E S").x_em);
        assert_eq!(caret("k3 = E S / L + ").scale, 1.);
        assert!((caret(line).baseline_em - typeset.height_em).abs() < 0.01);
        assert!(caret(line).x_em <= typeset.width_em + LEAN_EM);
        for at in 0..line.len() {
            let caret = typeset.caret(at);
            let middle = caret.baseline_em - MIDDLE_EM * caret.scale;
            let found = typeset.place_at(caret.x_em, middle);
            assert_eq!(typeset.caret(found), caret, "at {at}");
        }
    }

    #[test]
    fn the_caret_stands_where_something_is_to_come() {
        for line in ["x^", "a / ", "sqrt", "a/"] {
            let typeset = Typeset::new(line).expect("it is drawn");
            let caret = typeset.caret(line.trim_end().len().max(line.len() - 1));
            assert!(caret.x_em <= typeset.width_em, "{line}: {caret:?}");
            assert!(
                (caret.baseline_em - typeset.height_em).abs() > 0.05 || line == "sqrt",
                "{line}: {caret:?}"
            );
        }
    }

    #[test]
    fn a_number_is_drawn_with_the_line() {
        let width = |line: &str| Typeset::new(line).expect("it is drawn").width_em;
        let numbered = width(r"a = \frac{b}{c} \tag{7}");
        assert!(numbered > width(r"a = \frac{b}{c}") + 2., "{numbered}");
    }
}
