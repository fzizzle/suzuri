//! Recognition can finish after the page changes, without another key.

use super::*;
use markdown_live_preview::{LayerOwner, has_page_layer, reading::ToggleReadingMode};
use pretty_assertions::assert_eq;
use project::Project;
use suzuri_voice::talk::Input;
use workspace::MultiWorkspace;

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

/// A window opened on the note alone, which has its own copy of the text.
async fn window_on_the_note(desk: &mut Desk<'_>) -> (Entity<Editor>, VisualTestContext) {
    let path = path!("/notes/Cooling.md");
    let files = desk.desk.file_system.clone();
    let project = Project::test(files, [path.as_ref()], desk.cx).await;
    project.read_with(desk.cx, |project, _| {
        project.languages().add(language::markdown_lang())
    });
    let window = desk
        .cx
        .add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let mut there = VisualTestContext::from_window(window.into(), &desk.cx.cx);
    let workspace = window
        .read_with(&there, |root, _| root.workspace().clone())
        .expect("the window is there");
    let opened = workspace.update_in(&mut there, |workspace, window, cx| {
        workspace.open_abs_path(path.into(), workspace::OpenOptions::default(), window, cx)
    });
    let note = opened.await.expect("it opens").downcast::<Editor>();
    draw(&mut there);
    (note.expect("in an editor"), there)
}

#[gpui::test]
async fn good_night_in_a_window_of_another_folder(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let (other, mut there) = window_on_the_note(&mut desk).await;
    there.dispatch_action(suzuri_evening::GoodNight);
    draw(&mut there);
    assert!(other.read_with(&there, |note, _| has_page_layer(note, LayerOwner::Evening)));

    desk.write("Why?");
    assert_eq!(desk.sessions(), 0);
    let said = Some("No help under the Good Night sheet.");
    assert_eq!(desk.notice().as_deref(), said);
}

/// The answer is drawn where the talk runs, so it has to run where it was asked.
#[gpui::test]
async fn a_question_in_a_window_of_another_folder_moves_the_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("Why?");
    desk.wait(2);
    assert_eq!(desk.sessions(), 1);

    let (other, mut there) = window_on_the_note(&mut desk).await;
    desk.desk.update_view(&mut there, |view, _, cx| {
        view.write(&other, "And here?".into(), cx)
    });
    assert_eq!(desk.sessions(), 2);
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
