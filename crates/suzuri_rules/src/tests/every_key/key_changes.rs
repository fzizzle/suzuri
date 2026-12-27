//! The next key, either in the same event batch or after the next drawing.
use super::*;
use Change::*;
use gpui::{
    InputEvent as _, MouseButton::Left, MouseDownEvent, MouseUpEvent, Pixels, Point, point,
};

const TABLE: &str = "| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |";
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    SameClick,
    Escape,
    SecondClick,
    Undo,
    Delete,
    OtherTable,
    CancelDrag,
    SameDrop,
    Lock,
    InsertAbove,
    Move,
}

fn center(desk: &mut Desk, name: &'static str) -> Point<Pixels> {
    desk.cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .center()
}

pub(super) enum Finish {
    Click(Point<Pixels>),
    Release(Point<Pixels>),
    Key(&'static str),
}

fn finish(desk: &mut Desk, event: Finish, next: &'static str, wait: bool) {
    desk.cx.update(|window, cx| {
        event.send(window, cx);
        if !wait {
            window.dispatch_keystroke(Keystroke::parse(next).unwrap(), cx);
        }
    });
    if wait {
        desk.settle(300);
        desk.cx
            .update(|window, cx| window.dispatch_keystroke(Keystroke::parse(next).unwrap(), cx));
    }
}

async fn check(cx: &mut TestAppContext, changes: &[Change]) {
    init(false, cx);
    let mut faults = vec![];
    for &change in changes {
        for wait in [false, true] {
            let note = match change {
                SameClick => "---\ntitle: Rods\n---\n\nHere is the cursor.\n".to_string(),
                OtherTable => format!(
                    "Top.\n\n{TABLE}\n| 5 | 6 |\n\nBetween.\n\n{}\n\nEnd.",
                    TABLE.replace("3 | 4", "7 | 8")
                ),
                Escape | SecondClick | Undo | Delete => {
                    format!("Top.\n\n{}\n{TABLE}\n\nEnd.", many_lines())
                }
                _ => format!("Top.\n\n{TABLE}\n\nEnd."),
            };
            let mut desk = open_in(&note, &format!("{change:?}-{wait}.md"), cx, Desk::settle).await;
            let mut expected = note.clone();
            let mut clipboard = None;
            let (event, next) = match change {
                SameClick => {
                    let at = on_words("Here", &mut desk);
                    desk.cx.simulate_click(at, Default::default());
                    let cursor = desk.see().selections[0].start;
                    assert!(cursor >= note.find("Here").unwrap());
                    expected.insert(cursor, 'z');
                    desk.press_field("mdlp-property-field-0");
                    assert_eq!(desk.seen().field.unwrap().0, "Rods");
                    (Finish::Click(at), "z")
                }
                Escape | SecondClick | Undo | Delete => {
                    desk.cx.simulate_event(gpui::ScrollEvent {
                        position: point(px(600.), px(400.)),
                        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-5000.))),
                        ..Default::default()
                    });
                    desk.settle(300);
                    assert_eq!(desk.seen().selections, [0..0]);
                    expected = expected.replace("\n\nEnd.", "\n\nz\n\nEnd.");
                    let event = if matches!(change, Escape | Undo) {
                        let from = center(&mut desk, "mdlp-cell-0-0");
                        let to = center(&mut desk, "mdlp-cell-1-1");
                        desk.cx.simulate_mouse_down(from, Left, Default::default());
                        desk.cx.simulate_mouse_move(to, Left, Default::default());
                        desk.cx.simulate_mouse_up(to, Left, Default::default());
                        desk.settle(150);
                        desk.one_key("ctrl-c");
                        assert_eq!(desk.seen().clipboard.as_deref(), Some("1\t2\n3\t4"));
                        if change == Undo {
                            desk.one_key("backspace");
                            assert!(desk.see().text.contains("|  |  |"));
                            Finish::Key(if cfg!(target_os = "macos") {
                                "cmd-z"
                            } else {
                                "ctrl-z"
                            })
                        } else {
                            Finish::Key("escape")
                        }
                    } else {
                        desk.press_field("mdlp-row-handle-1");
                        assert!(desk.cx.debug_bounds("mdlp-unit-delete").is_some());
                        if change == Delete {
                            expected = expected.replace("| 3 | 4 |\n", "");
                            Finish::Key("backspace")
                        } else {
                            Finish::Click(center(&mut desk, "mdlp-row-handle-1"))
                        }
                    };
                    (event, "z")
                }
                OtherTable => {
                    let third = center(&mut desk, "mdlp-row-handle-2");
                    let height = desk.cx.debug_bounds("mdlp-cell-2-0").unwrap().size.height;
                    desk.cx
                        .simulate_click(third - point(px(0.), height), Default::default());
                    desk.settle(200);
                    desk.one_key("ctrl-c");
                    assert_eq!(desk.seen().clipboard.as_deref(), Some("3\t4"));
                    expected = expected.replace("| 7 | 8 |\n", "");
                    (
                        Finish::Click(center(&mut desk, "mdlp-row-handle-1")),
                        "backspace",
                    )
                }
                CancelDrag | SameDrop | Lock | InsertAbove | Move => {
                    let other = if change == InsertAbove {
                        desk.trigger(workspace::SplitRight::default());
                        let second = desk.workspace.read_with(&desk.cx, |workspace, cx| {
                            workspace
                                .active_item(cx)
                                .unwrap()
                                .downcast::<Editor>()
                                .unwrap()
                        });
                        Some(std::mem::replace(&mut desk.editor, second))
                    } else {
                        None
                    };
                    desk.press_field("mdlp-row-handle-1");
                    assert!(desk.cx.debug_bounds("mdlp-unit-delete").is_some());
                    let from = center(&mut desk, "mdlp-row-handle-0");
                    let target = desk.cx.debug_bounds("mdlp-cell-1-0").unwrap();
                    let to = match change {
                        SameDrop => center(&mut desk, "mdlp-cell-0-0"),
                        CancelDrag => point(px(2.), px(2.)),
                        _ => target.center() + point(px(0.), target.size.height * 0.3),
                    };
                    desk.cx.simulate_mouse_down(from, Left, Default::default());
                    desk.cx.simulate_mouse_move(
                        from + point(px(0.), px(6.)),
                        Left,
                        Default::default(),
                    );
                    desk.cx.simulate_mouse_move(to, Left, Default::default());
                    if change == Lock {
                        desk.editor
                            .update(&mut desk.cx, |editor, _| editor.set_read_only(true));
                    }
                    if let Some(other) = other {
                        let added = "| 9 | 0 |\n| 1 |";
                        write(&other, "| 1 |", added, &mut desk.cx);
                        expected = note.replace("| 1 |", added);
                    } else if change == Move {
                        expected = note.replace("| 1 | 2 |\n| 3 | 4 |", "| 3 | 4 |\n| 1 | 2 |");
                        clipboard = Some("1\t2");
                    } else {
                        clipboard = Some("3\t4");
                    }
                    (
                        Finish::Release(to),
                        if change == InsertAbove {
                            "z"
                        } else if cfg!(target_os = "macos") {
                            "cmd-c"
                        } else {
                            "ctrl-c"
                        },
                    )
                }
            };
            finish(&mut desk, event, next, wait);
            let seen = desk.see();
            if matches!(change, Escape | SecondClick | Undo | Delete) {
                assert!(
                    desk.editor.read_with(&desk.cx, |editor, cx| {
                        workspace::Item::pixel_position_of_cursor(editor, cx).is_some()
                    }),
                    "{change:?} wait={wait}"
                );
            }
            let broken = seen.text != expected
                || clipboard.is_some_and(|text| seen.clipboard.as_deref() != Some(text));
            if broken {
                faults.push(format!(
                    "{change:?} wait={wait} clipboard {:?}, expected {:?}, saw {:?}",
                    seen.clipboard,
                    expected.replace(&many_lines(), "..."),
                    seen.text.replace(&many_lines(), "...")
                ));
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn each_key_acts_in_sight_or_not_at_all_after_a_click(cx: &mut TestAppContext) {
    check(cx, &[SameClick, OtherTable]).await;
}
#[gpui::test]
async fn each_key_acts_in_sight_or_not_at_all_after_a_selection(cx: &mut TestAppContext) {
    check(cx, &[Escape, SecondClick, Undo, Delete]).await;
}
#[gpui::test]
async fn each_key_acts_in_sight_or_not_at_all_after_a_drag(cx: &mut TestAppContext) {
    check(cx, &[CancelDrag, SameDrop, Lock, InsertAbove, Move]).await;
}

impl Finish {
    pub(super) fn send(self, window: &mut gpui::Window, cx: &mut gpui::App) {
        match self {
            Finish::Click(position) | Finish::Release(position) => {
                if matches!(self, Finish::Click(_)) {
                    window.dispatch_event(
                        MouseDownEvent {
                            position,
                            button: Left,
                            modifiers: Default::default(),
                            click_count: 1,
                            first_mouse: false,
                        }
                        .to_platform_input(),
                        cx,
                    );
                }
                window.dispatch_event(
                    MouseUpEvent {
                        position,
                        button: Left,
                        modifiers: Default::default(),
                        click_count: 1,
                    }
                    .to_platform_input(),
                    cx,
                );
            }
            Finish::Key(key) => {
                window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
            }
        }
    }
}
