//! An open question and the row that is chosen.

use gpui::KeyDownEvent;
use markdown_live_preview::{LayerOwner, has_page_layer};
use pretty_assertions::assert_eq;

use super::{agent::StandIn, row::NOTHING, *};

impl Desk<'_> {
    fn is_looking(&mut self) -> bool {
        let note = self.note.clone();
        self.cx
            .read(|cx| has_page_layer(note.read(cx), LayerOwner::Study))
    }

    fn typed_so_far(&mut self) -> Option<String> {
        let asked = self.asked();
        self.cx.read(|cx| {
            let question = asked.read(cx).question.as_ref();
            question.map(|question| question.typed.clone())
        })
    }

    fn hold_space(&mut self) {
        self.space(true);
        self.wait(HOLD);
        // The key goes on repeating.
        for _ in 0..3 {
            self.cx.simulate_event(KeyDownEvent {
                keystroke: gpui::Keystroke::parse("space").expect("a key"),
                is_held: true,
                prefer_character_input: false,
            });
        }
        self.wait(Duration::from_secs(1));
    }

    fn let_go_of_space(&mut self) {
        self.space(false);
        self.wait(Duration::from_secs(1));
    }
}

#[gpui::test]
async fn the_chosen_row_has_the_question_and_the_only_mark(cx: &mut TestAppContext) {
    let note = LEVERS.replace("That is all.", "Here $x$ turns, and $a$ does not.");
    let mut desk = Desk::open_with(cx, &note, LEVER_NAMES).await;
    let third = lever(&mut desk, 2);
    desk.click(third);
    let note = desk.note.clone();
    let numbers = desk
        .cx
        .update(|_, cx| formulas_on_page(&note, cx).remove(1).picture);
    let below = point(px(400.), numbers.bottom() + px(40.));
    for at in [below, below + point(px(7.), px(0.))] {
        desk.point_at(at);
        desk.keys("?");
        assert!(desk.is_shown("asked-question"));
        assert!(!desk.is_shown("asked-line"), "the row has its line already");
        let question = desk.cx.debug_bounds("asked-question").expect("it is open");
        assert!(
            question.top() < third.y && third.y < question.bottom(),
            "{question:?} beside {third:?}"
        );
        desk.keys("enter");
        assert_eq!(desk.answer(), answered("z", "way of the third lever"));
        assert!(desk.chosen().is_some_and(|row| row.starts_with("z &= c")));
        desk.keys("escape");
    }
}

#[gpui::test]
async fn space_shows_the_chosen_row_while_a_question_is_open(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, LEVERS, LEVER_NAMES).await;
    let second = lever(&mut desk, 1);
    desk.click(second);
    // As it is offered, and with its answer.
    for keys in ["?", "enter"] {
        desk.keys(keys);
        assert!(!desk.is_looking() && desk.is_shown("asked-question"));
        let answer = desk.answer();
        desk.hold_space();
        assert!(desk.is_looking(), "{keys}: the names of the row");
        assert!(!desk.is_shown("asked-question"), "{keys}: it steps aside");
        desk.let_go_of_space();
        assert!(!desk.is_looking());
        assert!(desk.is_shown("asked-question") && desk.is_asking());
        assert_eq!(desk.answer(), answer, "{keys}: it is there again");
        assert_eq!(desk.scrolled(), 0.);
    }
    // A tap is not to turn the page.
    desk.space(true);
    desk.space(false);
    desk.wait(Duration::from_secs(1));
    assert!(desk.is_asking() && !desk.is_looking());
    assert_eq!(desk.scrolled(), 0.);

    // Tab is for the names then, and Escape puts those away first.
    desk.hold_space();
    let answer = desk.answer();
    desk.keys("tab");
    assert_eq!(desk.answer(), answer, "it asks for no other sign");
    assert!(desk.is_looking());
    desk.keys("escape");
    desk.wait(Duration::from_secs(1));
    assert!(!desk.is_looking() && desk.is_asking());
    desk.let_go_of_space();
    assert!(desk.is_shown("asked-question"));
    desk.keys("escape");
    assert!(!desk.is_asking());

    // Enter has the names stay, and the question makes room for good.
    desk.keys("? enter");
    desk.hold_space();
    desk.keys("enter");
    desk.let_go_of_space();
    assert!(desk.is_looking() && !desk.is_asking());
}

#[gpui::test]
async fn a_typed_question_keeps_its_spaces(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, LEVERS, LEVER_NAMES).await;
    let second = lever(&mut desk, 1);
    desk.click(second);
    desk.keys("?");
    desk.write("a");
    desk.hold_space();
    assert!(!desk.is_looking());
    desk.let_go_of_space();
    desk.write("y");
    assert_eq!(desk.typed_so_far().as_deref(), Some("a y"));
}

#[gpui::test]
async fn the_agent_is_offered_for_a_row_with_a_question_open(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, LEVERS, NOTHING).await;
    let claude = StandIn::new(&mut desk);
    let second = lever(&mut desk, 1);
    desk.click(second);
    desk.keys("?");
    desk.hold_space();
    assert!(desk.is_shown("study-ask") && !desk.is_shown("asked-question"));
    desk.keys("enter");
    desk.let_go_of_space();
    assert_eq!((desk.stage(), claude.count()), (Some(Stage::Waiting), 1));
    assert_eq!(claude.waiting().0.about, crate::About::Row);
}

/// Nobody has asked to edit the formula that was clicked on.
#[gpui::test]
async fn a_formula_stays_drawn_when_one_goes_on_writing(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, LEVERS, LEVER_NAMES).await;
    let written = |desk: &mut Desk| {
        let note = desk.note.clone();
        let text = note.update(desk.cx, |note, cx| note.display_text(cx));
        text.contains("aligned")
    };
    let second = lever(&mut desk, 1);
    desk.click(second);
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.draw();
    assert!(!written(&mut desk), "after a click");
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.draw();
    let second = lever(&mut desk, 1);
    desk.click(second);
    desk.keys("? enter enter");
    desk.wait(Duration::from_secs(2));
    assert!(
        desk.text().contains("way of the second lever"),
        "it is kept"
    );
    desk.keys("escape");
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.draw();
    assert!(!written(&mut desk), "after an answer was kept");
}

#[gpui::test]
async fn scrolling_keeps_a_draft_without_marking_another_line(cx: &mut TestAppContext) {
    let source = format!("{NOTE}\n\n{}", "Read again.\n\n".repeat(50));
    let mut desk = Desk::open(cx, &source).await;
    let formula = desk.formula();
    desk.point_at(formula.center());
    desk.keys("?");
    desk.write("Q");
    desk.note.update_in(desk.cx, |note, window, cx| {
        note.set_scroll_position(point(0., 40.), window, cx);
    });
    desk.draw();
    assert_eq!(desk.typed_so_far().as_deref(), Some("Q"));
    assert!(!desk.is_shown("asked-line"));
}
