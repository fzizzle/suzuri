//! A sign in the colour of what is meant, wherever it stands in the formulas on
//! the page. The formula is cut into its signs, and those are drawn again from
//! the same dots as the page's own picture.

use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    ops::Range,
    sync::Arc,
};

use gpui::{
    App, Bounds, Hsla, Pixels, Point, SharedString, TransformationMatrix, Window, fill, point, px,
    size,
};
use markdown_live_preview::{FormulaOnPage, LitFormula, LitPart};
use math_render::{Area, MathStyle, MathTheme, Pieces};
use multi_buffer::Anchor;
use suzuri_study::Formula;
use util::ResultExt as _;

use crate::read::Sign;

/// How far from a sign a click on it may be, if no other is about as near. It is in pixels of the
/// layout, like the two after it.
pub(crate) const NEAR: f32 = 6.;
/// How much further away every other sign has to be.
const CLEARLY: f32 = 1.;
/// This near a click is on the sign, whatever is beside it.
const ON_IT: f32 = 2.;

/// A sign as it is lit on the page.
#[derive(Clone, Debug)]
pub(crate) struct Meant {
    pub key: String,
    /// Where it stands in the note with the same meaning.
    pub places: HashSet<usize>,
}

impl Meant {
    pub fn is(&self, sign: &Sign) -> bool {
        sign.key == self.key && self.places.contains(&sign.range.start)
    }
}

/// A formula cut at its signs.
pub(crate) struct Cut {
    pieces: Pieces,
    /// Where each of the signs is in the text that was cut. Some are parts of others.
    marks: Vec<Range<usize>>,
    signs: Vec<Sign>,
}

/// Where the signs of a formula in the text are in the source the page drew it from.
pub(crate) fn marks(formula: &Formula, drawn: &str, signs: &[Sign]) -> Option<Vec<Range<usize>>> {
    signs
        .iter()
        .map(|sign| in_drawn(formula, drawn, &sign.range))
        .collect()
}

/// The same for a formula on lines of its own, which the page may have cut into rows. A sign that
/// is there in several places is given with each of them.
pub(crate) fn marks_on_page(
    formula: &Formula,
    drawn: &FormulaOnPage,
    signs: &[Sign],
) -> Option<(Vec<Range<usize>>, Vec<Sign>)> {
    let places = suzuri_study::places_in(formula, drawn)?;
    let mut marks = Vec::new();
    let mut marked = Vec::new();
    for sign in signs {
        let places = places(&sign.range);
        if places.is_empty() {
            return None;
        }
        for place in places {
            marks.push(place);
            marked.push(sign.clone());
        }
    }
    Some((marks, marked))
}

/// Cuts a formula, which was drawn from `drawn`, at its signs. `None` when they
/// cannot be told apart in its picture.
pub(crate) fn cut(
    drawn: &str,
    style: MathStyle,
    marks: &[Range<usize>],
    signs: Vec<Sign>,
) -> Option<Cut> {
    let theme = MathTheme {
        text_color: gpui::black(),
        font_size: 64.,
    };
    let pieces = math_render::cut(drawn, style, &theme, marks)?;
    Some(Cut {
        pieces,
        marks: marks.to_vec(),
        signs,
    })
}

/// Where a place of the note is in the text the page drew, which can have other
/// blanks than the note.
fn in_drawn(formula: &Formula, drawn: &str, place: &Range<usize>) -> Option<Range<usize>> {
    let solid = |text: &str| {
        text.char_indices()
            .filter(|(_, character)| !character.is_whitespace())
            .collect::<Vec<_>>()
    };
    let (read, shown) = (solid(&formula.source), solid(drawn));
    if !read.iter().map(|c| c.1).eq(shown.iter().map(|c| c.1)) {
        return None;
    }
    let place = formula.in_source(place);
    let first = read.partition_point(|(at, _)| *at < place.start);
    let last = read
        .partition_point(|(at, _)| *at < place.end)
        .checked_sub(1)?;
    let &(start, _) = shown.get(first)?;
    let &(end, character) = shown.get(last)?;
    (start <= end).then(|| start..end + character.len_utf8())
}

/// Where the first dot of a formula's picture is, and how many there are to an em.
#[derive(Clone, Copy)]
struct Placed {
    origin: Point<f32>,
    per_em: f32,
}

impl Placed {
    /// As the window places the picture it makes of an SVG.
    fn new(pieces: &Pieces, picture: Bounds<Pixels>, scale: f32) -> Self {
        let snap = |at: Pixels| {
            let at = at.as_f32() * scale;
            if at >= 0. {
                (at - 0.5).ceil()
            } else {
                (at + 0.5).floor()
            }
        };
        let (left, right) = (snap(picture.left()), snap(picture.right()));
        let middle = (snap(picture.top()) + snap(picture.bottom())) / 2.;
        let width = (right - left).max(1.);
        let tile = (2. * width * (pieces.height_em + pieces.depth_em) / pieces.width_em)
            .floor()
            .max(1.);
        let top = middle - tile / 4.;
        Self {
            origin: point(
                left,
                if top >= 0. {
                    (top - 0.5).ceil()
                } else {
                    (top + 0.5).floor()
                },
            ),
            per_em: width / pieces.width_em,
        }
    }

    fn on_screen(&self, area: Area) -> Bounds<f32> {
        let at = |x: f32, y: f32| {
            point(
                self.origin.x + x * self.per_em,
                self.origin.y + y * self.per_em,
            )
        };
        Bounds::from_corners(
            at(area.left_em, area.top_em),
            at(area.right_em, area.bottom_em),
        )
    }
}

/// A picture of some signs of a formula, where they are on the page.
struct Picture {
    name: SharedString,
    data: Arc<[u8]>,
    place: Bounds<f32>,
}

/// A formula drawn again with some of its signs lit.
pub(crate) struct Lit {
    paper: Hsla,
    cover: Bounds<f32>,
    pictures: Vec<(Picture, Hsla)>,
}

impl Cut {
    /// The picture of a formula in the text, which is in the middle of its line and
    /// as wide as `line`.
    pub fn fit(&self, line: Bounds<Pixels>) -> Bounds<Pixels> {
        let pieces = &self.pieces;
        let height =
            line.size.width * ((pieces.height_em + pieces.depth_em) / pieces.width_em.max(0.01));
        // One on lines of its own is given as it is.
        if line.size.height >= height {
            return line;
        }
        Bounds::new(
            point(line.left(), line.center().y - height / 2.),
            size(line.size.width, height),
        )
    }

    /// The sign that is drawn at a place in the window, for a formula drawn in
    /// `picture`, or else the one that is clearly the nearest to it.
    pub fn sign_at(
        &self,
        position: Point<Pixels>,
        picture: Bounds<Pixels>,
        scale: f32,
    ) -> Option<&Sign> {
        let placed = Placed::new(&self.pieces, picture, scale);
        let position = position.map(|at| at.as_f32() * scale);
        let around = ON_IT * scale;
        let signs = || {
            let pieces = self.pieces.signs.iter();
            pieces.map(|piece| (placed.on_screen(piece.area), piece.mark))
        };
        let on_it = signs()
            .filter_map(|(bounds, mark)| Some((bounds, mark?)))
            .filter(|(bounds, _)| bounds.dilate(around).contains(&position))
            .min_by(|(a, _), (b, _)| {
                let away = |bounds: &Bounds<f32>| {
                    let to = bounds.center() - position;
                    to.x * to.x + to.y * to.y
                };
                away(a).total_cmp(&away(b))
            });
        if let Some((_, mark)) = on_it {
            return self.signs.get(mark);
        }
        // On a sign such as a bracket, which nothing is asked about. Around its ink there is a
        // little air.
        let is_on_ink = |bounds: Bounds<f32>| bounds.dilate(-scale).contains(&position);
        if signs().any(|(bounds, mark)| mark.is_none() && is_on_ink(bounds)) {
            return None;
        }
        let from_edge = |bounds: &Bounds<f32>| {
            let x = (bounds.left() - position.x).max(position.x - bounds.right());
            let y = (bounds.top() - position.y).max(position.y - bounds.bottom());
            x.max(0.).hypot(y.max(0.)) / scale
        };
        let away = signs().filter_map(|(bounds, mark)| Some((from_edge(&bounds), mark?)));
        let away = away.collect::<Vec<_>>();
        let (nearest, mark) = *away.iter().min_by(|(a, _), (b, _)| a.total_cmp(b))?;
        let mut others = away.iter().filter(|(_, other)| *other != mark);
        let is_clear = others.all(|(other, _)| *other >= nearest + CLEARLY);
        (nearest <= NEAR && is_clear)
            .then(|| self.signs.get(mark))
            .flatten()
    }

    /// A formula in the text with one sign lit, or `None` without that sign.
    pub fn light_in_text(&self, meant: &Meant, start: Anchor) -> Option<LitFormula> {
        let is_lit = self.lit_pieces(|sign| meant.is(sign));
        let (lit, rest): (Vec<_>, Vec<_>) = (0..is_lit.len()).partition(|piece| is_lit[*piece]);
        if lit.is_empty() {
            return None;
        }
        let whole = Area {
            left_em: 0.,
            top_em: 0.,
            right_em: self.pieces.width_em,
            bottom_em: self.pieces.height_em + self.pieces.depth_em,
        };
        let svg = |pieces: &[usize]| self.pieces.svg(pieces, whole);
        let part = (!rest.is_empty()).then(|| LitPart::new(svg(&rest), svg(&lit)));
        Some(LitFormula { start, part })
    }

    /// The formula with one sign in the colour `lit`, or `None` without that sign.
    pub fn light(
        &self,
        meant: &Meant,
        picture: Bounds<Pixels>,
        scale: f32,
        paper: Hsla,
        ink: Hsla,
        lit: Hsla,
    ) -> Option<Lit> {
        let placed = Placed::new(&self.pieces, picture, scale);
        let is_lit = self.lit_pieces(|sign| meant.is(sign));
        let (meant, rest): (Vec<_>, Vec<_>) = (0..is_lit.len()).partition(|piece| is_lit[*piece]);
        if meant.is_empty() {
            return None;
        }
        let all = self
            .pieces
            .signs
            .iter()
            .map(|sign| placed.on_screen(sign.area))
            .reduce(|all, one| all.union(&one))?;
        let pictures = [(rest, ink), (meant, lit)]
            .into_iter()
            .filter_map(|(pieces, color)| Some((self.picture(&pieces, placed)?, color)))
            .collect();
        Some(Lit {
            paper,
            cover: Bounds::from_corners(
                all.origin.map(f32::floor),
                all.bottom_right().map(f32::ceil),
            ),
            pictures,
        })
    }

    /// Which pieces the signs that are wanted are made of.
    pub fn lit_pieces(&self, is_wanted: impl Fn(&Sign) -> bool) -> Vec<bool> {
        let wanted = (self.marks.iter().zip(&self.signs))
            .filter(|(_, sign)| is_wanted(sign))
            .map(|(mark, _)| mark)
            .collect::<Vec<_>>();
        // A piece is told by the smallest sign it is in, and that can be a part of the wanted one.
        let is_meant = |mark: Option<usize>| {
            mark.and_then(|mark| self.marks.get(mark))
                .is_some_and(|mark| {
                    wanted
                        .iter()
                        .any(|wanted| wanted.start <= mark.start && mark.end <= wanted.end)
                })
        };
        let pieces = self.pieces.signs.iter();
        pieces.map(|piece| is_meant(piece.mark)).collect()
    }

    fn picture(&self, pieces: &[usize], placed: Placed) -> Option<Picture> {
        let around = pieces
            .iter()
            .map(|&piece| placed.on_screen(self.pieces.signs[piece].area))
            .reduce(|all, one| all.union(&one))?;
        let left = (around.left() - placed.origin.x).floor() - 1.;
        let top = (around.top() - placed.origin.y).floor() - 1.;
        let width = (around.right() - placed.origin.x).ceil() + 1. - left;
        let height = (around.bottom() - placed.origin.y).ceil() + 1. - top;
        let frame = Area {
            left_em: left / placed.per_em,
            top_em: top / placed.per_em,
            right_em: (left + width) / placed.per_em,
            // The window cuts the height of its picture off to whole dots.
            bottom_em: (top + height + 0.01) / placed.per_em,
        };
        let svg = self.pieces.svg(pieces, frame);
        let mut hasher = DefaultHasher::new();
        svg.hash(&mut hasher);
        Some(Picture {
            name: format!("asked-piece-{:016x}.svg", hasher.finish()).into(),
            data: svg.into_bytes().into(),
            place: Bounds::new(
                point(placed.origin.x + left, placed.origin.y + top),
                size(width, height),
            ),
        })
    }
}

impl Lit {
    pub fn names(&self) -> impl Iterator<Item = SharedString> {
        self.pictures
            .iter()
            .map(|(picture, _)| picture.name.clone())
    }

    pub fn paint(&self, window: &mut Window, cx: &App) {
        let scale = window.scale_factor();
        let logical = |bounds: Bounds<f32>| bounds.map(|at| px(at / scale));
        window.paint_quad(fill(logical(self.cover), self.paper));
        for (picture, color) in &self.pictures {
            window
                .paint_svg(
                    logical(picture.place),
                    picture.name.clone(),
                    Some(&picture.data),
                    TransformationMatrix::unit(),
                    *color,
                    cx,
                )
                .log_err();
        }
    }
}
