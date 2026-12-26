//! What a talk sends of a note while the note goes on changing.

use pretty_assertions::assert_eq;

use super::*;

const BEAM: &str = "\
# Beam

%% ask about
this later %%

The load is even, see [the method](Method.md).

```python
def moment(x):
    return x % 2
```

The slope is steep.

The end is free.
";

async fn beam(cx: &mut TestAppContext) -> Desk<'_> {
    let mut desk = Desk::new(cx).await;
    desk.note = desk.desk.open_text("Beam.md", BEAM, desk.cx).await;
    desk
}

fn opening(desk: &Desk) -> String {
    text_of(&desk.session().opening.message)
}

fn last_question(desk: &Desk) -> String {
    desk.asked().pop().expect("it was asked").1
}

#[gpui::test]
async fn the_lines_have_the_numbers_of_the_note(cx: &mut TestAppContext) {
    let mut desk = beam(cx).await;
    desk.write("Why?");
    let sent = opening(&desk);
    for wanted in [
        "1| # Beam",
        "6| The load is even, see the method.",
        "9| def moment(x):",
        "10|     return x % 2",
        "13| The slope is steep.",
        "15| The end is free.",
    ] {
        assert!(sent.contains(wanted), "{wanted} missing in {sent}");
    }
    assert!(!sent.contains("later"), "{sent}");
    desk.answer("@at 13\nIt is steep there.\n");
    assert_eq!(desk.beside(), "The slope is steep.");

    // Two lines more above it, and Claude still says 13.
    desk.change("# Beam\n", "# Beam\n\nIt is long.\n");
    desk.write("And there?");
    let question = last_question(&desk);
    assert!(question.contains("It is long."), "{question}");
    desk.answer("@at 13\nIt is steep there.\n");
    assert_eq!(desk.beside(), "The slope is steep.");

    desk.change("return x % 2", "return x % 3");
    desk.write("And now?");
    let question = last_question(&desk);
    assert!(question.contains("return x % 3"), "{question}");
    assert!(!question.contains("return x % 2"), "{question}");
}

#[gpui::test]
async fn words_taken_back_or_put_in_a_comment_do_not_return(cx: &mut TestAppContext) {
    let mut desk = beam(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.change("steep", "gentle");
    desk.write("And now?");
    assert!(last_question(&desk).contains("The slope is gentle."));
    desk.answer("Yes.\n");

    desk.change("gentle", "steep");
    desk.write("And now?");
    let question = last_question(&desk);
    assert!(question.contains("The slope is steep."), "{question}");
    assert!(!question.contains("gentle"), "{question}");
    desk.answer("Yes.\n");

    desk.change("The end is free.", "%%The end is free.%%");
    desk.write("And now?");
    let question = last_question(&desk);
    assert!(!question.contains("free"), "{question}");
    assert!(question.contains("gone"), "{question}");
    desk.answer("Yes.\n");

    desk.change("%%The end is free.%%", "The end is held.");
    desk.write("And now?");
    let question = last_question(&desk);
    assert!(question.contains("The end is held."), "{question}");
    desk.answer("@at 13\nIt is steep there.\n");
    assert_eq!(desk.beside(), "The slope is steep.");
}

#[gpui::test]
async fn an_edit_while_the_note_is_read_is_what_goes(cx: &mut TestAppContext) {
    let mut desk = beam(cx).await;
    let (note, view) = (desk.note.clone(), desk.desk.view.clone());
    view.update(desk.cx, |view, cx| view.write(&note, "Why?".into(), cx));
    assert_eq!(desk.sessions(), 0, "the note is still being read");
    desk.change("steep", "gentle");
    let sent = format!("{}{}", opening(&desk), last_question(&desk));
    assert!(sent.contains("gentle") && !sent.contains("steep"), "{sent}");
    assert_eq!((desk.sessions(), desk.questions()), (1, 1));
}

#[gpui::test]
async fn ending_while_the_note_is_read_sends_nothing(cx: &mut TestAppContext) {
    let mut desk = beam(cx).await;
    let (note, view) = (desk.note.clone(), desk.desk.view.clone());
    view.update(desk.cx, |view, cx| {
        view.write(&note, "Why?".into(), cx);
        cx.emit(UserRequest::End);
    });
    draw(desk.cx);
    desk.wait(5);
    assert!(!desk.is_talking());
    assert_eq!(desk.sessions(), 0);
    assert_eq!(desk.draft(), "Why?", "the question is not lost");
}

#[gpui::test]
async fn a_session_that_begins_anew_gets_the_note_of_now(cx: &mut TestAppContext) {
    let mut desk = beam(cx).await;
    for (session, problem) in [Problem::SignedOut, Problem::NotInstalled]
        .into_iter()
        .enumerate()
    {
        desk.write("Why?");
        let turn = None;
        desk.event(PartnerEvent::Failed { turn, problem });
        assert!(desk.notice().is_some(), "it is said in words");
        assert!(desk.is_dropped(session));
        let (from, to) = [("steep", "gentle"), ("gentle", "flat")][session];
        desk.change(from, to);
        desk.write("Really?");
        desk.wait(1);
        assert_eq!(desk.sessions(), session + 2, "it tries again");
        let sent = format!("{}{}", opening(&desk), last_question(&desk));
        assert!(sent.contains(to) && !sent.contains(from), "{sent}");
        assert!(sent.contains("Why?"), "{sent}");
    }

    // One that stops by itself is begun again without a word.
    desk.answer("Because.\n");
    desk.change("flat", "round");
    desk.write("And now?");
    let turn = None;
    let problem = Problem::Stopped;
    desk.event(PartnerEvent::Failed { turn, problem });
    let sent = format!("{}{}", opening(&desk), last_question(&desk));
    assert!(sent.contains("round") && !sent.contains("flat"), "{sent}");
    assert!(sent.ends_with("And now?"), "{sent}");
}
