//! Rule 6: no version of a note disappears.

use super::super::*;
use super::program::{App, Change, Start};

const NOTE: &str = "The beam holds.\n\nThe wall stands.\n";

#[gpui::test]
fn a_change_elsewhere_is_joined_or_asked(cx: &mut TestAppContext) {
    let after_a_delay = AutosaveSetting::AfterDelay {
        milliseconds: settings::DelayMs(1000),
    };
    let mut app = App::new(json!({ "note.md": NOTE }), after_a_delay, cx);
    app.start(Start::File);

    // Another program changes the paragraph before what was typed in it is saved.
    app.type_text("Mine:");
    let mine = format!("Mine:{NOTE}");
    assert_eq!(app.page(), mine);
    let theirs = NOTE.replace("The beam", "The long beam");
    app.other_program(Change::Write("note.md", &theirs));
    app.wait(SETTLED);
    assert_eq!(app.page(), mine);
    assert_eq!(app.file("note.md"), theirs);

    app.press_answer("Keep both");
    app.wait(SETTLED);
    let both = "Mine:The beam holds.\n\nThe long beam holds.\n\nThe wall stands.\n";
    assert_eq!(app.page(), both);
    assert_eq!(app.file("note.md"), both);
}
