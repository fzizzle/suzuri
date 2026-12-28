//! What is kept of the answers that differed, over a restart and past midnight.

use pretty_assertions::assert_eq;

use super::*;
use crate::{storage::ExamsDb, time::next_day};

const NOTE: &str = "\
# A rod

## Question 1

Find the length.

### Answer

It is namely long.

## Question 2

Find the width.

### Answer

It is namely wide.

## Question 3

Find the mass.
";
const LAST_ANSWER: &str = "
### Answer

It is namely heavy.
";

/// Begins an exam and goes to its first answer.
fn begin_answers(note: &Entity<Editor>, cx: &mut VisualTestContext) {
    begin(cx);
    for _ in 0..4 {
        tap("space", cx);
    }
    assert!(page(note, cx).contains("namely long"));
}

/// The questions that will be asked again, each with its day.
fn kept(cx: &mut VisualTestContext) -> Vec<(String, i64)> {
    let database = cx.update(|_, cx| ExamsDb::try_global(cx).expect("a database"));
    let kept = database.differed(path!("/notes/note.md").into());
    let kept = kept.expect("they are read").into_iter();
    let mut kept = kept
        .map(|kept| (kept.asked.line, kept.due_at))
        .collect::<Vec<_>>();
    kept.sort();
    kept
}

#[gpui::test]
async fn a_question_that_was_skipped_is_still_asked_again(cx: &mut TestAppContext) {
    let note = format!("{NOTE}{LAST_ANSWER}");
    let (desk, cx) = Desk::new(&[("note.md", &note)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin_answers(&note, cx);
    tap("down", cx);
    tap("tab", cx);
    tap("escape", cx);
    assert!(!takes_exam(&note, cx));

    begin_answers(&note, cx);
    click_words("exam-question-2", cx);
    desk.close(note, cx);
    let note = desk.open("note.md", cx).await;
    assert!(page(&note, cx).contains("namely heavy"));
    tap("tab", cx);
    let day = next_day(NOON as i64);
    let expected = ["## Question 2", "## Question 3"].map(|line| (line.to_string(), day));
    assert_eq!(kept(cx), expected);
}

#[gpui::test]
async fn a_mark_is_still_there_when_i_go_back_after_a_restart(cx: &mut TestAppContext) {
    let note = format!("{NOTE}{LAST_ANSWER}");
    let (desk, cx) = Desk::new(&[("note.md", &note)], cx).await;
    let note = desk.read("note.md", cx).await;
    let midnight = next_day(NOON as i64);
    let before = midnight as u64 - NOON - 10 * MINUTE;
    set_clock(before, cx);
    begin_answers(&note, cx);
    tap("tab", cx);
    click_words("exam-question-2", cx);
    desk.close(note, cx);

    set_clock(before + 20 * MINUTE, cx);
    let note = desk.open("note.md", cx).await;
    assert!(!is_drawn(DIFFERED, cx));
    click_words("exam-question-0", cx);
    assert!(page(&note, cx).contains("namely long"));
    assert!(is_drawn(DIFFERED, cx));
    assert_eq!(kept(cx), [("## Question 1".into(), midnight)]);
}

#[gpui::test]
async fn a_mark_after_midnight_leaves_the_day_of_the_one_before(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", NOTE)], cx).await;
    let note = desk.read("note.md", cx).await;
    let midnight = next_day(NOON as i64);
    let before = midnight as u64 - NOON - 10 * MINUTE;
    set_clock(before, cx);
    begin_answers(&note, cx);
    tap("tab", cx);
    set_clock(before + 20 * MINUTE, cx);
    tap("down", cx);
    tap("tab", cx);
    let expected = [
        ("## Question 1".into(), midnight),
        ("## Question 2".into(), next_day(midnight)),
    ];
    assert_eq!(kept(cx), expected);
}

#[gpui::test]
async fn a_mark_beside_an_answer_written_meanwhile_is_kept(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", NOTE)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin_answers(&note, cx);
    click_words("exam-question-2", cx);
    let path = Path::new(path!("/notes/note.md")).to_path_buf();
    let files = files(&desk, cx);
    let written = files.atomic_write(path, format!("{NOTE}{LAST_ANSWER}"));
    written.await.expect("the answer is written");
    wait(Duration::from_secs(1), cx);
    assert!(page(&note, cx).contains("namely heavy"));
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx));
    assert_eq!(kept(cx), [("## Question 3".into(), next_day(NOON as i64))]);
}
