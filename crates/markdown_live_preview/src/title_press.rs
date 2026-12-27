//! A press on the title of a callout puts the cursor at the same place in the line that the title
//! is written in. The editor by itself only finds the start of the callout, before its `>`.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use editor::Editor;
use gpui::{
    App, Bounds, MouseButton, MouseDownEvent, Pixels, Point, SharedString, TextLayout, WeakEntity,
    Window, px,
};
use multi_buffer::{Anchor, ToOffset as _};

use crate::aim::shows_source;

/// The pieces of a title as they are drawn in this frame, in the order of the text.
#[derive(Clone, Default)]
pub(crate) struct DrawnTitle(Rc<RefCell<Vec<DrawnPiece>>>);

struct DrawnPiece {
    /// What is shown, and of a formula its source.
    text: SharedString,
    is_link: bool,
    place: PiecePlace,
}

enum PiecePlace {
    Text(TextLayout),
    /// `None` until it has been laid out.
    Formula(Rc<Cell<Option<Bounds<Pixels>>>>),
}

/// Beside which character of the shown text a press was. Between two of them the source can have
/// marks that are not shown.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Beside {
    Before(usize),
    After(usize),
}

impl DrawnTitle {
    pub(crate) fn add_text(&self, text: SharedString, layout: TextLayout, is_link: bool) {
        self.0.borrow_mut().push(DrawnPiece {
            text,
            is_link,
            place: PiecePlace::Text(layout),
        });
    }

    /// Returns where the bounds of the drawing are to be put.
    pub(crate) fn add_formula(
        &self,
        source: SharedString,
        is_link: bool,
    ) -> Rc<Cell<Option<Bounds<Pixels>>>> {
        let bounds = Rc::<Cell<_>>::default();
        self.0.borrow_mut().push(DrawnPiece {
            text: source,
            is_link,
            place: PiecePlace::Formula(bounds.clone()),
        });
        bounds
    }

    /// Aims a press on the title, or beside it, for the editor that draws the callout in `range`.
    /// The press itself is left to the editor.
    pub(crate) fn aim(
        &self,
        editor: &WeakEntity<Editor>,
        range: &Range<Anchor>,
        event: &MouseDownEvent,
        window: &Window,
        cx: &mut App,
    ) {
        if !shows_source(editor, event, window, cx) {
            return;
        }
        // Its menu has the lines for a link and those for the text.
        let opens_links = event.button != MouseButton::Right;
        let Some(beside) = self.beside(event.position, opens_links) else {
            return;
        };
        let shown: String = self.0.borrow().iter().map(|piece| &*piece.text).collect();
        editor
            .update(cx, |editor, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let callout: String = snapshot.text_for_range(range.clone()).collect();
                if let Some(place) = place_in_callout(&callout, &shown, beside) {
                    let place = range.start.to_offset(&snapshot) + place;
                    editor.aim_press(event.position, snapshot.anchor_before(place));
                }
            })
            // The editor was closed.
            .ok();
    }

    /// `None` on a link that opens instead.
    fn beside(&self, position: Point<Pixels>, opens_links: bool) -> Option<Beside> {
        let pieces = self.0.borrow();
        let mut end = 0;
        let (distance, start, piece, bounds) = pieces
            .iter()
            .filter_map(|piece| {
                let start = end;
                end += piece.text.len();
                let bounds = piece.bounds()?;
                let down = (bounds.top() - position.y).max(position.y - bounds.bottom());
                let across = (bounds.left() - position.x).max(position.x - bounds.right());
                let distance = (down.max(px(0.)), across.max(px(0.)));
                Some((distance, start, piece, bounds))
            })
            .min_by_key(|(distance, ..)| *distance)?;
        if opens_links && piece.is_link && distance == (px(0.), px(0.)) {
            return None;
        }
        Some(match piece.beside(position, bounds) {
            Beside::Before(index) => Beside::Before(start + index),
            Beside::After(index) => Beside::After(start + index),
        })
    }
}

impl DrawnPiece {
    fn bounds(&self) -> Option<Bounds<Pixels>> {
        match &self.place {
            PiecePlace::Text(layout) => Some(layout.bounds()),
            PiecePlace::Formula(bounds) => bounds.get(),
        }
    }

    fn beside(&self, position: Point<Pixels>, bounds: Bounds<Pixels>) -> Beside {
        let end = Beside::After(self.text.len());
        let PiecePlace::Text(layout) = &self.place else {
            return if position.x < bounds.center().x {
                Beside::Before(0)
            } else {
                end
            };
        };
        let last_line = (bounds.size.height - px(1.)).max(px(0.));
        let x = (position.x - bounds.left()).max(px(0.));
        let y = (position.y - bounds.top()).clamp(px(0.), last_line);
        let Some(line) = layout.line_layouts().first().cloned() else {
            return end;
        };
        let position = gpui::point(x, y);
        let line_height = layout.line_height();
        let (index, is_after) = match line.index_for_position(position, line_height) {
            Ok(under) => match line.closest_index_for_position(position, line_height) {
                Ok(closest) if closest > under => (closest, true),
                _ => (under, false),
            },
            Err(line_end) => (line_end, line_end > 0),
        };
        // A title that is cut short ends in a sign that is not in it.
        if index > self.text.len() || !self.text.is_char_boundary(index) {
            end
        } else if is_after {
            Beside::After(index)
        } else {
            Beside::Before(index)
        }
    }
}

/// Where in the text of a callout something typed `beside` its shown title belongs.
fn place_in_callout(callout: &str, shown: &str, beside: Beside) -> Option<usize> {
    let title = written_title(callout)?;
    let written = callout.get(title.clone())?;
    let end = written.trim_end().len();
    // The name of the kind stands there where no title is written.
    let Some(places) = places_in(written, shown) else {
        return Some(title.start + end);
    };
    let place = match beside {
        Beside::Before(index) => *places.get(shown.get(..index)?.chars().count())?,
        Beside::After(index) => {
            let before = shown.get(..index)?;
            let place = *places.get(before.chars().count().checked_sub(1)?)?;
            let place = place + before.chars().next_back()?.len_utf8();
            let rest = written.get(place..end).unwrap_or_default();
            let is_hidden = ["%%", " ^", "{#"].iter().any(|start| rest.contains(start));
            if index == shown.len() && !is_hidden {
                end
            } else {
                place
            }
        }
    };
    Some(title.start + place)
}

/// Where what is written as the title of a callout begins.
pub(crate) fn title_start(callout: &str) -> Option<usize> {
    let title = written_title(callout)?;
    let written = callout.get(title.clone())?;
    let text = written.trim_start();
    let blank = if text.is_empty() {
        0
    } else {
        written.len() - text.len()
    };
    Some(title.start + blank)
}

/// Where a callout has its title, without the marks before it.
fn written_title(callout: &str) -> Option<Range<usize>> {
    let first_line = callout.lines().next()?;
    if let Some(kind) = first_line.find("[!") {
        let after = kind + first_line.get(kind..)?.find(']')? + 1;
        let title = first_line.get(after..)?;
        let title = title.strip_prefix(['+', '-']).unwrap_or(title);
        return Some(first_line.len() - title.len()..first_line.len());
    }
    // Quarto has it in the opening line or in a heading below that.
    if let Some(attribute) = first_line.find("title=") {
        let start = attribute + "title=".len();
        let value = first_line.get(start..)?;
        let quote = value
            .chars()
            .next()
            .filter(|sign| matches!(sign, '"' | '\''))?;
        let length = value.get(1..)?.find(quote)?;
        return Some(start + 1..start + 1 + length);
    }
    let mut start = 0;
    for line in callout.split_inclusive('\n') {
        let title = line.trim_end();
        if start > 0 && !title.is_empty() {
            let end = start + title.len();
            let title = title.trim_start().strip_prefix('#')?;
            return Some(end - title.trim_start_matches('#').len()..end);
        }
        start += line.len();
    }
    None
}

/// Where each character of `shown` is in `written`, which has them in the same order with marks
/// between them. Of all the ways to find them it is the one with the fewest breaks.
fn places_in(written: &str, shown: &str) -> Option<Vec<usize>> {
    /// Longer than any title. The time and the room go with the product of the two.
    const LONGEST: usize = 2000;
    const NOT_THERE: u16 = u16::MAX;

    let written = written.char_indices().collect::<Vec<_>>();
    let shown = shown.chars().collect::<Vec<_>>();
    if written.len() > LONGEST || shown.len() > written.len() {
        return None;
    }
    let is_same = |index: usize, at: usize| {
        let sign = written.get(at).map(|(_, sign)| sign);
        sign.is_some() && sign == shown.get(index)
    };
    // How many runs the characters from `index` on need in what is written from `at` on: when the
    // character before was found right before `at`, and when it was not.
    let width = written.len() + 1;
    let cell = |index: usize, at: usize| index * width + at;
    let mut going_on = vec![NOT_THERE; cell(shown.len(), width)];
    let mut anew = going_on.clone();
    for at in 0..width {
        going_on[cell(shown.len(), at)] = 0;
        anew[cell(shown.len(), at)] = 0;
    }
    for index in (0..shown.len()).rev() {
        for at in (0..written.len()).rev() {
            let taken = if is_same(index, at) {
                going_on[cell(index + 1, at + 1)]
            } else {
                NOT_THERE
            };
            let fewest = taken.saturating_add(1).min(anew[cell(index, at + 1)]);
            anew[cell(index, at)] = fewest;
            going_on[cell(index, at)] = taken.min(fewest);
        }
    }

    let mut places = Vec::with_capacity(shown.len());
    let mut goes_on = false;
    let mut at = 0;
    while places.len() < shown.len() {
        let index = places.len();
        let runs = if goes_on { &going_on } else { &anew };
        let fewest = runs[cell(index, at)];
        if fewest == NOT_THERE {
            return None;
        }
        let begins = u16::from(!goes_on);
        goes_on = is_same(index, at)
            && going_on[cell(index + 1, at + 1)].saturating_add(begins) == fewest;
        if goes_on {
            places.push(written.get(at)?.0);
        }
        at += 1;
    }
    Some(places)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// `|` stands for the place that is pressed, and for the cursor.
    #[track_caller]
    fn check(shown: &str, is_after: bool, callout: &str) {
        let index = shown.find('|').expect("a place is pressed");
        let shown = shown.replace('|', "");
        let beside = if is_after {
            Beside::After(index)
        } else {
            Beside::Before(index)
        };
        let mut found = callout.replace('|', "");
        let place = place_in_callout(&found, &shown, beside).expect("there is a title");
        found.insert(place, '|');
        assert_eq!(found, callout);
    }

    #[test]
    fn test_a_place_in_the_title_as_it_is_written() {
        check("A ti|tle", false, "> [!note] A ti|tle\n> Body");
        check("|A title", false, "> [!note]- |A title\n> Body");
        check("A title|", true, "> [!note]+ A title|\n> Body");
        // On either side of the marks.
        check("A bold| word", true, "> [!note] A **bold|** word");
        check("A bold| word", false, "> [!note] A **bold**| word");
        check("A bold|", true, "> [!note] A **bold**|");
        check("x = 1 or| 2", true, "> [!note] `x = 1` or| $2$");
        check("the be|am", false, "> [!note] the [[be|am]]");
        check(
            "the be|am",
            false,
            "> [!note] [the be|am](https://example.com)",
        );
        // Nothing is typed into what is hidden.
        check("Work|", true, "> [!note] Work| ^work");
        check("Work|", true, "> [!note] Work| %%check%%");
        check("Work  do|ne", false, "> [!note] Work %%done%% do|ne");
        // No title is written.
        check("No|te", false, "> [!note]|\n> Note");
        check("Note|", true, "> [!note]-|");
        check("Größe| ü", true, "> [!note] *Größe|* ü");
        // Quarto.
        check(
            "My t|itle",
            false,
            "::: {.callout-note title=\"My t|itle\"}\nText\n:::",
        );
        check(
            "My title|",
            true,
            "::: {.callout-note title=\"My title|\"}\nText\n:::",
        );
        check(
            "Wo|rk",
            false,
            "::: {.callout-note}\n\n## Wo|rk {#sec}\nText\n:::",
        );
        check(
            "Work|",
            true,
            "::: {.callout-note}\n## Work| {#sec}\nText\n:::",
        );
        let untitled = "::: {.callout-note}\nNote\n:::";
        assert_eq!(place_in_callout(untitled, "Note", Beside::Before(0)), None);
    }

    #[test]
    fn test_a_very_long_title_takes_no_time() {
        let long = "word ".repeat(1000);
        let callout = format!("> [!note] {long}");
        let place = place_in_callout(&callout, long.trim_end(), Beside::Before(2));
        assert_eq!(place, Some(callout.trim_end().len()));
    }
}
