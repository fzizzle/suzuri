//! Where a click turns the page or uncovers something, letting go of the mouse after a drag does
//! nothing.

use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px};
use markdown_live_preview::{
    ToggleSheet, covered_from, is_partly_off_page, reading::ToggleReadingMode,
};
use project::FakeFs;
use serde_json::json;

use super::{desk::Desk, every_key};

const PARAGRAPHS: &str = "# Rods\n\nOne.\n\nTwo.\n\nThree.\n\nFour.\n";

const EXAM: &str = "\
# A thrown ball

## Exercise 4

A ball leaves the ground at an angle.

1. Find how long it flies.
2. Compute how far it comes.
3. Which angle brings it furthest?

## Solution

1. Two seconds.
2. Ten metres.
3. Half of a right angle.
";

const STEPS: &str = "\
# A rod

## Question

Find how far the end comes down.

### Step 1: Stress

Spread the force:

$$
s = F
$$

### Step 2: End

Stretch it:

$$
u = e
$$
";

#[derive(Clone, Copy)]
enum Tool {
    Sheet,
    Exam,
    Stand,
    Paper,
}

struct Row {
    tool: Tool,
    /// What is pressed. The page of the sheet and of the exam have no name of their own.
    place: &'static str,
}

const ROWS: &[Row] = &[
    Row {
        tool: Tool::Sheet,
        place: "the page under the sheet",
    },
    Row {
        tool: Tool::Sheet,
        place: "sheet-next",
    },
    Row {
        tool: Tool::Sheet,
        place: "sheet-lift",
    },
    Row {
        tool: Tool::Exam,
        place: "the page of the exam",
    },
    Row {
        tool: Tool::Exam,
        place: "exam-on",
    },
    Row {
        tool: Tool::Exam,
        place: "exam-close",
    },
    Row {
        tool: Tool::Exam,
        place: "exam-question-1",
    },
    Row {
        tool: Tool::Stand,
        place: "stand",
    },
    Row {
        tool: Tool::Stand,
        place: "stand-on",
    },
    Row {
        tool: Tool::Stand,
        place: "stand-back",
    },
    Row {
        tool: Tool::Stand,
        place: "stand-close",
    },
    Row {
        tool: Tool::Paper,
        place: "suzuri-paper-cover",
    },
];

async fn brought_to(row: &Row, folder: &str, cx: &mut TestAppContext) -> Desk {
    let note = match row.tool {
        Tool::Sheet => PARAGRAPHS,
        Tool::Exam => EXAM,
        Tool::Stand | Tool::Paper => STEPS,
    };
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(folder, json!({ "note.md": note })).await;
    let mut desk = Desk::undrawn(fs, folder, "note.md", cx).await;
    desk.cx.update(|window, _| window.activate_window());
    desk.pause(600);
    match row.tool {
        Tool::Sheet => desk.cx.dispatch_action(ToggleSheet),
        Tool::Exam => {
            desk.cx.dispatch_action(ToggleReadingMode);
            desk.pause(600);
            desk.cx.dispatch_action(suzuri_clock::AnExam);
            desk.pause(600);
            desk.cx.simulate_keystrokes("enter");
        }
        Tool::Stand => desk.cx.dispatch_action(suzuri_stand::TheStand),
        Tool::Paper => {
            desk.cx.dispatch_action(ToggleReadingMode);
            desk.pause(600);
            desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
        }
    }
    desk.pause(600);
    // There is nothing to go back from at the first step. And the first click on the words that
    // end an exam only changes those words.
    let before = match row.place {
        "stand-back" => Some("stand-on"),
        "exam-close" => Some("exam-close"),
        _ => None,
    };
    if let Some(words) = before {
        let words = desk.cx.debug_bounds(words).expect("the words").center();
        desk.cx.simulate_click(words, Modifiers::none());
        desk.pause(600);
    }
    desk
}

fn middle_of(place: &'static str, desk: &mut Desk) -> Point<Pixels> {
    match place {
        "the page under the sheet" => {
            let hint = desk.cx.debug_bounds("sheet-hint").expect("the sheet");
            point(hint.center().x, hint.bottom() + px(30.))
        }
        "the page of the exam" => point(px(300.), px(130.)),
        _ => desk.cx.debug_bounds(place).expect(place).center(),
    }
}

/// What the reader sees of the note and of what lies over it.
fn seen(desk: &mut Desk) -> String {
    let note = desk.editor.update(&mut desk.cx, |editor, cx| {
        let covered = covered_from(editor, cx);
        let cursor = editor.selections.disjoint_anchors_arc();
        let scrolled = editor.scroll_position(cx);
        let text = editor.display_text(cx);
        let is_kept = is_partly_off_page(editor);
        format!("{text}\n{covered:?}\n{cursor:?}\n{scrolled:?}\n{is_kept}")
    });
    let stand = ["stand-step-1", "stand-step-2", "stand-clue", "stand-result"]
        .map(|part| desk.cx.debug_bounds(part).is_some());
    format!("{note}\n{stand:?}")
}

/// Presses, moves by `slip` and lets go, without leaving what was pressed.
fn drag(desk: &mut Desk, middle: Point<Pixels>, slip: Pixels) {
    let from = middle - point(slip / 2., px(0.));
    let to = from + point(slip, px(0.));
    let none = Modifiers::none();
    desk.cx.simulate_mouse_down(from, MouseButton::Left, none);
    desk.cx.simulate_mouse_move(to, MouseButton::Left, none);
    desk.cx.simulate_mouse_up(to, MouseButton::Left, none);
    desk.pause(600);
}

#[gpui::test]
async fn letting_go_after_a_drag_turns_and_uncovers_nothing(cx: &mut TestAppContext) {
    every_key::init(false, cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut broken = Vec::new();
    for (number, row) in ROWS.iter().enumerate() {
        let mut desk = brought_to(row, &format!("/row-{number}/notes"), cx).await;
        let middle = middle_of(row.place, &mut desk);
        let before = seen(&mut desk);
        drag(&mut desk, middle, px(6.));
        if seen(&mut desk) != before {
            broken.push(format!("{}: a drag did it", row.place));
        } else {
            drag(&mut desk, middle, px(3.));
            if seen(&mut desk) == before {
                broken.push(format!("{}: a click did nothing", row.place));
            }
        }
        // An exam left open would hold on to the next one.
        desk.cx.update(|window, _| window.remove_window());
        desk.cx.run_until_parked();
    }
    assert!(broken.is_empty(), "{broken:#?}");
}
