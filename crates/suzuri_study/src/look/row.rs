//! The row that Space means. A chosen row, or one that the pointer has come to, is meant for good:
//! where nothing is known of it, the key does not go on to a neighbour. Only without one does the
//! height on the page decide.

use markdown_live_preview::{
    MeantBy, RowMeant, Thing, ThingKind, book_step, bounds_of, choose_row, chosen_row,
    thing_containing,
};

use super::{
    leans::{anchors, bounds_of_line},
    *,
};
use crate::Place;

impl Page {
    /// Whether a row is not on the page as it is scrolled, or not all of it. One of a formula that
    /// is there and whose rows cannot be told apart is not said to be gone.
    fn is_off(&self, row: RowAt, study: &Study, editor: &Entity<Editor>, cx: &App) -> bool {
        if self.rows.contains_key(&row) {
            return !self.is_in_sight(row);
        }
        let Some(written) = study.formulas.get(row.formula) else {
            return false;
        };
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        !self.formulas.iter().any(|drawn| {
            let place =
                drawn.range.start.to_offset(&snapshot).0..drawn.range.end.to_offset(&snapshot).0;
            overlap(&place, &written.range) && drawn.picture.intersects(&self.seen)
        })
    }
}

/// A line as bytes of the note. `None` for one that this note's own file says nothing of.
fn range_of(line: Line, study: &Study) -> Option<Range<usize>> {
    let place = match line {
        Line::Row(at) => Place::Row(at),
        Line::Text(lean) => study.leans.get(lean)?.line.clone(),
        Line::Elsewhere(_) => return None,
    };
    Some(place.range(&study.formulas))
}

fn overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn bytes_of(row: &Thing, editor: &Entity<Editor>, cx: &App) -> Range<usize> {
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    row.range.start.to_offset(&snapshot).0..row.range.end.to_offset(&snapshot).0
}

/// Whether the second file says anything of a row, also what cannot be shown now because the row
/// above it is out of sight.
fn is_noted(study: &Study, row: &Thing, bytes: &Range<usize>) -> bool {
    if row.kind == ThingKind::Text {
        let mut lines = study.leans.iter().map(|lean| &lean.line);
        return lines.any(|line| {
            matches!(line, Place::Text(_)) && overlap(&line.range(&study.formulas), bytes)
        });
    }
    study.formulas.iter().enumerate().any(|(formula, read)| {
        read.rows.iter().enumerate().any(|(row, written)| {
            let at = RowAt { formula, row };
            overlap(&written.range, bytes)
                && (study.steps.iter().any(|step| step.to == at)
                    || words::has_words(study, at)
                    || leans::is_leaning(study, at)
                    || !entries_of(study, at).is_empty())
        })
    })
}

impl NoteStudy {
    pub(super) fn row_meant(&self, window: &Window, cx: &App) -> Option<RowMeant> {
        let editor = self.editor.upgrade()?;
        let meant = row_for_study(&editor, window, cx)?;
        let formula = self.formula_of_words(&meant, &editor, window, cx);
        Some(match formula {
            Some(row) => RowMeant { row, ..meant },
            None => meant,
        })
    }

    /// Set like a book, the words of a step and its formula are one step: where nothing is noted
    /// about the words themselves, they mean the formula.
    fn formula_of_words(
        &self,
        meant: &RowMeant,
        editor: &Entity<Editor>,
        window: &Window,
        cx: &App,
    ) -> Option<Thing> {
        if meant.row.kind != ThingKind::Text {
            return None;
        }
        let formula = book_step(editor, &meant.row, cx)?.formula;
        let bytes = bytes_of(&meant.row, editor, cx);
        let mut study = self.study.iter();
        let source = self.from_elsewhere.source.as_ref();
        let has_own = study.any(|study| is_noted(study, &meant.row, &bytes))
            || source.is_some_and(|source| {
                let line = self.line_elsewhere_in(meant, source.as_ref(), window, cx);
                line.is_some()
            });
        if has_own {
            return None;
        }
        thing_containing(editor, formula..formula, cx)
    }

    /// Where the row that is chosen begins.
    pub(super) fn chosen_at(&self, cx: &App) -> Option<multi_buffer::Anchor> {
        let editor = self.editor.upgrade()?;
        chosen_row(editor.read(cx)).map(|row| row.range.start)
    }

    /// What there is to look at in a row: of a paragraph with several such lines the one at the
    /// pointer, or the first of a chosen one.
    pub(super) fn stop_in(&self, meant: &RowMeant, window: &Window, cx: &App) -> Option<Stop> {
        let study = self.study.as_ref().filter(|_| self.is_reading)?;
        let editor = self.editor.upgrade()?;
        let bytes = bytes_of(&meant.row, &editor, cx);
        let is_text = meant.row.kind == ThingKind::Text;
        let page = Page::new(study, &editor, cx);
        let mut stops = page
            .stops_in_sight(study, &editor, cx)
            .into_iter()
            .filter(|stop| matches!(stop.line, Line::Text(_)) == is_text)
            .filter(|stop| range_of(stop.line, study).is_some_and(|line| overlap(&line, &bytes)));
        match meant.by {
            MeantBy::Choice => stops.next(),
            MeantBy::Pointer => {
                let y = window.mouse_position().y;
                let away = |stop: Stop| {
                    let bounds = bounds_of_line(stop.line, study, &page, &editor, cx)?;
                    Some((stop, distance(bounds, y)))
                };
                stops
                    .filter_map(away)
                    .min_by(|a, b| nearer(a.1, b.1))
                    .map(|(stop, _)| stop)
            }
        }
    }

    /// Where the line in a row begins that needs something from elsewhere.
    pub(super) fn line_elsewhere_in(
        &self,
        meant: &RowMeant,
        source: &dyn elsewhere::Elsewhere,
        window: &Window,
        cx: &App,
    ) -> Option<usize> {
        let editor = self.editor.upgrade()?;
        let bytes = bytes_of(&meant.row, &editor, cx);
        let seen = page_in_sight(&editor, cx)?;
        let bounds = bounds_of(&editor, &meant.row, cx)?.intersect(&seen);
        let find = |y, reach| {
            let line = source.line_near(y, reach, cx)?;
            overlap(&line, &bytes).then_some(line.start)
        };
        let pointed = (meant.by == MeantBy::Pointer)
            .then(|| find(window.mouse_position().y, px(0.)))
            .flatten();
        pointed.or_else(|| find(bounds.center().y, bounds.size.height / 2.))
    }

    /// Why there is nothing to show for a row. Every such row has a reason, and with it an answer:
    /// that something is noted, or that nothing is, never keeps the key from saying something.
    pub(super) fn why_silent(&self, row: &Thing, editor: &Entity<Editor>, cx: &App) -> Silence {
        let bytes = bytes_of(row, editor, cx);
        let study = self.study.as_ref();
        let Some(study) = study.filter(|study| is_noted(study, row, &bytes)) else {
            let is_covered = self.edge.is_some()
                && self
                    .whole
                    .as_ref()
                    .is_some_and(|whole| is_noted(whole, row, &bytes));
            return if is_covered {
                Silence::Covered
            } else {
                Silence::Unknown
            };
        };
        let page = Page::new(study, editor, cx);
        let is_above_off = study.steps.iter().any(|step| {
            let line = range_of(Line::Row(step.to), study);
            line.is_some_and(|line| overlap(&line, &bytes))
                && page.is_off(step.from, study, editor, cx)
        });
        if is_above_off {
            Silence::AboveIsOff
        } else {
            Silence::Unshown
        }
    }

    /// The look goes. When Tab has taken it to another line, the choice goes there too. That waits
    /// until now because it may move the page, which would end the look.
    pub(super) fn take_choice_along(&mut self, cx: &mut Context<Self>) {
        let Some(look) = self.look.as_mut() else {
            return;
        };
        if !std::mem::take(&mut look.has_gone_on) || self.chosen_at(cx).is_none() {
            return;
        }
        let (Some(study), Some(editor), Some(look), Some(handle)) = (
            self.study.as_ref(),
            self.editor.upgrade(),
            self.look.as_ref(),
            self.window,
        ) else {
            return;
        };
        let Some(line) = range_of(look.stop.line, study) else {
            return;
        };
        let line = anchors(&editor.read(cx).buffer().read(cx).snapshot(cx), &line);
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| choose_row(&editor, line, window, cx))
                .log_err();
        });
    }

    /// While a look is open the line beside the chosen row is away. It comes back as the look
    /// fades.
    pub(crate) fn row_line(&self) -> RowLine {
        let is_looking =
            self.leaving.is_none() && self.look.as_ref().is_some_and(|look| look.opened.is_some());
        if is_looking || self.carrying.is_away() {
            RowLine::Hidden
        } else if self.nothing.as_ref().is_some_and(Nothing::is_open) {
            RowLine::Held
        } else {
            RowLine::Free
        }
    }
}
