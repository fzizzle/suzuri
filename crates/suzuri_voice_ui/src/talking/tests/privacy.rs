//! Recognition can finish after the page changes, without another key.

use super::*;
use markdown_live_preview::{LayerOwner, has_page_layer, reading::ToggleReadingMode};
use pretty_assertions::assert_eq;
use suzuri_voice::talk::Input;

async fn listening(cx: &mut TestAppContext) -> Desk<'_> {
    let mut desk = Desk::aloud(cx).await;
    desk.cx.update(|_, cx| {
        let keys = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        );
        cx.bind_keys(keys.expect("the shipped keys"));
    });
    desk.note = desk.desk.open_text("Beam.md", EXAM, desk.cx).await;
    desk.cx.dispatch_action(ToggleReadingMode);
    for _ in 0..6 {
        draw(desk.cx);
    }
    desk.start_aloud();
    desk
}

fn finish_speaking(desk: &mut Desk<'_>) {
    let driver = desk.driver();
    driver.update(desk.cx, |talk, cx| {
        talk.handle(Input::SpeechStarted, cx);
        talk.handle(
            Input::Heard {
                text: "Why?".into(),
                language: Language::English,
                goes_on: false,
            },
            cx,
        );
    });
    desk.wait(2);
}

#[gpui::test]
async fn speech_without_a_cover_reaches_the_stand_in(cx: &mut TestAppContext) {
    let mut desk = listening(cx).await;
    finish_speaking(&mut desk);
    assert_eq!((desk.sessions(), desk.questions()), (1, 1));
}

#[gpui::test]
async fn good_night_over_a_spoken_question(cx: &mut TestAppContext) {
    let mut desk = listening(cx).await;
    desk.cx.dispatch_action(suzuri_evening::GoodNight);
    draw(desk.cx);
    assert!(
        desk.note
            .read_with(desk.cx, |note, _| has_page_layer(note, LayerOwner::Evening))
    );
    finish_speaking(&mut desk);
    assert_eq!((desk.sessions(), desk.questions()), (0, 0));
    let said = Some("No help under the Good Night sheet.");
    assert_eq!(desk.notice().as_deref(), said);
    // The page is dark, so it is still there when the reader comes back.
    desk.wait(600);
    assert_eq!(desk.notice().as_deref(), said);
    desk.write("Why?");
    assert_eq!(desk.sessions(), 0);
    assert_eq!(desk.notice().as_deref(), said);
}

#[gpui::test]
async fn exam_beside_a_spoken_question(cx: &mut TestAppContext) {
    let mut desk = listening(cx).await;
    let left = desk.active_pane();
    desk.split();
    let exam = desk.desk.open_text("Other beam.md", EXAM, desk.cx).await;
    desk.cx
        .update(|window, cx| window.focus(&exam.focus_handle(cx), cx));
    if !exam.read_with(desk.cx, |note, _| {
        markdown_live_preview::reading::is_reading(note)
    }) {
        desk.cx.dispatch_action(ToggleReadingMode);
    }
    assert!(exam.read_with(desk.cx, |note, _| {
        markdown_live_preview::reading::is_reading(note)
    }));
    for _ in 0..6 {
        draw(desk.cx);
    }
    desk.cx.dispatch_action(suzuri_clock::AnExam);
    draw(desk.cx);
    desk.cx.simulate_keystrokes("enter");
    draw(desk.cx);
    desk.go_to(&left);
    assert!(exam.read_with(desk.cx, |note, _| suzuri_clock::is_under_way(note)));
    finish_speaking(&mut desk);
    assert_eq!((desk.sessions(), desk.questions()), (0, 0));
    assert_eq!(desk.notice().as_deref(), Some("No help during an exam."));
}

#[gpui::test]
async fn a_question_aloud_goes_on_under_a_cover_in_a_second_column(cx: &mut TestAppContext) {
    let mut desk = listening(cx).await;
    let left = desk.active_pane();
    let first = desk.note.clone();
    desk.split();
    desk.note = desk.desk.open("Beam.md", desk.cx).await;
    assert_ne!(desk.note, first);
    if !desk.note.read_with(desk.cx, |note, _| {
        markdown_live_preview::reading::is_reading(note)
    }) {
        desk.cx.dispatch_action(ToggleReadingMode);
        draw(desk.cx);
    }
    desk.put_cursor("Step 1");
    desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
    for _ in 0..6 {
        draw(desk.cx);
    }
    desk.go_to(&left);
    desk.note = first;
    assert!(desk.note.read_with(
        desk.cx,
        |note, _| markdown_live_preview::is_partly_off_page(note)
    ));
    finish_speaking(&mut desk);
    assert_eq!((desk.sessions(), desk.questions()), (1, 1));
    let question = desk.asked().pop().expect("a question").1;
    let sent = format!("{}{question}", text_of(&desk.session().opening.message));
    assert!(
        sent.contains("Covered: line") && !sent.contains("namely-2"),
        "{sent}"
    );
}

#[gpui::test]
async fn a_spoken_question_does_not_send_the_sheet(cx: &mut TestAppContext) {
    let mut desk = listening(cx).await;
    desk.put_cursor("What holds");
    desk.cx.dispatch_action(ToggleSheet);
    draw(desk.cx);
    assert!(
        desk.note
            .read_with(desk.cx, |note, _| markdown_live_preview::sheet_is_laid(
                note
            ))
    );
    finish_speaking(&mut desk);
    let opening = text_of(&desk.session().opening.message);
    assert!(
        !opening.contains("namely-2") && opening.contains("What holds"),
        "{opening}"
    );
    let question = desk.asked().pop().expect("a question").1;
    assert!(
        question.contains("Covered: line") && !question.contains("namely-2"),
        "{question}"
    );
    desk.answer("Because.\n");
    desk.change("namely-2", "hidden-edit");
    desk.write("And now?");
    let question = desk.asked().pop().expect("the next question").1;
    assert!(!question.contains("hidden-edit"), "{question}");
}
