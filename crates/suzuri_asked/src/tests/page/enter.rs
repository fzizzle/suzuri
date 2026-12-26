//! Nothing of a note goes to Claude before Enter says yes, however the question was asked.

use pretty_assertions::assert_eq;

use super::{
    agent::{StandIn, says},
    *,
};
use crate::AskHere;

/// Whoever reads the offer has had the time to.
const A_WHILE: Duration = Duration::from_secs(10);
const QUIET: &str = r#"{"study": 1}"#;
/// Nothing says what the letters are, nor why a row follows.
const ROWS: &str = "# Swing\n\nBalance $m a$ on it:\n\n$$\nm \\cdot a = q\n$$\n\nThen:\n\n$$\na = q / m\n$$\n\nThat is all.\n";

impl Desk<'_> {
    fn hold_enter(&mut self, is_first: bool, is_told: bool) {
        self.cx.update(|window, cx| {
            let event = KeyDownEvent {
                keystroke: Keystroke::parse("enter").expect("a key"),
                is_held: !is_first && is_told,
                prefer_character_input: false,
            };
            window.dispatch_event(PlatformInput::KeyDown(event), cx);
        });
        self.draw();
    }

    fn letter(&mut self) -> Point<Pixels> {
        let formula = self.formula();
        point(formula.left() + px(4.), formula.center().y)
    }
}

#[derive(Clone, Copy, Debug)]
enum Way {
    Key,
    KeyAndTab,
    KeyAndTyped,
    KeyAndTypedUnknown,
    Command,
    Click,
    ClickOnChosen,
    DoubleClick,
    DoubleClickOnChosen,
    ClickInText,
    Row,
}

/// Asks in one of the ways, up to where the note has no answer.
fn ask(desk: &mut Desk, way: Way) {
    let letter = desk.letter();
    match way {
        Way::Key | Way::KeyAndTab | Way::KeyAndTyped | Way::KeyAndTypedUnknown => {
            desk.point_at(letter);
            desk.keys("?");
            match way {
                Way::KeyAndTab => desk.keys("tab"),
                Way::KeyAndTyped => desk.write("q"),
                Way::KeyAndTypedUnknown => desk.write("Z"),
                _ => {}
            }
            desk.keys("enter");
        }
        // As Ctrl+P and the menus do it.
        Way::Command => {
            desk.point_at(letter);
            desk.cx.dispatch_action(AskHere);
            desk.draw();
            desk.keys("enter");
        }
        Way::Click => desk.click_sign(letter),
        Way::ClickOnChosen => {
            desk.click(letter);
            desk.wait(A_WHILE);
            desk.click(letter);
        }
        Way::DoubleClick => desk.double_click(letter),
        Way::DoubleClickOnChosen => {
            desk.click(letter);
            desk.wait(A_WHILE);
            desk.double_click(letter);
        }
        Way::ClickInText => {
            let place = desk
                .cx
                .debug_bounds("mdlp-formula-m a")
                .expect("it is in sight");
            desk.click_sign(point(place.left() + px(4.), place.center().y));
        }
        Way::Row => {
            desk.click(letter);
            desk.space(true);
            desk.wait(Duration::from_secs(1));
            assert!(desk.is_shown("study-ask"), "Enter would ask");
        }
    }
}

#[gpui::test]
async fn nothing_is_handed_over_before_enter_by_the_key(cx: &mut TestAppContext) {
    nothing_is_handed_over_before_enter(&[Way::Key, Way::KeyAndTab, Way::KeyAndTyped], cx).await;
}

#[gpui::test]
async fn nothing_is_handed_over_before_enter_by_command(cx: &mut TestAppContext) {
    nothing_is_handed_over_before_enter(&[Way::KeyAndTypedUnknown, Way::Command, Way::Row], cx)
        .await;
}

#[gpui::test]
async fn nothing_is_handed_over_before_enter_by_a_click(cx: &mut TestAppContext) {
    let ways = [Way::Click, Way::ClickOnChosen, Way::ClickInText];
    nothing_is_handed_over_before_enter(&ways, cx).await;
}

#[gpui::test]
async fn nothing_is_handed_over_before_enter_by_a_double_click(cx: &mut TestAppContext) {
    let ways = [Way::DoubleClick, Way::DoubleClickOnChosen];
    nothing_is_handed_over_before_enter(&ways, cx).await;
}

async fn nothing_is_handed_over_before_enter(ways: &[Way], cx: &mut TestAppContext) {
    for way in ways.iter().copied() {
        let mut cx = cx.clone();
        let mut desk = Desk::open_with(&mut cx, ROWS, QUIET).await;
        let claude = StandIn::new(&mut desk);
        // Escape and a click elsewhere leave it.
        for leaves in ["escape", "click"] {
            ask(&mut desk, way);
            desk.wait(A_WHILE);
            assert_eq!(claude.count(), 0, "{way:?}");
            let is_row = matches!(way, Way::Row);
            if !is_row {
                assert!(desk.is_shown("asked-silent"), "{way:?}: it is offered");
            }
            match leaves {
                "escape" => desk.keys("escape"),
                _ => {
                    let formula = desk.formula();
                    desk.click(point(formula.left() + px(4.), formula.top() - px(60.)));
                }
            }
            if is_row {
                desk.space(false);
            }
            desk.wait(A_WHILE);
            assert!(!desk.is_asking(), "{way:?} {leaves}");
            assert_eq!(claude.count(), 0, "{way:?} {leaves}");
            desk.keys("escape");
            desk.wait(A_WHILE);
        }

        // Enter sends once, also when it is pressed again and again.
        ask(&mut desk, way);
        desk.wait(A_WHILE);
        desk.keys("enter");
        assert_eq!(claude.count(), 1, "{way:?}");
        desk.space(false);
        for _ in 0..3 {
            desk.keys("enter");
            desk.wait(A_WHILE);
        }
        assert_eq!(claude.count(), 1, "{way:?}");
        claude.reply(says("mass", "How heavy it is."));
        desk.draw();
        assert!(desk.is_shown("asked-by-agent"), "{way:?}");
        assert_eq!(claude.count(), 1, "{way:?}");
        assert_eq!(desk.text(), ROWS);
    }
}

/// The key that asked the note goes on to repeat. Not every system tells that it does.
#[gpui::test]
async fn an_enter_that_is_held_down_sends_nothing(cx: &mut TestAppContext) {
    for is_told in [true, false] {
        for way in [Way::Key, Way::Row] {
            let mut cx = cx.clone();
            let mut desk = Desk::open_with(&mut cx, ROWS, QUIET).await;
            let claude = StandIn::new(&mut desk);
            let letter = desk.letter();
            if matches!(way, Way::Row) {
                desk.click(letter);
                desk.space(true);
                desk.wait(Duration::from_millis(200));
                assert!(desk.is_shown("study-ask"));
            } else {
                desk.point_at(letter);
                desk.keys("?");
            }
            desk.hold_enter(true, is_told);
            desk.wait(Duration::from_millis(600));
            for _ in 0..60 {
                desk.hold_enter(false, is_told);
                desk.wait(Duration::from_millis(33));
            }
            assert_eq!(claude.count(), 0, "{way:?} {is_told}");
            desk.keys("enter");
            desk.wait(A_WHILE);
            assert_eq!(claude.count(), 0, "{way:?}: it was only let go of");
            desk.keys("enter");
            assert_eq!(claude.count(), 1, "{way:?}: and this one is meant");
            desk.space(false);
        }
    }
}

#[gpui::test]
async fn an_enter_that_was_on_its_way_sends_nothing(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    let claude = StandIn::new(&mut desk);
    let letter = desk.letter();
    desk.point_at(letter);
    // Some of these are pressed before the note is read.
    desk.keys("? enter enter enter");
    desk.wait(Duration::from_millis(300));
    desk.keys("enter");
    desk.wait(Duration::from_millis(300));
    desk.keys("enter");
    desk.wait(A_WHILE);
    assert_eq!(claude.count(), 0);
    desk.keys("escape");

    desk.click(letter);
    desk.space(true);
    desk.wait(Duration::from_millis(200));
    assert!(desk.is_shown("study-ask"));
    desk.keys("enter");
    desk.wait(A_WHILE);
    assert_eq!((claude.count(), desk.is_asking()), (0, false));
    desk.space(false);
}

/// In the writing view the note has the keys, and Enter is a new line.
#[gpui::test]
async fn enter_in_the_writing_view_only_writes(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    let claude = StandIn::new(&mut desk);
    ask(&mut desk, Way::Key);
    desk.wait(A_WHILE);
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.draw();
    assert!(!desk.is_asking());
    let note = desk.note.clone();
    desk.cx.update(|window, cx| {
        let focus = note.focus_handle(cx);
        window.focus(&focus, cx);
    });
    desk.draw();
    for _ in 0..3 {
        desk.keys("enter");
        desk.wait(A_WHILE);
    }
    assert_eq!(claude.count(), 0);
    assert_eq!(desk.text().len(), ROWS.len() + 3);
}

#[gpui::test]
async fn a_held_key_from_elsewhere_never_confirms_an_offer(cx: &mut TestAppContext) {
    for way in [Way::Click, Way::Row] {
        let mut cx = cx.clone();
        let mut desk = Desk::open_with(&mut cx, ROWS, QUIET).await;
        let claude = StandIn::new(&mut desk);
        ask(&mut desk, way);
        desk.wait(A_WHILE);
        desk.hold_enter(false, true);
        desk.wait(A_WHILE);
        assert_eq!(claude.count(), 0, "{way:?}");
    }
}

#[gpui::test]
async fn an_inactive_window_cannot_consent(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    let claude = StandIn::new(&mut desk);
    ask(&mut desk, Way::Click);
    desk.wait(A_WHILE);
    desk.cx.deactivate_window();
    desk.draw();
    assert!(!desk.cx.update(|window, _| window.is_window_active()));
    desk.keys("enter");
    assert_eq!(claude.count(), 0);
}

/// The click can be the one that brings the window to the front.
#[gpui::test]
async fn a_click_in_an_inactive_window_still_gets_the_offer(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    let claude = StandIn::new(&mut desk);
    desk.cx.deactivate_window();
    desk.draw();
    ask(&mut desk, Way::Click);
    assert_eq!(desk.stage(), Some(Stage::Offered));
    desk.wait(A_WHILE);
    desk.keys("enter");
    assert_eq!(claude.count(), 0);
    desk.cx.update(|window, _| window.activate_window());
    desk.draw();
    desk.say_yes();
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn enabling_claude_does_not_consent_to_a_question(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    ask(&mut desk, Way::Click);
    desk.wait(A_WHILE);
    assert_eq!(desk.stage(), Some(Stage::Silent));
    let claude = StandIn::new(&mut desk);
    desk.keys("enter");
    assert_eq!(claude.count(), 0);
    assert_eq!(desk.stage(), Some(Stage::Offered));
    desk.say_yes();
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn one_offer_at_the_foot_and_beside_the_row(cx: &mut TestAppContext) {
    for width in [1252., 520.] {
        let mut cx = cx.clone();
        let mut desk = Desk::open_with(&mut cx, ROWS, QUIET).await;
        let _claude = StandIn::new(&mut desk);
        desk.cx.simulate_resize(size(px(width), px(420.)));
        desk.draw();
        ask(&mut desk, Way::Row);
        let line = desk.cx.debug_bounds("study-nothing").expect("line");
        let offer = desk.cx.debug_bounds("study-ask").expect("offer");
        // The foot adds 12 and 16 pixels of padding and a one pixel rule.
        let padding = if width < 600. { px(29.) } else { px(0.) };
        assert_eq!(line.size.height, offer.size.height + padding, "{width}");
        assert!(offer.bottom() <= px(420.) && offer.right() <= px(width));
    }
}

#[gpui::test]
async fn a_quick_enter_has_a_visible_answer(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    let claude = StandIn::new(&mut desk);
    ask(&mut desk, Way::Click);
    desk.wait(Duration::from_millis(300));
    desk.keys("enter");
    assert_eq!(claude.count(), 0);
    let asked = desk.asked();
    let words = desk.cx.read(|cx| {
        asked
            .read(cx)
            .question
            .as_ref()
            .and_then(|q| q.texts.answer.as_ref())
            .expect("offer")
            .word_count()
    });
    assert!(words > 3);
    assert!(!desk.is_shown("asked-notice"));
    desk.wait(Duration::from_millis(450));
    desk.keys("enter");
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn enter_in_the_command_palette_does_not_confirm_a_question(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    let claude = StandIn::new(&mut desk);
    ask(&mut desk, Way::Click);
    desk.wait(A_WHILE);
    desk.cx
        .dispatch_action(zed_actions::command_palette::Toggle);
    desk.draw();
    assert!(!desk.is_asking());
    desk.write("toggle sheet");
    desk.keys("enter");
    assert_eq!(claude.count(), 0);
}

#[gpui::test]
async fn a_retry_and_a_new_question_go_once_each(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_unsaid();
    claude.reply(Err(suzuri_claude::Problem::Offline));
    desk.draw();
    desk.say_yes();
    desk.keys("enter enter");
    desk.wait(A_WHILE);
    assert_eq!(claude.count(), 2);
    let (_, reply) = claude.waiting();
    desk.keys("?");
    desk.write("Z");
    desk.keys("enter enter");
    assert!(reply.is_canceled());
    assert_eq!(claude.count(), 2);
    desk.say_yes();
    desk.keys("enter enter");
    assert_eq!(claude.count(), 3);
}

#[gpui::test]
async fn enter_in_a_table_cell_does_not_confirm_a_question(cx: &mut TestAppContext) {
    let note = format!("{ROWS}\n| a | b |\n| - | - |\n| 1 | 2 |\n");
    let mut desk = Desk::open_with(cx, &note, QUIET).await;
    let claude = StandIn::new(&mut desk);
    ask(&mut desk, Way::Click);
    desk.wait(A_WHILE);
    desk.cx.dispatch_action(ToggleReadingMode);
    desk.draw();
    let cell = desk.cx.debug_bounds("mdlp-cell-0-0").expect("a table cell");
    desk.click(cell.center());
    desk.write("Q");
    desk.keys("enter");
    assert!(desk.text().contains("Q"));
    assert_eq!(claude.count(), 0);
}

#[gpui::test]
async fn only_the_words_of_an_offer_ask(cx: &mut TestAppContext) {
    for width in [700., 1280.] {
        let mut cx = cx.clone();
        let mut desk = Desk::open_with(&mut cx, ROWS, QUIET).await;
        let claude = StandIn::new(&mut desk);
        desk.cx.simulate_resize(size(px(width), px(900.)));
        desk.draw();
        ask(&mut desk, Way::Click);
        desk.wait(A_WHILE);
        let offer = desk.cx.debug_bounds("asked-silent").expect("the offer");
        let beside = point(offer.right() - px(2.), offer.center().y);
        desk.click(beside);
        assert_eq!(claude.count(), 0);
        assert!(!desk.is_asking());
        let letter = desk.letter();
        if desk.chosen().is_none() {
            desk.click(letter);
        }
        desk.click(letter);
        desk.wait(A_WHILE);
        let offer = desk.cx.debug_bounds("asked-silent").expect("the offer");
        desk.click(point(offer.left() + px(12.), offer.top() + px(8.)));
        assert_eq!(claude.count(), 1, "{width}");
        assert_eq!(desk.stage(), Some(Stage::Waiting));
        assert_eq!(desk.text(), ROWS);
    }
}

#[gpui::test]
async fn the_same_offer_on_a_row_can_be_clicked(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    let claude = StandIn::new(&mut desk);
    desk.cx.deactivate_window();
    desk.draw();
    ask(&mut desk, Way::Row);
    desk.wait(A_WHILE);
    let offer = desk.cx.debug_bounds("study-ask").expect("the row's offer");
    desk.click(point(offer.left() + px(10.), offer.center().y));
    assert_eq!(claude.count(), 1);
    desk.space(false);
    assert_eq!(desk.text(), ROWS);
}

#[gpui::test]
async fn clicks_offer_chat_before_opening_it_and_keep_only_on_request(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    let claude = StandIn::new(&mut desk);
    let chats = super::chat::Chats::new(&mut desk);
    ask(&mut desk, Way::Click);
    desk.say_yes();
    claude.reply(says("mass", "How heavy it is."));
    desk.cx.deactivate_window();
    desk.draw();
    let offer = desk.cx.debug_bounds("asked-chat").expect("the offer");
    desk.click(offer.center());
    assert!(matches!(desk.stage(), Some(Stage::Chat(_))));
    assert!(chats.take().is_empty());
    desk.wait(A_WHILE);
    let line = desk
        .cx
        .debug_bounds("asked-silent")
        .expect("the folder warning");
    desk.click(point(line.left() + px(8.), line.top() + px(8.)));
    assert_eq!(chats.take().len(), 1);
    assert!(!desk.is_asking());
    let letter = desk.letter();
    desk.click(letter);
    assert_eq!(
        desk.stage(),
        super::agent::agent("mass", "How heavy it is.")
    );
    let keep = desk.cx.debug_bounds("asked-keep").expect("keep it");
    desk.click(keep.center());
    let saved = desk
        .fs
        .load(Path::new(path!("/notes/Swing.study")))
        .await
        .expect("the second file");
    assert_eq!(crate::keep::entries(&saved).len(), 1);
    assert_eq!(claude.count(), 1);
    assert!(chats.take().is_empty());
    assert_eq!(desk.text(), ROWS);
}

/// The offer is one thing to click, and has no holes between its words.
#[gpui::test]
async fn a_click_between_two_words_of_the_offer_takes_it(cx: &mut TestAppContext) {
    for beside in [-1., 1., 2.] {
        let mut cx = cx.clone();
        let mut desk = Desk::open_with(&mut cx, ROWS, QUIET).await;
        let claude = StandIn::new(&mut desk);
        ask(&mut desk, Way::Click);
        desk.say_yes();
        claude.reply(says("mass", "How heavy it is."));
        desk.wait(A_WHILE);
        let word = desk.cx.debug_bounds("asked-keep").expect("keep it");
        desk.click(point(word.right() + px(beside), word.center().y));
        let saved = desk.fs.load(Path::new(path!("/notes/Swing.study"))).await;
        let saved = saved.expect("the second file");
        assert_eq!(crate::keep::entries(&saved).len(), 1, "{beside}");
    }
}

#[gpui::test]
async fn the_answer_itself_cannot_give_consent(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, QUIET).await;
    let claude = StandIn::new(&mut desk);
    let chats = super::chat::Chats::new(&mut desk);
    ask(&mut desk, Way::Click);
    desk.say_yes();
    claude.reply(says("mass", "Enter keeps it, A offers a chat."));
    desk.draw();
    let answer = desk.cx.debug_bounds("asked-answer").expect("the answer");
    desk.click(point(answer.left() + px(6.), answer.top() + px(8.)));
    assert!(!desk.is_asking());
    assert!(chats.take().is_empty());
    assert_eq!(claude.count(), 1);
    let file = desk
        .fs
        .load(Path::new(path!("/notes/Swing.study")))
        .await
        .expect("the second file");
    assert_eq!(file, QUIET);
    assert_eq!(desk.text(), ROWS);
}

#[gpui::test]
async fn an_offer_can_be_clicked_without_a_keyboard(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(
        cx,
        "The letter $q$.\n\n> [!note] Measurements\n> Take $x$ and $y$.\n",
        QUIET,
    )
    .await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(false));
    desk.cx.deactivate_window();
    desk.draw();
    let claude = StandIn::new(&mut desk);
    let at = desk
        .cx
        .debug_bounds("mdlp-formula-q")
        .expect("the letter")
        .center();
    desk.click_sign(at);
    desk.wait(A_WHILE);
    assert!(!desk.cx.update(|window, _| window.is_window_active()));
    desk.keys("enter");
    let at = desk
        .cx
        .debug_bounds("asked-confirm")
        .expect("the offer")
        .center();
    desk.point_at(at);
    desk.cx
        .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    desk.wait(Duration::from_millis(80));
    assert_eq!(claude.count(), 0);
    desk.cx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    desk.draw();
    assert_eq!(claude.count(), 1);
}
