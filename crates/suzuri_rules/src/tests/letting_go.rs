//! Where a click turns the page or uncovers something, letting go of the mouse after a drag does
//! nothing.

use editor::{Editor, MultiBufferOffset};
use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px};
use language::Bias;
use markdown_live_preview::{
    ToggleSheet, covered_from, covered_in_view, open_kind,
    reading::{ToggleReadingMode, chosen_row},
};
use multi_buffer::ToPoint as _;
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

const PAGE: &str = "\
# A rod

- [ ] Weigh the rod

> [!note]- Folded
> Hidden words.

![[other]]

Read [[other]] or see https://example.com first.

$$
s = F
$$
";

const TABLE: &str = "Top.\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n\nEnd.";
const LINK: &str = "mdlp-callout-title-[First long label](other.md) and text";
const CELL: &str = "mdlp-cell-0-0";
const TICK: &str = "mdlp-property-field-0";

#[derive(Clone, Copy, Debug)]
enum Tool {
    Read,
    Write,
    Sheet,
    Exam,
    Stand,
    Paper,
}
use Tool::*;

type Row = (Tool, &'static str);

#[gpui::test]
async fn ticks_and_links_in_reading(cx: &mut TestAppContext) {
    check(
        &[
            (Read, "mdlp-task-open"),
            (Read, "mdlp-link"),
            (Read, CELL),
            (Read, LINK),
            (Read, "https://example.com"),
        ],
        cx,
    )
    .await;
}

#[gpui::test]
async fn ticks_and_links_in_writing(cx: &mut TestAppContext) {
    check(
        &[
            (Write, "mdlp-task-open"),
            (Write, TICK),
            (Write, "mdlp-link"),
            (Write, CELL),
            (Write, LINK),
        ],
        cx,
    )
    .await;
}

#[gpui::test]
async fn sections_and_rows(cx: &mut TestAppContext) {
    check(
        &[
            (Read, "mdlp-callout-title-Folded"),
            (Write, "mdlp-callout-title-Folded"),
            (Read, "mdlp-embed-header-other"),
            (Read, "s = F"),
        ],
        cx,
    )
    .await;
}

#[gpui::test]
async fn sheet_and_paper(cx: &mut TestAppContext) {
    check(
        &[
            (Sheet, "the page under the sheet"),
            (Sheet, "sheet-next"),
            (Sheet, "sheet-lift"),
            (Paper, "suzuri-paper-cover"),
        ],
        cx,
    )
    .await;
}

#[gpui::test]
async fn questions_of_an_exam(cx: &mut TestAppContext) {
    check(
        &[
            (Exam, "the page of the exam"),
            (Exam, "exam-on"),
            (Exam, "exam-close"),
            (Exam, "exam-question-1"),
        ],
        cx,
    )
    .await;
}

#[gpui::test]
async fn steps_on_the_stand(cx: &mut TestAppContext) {
    check(
        &[
            (Stand, "stand"),
            (Stand, "stand-on"),
            (Stand, "stand-back"),
            (Stand, "stand-close"),
        ],
        cx,
    )
    .await;
}

#[gpui::test]
async fn selecting_a_row_or_column(cx: &mut TestAppContext) {
    check(
        &[
            (Write, "mdlp-row-handle-0"),
            (Write, "mdlp-column-handle-0"),
        ],
        cx,
    )
    .await;
}

#[gpui::test]
async fn changes_in_a_table(cx: &mut TestAppContext) {
    check(
        &[
            (Write, "mdlp-add-row"),
            (Write, "mdlp-add-column"),
            (Write, "delete row"),
            (Write, "delete column"),
            (Write, "mdlp-cell-0-1"),
        ],
        cx,
    )
    .await;
}

#[gpui::test]
async fn new_property_and_source_buttons(cx: &mut TestAppContext) {
    check(
        &[
            (Write, "mdlp-add-property"),
            (Write, "mdlp-frontmatter-source"),
            (Write, "mdlp-table-source"),
            (Write, "mdlp-property-list"),
            (Write, "mdlp-property-field-1"),
        ],
        cx,
    )
    .await;
}

async fn brought_to((tool, place): Row, folder: &str, cx: &mut TestAppContext) -> Desk {
    let note = match (tool, place) {
        (
            _,
            "mdlp-row-handle-0"
            | "mdlp-column-handle-0"
            | "mdlp-add-row"
            | "mdlp-add-column"
            | "mdlp-table-source"
            | "delete row"
            | "delete column",
        ) => TABLE,
        (_, "mdlp-cell-0-1") => "Top.\n\n| a | b |\n| --- | --- |\n| 1 |\n| 3 | 4 |\n\nEnd.",
        (_, "mdlp-property-list" | "mdlp-property-field-1") => {
            "---\ntitle: First\ntags: [first, second]\n---\n\nEnd."
        }
        (_, "mdlp-add-property" | "mdlp-frontmatter-source" | TICK) => {
            "---\ndone: false\n---\n\nEnd."
        }
        (_, CELL) => {
            "Top.\n\n| a | b |\n| --- | --- |\n| [First long label](other.md) | 2 |\n\nEnd."
        }
        (_, LINK) => "Top.\n\n> [!note]+ [First long label](other.md) and text\n> Words.\n\nEnd.",
        (Read | Write, _) => PAGE,
        (Sheet, _) => PARAGRAPHS,
        (Exam, _) => EXAM,
        (Stand | Paper, _) => STEPS,
    };
    let fs = FakeFs::new(cx.executor());
    let other = "# Other\n\nWords.\n";
    fs.insert_tree(folder, json!({ "note.md": note, "other.md": other }))
        .await;
    let mut desk = Desk::undrawn(fs, folder, "note.md", cx).await;
    desk.cx.update(|window, _| window.activate_window());
    desk.pause(600);
    match tool {
        Write => {}
        Read => desk.cx.dispatch_action(ToggleReadingMode),
        Sheet => desk.cx.dispatch_action(ToggleSheet),
        Exam => {
            desk.cx.dispatch_action(ToggleReadingMode);
            desk.pause(600);
            desk.cx.dispatch_action(suzuri_clock::AnExam);
            desk.pause(600);
            desk.cx.simulate_keystrokes("enter");
        }
        Stand => desk.cx.dispatch_action(suzuri_stand::TheStand),
        Paper => {
            desk.cx.dispatch_action(ToggleReadingMode);
            desk.pause(600);
            desk.cx.dispatch_action(suzuri_paper::CoverThisStep);
        }
    }
    desk.pause(600);
    // There is nothing to go back from at the first step. And the first click on the words that
    // end an exam only changes those words.
    let before = match place {
        "stand-back" => Some("stand-on"),
        "delete row" => Some("mdlp-row-handle-0"),
        "delete column" => Some("mdlp-column-handle-0"),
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
        // In the middle of the row of a formula, which is in the middle of the column.
        "s = F" => point(px(660.), desk.y_of(place) + px(8.)),
        // A link written as its address stays text, which the editor itself opens.
        "https://example.com" => desk.editor.update(&mut desk.cx, |editor, cx| {
            let at = editor.text(cx).find(place).expect(place);
            let drawn = editor.drawn_text().expect("the page is drawn");
            let map = drawn.snapshot();
            let [start, end] = [at, at + 3].map(|at| {
                let at = MultiBufferOffset(at).to_point(map.buffer_snapshot());
                map.point_to_display_point(at, Bias::Left)
            });
            drawn.words(start..end)[0].bounds.center()
        }),
        "delete row" | "delete column" => {
            desk.cx.debug_bounds("mdlp-unit-delete").unwrap().center()
        }
        "mdlp-frontmatter-source" => {
            let b = desk.cx.debug_bounds(place).expect(place);
            point(b.left() + px(6.), b.center().y)
        }
        TICK | CELL | LINK => {
            let bounds = desk.cx.debug_bounds(place).expect(place);
            let x = if place == TICK {
                18.
            } else if place == LINK
                && desk.editor.read_with(&desk.cx, |editor, _| {
                    markdown_live_preview::reading::is_reading(editor)
                })
            {
                68.
            } else {
                35.
            };
            point(bounds.left() + px(x), bounds.center().y)
        }
        _ => desk.cx.debug_bounds(place).expect(place).center(),
    }
}

/// Inspect the outcome of that action. A drag can move the text cursor.
fn outcome(desk: &mut Desk, (tool, place): Row) -> String {
    match (tool, place) {
        (Sheet, _) => desk.editor.update(&mut desk.cx, |editor, cx| {
            format!("{:?}", covered_from(editor, cx))
        }),
        (Stand, _) => format!(
            "{:?}",
            ["stand-step-1", "stand-step-2", "stand-clue", "stand-result"]
                .map(|part| desk.cx.debug_bounds(part).is_some())
        ),
        (Exam | Paper, _) => desk.editor.update(&mut desk.cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let covered = covered_in_view(editor, cx)
                .into_iter()
                .map(|range| MultiBufferOffset(range.start)..MultiBufferOffset(range.end))
                .map(|range| snapshot.text_for_range(range).collect::<String>())
                .collect::<Vec<_>>();
            format!("{} {covered:?}", editor.display_text(cx))
        }),
        (_, "mdlp-callout-title-Folded") => format!(
            "{:?}",
            desk.cx
                .debug_bounds("mdlp-callout-Folded")
                .map(|b| b.size.height)
        ),
        (_, "mdlp-row-handle-0" | "mdlp-column-handle-0") => desk
            .cx
            .debug_bounds("mdlp-unit-delete")
            .is_some()
            .to_string(),
        (
            _,
            "mdlp-frontmatter-source"
            | "mdlp-property-list"
            | "mdlp-property-field-1"
            | "mdlp-table-source",
        ) => desk.cx.debug_bounds(place).is_some().to_string(),
        (_, "https://example.com") => desk.cx.opened_url().unwrap_or_default(),
        (_, "s = F") => desk.editor.read_with(&desk.cx, |editor, cx| {
            chosen_row(editor)
                .map(|row| {
                    editor
                        .buffer()
                        .read(cx)
                        .snapshot(cx)
                        .text_for_range(row.range.clone())
                        .collect()
                })
                .unwrap_or_default()
        }),
        (_, CELL | LINK | "mdlp-link" | "mdlp-embed-header-other") => {
            desk.workspace.read_with(&desk.cx, |workspace, cx| {
                workspace
                    .active_item(cx)
                    .and_then(|item| item.downcast::<Editor>())
                    .unwrap()
                    .read(cx)
                    .text(cx)
            })
        }
        _ => desk.editor.read_with(&desk.cx, |editor, cx| {
            format!("{} {:?}", editor.text(cx), open_kind(editor))
        }),
    }
}

async fn check(rows: &[Row], cx: &mut TestAppContext) {
    use MouseButton::{Left, Middle, Right};
    every_key::init(false, cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    for (number, &row) in rows.iter().enumerate() {
        let mut reference = String::new();
        for click in [true, false] {
            let mut desk = brought_to(row, &format!("/row-{number}-{click}/notes"), cx).await;
            let at = middle_of(row.1, &mut desk);
            if row.1 == "https://example.com" {
                desk.cx.update(|_, cx| cx.open_url("about:blank"));
            }
            let before = outcome(&mut desk, row);
            let none = Modifiers::none();
            if click {
                desk.cx.simulate_click(at, none);
                desk.pause(600);
                reference = outcome(&mut desk, row);
                assert_ne!(before, reference, "{row:?} did nothing");
            } else {
                if row.1 == CELL {
                    desk.cx.simulate_mouse_down(at, Middle, none);
                    desk.cx.simulate_mouse_up(at, Middle, none);
                    desk.pause(600);
                    assert_eq!(
                        outcome(&mut desk, row),
                        before,
                        "{row:?} middle click opened a link"
                    );
                }
                for (x, y, button) in [
                    (5., 0., Left),
                    (3., 3., Left),
                    (0., 0., Right),
                    (0., 0., Middle),
                    (4., 0., Left),
                ] {
                    // Stay on the narrow row handle by going along it.
                    let delta = if row.1 == "mdlp-row-handle-0" {
                        point(px(y), px(x))
                    } else {
                        point(px(x), px(y))
                    };
                    let from = at - point(delta.x / 2., delta.y / 2.);
                    let to = from + delta;
                    desk.cx.simulate_mouse_down(from, Left, none);
                    desk.pause(50);
                    assert_eq!(outcome(&mut desk, row), before, "{row:?} on press");
                    desk.cx.simulate_mouse_move(to, Left, none);
                    desk.cx.simulate_mouse_up(to, button, none);
                    desk.pause(600);
                    let expected = if x == 4. { &reference } else { &before };
                    assert_eq!(
                        &outcome(&mut desk, row),
                        expected,
                        "{row:?} {from:?} to {to:?} {button:?}, now {:?}",
                        desk.cx.debug_bounds(row.1)
                    );
                }
            }
            desk.cx.update(|window, _| window.remove_window());
            desk.cx.run_until_parked();
        }
    }
}
