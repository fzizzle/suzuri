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
    // A mark here writes nothing about a question that has not been on the page since.
    tap("tab", cx);
    let expected = [
        ("## Question 1".into(), midnight),
        ("## Question 3".into(), next_day(midnight)),
    ];
    assert_eq!(kept(cx), expected);
    click_words("exam-question-0", cx);
    assert!(page(&note, cx).contains("namely long"));
    assert!(is_drawn(DIFFERED, cx));
    assert_eq!(kept(cx), expected);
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

/// Goes to these questions, of which the last has no answer yet. It is written while the note is
/// closed, and shows once it is asked for.
async fn write_while_closed(
    before: &str,
    ways: &[&'static str],
    question: &str,
    answer: &str,
    cx: &mut TestAppContext,
) {
    let (desk, cx) = Desk::new(&[("note.md", before)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin_answers(&note, cx);
    for way in ways {
        click_words(way, cx);
    }
    assert!(page(&note, cx).contains(question));
    desk.close(note, cx);
    let path = Path::new(path!("/notes/note.md")).to_path_buf();
    let files = files(&desk, cx);
    let written = files.atomic_write(path, format!("{NOTE}{LAST_ANSWER}"));
    written.await.expect("the answer is written");

    let note = desk.open("note.md", cx).await;
    let opened = page(&note, cx);
    assert!(opened.contains(question), "{opened}");
    assert!(!opened.contains(answer), "nobody asked for it: {opened}");
    tap("space", cx);
    let asked = page(&note, cx);
    assert!(takes_exam(&note, cx) && asked.contains(question) && asked.contains(answer));
}

#[gpui::test]
async fn an_answer_written_while_the_note_is_closed_waits_for_space(cx: &mut TestAppContext) {
    let ways = ["exam-question-2"];
    write_while_closed(NOTE, &ways, "Find the mass", "namely heavy", cx).await;
}

#[gpui::test]
async fn an_answer_written_before_one_that_was_read_waits_for_space(cx: &mut TestAppContext) {
    let before = format!("{NOTE}{LAST_ANSWER}").replace("### Answer\n\nIt is namely wide.\n\n", "");
    let ways = ["exam-question-2", "exam-question-1"];
    write_while_closed(&before, &ways, "Find the width", "namely wide", cx).await;
}
