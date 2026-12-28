//! What must not be sent, and what must not be lost.

use markdown_live_preview::LayerOwner;
use pretty_assertions::assert_eq;

use super::{
    agent::{StandIn, says},
    row::{NOTHING, second_file},
    *,
};
use suzuri_study::BEFORE_YES;

/// Covers a step, or keeps the answers from view as an exam does.
fn keep_from_view(
    is_exam: bool,
    note: &Entity<Editor>,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    note.update(cx, |note, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let from = text.text().find("## Step 1").expect("the step");
        let anchor = |at| text.anchor_before(multi_buffer::MultiBufferOffset(at));
        if is_exam {
            let step = anchor(from)..anchor(text.len().0);
            markdown_live_preview::hide_on_page(note, vec![step], window, cx);
        } else {
            markdown_live_preview::set_page_layer(
                note,
                LayerOwner::Paper,
                Some(std::rc::Rc::new(CoversLaid)),
                cx,
            );
        }
    });
}

struct CoversLaid;

impl markdown_live_preview::PageLayer for CoversLaid {
    fn draw(
        &self,
        _: &editor::TextOverlayContext,
        _: &Entity<Editor>,
        _: &mut gpui::Window,
        _: &mut gpui::App,
    ) -> markdown_live_preview::LayerElements {
        Default::default()
    }

    fn keeps_from_view(&self, _: &Editor) -> bool {
        true
    }

    fn dismiss(&self, _: &mut gpui::Window, _: &mut gpui::App) -> bool {
        false
    }
}

/// A part can be covered while a question is open. The page closes it when it is drawn next, and
/// Enter may come before that.
async fn nothing_is_asked_before_the_page_is_drawn(is_exam: bool, cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    // What the agent said before would be there at once.
    desk.ask_the_unsaid();
    claude.reply(says("swing", "How fast it swings."));
    desk.draw();
    desk.keys("escape");
    for typed in [r"Q", r"\ddot{\theta}"] {
        let is_known = typed != "Q";
        desk.keys("?");
        if is_known {
            desk.keys("tab");
        } else {
            desk.write(typed);
            desk.keys("enter");
            assert_eq!(desk.stage(), Some(Stage::Offered), "Enter would ask");
            desk.wait(BEFORE_YES);
        }
        let (asked, note) = (desk.asked(), desk.note.clone());
        let is_open = desk.cx.update(|window, cx| {
            keep_from_view(is_exam, &note, window, cx);
            assert!(asked.read(cx).question.is_some(), "it is still open");
            assert!(asked.read(cx).is_kept_from_view(cx));
            asked.update(cx, |asked, cx| asked.confirm(window, cx));
            asked.read(cx).question.is_some()
        });
        assert!(!is_open, "it closes at once: {typed}");
        desk.wait(BEFORE_YES * 2);
        assert_eq!(claude.count(), 1, "{typed}");
        assert!(!desk.is_shown("asked-answer") && !desk.is_asking());

        // Nor why a row follows, by whichever way that comes.
        let row = desk.cx.update(|_, cx| {
            let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
            let at = snapshot.text().find("J \\").expect("the row");
            crate::page::thing_in(&note, &(at..at + 1), cx)
        });
        if let Some(row) = row {
            desk.cx
                .update(|window, cx| crate::asked::ask_about_row(&note, row, window, cx));
        }
        desk.wait(BEFORE_YES * 2);
        assert_eq!((desk.is_asking(), claude.count()), (false, 1));

        // All is there again.
        desk.cx.update(|window, cx| {
            note.update(cx, |note, cx| {
                markdown_live_preview::hide_on_page(note, Vec::new(), window, cx);
                markdown_live_preview::set_page_layer(note, LayerOwner::Paper, None, cx);
            })
        });
        desk.wait(Duration::from_secs(1));
        let formula = desk.formula();
        desk.point_at(formula.center());
    }
}

#[gpui::test]
async fn nothing_is_sent_of_a_step_that_is_covered_meanwhile(cx: &mut TestAppContext) {
    nothing_is_asked_before_the_page_is_drawn(false, cx).await;
}

#[gpui::test]
async fn nothing_is_sent_of_an_exam_that_begins_meanwhile(cx: &mut TestAppContext) {
    nothing_is_asked_before_the_page_is_drawn(true, cx).await;
}

/// A shared exam cover can close the question before the next Enter.
/// Even if it is still offered, nothing may leave the note.
async fn nothing_is_sent_once_it_is_covered_elsewhere(is_exam: bool, cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    let note = desk.note.clone();
    let other = desk.cx.update(|window, cx| {
        let buffer = note.read(cx).buffer().read(cx).as_singleton();
        let buffer = buffer.expect("one note");
        gpui::AppContext::new(cx, |cx| Editor::for_buffer(buffer, None, window, cx))
    });
    desk.ask_the_note();
    desk.wait(BEFORE_YES);
    assert_eq!(desk.stage(), Some(Stage::Offered));
    desk.cx
        .update(|window, cx| keep_from_view(is_exam, &other, window, cx));
    let asked = desk.asked();
    let (is_kept, is_open) = desk.cx.read(|cx| {
        let asked = asked.read(cx);
        (asked.is_kept_from_view(cx), asked.question.is_some())
    });
    assert!(is_kept, "the other view has covered the note");
    if !is_exam {
        assert!(is_open, "the question is still offered over a step");
    }
    desk.cx
        .update(|window, cx| asked.update(cx, |asked, cx| asked.enter(window, cx)));
    desk.cx.run_until_parked();
    assert_eq!(claude.count(), 0);
    desk.draw();
    assert!(!desk.is_asking(), "and it closes");
}

#[gpui::test]
async fn nothing_is_sent_when_a_step_is_covered_elsewhere(cx: &mut TestAppContext) {
    nothing_is_sent_once_it_is_covered_elsewhere(false, cx).await;
}

#[gpui::test]
async fn nothing_is_sent_when_an_exam_begins_elsewhere(cx: &mut TestAppContext) {
    nothing_is_sent_once_it_is_covered_elsewhere(true, cx).await;
}

#[gpui::test]
async fn an_answer_in_a_note_of_plain_words_is_not_lost(cx: &mut TestAppContext) {
    let words = "# Gate\n\nA gate swings on its hinge.\n\nThe hinge is made of brass.\n";
    let mut desk = Desk::open_with(cx, words, NOTHING).await;
    let claude = StandIn::new(&mut desk);
    let note = desk.note.clone();
    let at = desk.cx.update(|_, cx| {
        let drawn = note.read(cx).drawn_text().expect("it is drawn");
        let line = drawn.row_bounds(editor::display_map::DisplayRow(2));
        line.expect("the first line").center()
    });
    desk.point_at(at);
    desk.keys("?");
    desk.write("Q");
    desk.keys("enter");
    assert_eq!(desk.stage(), Some(Stage::Offered));
    desk.say_yes();
    let (question, reply) = claude.waiting();
    assert_eq!(question.row, "A gate swings on its hinge.");
    let text = "It is not in this note.";
    reply.send(says("nothing", text)).expect("the page waits");
    desk.draw();
    for _ in 0..2 {
        desk.keys("enter");
        assert_eq!(desk.kept_answer(), Some((None, false)));
        assert!(desk.is_shown("asked-answer") && desk.is_shown("asked-notice"));
        let asked = desk.asked();
        let notice = desk.cx.read(|cx| {
            let question = asked.read(cx).question.as_ref();
            question.and_then(|question| question.notice.clone())
        });
        assert_eq!(
            notice.as_deref(),
            Some("This line has no formula to keep it with.")
        );
    }
    let file = desk.fs.load(second_file()).await.expect("the second file");
    assert_eq!((desk.text().as_str(), file.as_str()), (words, NOTHING));
    // It is there again without asking.
    desk.keys("escape");
    desk.point_at(at + point(px(2.), px(0.)));
    desk.keys("?");
    desk.write("Q");
    desk.keys("enter enter");
    assert_eq!(
        (desk.kept_answer(), claude.count()),
        (Some((None, false)), 1)
    );
}

#[gpui::test]
async fn the_sheet_in_another_view_covers_what_would_be_sent(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let claude = StandIn::new(&mut desk);
    let note = desk.note.clone();
    let other = desk.cx.update(|window, cx| {
        let buffer = note
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .expect("a note");
        gpui::AppContext::new(cx, |cx| Editor::for_buffer(buffer, None, window, cx))
    });
    desk.ask_the_note();
    desk.wait(BEFORE_YES);
    desk.cx.update(|window, cx| {
        other.update(cx, |other, cx| {
            let text = other.buffer().read(cx).snapshot(cx);
            let at = text.text().find("J \\").expect("the row");
            let anchor = text.anchor_before(multi_buffer::MultiBufferOffset(at));
            markdown_live_preview::lay_sheet(other, anchor, window, cx);
            assert!(covered_from(other, cx).is_some());
        });
    });
    desk.keys("enter");
    let (asked, _) = claude.waiting();
    assert!(!asked.context.contains("stay."), "{asked:?}");
}

#[gpui::test]
async fn a_sign_itself_cannot_be_taken_from_under_a_sheet(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE).await;
    let _claude = StandIn::new(&mut desk);
    desk.ask_the_note();
    let asked = desk.asked();
    desk.cx.read(|cx| {
        let question = asked.read(cx).question.as_ref().expect("offered");
        let range = question.asked.as_ref().expect("a sign").range.clone();
        assert!(question.question_for_agent(&[range], &[]).is_none());
    });
}
