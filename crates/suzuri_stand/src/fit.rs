//! How large everything on the stand is, measured on the things themselves.
//! All steps of an exercise have the same letters, the largest at which the
//! widest and the highest of them fit.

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
    pub steps: Vec<StepFit>,
}

pub(crate) struct StepFit {
    pub ask: FormulaText,
    pub title_size: Pixels,
    pub text_size: Pixels,
    /// The size of the formulas of the result.
    pub letters: Pixels,
    pub result_width: Pixels,
    /// How many pieces of what is said, and which of the result, are drawn. The others do not
    /// fit in letters that can be read, and a "…" stands where they are left out.
    pub say_shown: usize,
    pub worked_shown: Vec<usize>,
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
        let pen = Pen::new(column, &self.pictures, note, unit, window, cx);
        let mut fit = Fit {
            made_for,
            is_wide,
            unit,
            left,
            ledge: room.height * if is_wide { 0.835 } else { 0.62 },
            side: unit * 788.,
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
        let ask_size = ask_size.max(pen.smallest);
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
                let result = pen.result(
                    step,
                    worked,
                    &(0..worked.len()).collect::<Vec<_>>(),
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
        let letters = (0..self.texts.len())
            .filter(|step| widest_em(*step, cx) > 0.)
            .map(|step| sides[step].width / widest_em(step, cx))
            .fold(largest_letters, Pixels::min)
            .max(smallest);

        // The sizes of a step at a scale: of its title, of its text and of its formulas.
        let sizes = |scale: f32| {
            [title_size, text_size, letters].map(|size| (size * scale).max(pen.smallest))
        };
        let height_at = |step: usize,
                         scale: f32,
                         (say, shown): (usize, &[usize]),
                         window: &mut Window,
                         cx: &mut App| {
            let texts = &self.texts[step];
            let [title_size, text_size, letters] = sizes(scale);
            let head = pen.head(texts, title_size, text_size, say, window, cx);
            let result = pen.result(
                step,
                &texts.worked,
                shown,
                letters,
                text_size,
                sides[step].width,
                window,
                cx,
            );
            let head = measure(head, Some(head_width), window, cx).height;
            let result = measure(result, Some(sides[step].width), window, cx);
            (head, result)
        };
        let all = |step: usize| {
            let worked = (0..self.texts[step].worked.len()).collect::<Vec<_>>();
            (self.texts[step].say.len(), worked)
        };
        let fits = |step: usize,
                    scale: f32,
                    shown: (usize, &[usize]),
                    window: &mut Window,
                    cx: &mut App| {
            let (head, result) = height_at(step, scale, shown, window, cx);
            fit.head_top() + head + unit * 14. + result.height <= ledge_top
        };
        let all_fits = |step: usize, scale: f32, window: &mut Window, cx: &mut App| {
            let (say, worked) = all(step);
            fits(step, scale, (say, &worked), window, cx)
        };
        // A step that is far too long does not make all the others small.
        let shared = largest(|scale| {
            scale <= 0.68 || (0..self.texts.len()).all(|step| all_fits(step, scale, window, cx))
        });
        let ask_width = if is_wide {
            fit.side - left - unit * 30.
        } else {
            full - unit * 110.
        };
        let steps = sides
            .iter()
            .enumerate()
            .map(|(step, side)| {
                let scale = shared * largest(|scale| all_fits(step, shared * scale, window, cx));
                // What still does not fit is left out. The last formula of the result is the
                // answer: first goes what follows it, then what is between it and the first
                // formula, then what is said, and then the first formula.
                let worked = &self.texts[step].worked;
                let is_formula = |piece: &Drawn| matches!(piece, Drawn::Formula(_));
                let first = worked.iter().position(is_formula).unwrap_or(0);
                let answer = worked.iter().rposition(is_formula).unwrap_or(0);
                let after = (answer + 1..worked.len()).rev();
                let between = (0..answer).rev().filter(|index| *index != first);
                let mut leaves = after.chain(between);
                let mut first = (first != answer).then_some(first);
                let (mut say_shown, mut worked_shown) = all(step);
                while !fits(step, scale, (say_shown, &worked_shown), window, cx) {
                    if let Some(index) = leaves.next() {
                        worked_shown.retain(|shown| *shown != index);
                    } else if say_shown > 1 {
                        say_shown -= 1;
                    } else if let Some(index) = first.take() {
                        worked_shown.retain(|shown| *shown != index);
                    } else {
                        break;
                    }
                }
                let (_, result) = height_at(step, scale, (say_shown, &worked_shown), window, cx);
                let [title_size, text_size, letters] = sizes(scale);
                let is_wide_result = side.width > head_width
                    && (letters * widest_em(step, cx) > head_width
                        || worked_shown
                            .iter()
                            .any(|index| !is_formula(&worked[*index])));
                let result_top = ledge_top - result.height - unit * 16.;
                StepFit {
                    ask: pen.one_line(&self.texts[step].ask, ask_size, ask_width, window, cx),
                    title_size,
                    text_size,
                    letters,
                    result_width: side.width,
                    say_shown,
                    worked_shown,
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
                next = point(left, row_end + gap);
                row_begins = places.len();
            }
            places.push((next, width));
            heights.push(height);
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
