//! Rule 7: a note is written within five seconds and on leaving.

use super::super::*;
use super::program::{App, Start};

const NOTE: &str = "The beam holds.\n";

#[gpui::test]
fn what_is_typed_is_in_the_file(cx: &mut TestAppContext) {
    let after_a_delay = AutosaveSetting::AfterDelay {
        milliseconds: settings::DelayMs(1000),
    };
    let mut app = App::new(json!({ "note.md": NOTE }), after_a_delay, cx);
    app.start(Start::Both);

    // Six seconds of typing, never with a pause as long as saving after a delay waits for.
    for letter in "abcdefghijkl".chars() {
        app.type_text(&letter.to_string());
        app.wait(Duration::from_millis(500));
    }
    let typed = format!("abcdefghijkl{NOTE}");
    assert_eq!(app.page(), typed);
    app.crash();

    // The file has all but what came after the first five seconds.
    assert_eq!(app.file("note.md"), format!("abcdefghij{NOTE}"));

    // The next start has the rest too, from what was noted down, and writes it.
    app.start(Start::Nothing);
    assert_eq!(app.page(), typed);
    app.wait(SETTLED);
    assert_eq!(app.file("note.md"), typed);
}
