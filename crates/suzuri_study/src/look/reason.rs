//! The reason of a step. Its words stand in the note, so they light up there, out of the dimmed
//! page. Only when they are out of sight are they said once more: in the margin beside the row, or
//! else under it, or above the row above.

use gpui::InteractiveElement as _;
use markdown_live_preview::{TextOnPage, formula_in_text};
use multi_buffer::{MultiBufferOffset, MultiBufferPoint, MultiBufferRow, ToPoint as _};

use super::{
    leans::{Lit, is_within, on_screen, rows_of_text},
    *,
};
use crate::{
    moves::logical,
    names::{Passage, letters_of},
    paint::Even,
};

/// Less motion: when the reason fades in.
const STILL: Range<f32> = 300.0..450.;
/// The same where no row comes down before it.
pub(super) const AT_ONCE: Range<f32> = 60.0..280.;
/// How many lines of the note are looked at for what a reason under or over a row would cover.
const LINES: u32 = 8;

/// The words of a reason where they stand in the note.
pub(super) struct InPlace {
    letters: Vec<TextOnPage>,
    /// Where the formulas between them are, each with its LaTeX.
    formulas: Vec<(TextOnPage, SharedString)>,
}

impl InPlace {
    /// `None` unless all of them can be read.
    pub(super) fn new(
        said: &Range<usize>,
        editor: &Entity<Editor>,
        seen: Bounds<Pixels>,
        cx: &App,
    ) -> Option<Self> {
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        // The sign that ends it is as bright as the sentence, though it is not always told.
        let end = snapshot
            .chars_at(MultiBufferOffset(said.end.min(snapshot.len().0)))
            .next()
            .filter(|next| matches!(next, '.' | ':' | '!' | '?'))
            .map_or(said.end, |next| said.end + next.len_utf8());
        let said = &(said.start..end);
        let text = snapshot
            .text_for_range(leans::anchors(&snapshot, said))
            .collect::<String>();
        let mut words = Self {
            letters: Vec::new(),
            formulas: Vec::new(),
        };
        for (piece, is_formula) in pieces(&text) {
            let rows = |piece: Range<usize>| {
                rows_of_text(
                    editor,
                    &(said.start + piece.start..said.start + piece.end),
                    cx,
                )
            };
            let is_read = |rows: &[TextOnPage]| {
                !rows.is_empty() && rows.iter().all(|row| is_within(row.words.bounds, seen))
            };
            let drawn = rows(piece.clone());
            if is_formula {
                if !is_read(&drawn) {
                    return None;
                }
                let latex = SharedString::from(text[piece].trim_matches('$').to_string());
                let drawn = drawn.into_iter().map(|row| (row, latex.clone()));
                words.formulas.extend(drawn);
                continue;
            }
            // Rows out of sight are not told, so both ends have to be there.
            let written = &text[piece.clone()];
            let first = written.find(char::is_whitespace).unwrap_or(written.len());
            let last = written
                .char_indices()
                .rev()
                .find(|(_, character)| character.is_whitespace())
                .map_or(0, |(at, character)| at + character.len_utf8());
            let ends = [
                piece.start..piece.start + first,
                piece.start + last..piece.end,
            ];
            if !is_read(&drawn) || !ends.into_iter().all(|end| is_read(&rows(end))) {
                return None;
            }
            words.letters.extend(drawn);
        }
        (!words.letters.is_empty() || !words.formulas.is_empty()).then_some(words)
    }

    pub(super) fn bounds(&self) -> impl Iterator<Item = Bounds<Pixels>> {
        let letters = self.letters.iter().map(|row| row.words.bounds);
        letters.chain(self.formulas.iter().map(|(row, _)| row.words.bounds))
    }

    /// When they light up. While the row above stands over them they wait until it has gone.
    pub(super) fn during(&self, plan: Option<&Plan>, is_still: bool, scale: f32) -> Range<f32> {
        let during = during(is_still);
        let Some(plan) = plan else {
            return during;
        };
        let reach = logical(plan.reach(), scale);
        if !self.bounds().any(|bounds| bounds.intersects(&reach)) {
            return during;
        }
        let landed = plan.landed(is_still);
        landed..landed + (during.end - during.start)
    }

    /// The formulas between the words come clear of the dimming.
    pub(super) fn holes(&self, strength: f32, scale: f32) -> impl Iterator<Item = Hole> {
        self.formulas.iter().map(move |(row, _)| Hole {
            bounds: on_screen(row.words.bounds, scale).map(f32::round),
            left: 1. - strength,
        })
    }

    /// The formulas in the ink of the text, which the words around them have too. They go over
    /// what [`Self::lit`] paints.
    pub(super) fn formulas(
        &self,
        strength: f32,
        column: TextColumn,
        size: Pixels,
        ink: Hsla,
        cx: &App,
    ) -> Vec<(Bounds<Pixels>, Div)> {
        if strength <= 0. {
            return Vec::new();
        }
        let formulas = self.formulas.iter().filter_map(|(row, latex)| {
            let bounds = row.words.bounds;
            let formula = formula_in_text(latex, column, size, ink, cx)?;
            let line = div().h(bounds.size.height).flex().items_center();
            let formula = line.bg(row.paper).opacity(strength).child(formula);
            Some((bounds, formula))
        });
        formulas.collect()
    }

    /// The words in the ink of the text, though the page may have them in a quieter one.
    pub(super) fn lit(self, strength: f32, scale: f32, ink: Hsla) -> Lit {
        let mut lit = Lit::default();
        if strength > 0. {
            lit.add_words(self.letters, strength, scale, ink);
        }
        lit
    }
}

/// The words and the formulas of a text, without the spaces around them.
fn pieces(text: &str) -> Vec<(Range<usize>, bool)> {
    let mut dollars = text
        .match_indices('$')
        .map(|(at, _)| at)
        .filter(|at| !text[..*at].ends_with('\\'))
        .collect::<Vec<_>>();
    // One without a partner is a sign like any other.
    if dollars.len() % 2 == 1 {
        dollars.pop();
    }
    let mut pieces = Vec::new();
    let mut words = |range: Range<usize>| {
        let written = &text[range.clone()];
        let start = range.end - written.trim_start().len();
        let end = range.start + written.trim_end().len();
        if start < end {
            pieces.push((start..end, false));
        }
    };
    let mut from = 0;
    for formula in dollars.chunks_exact(2) {
        words(from..formula[0]);
        from = formula[1] + 1;
    }
    words(from..text.len());
    let formulas = dollars
        .chunks_exact(2)
        .map(|formula| (formula[0]..formula[1] + 1, true));
    pieces.extend(formulas);
    pieces
}

/// When a reason comes, in milliseconds after the look opened.
pub(super) fn during(is_still: bool) -> Range<f32> {
    if is_still { STILL } else { WHY }
}

/// A reason that is said once more.
pub(super) struct Said {
    pub(super) element: AnyElement,
    pub(super) bounds: Bounds<Pixels>,
    /// In the margin, and not under or over the rows.
    pub(super) is_beside: bool,
    /// The paper under it, over all of the lines that it touches.
    pub(super) ground: Vec<Stroke>,
}

/// The two rows of the step and what is around them.
pub(super) struct Around<'a> {
    pub(super) layout: &'a Page,
    pub(super) boxes: &'a [TintedBox],
    pub(super) from: RowPlace,
    pub(super) to: RowPlace,
    /// Where the row above comes down to.
    pub(super) reach: Option<Bounds<Pixels>>,
    /// The line under what the agent said. That leans, and is not the note's word.
    pub(super) by: Option<SharedString>,
}

/// The words, and under what the agent said the line that tells so. That leans, for it is not the
/// note's word.
pub(super) fn words(
    why: &FormulaText,
    by: Option<&SharedString>,
    font: &Font,
    column: TextColumn,
    size: Pixels,
    opacity: f32,
    window: &Window,
    cx: &App,
) -> Div {
    let colors = cx.theme().colors();
    let (ink, quiet) = (colors.text, colors.text_muted);
    let slanted = by.map(|_| font.clone().italic());
    let font = slanted.as_ref().unwrap_or(font);
    let words = why.render(
        column,
        font,
        size,
        ink.opacity(opacity),
        size * 0.25,
        window,
        cx,
    );
    div().text_size(size).child(words).children(by.map(|by| {
        div()
            .debug_selector(|| "study-by-agent".into())
            .font(font.clone())
            .text_size(size * 0.88)
            .text_color(quiet.opacity(opacity))
            .child(by.clone())
    }))
}

/// What is said at the foot of a narrow page.
pub(super) fn foot(words: Div, column: TextColumn, room: Bounds<Pixels>, cx: &App) -> Div {
    let colors = cx.theme().colors();
    words
        .w_full()
        .bg(colors.editor_background)
        .border_t_1()
        .border_color(colors.border)
        .pl(column.left)
        .pr(room.size.width - column.left - column.width)
        .pt(px(12.))
        .pb(px(16.))
}

pub(super) fn say(
    why: &FormulaText,
    page: &TextOverlayContext,
    editor: &Entity<Editor>,
    around: Around,
    opacity: f32,
    slide: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Option<Said> {
    let Around {
        layout,
        boxes,
        from,
        to,
        reach,
        by,
    } = around;
    let column = text_column(page, editor, window, cx);
    let (font, note_size) = text_font(editor, cx);
    let font_size = note_size * 0.92;
    let line = font_size * 1.4;
    let text = page.text_bounds;
    let beside = text.left() + column.left + column.width + font_size * 1.5;
    let room = text.right() - beside - font_size * 0.5;
    let is_beside = room >= px(140.);
    let width = if is_beside {
        room.min(font_size * 18.)
    } else {
        column.width.min(font_size * 26.)
    };
    let build = |window: &mut Window, cx: &mut App| {
        let by = by.as_ref();
        let words = words(why, by, &font, column, font_size, opacity, window, cx);
        let box_ = words.w(width).line_height(line);
        if is_beside {
            box_
        } else {
            box_.px(font_size * 0.5).py(font_size * 0.2)
        }
    };
    let available = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
    let height = build(window, cx)
        .into_any_element()
        .layout_as_root(available, window, cx)
        .height;
    let mut ground = Vec::new();
    let origin = if is_beside {
        point(beside, to.bounds.center().y - line / 2.)
    } else {
        let left = text.left() + column.left;
        let foot = reach.map_or(to.bounds.bottom(), |reach| {
            reach.bottom().max(to.bounds.bottom())
        });
        let under = foot + px(4.);
        let over = from.bounds.top() - px(4.) - height;
        let fits_under = under + height <= layout.seen.bottom();
        let fits_over = over >= layout.seen.top();
        let others = others(editor, layout, from, to, cx);
        let holding = boxes
            .iter()
            .filter(|one| one.bounds.contains(&to.bounds.center()));
        // A box that has to reach on keeps its edge around the reason.
        let edge = |top: Pixels| {
            holding.clone().fold(px(0.), |edge, one| {
                let is_out = top < one.bounds.top() || top + height > one.bounds.bottom();
                if is_out { edge + px(16.) } else { edge }
            })
        };
        let touched = |top: Pixels| {
            let edge = edge(top);
            let all = top - edge..top + height + edge;
            others
                .iter()
                .filter(|other| {
                    let letters = letters_of(other.map(|value| value.as_f32()));
                    px(letters.top()) < all.end && px(letters.bottom()) > all.start
                })
                .fold(all.clone(), |all, other| {
                    all.start.min(other.top())..all.end.max(other.bottom())
                })
        };
        let is_free = |top: Pixels| touched(top) == (top - edge(top)..top + height + edge(top));
        let is_under = if fits_under && is_free(under) {
            true
        } else if fits_over && is_free(over) {
            false
        } else {
            fits_under || !fits_over
        };
        let top = if is_under { under } else { over };
        let covered = touched(top);
        // What is looked at stays.
        let covered = if is_under {
            covered.start.max(foot)..covered.end
        } else {
            covered.start..covered.end.min(from.bounds.top())
        };
        let scale = window.scale_factor();
        let area = Bounds::from_corners(
            point(left, covered.start),
            point(left + column.width, covered.end),
        );
        let end = if is_under {
            top + height + px(4.)
        } else {
            top - px(4.)
        };
        ground = paint::cover(
            &[on_screen(area, scale)],
            boxes,
            scale,
            cx.theme().colors().editor_background,
            opacity,
            None,
            paint::Growth {
                row: on_screen(to.bounds, scale).center(),
                foot: end.as_f32() * scale,
                is_above: !is_under,
                grown: opacity,
                margin: 16. * scale,
                stays: if is_under { covered.start } else { covered.end }.as_f32() * scale,
            },
        );
        point(left + (column.width - width) / 2., top)
    };
    let element = build(window, cx).into_any_element();
    Some(Said {
        element,
        bounds: Bounds::new(point(origin.x + slide, origin.y), size(width, height)),
        is_beside,
        ground,
    })
}

/// Where the rows of text are that the page draws a line of the note in.
fn text_of_line(editor: &Entity<Editor>, line: u32, cx: &App) -> Vec<Bounds<Pixels>> {
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let start = MultiBufferPoint::new(line, 0).to_offset(&snapshot).0;
    let range = start..start + snapshot.line_len(MultiBufferRow(line)) as usize;
    let rows = rows_of_text(editor, &range, cx).into_iter();
    rows.map(|row| row.words.bounds).collect()
}

/// What is written to the left and to the right of a formula, near the height of its `row`: where
/// a page is set like a book, a reason stands there. A reason can be written over several lines of
/// the note.
pub(super) fn beside(
    editor: &Entity<Editor>,
    layout: &Page,
    row: RowPlace,
    scale: f32,
    cx: &App,
) -> Vec<Passage> {
    let Some(drawn) = layout.formulas.get(row.formula) else {
        return Vec::new();
    };
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let first = drawn.range.start.to_point(&snapshot).row;
    let last = drawn.range.end.to_point(&snapshot).row + 1;
    let near = first.saturating_sub(LINES)..(last + LINES).min(snapshot.max_point().row + 1);
    let mut passages = Vec::<Passage>::new();
    let mut line_before = None;
    for line in near.filter(|line| !(first..last).contains(line)) {
        let text = text_of_line(editor, line, cx)
            .into_iter()
            .filter(|text| {
                text.left() >= drawn.picture.right() || text.right() <= drawn.picture.left()
            })
            .map(|text| on_screen(text, scale))
            .collect::<Vec<_>>();
        if text.is_empty() {
            continue;
        }
        let goes_on = line_before.is_some_and(|before: u32| before + 1 == line);
        match passages.last_mut().filter(|_| goes_on) {
            Some(passage) => passage.0.extend(text),
            None => passages.push(Passage(text)),
        }
        line_before = Some(line);
    }
    passages
}

/// Each of what stands beside a formula is dimmed as a whole, as much as the clearest row at its
/// height, or the edge of a row would go through its sentence.
pub(super) fn even(beside: &[Passage], before: &Bands, after: &Bands) -> Vec<Even> {
    let even = beside.iter().filter_map(|text| {
        let around = text.around()?;
        let letters = text.0.iter().map(|line| letters_of(*line));
        let letters = letters.collect::<Vec<_>>();
        Some(Even {
            bounds: Bounds::from_corners(
                around.origin.map(|value| (value - 1.).floor()),
                around.bottom_right().map(|value| (value + 1.).ceil()),
            ),
            before: before.over(&letters),
            after: after.over(&letters),
        })
    });
    even.collect()
}

/// The lines of text and the rows of formulas near the two rows of a step.
fn others(
    editor: &Entity<Editor>,
    layout: &Page,
    from: RowPlace,
    to: RowPlace,
    cx: &App,
) -> Vec<Bounds<Pixels>> {
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let row_of = |at: multi_buffer::Anchor| at.to_point(&snapshot).row;
    let formula = |place: RowPlace| layout.formulas.get(place.formula).map(|drawn| &drawn.range);
    let above = formula(from).map_or(0..0, |range| {
        let row = row_of(range.start);
        row.saturating_sub(LINES)..row
    });
    let below = formula(to).map_or(0..0, |range| {
        let next = row_of(range.end) + 1;
        next..(next + LINES).min(snapshot.max_point().row + 1)
    });
    let text = above
        .chain(below)
        .flat_map(|row| text_of_line(editor, row, cx));
    let is_of_step = |place: &RowPlace| {
        [from, to]
            .iter()
            .any(|one| one.formula == place.formula && one.index == place.index)
    };
    let rows = layout.rows.values().filter(|place| !is_of_step(place));
    let unknown = layout.formulas.iter().enumerate().filter(|(at, _)| {
        // One that the second file does not know.
        layout.rows.values().all(|place| place.formula != *at)
    });
    text.chain(rows.map(|place| place.bounds))
        .chain(unknown.map(|(_, drawn)| drawn.picture))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_words_and_formulas() {
        let told = |text: &str| {
            let pieces = pieces(text).into_iter();
            let pieces = pieces.map(|(range, is_formula)| (text[range].to_string(), is_formula));
            pieces.collect::<Vec<_>>()
        };
        let words = |text: &str| (text.to_string(), false);
        let formula = |text: &str| (text.to_string(), true);
        assert_eq!(told("Take it."), [words("Take it.")]);
        assert_eq!(
            told("Take $a$ across, then $b$"),
            [
                words("Take"),
                words("across, then"),
                formula("$a$"),
                formula("$b$")
            ]
        );
        assert_eq!(
            told(r"It costs 5 $ or \$ 6"),
            [words(r"It costs 5 $ or \$ 6")]
        );
        assert_eq!(told(" "), []);
    }
}
