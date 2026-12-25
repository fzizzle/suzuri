//! An open question and the row that is chosen.

use pretty_assertions::assert_eq;

use super::*;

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
