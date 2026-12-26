//! The same keys under a cover, in an exam in the other column and at night.

use super::{
    agent::StandIn,
    chat::Chats,
    row::{NOTHING, ROWS},
    *,
};
use markdown_live_preview::{LayerOwner, has_page_layer, is_partly_off_page};
use pretty_assertions::assert_eq;
use suzuri_study::BEFORE_YES;

const EXAM: &str = "# Beam\n\n## Question 1\n\nWhat holds it up?\n\n### Step 1\n\nTwo walls.\n\n## Question 2\n\nHow long?\n\n### Step 1\n\nThree metres.";

async fn exam_beside(desk: &mut Desk<'_>) {
    desk.cx.dispatch_action(workspace::SplitRight::default());
    desk.draw();
    let path = Path::new(path!("/notes/Beam.md"));
    desk.fs.insert_file(path, EXAM.as_bytes().to_vec()).await;
    let workspace = desk
        .note
        .read_with(desk.cx, |note, _| note.workspace().expect("a workspace"));
    let other = workspace
        .update_in(desk.cx, |workspace, window, cx| {
            workspace.open_abs_path(path.to_path_buf(), OpenOptions::default(), window, cx)
        })
        .await
        .expect("open the other note")
        .downcast::<Editor>()
        .expect("a note");
    desk.draw();
    if !other.read_with(desk.cx, |note, _| {
        markdown_live_preview::reading::is_reading(note)
    }) {
        desk.cx.dispatch_action(ToggleReadingMode);
        desk.draw();
    }
    desk.cx.dispatch_action(suzuri_clock::AnExam);
    desk.draw();
    desk.keys("enter");
    let left = desk.note.clone();
    desk.cx
        .update(|window, cx| window.focus(&left.focus_handle(cx), cx));
    desk.draw();
    assert!(
        desk.has_keys() && other.read_with(desk.cx, |note, _| suzuri_clock::is_under_way(note))
    );
}

#[gpui::test]
async fn exam_beside_a_written_question(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    exam_beside(&mut desk).await;
    desk.ask_the_unsaid();
    assert_eq!(claude.count(), 0);
    assert!(!desk.is_asking());
}

#[gpui::test]
async fn exam_beside_a_chat(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let chats = Chats::new(&mut desk);
    exam_beside(&mut desk).await;
    let at = desk.formula().center();
    desk.point_at(at);
    desk.keys("? enter");
    desk.write("a");
    desk.say_yes();
    assert!(chats.take().is_empty());
}

#[gpui::test]
async fn exam_beside_a_space_offer(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, NOTHING).await;
    let claude = StandIn::new(&mut desk);
    exam_beside(&mut desk).await;
    desk.hold_on(1);
    let offered = desk.is_shown("study-ask");
    desk.keys("enter");
    assert_eq!((offered, claude.count()), (false, 0));
}

fn evening(desk: &mut Desk<'_>) {
    desk.cx.dispatch_action(suzuri_evening::GoodNight);
    desk.draw();
    assert!(
        desk.note
            .read_with(desk.cx, |note, _| has_page_layer(note, LayerOwner::Evening))
    );
}

// Even an Enter already on its way when the modal took focus must do nothing.
fn pending_enter(desk: &mut Desk<'_>) {
    let asked = desk.asked();
    desk.cx
        .update(|window, cx| asked.update(cx, |asked, cx| asked.enter(window, cx)));
    desk.draw();
}

#[gpui::test]
async fn good_night_over_a_written_question(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.ask_the_note();
    assert_eq!(desk.stage(), Some(Stage::Offered));
    desk.wait(BEFORE_YES);
    evening(&mut desk);
    pending_enter(&mut desk);
    assert_eq!(claude.count(), 0);
    assert!(!desk.is_asking());
}

#[gpui::test]
async fn good_night_over_a_chat(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let chats = Chats::new(&mut desk);
    let at = desk.formula().center();
    desk.point_at(at);
    desk.keys("? enter");
    desk.write("a");
    assert!(matches!(desk.stage(), Some(Stage::Chat(_))));
    desk.wait(BEFORE_YES);
    evening(&mut desk);
    pending_enter(&mut desk);
    assert!(chats.take().is_empty());
    assert!(!desk.is_asking());
}

#[gpui::test]
async fn good_night_over_a_space_offer(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, ROWS, NOTHING).await;
    let claude = StandIn::new(&mut desk);
    desk.hold_on(1);
    assert!(desk.is_shown("study-ask"));
    evening(&mut desk);
    desk.wait(Duration::from_secs(1));
    assert!(!desk.is_shown("study-ask"));
    desk.keys("enter");
    assert_eq!(claude.count(), 0);
}

#[gpui::test]
async fn shared_cover_in_a_second_column(cx: &mut TestAppContext) {
    let note = ROWS.replace(
        "A load pulls on it.",
        "## Question 1\n\nA load pulls on it.\n\n### Step 1\n\nBalance the spring.",
    );
    let mut desk = Desk::open_with(cx, &note, NOTHING).await;
    let claude = StandIn::new(&mut desk);
    let chats = Chats::new(&mut desk);
    desk.cx.dispatch_action(workspace::SplitRight::default());
    desk.draw();
    let first = desk.note.clone();
    desk.note = desk.focused_note();
    assert_ne!(desk.note, first);
    if !desk.is_read() {
        desk.cx.dispatch_action(ToggleReadingMode);
        desk.draw();
    }
    let at = desk.formula().center();
    desk.click(at);
    desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
    desk.draw();
    desk.note = first.clone();
    desk.cx
        .update(|window, cx| window.focus(&first.focus_handle(cx), cx));
    desk.draw();
    assert!(first.read_with(desk.cx, |note, _| is_partly_off_page(note)));
    desk.keys("? enter");
    desk.write("a");
    desk.say_yes();
    desk.space(true);
    desk.wait(Duration::from_secs(1));
    assert!(!desk.is_asking() && !desk.is_shown("study-ask"));
    desk.keys("enter");
    assert_eq!(claude.count(), 0);
    assert!(chats.take().is_empty());
}

#[gpui::test]
async fn a_sheet_keeps_a_chat_from_the_project(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let chats = Chats::new(&mut desk);
    let at = desk.formula().center();
    desk.point_at(at);
    desk.keys("? enter");
    desk.write("a");
    assert!(matches!(desk.stage(), Some(Stage::Chat(_))));
    desk.wait(BEFORE_YES);
    desk.note.update_in(desk.cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let start = text.text().find("J \\").expect("the formula");
        let anchor = text.anchor_before(multi_buffer::MultiBufferOffset(start));
        markdown_live_preview::lay_sheet(note, anchor, window, cx);
        assert!(covered_from(note, cx).is_some());
    });
    pending_enter(&mut desk);
    assert!(chats.take().is_empty());
}

fn activate(desk: &mut Desk<'_>) {
    let note = desk.note.clone();
    desk.cx.update(|window, cx| {
        window.activate_window();
        window.focus(&note.focus_handle(cx), cx);
    });
    desk.draw();
    assert!(desk.cx.update(|window, _| window.is_window_active()));
}

#[gpui::test]
async fn an_exam_in_another_window_keeps_help_away_until_it_ends(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    desk.fs
        .insert_file(Path::new(path!("/notes/Beam.md")), EXAM.as_bytes().to_vec())
        .await;
    let mut app = desk.cx.cx.clone();
    let mut other = Desk::window(&mut app, desk.fs.clone(), "Beam.md").await;
    other.cx.dispatch_action(suzuri_clock::AnExam);
    other.draw();
    other.keys("enter");
    assert!(
        other
            .note
            .read_with(other.cx, |note, _| suzuri_clock::is_under_way(note))
    );
    activate(&mut desk);
    desk.ask_the_unsaid();
    assert_eq!(claude.count(), 0);
    assert!(!desk.is_asking());
    activate(&mut other);
    other.keys("escape escape");
    assert!(
        !other
            .note
            .read_with(other.cx, |note, _| suzuri_clock::is_under_way(note))
    );
    activate(&mut desk);
    assert!(desk.cx.read(|cx| !suzuri_study::exam_in_progress(cx)));
    // A named sign answers locally. Ask for one the note does not know.
    desk.keys("?");
    desk.write("Q");
    desk.keys("enter");
    assert_eq!(desk.stage(), Some(Stage::Offered));
    desk.say_yes();
    assert_eq!(claude.count(), 1);
}

#[gpui::test]
async fn a_sheet_over_a_separate_buffer_of_the_same_file(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    let mut app = desk.cx.cx.clone();
    let mut other = Desk::window(&mut app, desk.fs.clone(), "Swing.md").await;
    other.cx.dispatch_action(markdown_live_preview::ToggleSheet);
    other.draw();
    assert!(
        other
            .note
            .read_with(other.cx, |note, _| markdown_live_preview::sheet_is_laid(
                note
            ))
    );
    assert!(
        !desk
            .note
            .read_with(desk.cx, |note, _| markdown_live_preview::sheet_is_laid(
                note
            ))
    );
    activate(&mut desk);
    desk.ask_the_unsaid();
    assert_eq!(claude.count(), 0);
}

#[gpui::test]
async fn a_sheet_over_another_note_in_the_chat_folder(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let chats = Chats::new(&mut desk);
    desk.fs
        .insert_file(Path::new(path!("/notes/Beam.md")), EXAM.as_bytes().to_vec())
        .await;
    let mut app = desk.cx.cx.clone();
    let mut other = Desk::window(&mut app, desk.fs.clone(), "Beam.md").await;
    other.cx.dispatch_action(markdown_live_preview::ToggleSheet);
    other.draw();
    assert!(
        other
            .note
            .read_with(other.cx, |note, _| markdown_live_preview::sheet_is_laid(
                note
            ))
    );
    activate(&mut desk);
    let at = desk.formula().center();
    desk.point_at(at);
    desk.keys("? enter");
    desk.write("a");
    desk.say_yes();
    assert!(chats.take().is_empty());
}
