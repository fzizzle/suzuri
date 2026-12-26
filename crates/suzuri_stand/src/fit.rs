//! How large everything on the stand is, measured on the things themselves.
//! All steps of an exercise have the same letters, the largest at which they
//! fit, but never under [`LEAST`]. A step that is too long even then is turned
//! a leaf at a time.

use std::ops::Range;

use editor::Editor;
use gpui::{
    AnyElement, App, AvailableSpace, Entity, Font, IntoElement, ParentElement as _, Pixels, Point,
    SharedString, Size, Styled as _, Window, div, point, px, size,
};
use markdown_live_preview::{
    FormulaSizes, FormulaText, TextColumn, cached_display_formula, formula_sizes,
    reading::measures::formula_scale,
};

use crate::{
    draw::{Drawn, Pen},
    stand::Stand,
};

/// From here down everything stands in one column.
const WIDE: Pixels = px(900.);
const SCALES: [f32; 9] = [1., 0.92, 0.84, 0.76, 0.68, 0.6, 0.52, 0.44, 0.36];
/// No step is made smaller than this share of its full size to fit, and no
/// letters are under this share of the letters of the page.
pub(crate) const LEAST: f32 = 0.85;

pub(crate) struct Fit {
    made_for: MadeFor,
    pub is_wide: bool,
    /// A point of the drawing the stand was made after: the stand is as large as
    /// its window allows.
    pub unit: Pixels,
    /// Where text begins, and as far from the right edge the ledge ends.
    pub left: Pixels,
    pub ledge: Pixels,
    /// Where the side begins that holds what a step needs.
    pub side: Pixels,
    pub ask_size: Pixels,
    pub ask_width: Pixels,
    pub steps: Vec<StepFit>,
}

/// What one turn of a step shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Leaf {
    /// Which pieces of what is said, and of the result.
    pub say: Range<usize>,
    pub worked: Range<usize>,
    /// Of a piece that is higher than a leaf: how far it is moved up, and how much of it shows.
    pub window: Option<(Pixels, Pixels)>,
    /// Something follows.
    pub has_more: bool,
}

pub(crate) struct StepFit {
    /// Under the question, however many lines that takes.
    pub head_top: Pixels,
    pub title_size: Pixels,
    pub text_size: Pixels,
    /// The size of the formulas of the result.
    pub letters: Pixels,
    pub result_width: Pixels,
    /// The turns before the result is asked for, and those of the result. Neither is empty.
    pub say_leaves: Vec<Leaf>,
    pub result_leaves: Vec<Leaf>,
    pub clue_size: Pixels,
    pub need_size: Pixels,
    /// Where each thing it needs stands, and how wide it is.
    pub needs: Vec<(Point<Pixels>, Pixels)>,
    /// How far down the side is free while the result shows.
    pub side_end: Pixels,
}

#[derive(PartialEq)]
struct MadeFor {
    room: Size<Pixels>,
    font: Font,
    formulas: FormulaSizes,
    pictures: usize,
}

impl Fit {
    pub fn head_top(&self) -> Pixels {
        self.unit * if self.is_wide { 75. } else { 56. }
    }

    pub fn head_width(&self, room: Size<Pixels>) -> Pixels {
        if self.is_wide {
            self.unit * 670.
        } else {
            room.width - self.left * 2.
        }
    }

    pub fn above_ledge(&self) -> Pixels {
        self.unit * if self.is_wide { 18. } else { 14. }
    }

    pub fn ask_top(&self) -> Pixels {
        self.unit * if self.is_wide { 42. } else { 26. }
    }

    pub fn clue_top(&self) -> Pixels {
        self.ledge + self.unit * if self.is_wide { 22. } else { 12. }
    }

    pub fn needs_top(&self) -> Pixels {
        self.unit * 104.
    }

    fn foot(&self) -> Pixels {
        self.unit * 16.
    }
}

pub(crate) fn measure(
    element: AnyElement,
    width: Option<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Size<Pixels> {
    let mut element = match width {
        Some(width) => div().w(width).child(element).into_any_element(),
        None => element,
    };
    let width = width.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite);
    element.layout_as_root(size(width, AvailableSpace::MaxContent), window, cx)
}

/// The largest scale that fits, or the smallest there is.
pub(crate) fn largest(mut fits: impl FnMut(f32) -> bool) -> f32 {
    let last = SCALES[SCALES.len() - 1];
    SCALES
        .into_iter()
        .find(|scale| fits(*scale))
        .unwrap_or(last)
}

impl Stand {
    /// All text and all formulas on lines of their own.
    pub fn formulas(&self) -> (Vec<&FormulaText>, Vec<SharedString>) {
        let mut texts = Vec::new();
        let mut display = Vec::new();
        for step in &self.texts {
            step.formulas(&mut texts, &mut display);
        }
        for piece in &self.question {
            piece.formulas(&mut texts, &mut display);
        }
        (texts, display)
    }

    /// Measures again only what may have another size now.
    pub fn refit(
        &mut self,
        room: Size<Pixels>,
        column: TextColumn,
        note: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (texts, display) = self.formulas();
        let made_for = MadeFor {
            room,
            font: column.font(cx),
            formulas: formula_sizes(&texts, &display, cx),
            pictures: self.pictures.len(),
        };
        if self.fit.as_ref().is_none_or(|fit| fit.made_for != made_for) {
            self.fit = Some(self.measured(made_for, column, note, window, cx));
        }
    }

    fn measured(
        &self,
        made_for: MadeFor,
        column: TextColumn,
        note: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> Fit {
        let room = made_for.room;
        let is_wide = room.width >= WIDE;
        let share = |width: f32, height: f32| {
            (room.width.as_f32() / width).min(room.height.as_f32() / height)
        };
        let unit = px(if is_wide {
            share(1252., 614.).clamp(0.7, 1.7)
        } else {
            share(640., 614.).clamp(0.62, 1.4)
        });
        let left = if is_wide { unit * 92. } else { px(32.) };
        let mut pen = Pen::new(column, &self.pictures, note, unit, window, cx);
        pen.is_wide = is_wide;
        let mut fit = Fit {
            made_for,
            is_wide,
            unit,
            left,
            ledge: room.height * if is_wide { 0.835 } else { 0.62 },
            side: unit * 788.,
            ask_size: px(0.),
            ask_width: px(0.),
            steps: Vec::new(),
        };
        let full = room.width - left * 2.;
        let head_width = fit.head_width(room);
        let [title_size, text_size, clue_size, need_size, ask_size] = if is_wide {
            [50., 27., 24., 26., 21.]
        } else {
            [34., 21., 18.5, 22., 18.]
        }
        .map(|size| unit * size);
        fit.ask_size = ask_size.max(pen.smallest);
        fit.ask_width = if is_wide {
            fit.side - left - unit * 30.
        } else {
            full - unit * 110.
        };
        let (smallest, largest_letters) = if is_wide {
            (unit * 26., unit * 40.)
        } else {
            (unit * 22., unit * 31.)
        };

        // The ledge gives way to a long clue, but not by much.
        let below = |step: usize, scale: f32, window: &mut Window, cx: &mut App| {
            let texts = &self.texts[step];
            let clue = texts.clue.as_ref().map(|clue| {
                let size = (clue_size * scale).max(pen.smallest);
                pen.clue(clue, size, full, window, cx)
            });
            let mut height = clue.map_or(px(0.), |clue| {
                measure(clue, Some(full), window, cx).height + unit * 14.
            });
            if !is_wide {
                let size = (need_size * scale).max(pen.smallest);
                height += self.flow(step, size, &pen, room, window, cx).1;
            }
            height
        };
        let highest = (0..self.texts.len())
            .map(|step| below(step, 1., window, cx))
            .fold(px(0.), Pixels::max);
        let gaps = fit.clue_top() - fit.ledge + fit.foot();
        let floor = room.height * if is_wide { 0.68 } else { 0.5 };
        fit.ledge = fit.ledge.min(room.height - highest - gaps).max(floor);

        struct Side {
            clue: f32,
            need_size: Pixels,
            needs: Vec<(Point<Pixels>, Pixels)>,
            needs_end: Pixels,
            width: Pixels,
        }
        let ledge_top = fit.ledge - fit.above_ledge();
        let sides = (0..self.texts.len())
            .map(|step| {
                let clue = largest(|scale| {
                    below(step, scale, window, cx) <= room.height - fit.ledge - gaps
                });
                let needs_scale = if is_wide {
                    largest(|scale| {
                        let size = (need_size * scale).max(pen.smallest);
                        let height = self.flow(step, size, &pen, room, window, cx).1;
                        fit.needs_top() + height <= fit.ledge - unit * 16.
                    })
                } else {
                    clue
                };
                let need_size = (need_size * needs_scale).max(pen.smallest);
                let (mut needs, height) = self.flow(step, need_size, &pen, room, window, cx);
                let top = if is_wide {
                    fit.needs_top()
                } else {
                    room.height - fit.foot() - height
                };
                for (place, _) in &mut needs {
                    place.y += top;
                }
                // Under what stands at the side the result has the whole ledge,
                // if it is low enough.
                let worked = &self.texts[step].worked;
                let all = Leaf {
                    worked: 0..worked.len(),
                    ..Leaf::default()
                };
                let result = pen.result(
                    step,
                    worked,
                    &all,
                    largest_letters,
                    text_size,
                    full,
                    window,
                    cx,
                );
                let result = measure(result, Some(full), window, cx).height;
                let has_room =
                    !is_wide || needs.is_empty() || top + height + unit * 16. <= ledge_top - result;
                Side {
                    clue,
                    need_size,
                    needs,
                    needs_end: top + height,
                    width: if has_room { full } else { head_width },
                }
            })
            .collect::<Vec<_>>();

        let scale = formula_scale(&column.font(cx), cx);
        let widest_em = |step: usize, cx: &App| {
            self.texts[step]
                .worked
                .iter()
                .filter_map(|piece| match piece {
                    Drawn::Formula(latex) => cached_display_formula(latex, cx),
                    _ => None,
                })
                .map(|formula| formula.width_em * scale)
                .fold(0., f32::max)
        };
        // A formula that is wider still is made smaller by itself.
        let least_letters = (largest_letters * LEAST).max(smallest);
        let letters = (0..self.texts.len())
            .filter(|step| widest_em(*step, cx) > 0.)
            .map(|step| sides[step].width / widest_em(step, cx))
            .fold(largest_letters, Pixels::min)
            .max(least_letters);

        // The sizes of a step at a scale: of its title, of its text and of its formulas.
        let sizes = |scale: f32| {
            [
                (title_size * scale).max(pen.smallest),
                (text_size * scale).max(pen.smallest),
                (letters * scale).max(least_letters).max(pen.smallest),
            ]
        };
        // A question that takes more than its line pushes the step down.
        let head_tops = self
            .texts
            .iter()
            .map(|texts| {
                let ask = pen.text(&texts.ask, fit.ask_size, &pen.font, pen.quiet, window, cx);
                let height =
                    measure(ask.into_any_element(), Some(fit.ask_width), window, cx).height;
                (fit.ask_top() + height + unit * 3.).max(fit.head_top())
            })
            .collect::<Vec<_>>();
        let head_height =
            |step: usize, scale: f32, leaf: &Leaf, window: &mut Window, cx: &mut App| {
                let [title_size, text_size, _] = sizes(scale);
                let head = pen.head(&self.texts[step], title_size, text_size, leaf, window, cx);
                measure(head, Some(head_width), window, cx).height
            };
        let result_height =
            |step: usize, scale: f32, leaf: &Leaf, window: &mut Window, cx: &mut App| {
                let [_, text_size, letters] = sizes(scale);
                let width = sides[step].width;
                let worked = &self.texts[step].worked;
                let result = pen.result(step, worked, leaf, letters, text_size, width, window, cx);
                measure(result, Some(width), window, cx).height
            };
        let area = |step: usize| ledge_top - head_tops[step];
        let between = unit * 14.;
        let all_fits = |step: usize, scale: f32, window: &mut Window, cx: &mut App| {
            let all = Leaf {
                say: 0..self.texts[step].say.len(),
                worked: 0..self.texts[step].worked.len(),
                ..Leaf::default()
            };
            let head = head_height(step, scale, &all, window, cx);
            let result = result_height(step, scale, &all, window, cx);
            head + between + result <= area(step)
        };
        // A step that is too long at any size does not make the others small: it is turned.
        let fitting = (0..self.texts.len())
            .filter(|step| all_fits(*step, LEAST, window, cx))
            .collect::<Vec<_>>();
        let scale = SCALES
            .into_iter()
            .filter(|scale| *scale > LEAST)
            .find(|scale| {
                fitting
                    .iter()
                    .all(|step| all_fits(*step, *scale, window, cx))
            })
            .unwrap_or(LEAST);
        let steps = sides
            .iter()
            .enumerate()
            .map(|(step, side)| {
                let texts = &self.texts[step];
                let [title_size, text_size, letters] = sizes(scale);
                let line = text_size * 1.42;
                let said = texts.say.len();
                let mut say_leaves = turned(0..said, area(step), line, &[], |shown, has_more| {
                    let leaf = Leaf {
                        say: shown,
                        has_more,
                        ..Leaf::default()
                    };
                    head_height(step, scale, &leaf, window, cx)
                })
                .into_iter()
                .map(|(say, piece_window)| Leaf {
                    say,
                    window: piece_window,
                    has_more: true,
                    ..Leaf::default()
                })
                .collect::<Vec<_>>();
                if say_leaves.is_empty() {
                    say_leaves.push(Leaf::default());
                }
                if let Some(last) = say_leaves.last_mut() {
                    last.has_more = false;
                }

                let worked = texts.worked.len();
                let last_said = say_leaves.last().cloned().unwrap_or_default();
                let mut result_leaves = Vec::new();
                // As much of the result as there is room for stays with what was said last.
                let mut with_said = 0;
                if last_said.window.is_none() {
                    let head = head_height(step, scale, &last_said, window, cx);
                    while with_said < worked {
                        let leaf = Leaf {
                            worked: 0..with_said + 1,
                            has_more: with_said + 1 < worked,
                            ..Leaf::default()
                        };
                        let result = result_height(step, scale, &leaf, window, cx);
                        if head + between + result > area(step) {
                            break;
                        }
                        with_said += 1;
                    }
                    with_said = kept_together(0..with_said, worked, &texts.leads_on);
                }
                if with_said > 0 || worked == 0 {
                    result_leaves.push(Leaf {
                        worked: 0..with_said,
                        ..last_said
                    });
                }
                let title = head_height(step, scale, &Leaf::default(), window, cx) + between;
                let leads_on = &texts.leads_on;
                let rest = turned(
                    with_said..worked,
                    area(step),
                    line,
                    leads_on,
                    |shown, has_more| {
                        let leaf = Leaf {
                            worked: shown,
                            has_more,
                            ..Leaf::default()
                        };
                        title + result_height(step, scale, &leaf, window, cx)
                    },
                );
                result_leaves.extend(rest.into_iter().map(|(worked, piece_window)| Leaf {
                    worked,
                    window: piece_window,
                    ..Leaf::default()
                }));
                let count = result_leaves.len();
                for (index, leaf) in result_leaves.iter_mut().enumerate() {
                    leaf.has_more = index + 1 < count;
                }

                let highest = result_leaves
                    .iter()
                    .map(|leaf| result_height(step, scale, leaf, window, cx))
                    .fold(px(0.), Pixels::max);
                let is_formula = |piece: &Drawn| matches!(piece, Drawn::Formula(_));
                let is_wide_result = side.width > head_width
                    && (letters * widest_em(step, cx) > head_width
                        || texts.worked.iter().any(|piece| !is_formula(piece)));
                let result_top = ledge_top - highest - unit * 16.;
                StepFit {
                    head_top: head_tops[step],
                    title_size,
                    text_size,
                    letters,
                    result_width: side.width,
                    say_leaves,
                    result_leaves,
                    clue_size: (clue_size * side.clue).max(pen.smallest),
                    need_size: side.need_size,
                    side_end: if is_wide_result {
                        result_top.max(side.needs_end)
                    } else {
                        fit.ledge - unit * 16.
                    },
                    needs: side.needs.clone(),
                }
            })
            .collect();
        fit.steps = steps;
        fit
    }

    /// Where the things a step needs stand to each other, and how high they are
    /// together: below each other at the side, or in rows at the foot.
    fn flow(
        &self,
        step: usize,
        font_size: Pixels,
        pen: &Pen,
        room: Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> (Vec<(Point<Pixels>, Pixels)>, Pixels) {
        let is_wide = room.width >= WIDE;
        let (left, widest) = if is_wide {
            (pen.unit * 788., room.width - pen.unit * 848.)
        } else {
            (px(32.), room.width - px(64.))
        };
        let gap = pen.unit * if is_wide { 26. } else { 14. };
        let mut places = Vec::<(Point<Pixels>, Pixels)>::new();
        let mut heights = Vec::new();
        let mut row_begins = 0;
        let mut next = point(left, px(0.));
        let mut row_end = px(0.);
        let mut gap_above = gap;
        for need in &self.texts[step].needs {
            let natural = measure(
                pen.need(need, font_size, None, 1., 1., window, cx),
                None,
                window,
                cx,
            );
            // As wide as what it is a caption for, if that is not very narrow.
            let width = natural.width.min(widest).ceil();
            let element = pen.need(need, font_size, Some(width), 1., 1., window, cx);
            let height = measure(element, Some(width), window, cx).height;
            let is_new_row = is_wide || next.x + width > left + widest;
            if is_new_row && !places.is_empty() {
                next = point(left, row_end + gap_above);
                row_begins = places.len();
            }
            places.push((next, width));
            heights.push(height);
            // Under one caption they are close together.
            gap_above = if is_wide && need.shares_caption {
                gap * 0.4
            } else {
                gap
            };
            row_end = row_end.max(next.y + height);
            next.x += width + pen.unit * 36.;
            // All of a row stand on one line.
            for (place, height) in places.iter_mut().zip(&heights).skip(row_begins) {
                place.0.y = row_end - *height;
            }
        }
        (places, row_end)
    }
}

/// The pieces in `pieces` on as many leaves as they need, each leaf as high as `room` at
/// most: which of them it shows, and of a piece that is higher than a leaf, how far it is
/// moved up and how much shows. `height` is that of a leaf that shows some of them, with a
/// mark under them if more follows.
fn turned(
    pieces: Range<usize>,
    room: Pixels,
    line: Pixels,
    leads_on: &[bool],
    mut height: impl FnMut(Range<usize>, bool) -> Pixels,
) -> Vec<(Range<usize>, Option<(Pixels, Pixels)>)> {
    let mut leaves = Vec::new();
    let mut begins = pieces.start;
    while begins < pieces.end {
        let mut ends = begins;
        while ends < pieces.end && height(begins..ends + 1, ends + 1 < pieces.end) <= room {
            ends += 1;
        }
        if ends > begins {
            ends = kept_together(begins..ends, pieces.end, leads_on).max(begins + 1);
            leaves.push((begins..ends, None));
            begins = ends;
            continue;
        }
        // Higher than a leaf, it is turned a few lines at a time, the last line of one
        // being the first of the next.
        let around = height(begins..begins, false);
        let all = height(begins..begins + 1, false) - around;
        let lines = ((room - around - line) / line).floor().max(2.);
        let shows = line * lines;
        let mut moved = px(0.);
        loop {
            leaves.push((begins..begins + 1, Some((moved, shows.min(all - moved)))));
            if moved + shows >= all {
                break;
            }
            moved += shows - line;
        }
        begins += 1;
    }
    leaves
}

/// Where a leaf with the pieces `shown`, of `count`, had better end: a sentence that leads
/// on goes to the next leaf, with what it leads to.
fn kept_together(shown: Range<usize>, count: usize, leads_on: &[bool]) -> usize {
    let mut ends = shown.end;
    while ends < count && ends > shown.start && leads_on.get(ends - 1) == Some(&true) {
        ends -= 1;
    }
    ends
}
