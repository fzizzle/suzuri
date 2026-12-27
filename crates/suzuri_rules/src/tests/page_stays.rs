//! The page stays where I was. What is opened, typed in and left again moves nothing around it,
//! as long as the text has no more lines than before.

use std::time::Duration;

use gpui::{Bounds, Modifiers, Pixels, TestAppContext, point, px};
use project::FakeFs;
use serde_json::json;

use super::{desk::Desk, every_key};

struct Row {
    what: &'static str,
    /// Between a line above and a line below it.
    note: &'static str,
    /// What is clicked, at its left.
    place: &'static str,
    /// What stays at its left edge while letters come in.
    holder: &'static str,
}

const ROWS: &[Row] = &[
    Row {
        what: "a cell",
        note: "| a | b |\n| --- | --- |\n| 1 | 2 |",
        place: "mdlp-cell-0-0",
        holder: "mdlp-cell-0-0",
    },
    Row {
        what: "a centred cell",
        note: "| a | b |\n| :---: | :---: |\n| 1 | 2 |",
        place: "mdlp-cell-0-1",
        holder: "mdlp-cell-0-0",
    },
    Row {
        what: "a property",
        note: "---\ntitle: abc\nauthor: z\n---",
        place: "mdlp-property-field-0",
        holder: "mdlp-property-words-0",
    },
];

/// Where all that is not to move is drawn: the lines above and below, and the row itself.
fn places(desk: &mut Desk, row: &Row) -> (Vec<Pixels>, Bounds<Pixels>) {
    let is_first = row.note.starts_with("---");
    let lines = ["Above.", "Below."];
    let lines = lines.iter().skip(usize::from(is_first));
    let ys = lines.map(|line| desk.y_of(line)).collect();
    let holder = desk.cx.debug_bounds(row.holder).expect(row.holder);
    (ys, holder)
}

fn assert_stays(desk: &mut Desk, row: &Row, before: &(Vec<Pixels>, Bounds<Pixels>), when: &str) {
    for frame in 0..3 {
        let (ys, holder) = places(desk, row);
        for (y, was) in ys.iter().zip(&before.0) {
            let moved = (*y - *was).abs();
            assert!(
                moved < px(1.),
                "{} {when}, frame {frame}: a line went from {was:?} to {y:?}",
                row.what
            );
        }
        let sideways = (holder.left() - before.1.left()).abs();
        // A table goes back to the middle once nobody writes in it.
        assert!(
            sideways < px(1.) || when == "is left",
            "{} {when}, frame {frame}: it went from {:?} to {:?}",
            row.what,
            before.1.left(),
            holder.left()
        );
        assert!(
            (holder.top() - before.1.top()).abs() < px(1.),
            "{} {when}, frame {frame}: it went from {:?} to {:?}",
            row.what,
            before.1.top(),
            holder.top()
        );
        desk.frame();
    }
}

#[gpui::test]
async fn what_i_open_and_type_in_moves_nothing_around_it(cx: &mut TestAppContext) {
    every_key::init(false, cx);
    for row in ROWS {
        let is_first = row.note.starts_with("---");
        let above = if is_first { "" } else { "Above.\n\n" };
        let note = format!("{above}{}\n\nBelow.\n", row.note);
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree("/notes", json!({ "note.md": note })).await;
        let mut desk = Desk::undrawn(fs, "/notes", "note.md", cx).await;
        desk.cx.update(|window, _| window.activate_window());
        desk.pause(300);
        desk.cx.executor().advance_clock(Duration::from_secs(5));
        desk.pause(300);
        let before = places(&mut desk, row);

        let place = desk.cx.debug_bounds(row.place).expect(row.place);
        let at = point(place.left() + px(14.), place.center().y);
        desk.cx.simulate_click(at, Modifiers::default());
        assert_stays(&mut desk, row, &before, "is opened");
        for letter in "helloworld".chars() {
            desk.cx.simulate_input(&letter.to_string());
            assert_stays(&mut desk, row, &before, "is typed in");
        }
        let text = desk
            .editor
            .read_with(&desk.cx, |editor, cx| editor.text(cx));
        desk.cx.simulate_keystrokes("enter");
        assert_stays(&mut desk, row, &before, "is left");
        let left = desk
            .editor
            .read_with(&desk.cx, |editor, cx| editor.text(cx));
        assert!(
            text.contains("helloworld") || left.contains("helloworld"),
            "{left}"
        );
    }
}
