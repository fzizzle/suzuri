//! Space held on a row of a formula is answered, however the row was chosen.

use pretty_assertions::assert_eq;

use super::{elsewhere::source_at, *};

/// How the row comes to be the one that is meant.
#[derive(Clone, Copy, Debug)]
enum By {
    /// The pointer rests on it.
    Resting,
    Click,
    Arrows,
    /// Clicked, and the pointer has left.
    ClickAndAway,
    /// No row is chosen or pointed at.
    NoRow,
}

const WAYS: [By; 4] = [By::Resting, By::Click, By::Arrows, By::ClickAndAway];

/// What holding Space on a row shows.
#[derive(Clone, Debug, PartialEq)]
enum Answer {
    Nothing,
    /// The move that ends in the row.
    Step(usize),
    /// Names of so many things of the row.
    Names(usize),
    /// Only the thing that another part of Suzuri has ready for it.
    Elsewhere,
    /// The line that offers to ask the agent.
    Offer,
}

/// What another part of Suzuri has for the lines of the formula.
#[derive(Clone, Copy, Debug)]
enum FromElsewhere {
    NoSuchPart,
    /// The line needs something from there, and none of it is ready.
    NothingReady,
    Ready,
}

/// Only the sign `u` is named: of the rows of the note something is noted, but no more.
const ONLY_A_SIGN: &str = r#"{"study": 1, "list": ["u  the height"]}"#;

impl Desk<'_> {
    fn choose_by(&mut self, by: By, row: usize) {
        match by {
            By::NoRow => {}
            By::Resting => self.point_at(row),
            By::Click => self.choose(row),
            By::Arrows => {
                let (from, arrow) = if row == 0 {
                    (1, "up")
                } else {
                    (row - 1, "down")
                };
                self.choose(from);
                self.press(arrow);
                self.wait(1000);
            }
            By::ClickAndAway => {
                self.choose(row);
                self.cx
                    .simulate_mouse_move(point(px(20.), px(650.)), None, Modifiers::none());
                self.draw();
            }
        }
    }

    /// Holds Space, says what came of it, lets go and lets go of the row.
    fn held(
        &mut self,
        source: Option<&std::rc::Rc<std::cell::RefCell<super::elsewhere::Source>>>,
    ) -> Answer {
        let shown = source.map_or(0, |source| source.borrow().shown.len());
        self.look();
        let came = source.is_some_and(|source| source.borrow().shown.len() > shown);
        let answer = if self.cx.debug_bounds("study-ask").is_some() {
            Answer::Offer
        } else if let Some(step) = self.step() {
            Answer::Step(step)
        } else if let Some((.., things)) = self.names() {
            Answer::Names(things)
        } else if came {
            Answer::Elsewhere
        } else {
            assert!(self.cx.debug_bounds("study-nothing").is_none());
            Answer::Nothing
        };
        self.up("space");
        self.wait(1000);
        assert_eq!(self.scrolled(), 0., "the key was held, not tapped");
        assert_eq!(
            (self.nothing(), self.step(), self.names().is_some()),
            ((false, false), None, false),
            "{answer:?} stays after the key is let go"
        );
        if let Some(source) = source.filter(|_| came) {
            assert_eq!(source.borrow().shown.last(), Some(&None));
        }
        self.press("escape");
        self.wait(1000);
        self.cx
            .simulate_mouse_move(point(px(20.), px(650.)), None, Modifiers::none());
        self.draw();
        answer
    }
}

async fn every_way(
    study: &str,
    elsewhere: FromElsewhere,
    ways: &[By],
    rows: &[(usize, Answer)],
    cx: &mut TestAppContext,
) {
    let formula = NOTE.find("$$").expect("a formula")..NOTE.rfind("$$").expect("its end") + 2;
    let source = match elsewhere {
        FromElsewhere::NoSuchPart => None,
        FromElsewhere::NothingReady => Some(source_at(0, formula, cx)),
        FromElsewhere::Ready => Some(source_at(1, formula, cx)),
    };
    let mut desk = Desk::open(cx, &long(NOTE), Some(study)).await;
    desk.hear();
    desk.wait(1000);
    let mut faults = Vec::new();
    for &by in ways {
        for (row, answer) in rows {
            // What the note says itself comes first, and what is ready elsewhere answers where
            // the note has nothing.
            let answer = match (elsewhere, answer) {
                (FromElsewhere::Ready, Answer::Offer) => Answer::Elsewhere,
                _ => answer.clone(),
            };
            desk.choose_by(by, *row);
            let got = desk.held(source.as_ref());
            if got != answer {
                faults.push(format!("{by:?}, row {row}: {got:?} in place of {answer:?}"));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

const WHOLE: [(usize, Answer); 3] = [
    (0, Answer::Offer),
    (1, Answer::Step(0)),
    (2, Answer::Step(1)),
];
const PART: [(usize, Answer); 2] = [(0, Answer::Names(1)), (1, Answer::Names(1))];

#[gpui::test]
async fn space_held_on_a_row_answers(cx: &mut TestAppContext) {
    every_way(STUDY, FromElsewhere::NoSuchPart, &WAYS, &WHOLE, cx).await;
}

#[gpui::test]
async fn space_held_on_a_row_answers_while_nothing_is_ready_elsewhere(cx: &mut TestAppContext) {
    every_way(STUDY, FromElsewhere::NothingReady, &WAYS, &WHOLE, cx).await;
}

#[gpui::test]
async fn space_held_on_a_row_answers_with_what_is_ready_elsewhere(cx: &mut TestAppContext) {
    every_way(STUDY, FromElsewhere::Ready, &WAYS, &WHOLE, cx).await;
}

#[gpui::test]
async fn space_held_on_a_row_answers_where_only_a_part_is_noted(cx: &mut TestAppContext) {
    every_way(ONLY_A_SIGN, FromElsewhere::NoSuchPart, &WAYS, &PART, cx).await;
}

/// With no row meant, a line that needs something from elsewhere must not take away the offer for
/// the row that ? would ask about. The second file says nothing of the formula, so that the note
/// has nothing of its own to show.
#[gpui::test]
async fn space_held_with_no_row_meant_offers_to_ask(cx: &mut TestAppContext) {
    let says_nothing = r#"{"study": 1}"#;
    let offer = [(0, Answer::Offer)];
    every_way(
        says_nothing,
        FromElsewhere::NothingReady,
        &[By::NoRow],
        &offer,
        cx,
    )
    .await;
}

/// Two rows with no environment around them are drawn as one picture, whose rows cannot be told
/// apart: what is noted about them has no place.
#[gpui::test]
async fn space_held_on_rows_that_cannot_be_told_apart_answers(cx: &mut TestAppContext) {
    let note = "# Two\n\n$$\nf = x \\\\\ng = x\n$$\n\nThat is all.\n";
    let list = r#"{"study": 1, "list": ["x  a place"]}"#;
    let mut desk = Desk::open(cx, &long(note), Some(list)).await;
    desk.wait(1000);
    let mut asked = None;
    for can_ask in [false, true] {
        if can_ask {
            asked = Some(desk.hear());
        }
        for by in [By::Resting, By::Click, By::ClickAndAway] {
            let formula = desk.formula(0);
            match by {
                By::Resting => desk.point_at_formula(0),
                _ => {
                    desk.click(formula.center().x, formula.center().y);
                    desk.wait(1000);
                }
            }
            if matches!(by, By::ClickAndAway) {
                desk.cx
                    .simulate_mouse_move(point(px(20.), px(650.)), None, Modifiers::none());
                desk.draw();
            }
            desk.look();
            assert_eq!(desk.nothing(), (true, can_ask), "{by:?}");
            desk.up("space");
            desk.wait(1000);
            desk.press("escape");
            desk.wait(1000);
        }
    }
    assert!(asked.is_some_and(|asked| asked.borrow().is_empty()));
    assert_eq!(desk.scrolled(), 0.);
}

/// Where the note keeps the reader from something: an exam has no help at all, and of a step
/// whose words lie under the sheet only that is said, with nothing to ask.
#[gpui::test]
async fn space_held_on_a_row_keeps_what_is_covered(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    let asked = desk.hear();
    desk.wait(1000);
    let below = NOTE.rfind("$$").expect("its end") + 2;
    let editor = desk.editor.clone();
    // Not the arrows: while a sheet lies they move the sheet and choose no row.
    for by in [By::Resting, By::Click, By::ClickAndAway] {
        editor.update_in(desk.cx, |editor, window, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let edge = snapshot.anchor_before(MultiBufferOffset(below));
            lay_sheet(editor, edge, window, cx);
        });
        desk.wait(1000);
        desk.choose_by(by, 1);
        desk.look();
        let note = desk.note();
        assert!(
            note.read_with(desk.cx, |note, _| note.says_under_sheet()),
            "{by:?}"
        );
        assert_eq!(desk.nothing(), (true, false), "{by:?}");
        desk.up("space");
        desk.wait(1000);
        desk.press("escape");
        desk.wait(1000);
    }
    editor.update_in(desk.cx, |editor, window, cx| lift_sheet(editor, window, cx));
    desk.wait(1000);

    desk.keep_from_view(Keeping::Exam);
    for by in WAYS {
        desk.choose_by(by, 1);
        desk.down("space", false);
        desk.wait(1000);
        assert_eq!(
            (desk.nothing(), desk.step()),
            ((false, false), None),
            "{by:?}"
        );
        desk.up("space");
        desk.wait(1000);
        assert!(desk.scrolled() > 0., "the key only turns the page: {by:?}");
        desk.press("shift-space");
        desk.wait(1000);
        desk.press("escape");
        desk.wait(1000);
    }
    assert!(asked.borrow().is_empty());
}

/// While the note is written, Space is a letter.
#[gpui::test]
async fn space_held_while_the_note_is_written_is_typed(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.hear();
    desk.wait(1000);
    desk.choose(1);
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.wait(1000);
    let editor = desk.editor.clone();
    let text = |desk: &mut Desk| {
        desk.cx
            .read(|cx| editor.read(cx).buffer().read(cx).snapshot(cx).text())
    };
    let before = text(&mut desk);
    desk.cx.simulate_keystrokes("space");
    desk.wait(1000);
    assert_eq!(text(&mut desk).len(), before.len() + 1);
    assert_eq!(desk.nothing(), (false, false));
}
