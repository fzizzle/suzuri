//! What was just added is where the writer sees it, and stays there through Ctrl+S.

use super::*;
use gpui::{ScrollDelta, ScrollEvent, point};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Added {
    Name,
    Value,
    Row,
    Column,
}

/// Turns the wheel until the lower end of `selector` is just above the lower edge of the note.
fn to_the_lower_edge(desk: &mut Desk, selector: &'static str) {
    desk.frame();
    let outer = desk
        .editor
        .read_with(&desk.cx, |editor, _| editor.last_bounds().copied())
        .expect("a drawn note");
    let at = desk.cx.debug_bounds(selector).expect(selector);
    let down = outer.bottom() - px(1.) - at.bottom();
    desk.cx.simulate_event(ScrollEvent {
        position: outer.center(),
        delta: ScrollDelta::Pixels(point(px(0.), down)),
        ..Default::default()
    });
    desk.settle(400);
    let at = desk.cx.debug_bounds(selector).expect(selector);
    assert!(
        at.bottom() <= outer.bottom() && at.bottom() > outer.bottom() - px(40.),
        "{selector} at {at:?} is not at the lower edge of {outer:?}"
    );
}

#[gpui::test]
async fn the_words_of_a_field_are_never_lost_in_what_was_just_added(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let prose = |from: usize| {
        (from..from + 30)
            .map(|number| format!("Line {number}.\n\n"))
            .collect::<String>()
    };
    let properties = (10..40)
        .map(|number| format!("p{number}: x\n"))
        .collect::<String>();
    let with_properties = format!("---\n{properties}---\n\n{}", prose(0));
    let with_table = format!(
        "{}| a | b |\n| --- | --- |\n| 1 | 2 |\n\n{}",
        prose(0),
        prose(30)
    );
    let mut faults = vec![];
    let mut hidden = vec![];
    for added in [Added::Name, Added::Value, Added::Row, Added::Column] {
        for typed_first in [true, false] {
            let (note, selector, wanted) = match added {
                Added::Name => (&with_properties, "mdlp-add-property", "\njzx:"),
                Added::Value => (&with_properties, "mdlp-add-property", "\nk: jzx\n"),
                Added::Row => (&with_table, "mdlp-add-row", "\n| jzx |"),
                Added::Column => (&with_table, "mdlp-add-column", "| a | b | jzx |\n"),
            };
            let mut desk = open_note(note, cx, Desk::settle).await;
            if let Some(table) = note.find("| a |") {
                desk.select(&[table..table]);
            }
            to_the_lower_edge(&mut desk, selector);
            desk.press_field(selector);
            if added == Added::Value {
                desk.one_key("k");
                desk.one_key("enter");
                desk.settle(300);
            }
            let opened = desk.see().field.map(|(words, _)| words);
            assert_eq!(opened.as_deref(), Some(""), "{added:?}");
            if typed_first {
                desk.one_key("j");
            }
            desk.one_key("ctrl-s");
            desk.settle(600);
            assert_eq!(
                file(&desk.fs).await,
                page(&desk.editor, &desk.cx),
                "{added:?}: nothing was saved"
            );
            if !typed_first {
                desk.one_key("j");
            }
            desk.one_key("z");
            desk.one_key("x");
            desk.settle(300);
            let seen = desk.see();
            let words = seen.field.as_ref().map(|(words, _)| words.as_str());
            if words != Some("jzx") || !seen.text.contains(wanted) {
                faults.push(format!(
                    "{added:?}, typed first {typed_first}: field {words:?}, note {}",
                    seen.text.contains(wanted)
                ));
            }
            if !seen.in_sight {
                hidden.push((added, typed_first));
            }
            wait(SETTLED, &desk.cx);
            let saved = file(&desk.fs).await;
            let filed = |text: &str| text.replace(": \n", ":\n");
            if filed(&saved) != filed(&seen.text) || !saved.contains(wanted) {
                faults.push(format!(
                    "{added:?}, typed first {typed_first}: file does not match note"
                ));
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    assert!(hidden.is_empty(), "out of sight: {hidden:?}");
}

#[gpui::test]
async fn saving_a_formula_in_a_cell_then_opening_another(cx: &mut TestAppContext) {
    init(false, cx);
    let note = "Top.\n\n| a | b |\n| --- | --- |\n|   | 2 |\n\nEnd.\n";
    let mut desk = open_note(note, cx, Desk::settle).await;
    desk.press_field("mdlp-cell-0-0");
    for letter in ["$", "z", "^", "2", "$"] {
        desk.cx.simulate_input(letter);
        desk.settle(100);
    }
    desk.one_key("ctrl-s");
    desk.settle(600);
    let written = note.replace("|   |", "| $z^2$ |");
    assert_eq!(file(&desk.fs).await, written);
    desk.press_field("mdlp-cell-0-1");
    assert_eq!(desk.see().text, written);
    assert!(desk.cx.debug_bounds("mdlp-formula-z^2").is_some());
}
