//! Draws the thread of an exam with its knots and its flame, and the words beside it.

use std::ops::Range;

use editor::{
    Bias, DisplayPoint, Editor,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint as _},
};
use gpui::{
    AnyElement, App, Bounds, Context, Hsla, PathBuilder, Pixels, Point, StyledText, Window, canvas,
    fill, linear_color_stop, linear_gradient, point, px, relative, size,
};
use multi_buffer::{Anchor, ToPoint as _};
use ui::prelude::*;
use util::ResultExt as _;

use crate::questions::ExamQuestion;

pub(crate) const THREAD: &str = "suzuri-exam-thread";
pub(crate) const WORDS: &str = "suzuri-exam-words";

/// What the thread needs to the left of the text to stand beside it.
pub(crate) const BESIDE_TEXT: Pixels = px(66.);
/// The same for the words as well.
pub(crate) const WORDS_BESIDE_TEXT: Pixels = px(236.);
/// How high it is when it lies at the foot of the page.
const LYING_HEIGHT: Pixels = px(84.);
const NUMBERS_TO_TEXT: Pixels = px(10.);
const FLAME_TO_WORDS: Pixels = px(32.);
const WIDTH_OF_LETTER: f32 = 11.;
/// The words stand beside the flame as a block, and not as a line that leads away from it.
const LONGEST_LINE: usize = 18;
/// The flame has some thread of its own before it comes to the first knot.
const LEAD: f32 = 22.;
/// Two knots with less between them could not be told apart, nor their numbers.
const LEAST_GAP: f32 = 24.;
const KNOT: f32 = 9.;
const KNOT_OF_PART: f32 = 7.;
/// How much of the thread glows below the flame.
const WICK: f32 = 0.22;

/// A see-through theme must not let the page show through.
pub fn background(cx: &App) -> Hsla {
    Hsla {
        a: 1.,
        ..cx.theme().colors().editor_background
    }
}

/// `text` in the colour of a remark, with the keys between `**` in that of the text.
pub fn line_of_keys(text: &str, cx: &App) -> gpui::Div {
    let colors = cx.theme().colors();
    let mut line = String::new();
    let mut keys = Vec::new();
    for (index, piece) in text.split("**").enumerate() {
        let start = line.len();
        line.push_str(piece);
        if index % 2 == 1 {
            keys.push((start..line.len(), colors.text.into()));
        }
    }
    div()
        .text_color(colors.text_muted)
        .child(StyledText::new(line).with_highlights(keys))
}

/// The thread as it is now. Lengths along it go from 0 at the first knot to 1 at its end.
pub(crate) struct Thread {
    knots: Vec<Knot>,
    current: usize,
    /// How much of the time is gone, or `None` when the flame is out.
    burned: Option<f32>,
    /// From 1 to 0 in the last minute.
    flame_height: f32,
}

struct Knot {
    /// The number shows only at the first part of a question.
    number: SharedString,
    part: SharedString,
    weight: f32,
}

impl Knot {
    fn name(&self) -> impl Iterator<Item = gpui::Div> {
        [(&self.number, div()), (&self.part, div().italic())]
            .into_iter()
            .filter(|(name, _)| !name.is_empty())
            .map(|(name, element)| element.child(name.clone()))
    }
}

/// Breaks `words` into as few lines as this many letters allow, of about the same length.
pub(crate) fn even_lines(words: &str, most_letters: usize) -> Vec<String> {
    let lines_of = |letters: usize| {
        let mut lines: Vec<String> = Vec::new();
        for word in words.split_whitespace() {
            match lines.last_mut() {
                Some(line) if line.len() + 1 + word.len() <= letters => {
                    line.push(' ');
                    line.push_str(word);
                }
                _ => lines.push(word.to_string()),
            }
        }
        lines
    };
    let lines = lines_of(most_letters);
    (1..most_letters)
        .map(lines_of)
        .find(|even| even.len() == lines.len())
        .unwrap_or(lines)
}

impl Thread {
    pub(crate) fn new(
        questions: &[ExamQuestion],
        current: usize,
        burned: Option<f32>,
        flame_height: f32,
    ) -> Self {
        let mut above: Option<&ExamQuestion> = None;
        let knots = questions
            .iter()
            .map(|question| {
                let is_next_part = question.part.is_some()
                    && above.is_some_and(|above| above.number == question.number);
                above = Some(question);
                Knot {
                    number: if is_next_part {
                        SharedString::default()
                    } else {
                        question.number.clone().into()
                    },
                    part: question.part.clone().unwrap_or_default().into(),
                    weight: question.weight,
                }
            })
            .collect();
        Self {
            knots,
            current,
            burned,
            flame_height,
        }
    }

    /// Where the knots are on a thread of this length: as far apart as there is work between them.
    fn places(&self, length: f32) -> Vec<f32> {
        let count = self.knots.len().max(1) as f32;
        let total: f32 = self.knots.iter().map(|knot| knot.weight).sum();
        let least = LEAST_GAP.min(length / count);
        let mut gaps: Vec<f32> = self
            .knots
            .iter()
            .map(|knot| (length * knot.weight / total.max(f32::EPSILON)).max(least))
            .collect();
        // What the narrow gaps were given is taken from the others.
        let given: f32 = gaps.iter().sum::<f32>() - length;
        let spare: f32 = gaps.iter().map(|gap| gap - least).sum();
        if spare > 0. {
            for gap in &mut gaps {
                *gap -= (*gap - least) * given / spare;
            }
        }
        gaps.iter()
            .scan(0., |end, gap| {
                let place = *end;
                *end += gap;
                Some(place)
            })
            .collect()
    }

    /// Where the flame is on a thread of this length.
    fn flame(burned: f32, length: f32) -> f32 {
        burned * length - LEAD * (1. - burned / 0.03).max(0.)
    }

    /// Beside the text, over the whole height of the page. `text_left` is where the lines start.
    pub(crate) fn upright(
        self,
        bounds: Bounds<Pixels>,
        text_left: Pixels,
        words: Option<SharedString>,
        cx: &App,
    ) -> AnyElement {
        let top = px((f32::from(bounds.size.height) * 0.1).clamp(44., 64.));
        let length = (bounds.size.height - top - px(48.)).max(px(0.));
        let thread_left = text_left - BESIDE_TEXT;
        let colors = cx.theme().colors();
        let places = self.places(length.into());
        let line_height = px(24.);
        let numbers = self
            .knots
            .iter()
            .zip(&places)
            .enumerate()
            .map(|(index, (knot, place))| {
                h_flex()
                    .absolute()
                    .left(thread_left + px(14.))
                    .w(BESIDE_TEXT - px(14.) - NUMBERS_TO_TEXT)
                    .top(top + px(*place) - line_height / 2.)
                    .line_height(line_height)
                    .gap_1()
                    .text_color(self.color_of_number(index, cx))
                    .children(knot.name())
            })
            .collect::<Vec<_>>();
        let flame = Self::flame(self.burned.unwrap_or(0.), length.into());
        let words = words.map(|words| {
            let line_height = px(29.);
            let room = f32::from(thread_left - FLAME_TO_WORDS) / WIDTH_OF_LETTER;
            let lines = even_lines(&words, (room as usize).min(LONGEST_LINE));
            div()
                .debug_selector(|| WORDS.into())
                .absolute()
                .top((top + px(flame) - line_height).max(px(4.)))
                .right(bounds.size.width - thread_left + FLAME_TO_WORDS)
                .flex()
                .flex_col()
                .items_end()
                .whitespace_nowrap()
                .text_size(px(23.))
                .line_height(line_height)
                .italic()
                .text_color(colors.text)
                .children(lines)
        });
        div()
            .size_full()
            .relative()
            .child(
                self.line(places, length, false, cx)
                    .absolute()
                    .left(thread_left)
                    .top(top)
                    .w(px(1.))
                    .h(length),
            )
            .children(numbers)
            .children(words)
            .into_any_element()
    }

    /// At the foot of the page, burning from left to right.
    pub(crate) fn lying(self, width: Pixels, margin: Pixels, cx: &App) -> AnyElement {
        let left = margin + px(LEAD);
        let length = (width - left - margin).max(px(0.));
        let places = self.places(length.into());
        let above = LYING_HEIGHT - px(38.);
        let numbers = self
            .knots
            .iter()
            .zip(&places)
            .enumerate()
            .map(|(index, (knot, place))| {
                h_flex()
                    .absolute()
                    .left(left + px(*place) - px(20.))
                    .w(px(40.))
                    .top(above + px(9.))
                    .justify_center()
                    .gap_1()
                    .text_size(px(15.))
                    .text_color(self.color_of_number(index, cx))
                    .children(knot.name())
            })
            .collect::<Vec<_>>();
        div()
            .relative()
            .w_full()
            .h(LYING_HEIGHT)
            .bg(background(cx))
            .child(
                self.line(places, length, true, cx)
                    .absolute()
                    .left(left)
                    .top(above)
                    .w(length)
                    .h(px(1.)),
            )
            .children(numbers)
            .into_any_element()
    }

    fn color_of_number(&self, index: usize, cx: &App) -> Hsla {
        let colors = cx.theme().colors();
        if index == self.current {
            colors.text_accent
        } else {
            colors.text_muted
        }
    }

    /// The thread itself, on an element that is as long as it is.
    fn line(&self, places: Vec<f32>, length: Pixels, is_lying: bool, cx: &App) -> gpui::Div {
        let colors = cx.theme().colors();
        let (text, muted, accent) = (colors.text, colors.text_muted, colors.text_accent);
        let (ash, page) = (colors.border, background(cx));
        let burned = self.burned;
        let flame_height = self.flame_height;
        let current = self.current;
        let sizes: Vec<f32> = self
            .knots
            .iter()
            .map(|knot| match knot.number.is_empty() {
                true => KNOT_OF_PART,
                false => KNOT,
            })
            .collect();
        let length = f32::from(length);
        let paint = move |bounds: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
            let at = |along: f32| {
                if is_lying {
                    bounds.origin + point(px(along), px(0.))
                } else {
                    bounds.origin + point(px(0.), px(along))
                }
            };
            let line = |range: Range<f32>, width: f32| {
                let across = px(width / 2.);
                if is_lying {
                    Bounds::from_corners(
                        at(range.start) - point(px(0.), across),
                        at(range.end) + point(px(0.), across),
                    )
                } else {
                    Bounds::from_corners(
                        at(range.start) - point(across, px(0.)),
                        at(range.end) + point(across, px(0.)),
                    )
                }
            };
            let flame = burned.map_or(length, |burned| Self::flame(burned, length));
            window.paint_quad(fill(line(-LEAD..flame.max(-LEAD), 1.), ash));
            if burned.is_some() {
                window.paint_quad(fill(line(flame..length, 2.), muted));
                let wick = (length * WICK).min(length - flame).max(0.);
                let angle = if is_lying { 90. } else { 180. };
                let glow = linear_gradient(
                    angle,
                    linear_color_stop(text, 0.),
                    linear_color_stop(muted, 1.),
                );
                window.paint_quad(fill(line(flame..flame + wick, 2.), glow));
            }
            let mut is_on_knot = false;
            for (index, (place, knot)) in places.iter().zip(&sizes).enumerate() {
                let is_current = index == current;
                // The flame stands on the knot it is at, and wears its colour.
                let is_under_flame = burned.is_some()
                    && if is_lying {
                        (flame - place).abs() < 12.
                    } else {
                        (-4.0..28.).contains(&(flame - place))
                    };
                if is_current && is_under_flame && flame_height > 0.3 {
                    is_on_knot = true;
                    continue;
                }
                let is_passed = flame > place + 12. || burned.is_none();
                let (color, scale) = match (is_current, is_passed) {
                    (true, _) => (accent, 1.4),
                    (false, true) => (ash, 0.8),
                    (false, false) => (text, 1.),
                };
                let knot = px(knot * scale);
                let corner = at(*place) - point(knot / 2., knot / 2.);
                window.paint_quad(
                    fill(Bounds::new(corner, size(knot, knot)), color).corner_radii(knot / 2.),
                );
            }
            if burned.is_some_and(|burned| burned < 1.) {
                paint_flame(
                    at(flame),
                    0.5 + 0.5 * flame_height,
                    text,
                    if is_on_knot { accent } else { page },
                    page,
                    window,
                );
            }
        };
        div()
            .debug_selector(|| THREAD.into())
            .child(canvas(|_, _, _| {}, paint).size_full())
    }
}

/// Draws the flame with its foot at `foot`, in a line of the colour `edge`, and clear of what is
/// behind it.
fn paint_flame(
    foot: Point<Pixels>,
    scale: f32,
    color: Hsla,
    edge: Hsla,
    page: Hsla,
    window: &mut Window,
) {
    // Drawn on a field in which the foot is at 7, 26.
    let at = |x: f32, y: f32| foot + point(px((x - 7.) * scale), px((y - 26.) * scale));
    let outline = |path: &mut PathBuilder| {
        path.move_to(at(8., 0.3));
        path.cubic_bezier_to(at(12.7, 15.7), at(7.6, 4.9), at(12.7, 8.8));
        path.cubic_bezier_to(at(7., 23.3), at(12.7, 20.3), at(10.3, 23.3));
        path.cubic_bezier_to(at(1.3, 16.1), at(3.7, 23.3), at(1.3, 20.4));
        path.cubic_bezier_to(at(8., 0.3), at(1.3, 10.4), at(6.8, 7.7));
        path.close();
    };
    let mut paths = Vec::new();
    for (width, color) in [(6., page), (2.6, edge)] {
        let mut path = PathBuilder::stroke(px(width * scale));
        outline(&mut path);
        paths.push((path, color));
    }
    let mut inside = PathBuilder::fill();
    outline(&mut inside);
    paths.push((inside, page));
    let mut flame = PathBuilder::fill();
    outline(&mut flame);
    flame.move_to(at(7.1, 12.2));
    flame.cubic_bezier_to(at(4.1, 18.9), at(6.7, 14.9), at(4.1, 16.2));
    flame.cubic_bezier_to(at(7., 22.1), at(4.1, 20.9), at(5.3, 22.1));
    flame.cubic_bezier_to(at(9.9, 18.8), at(8.7, 22.1), at(9.9, 20.9));
    flame.cubic_bezier_to(at(7.1, 12.2), at(9.9, 16.), at(7.7, 14.8));
    flame.close();
    paths.push((flame, color));
    for (path, color) in paths {
        if let Some(path) = path.build().log_err() {
            window.paint_path(path, color);
        }
    }
}

/// The time in words when they stand at the foot of the page.
pub(crate) fn words_at_foot(words: SharedString, margin: Pixels, cx: &App) -> gpui::Div {
    div()
        .debug_selector(|| WORDS.into())
        .w_full()
        .px(margin)
        .pt_2()
        .bg(background(cx))
        .text_size(px(21.))
        .line_height(relative(1.3))
        .italic()
        .text_color(cx.theme().colors().text)
        .child(words)
}

/// How far above `y` the row or the block that `y` cuts begins.
pub(crate) fn room_above(
    editor: &mut Editor,
    y: Pixels,
    map: &DisplaySnapshot,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<Pixels> {
    let shown = DisplayRow(editor.scroll_position(cx).y as u32);
    let shown = map.display_point_to_anchor(DisplayPoint::new(shown, 0), Bias::Left);
    let row = shown.to_display_point(map).row();
    let at_row = editor.window_y_of_text(shown, map, window, cx)?.start;
    let line_height = editor
        .style(cx)
        .text
        .line_height_in_pixels(window.rem_size());
    let origin = map.visual_y_for_row(f64::from(row.0)) + f64::from(map.row_space(row).above);
    let top_of =
        |row: u32| at_row + line_height * (map.visual_y_for_row(f64::from(row)) - origin) as f32;
    let cut = (row.0..=map.max_point().row().0)
        .take_while(|&row| top_of(row) <= y)
        .last()?;
    let start = map
        .blocks_in_range(DisplayRow(cut)..DisplayRow(cut + 1))
        .next()
        .map_or(cut, |(start, _)| start.0.min(cut));
    // The gap under a row has nothing to cut.
    let below = line_height * map.row_space(DisplayRow(cut)).below;
    if start == cut && y >= top_of(cut + 1) - below {
        return None;
    }
    let room = y - top_of(start);
    (room > px(1.)).then_some(room)
}

/// Where what ends at `end` is over, from the top of the window. A formula or a table takes several
/// rows, and the place of its last character is only the first of them.
pub fn window_y_below(
    editor: &mut Editor,
    end: Anchor,
    map: &DisplaySnapshot,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<Pixels> {
    let last = editor.window_y_of_text(end, map, window, cx)?;
    let snapshot = map.buffer_snapshot();
    let row = end.to_display_point(map).row();
    let next = (end.to_point(snapshot).row + 1..=snapshot.max_point().row)
        .map(|line| snapshot.anchor_before(text::Point::new(line, 0)))
        .find(|line| line.to_display_point(map).row() > row);
    if let Some(next) = next {
        let next = editor.window_y_of_text(next, map, window, cx)?;
        return Some(next.start.max(last.end));
    }
    let line_height = editor
        .style(cx)
        .text
        .line_height_in_pixels(window.rem_size());
    let rows = map.visual_y_for_row(f64::from(map.max_point().row().0) + 1.)
        - map.visual_y_for_row(f64::from(row.0) + 1.);
    Some(last.end + line_height * rows.max(0.) as f32)
}
