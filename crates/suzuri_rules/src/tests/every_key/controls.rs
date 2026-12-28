use super::*;
use gpui::{App, Context, EntityInputHandler as _, InputEvent as _, MouseButton, Window, point};
use markdown_live_preview::{LayerOwner, PageLayer, hide_on_page, reading, set_page_layer};
use multi_buffer::Anchor;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum State {
    Free,
    Locked,
    Exam,
    Paper,
    Reading,
}

// Use the two ways study tools keep words off a page. Starting a whole exam
// here would take the keys away before the control could hear the press.
struct PaperCover(Range<Anchor>);

impl PageLayer for PaperCover {
    fn keeps_from_view(&self, _: &Editor) -> bool {
        true
    }

    fn covered_ranges(&self, _: &Editor) -> Vec<Range<Anchor>> {
        vec![self.0.clone()]
    }

    fn draw(
        &self,
        _: &editor::TextOverlayContext,
        _: &Entity<Editor>,
        _: &mut Window,
        _: &mut App,
    ) -> markdown_live_preview::LayerElements {
        Default::default()
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        false
    }
}

impl State {
    pub(super) fn lay(self, editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
        match self {
            Self::Free => {}
            Self::Locked => editor.set_read_only(true),
            Self::Reading => reading::read(editor, window, cx),
            Self::Exam | Self::Paper => {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let end = snapshot.anchor_before(MultiBufferOffset(
                    snapshot.text().rfind("\n\n").unwrap() + 2,
                ))..Anchor::Max;
                if self == Self::Exam {
                    hide_on_page(editor, vec![end], window, cx);
                } else {
                    set_page_layer(
                        editor,
                        LayerOwner::Paper,
                        Some(Rc::new(PaperCover(end))),
                        cx,
                    );
                }
            }
        }
    }

    fn still_there(self, editor: &Editor, cx: &App) -> bool {
        match self {
            Self::Free => !editor.read_only(cx),
            Self::Locked => !editor.capability(cx).editable(),
            Self::Reading => reading::is_reading(editor),
            Self::Exam | Self::Paper => {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                markdown_live_preview::ranges_kept_from_view(editor)
                    .iter()
                    .any(|range| {
                        snapshot.text_for_range(range.clone()).collect::<String>() == "End."
                    })
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Control {
    Task,
    Property,
    RowMenu,
    Plus,
    Missing,
    Clear,
    Letter,
    Paste,
    Resize,
    Move,
    Heading,
    Citation,
}

pub(super) const TABLE: &str = "Top.\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n\nEnd.";
pub(super) const EMPTY: &str = "Top.\n\n| a | b |\n| --- | --- |\n|  |  |\n|  |  |\n\nEnd.";
pub(super) const IMAGE: &str = "Top.\n\n![Plot](a.png)\n\nEnd.";

pub(super) fn drag_cells(desk: &mut Desk) -> gpui::Point<gpui::Pixels> {
    use MouseButton::Left;
    let from = desk.cx.debug_bounds("mdlp-cell-0-0").unwrap().center();
    let to = desk.cx.debug_bounds("mdlp-cell-1-1").unwrap().center();
    desk.cx.simulate_mouse_down(from, Left, Default::default());
    desk.settle(150);
    desk.cx.simulate_mouse_move(to, Left, Default::default());
    desk.settle(150);
    to
}

/// The permission to write can change while the mouse is down.
pub(super) fn drag_picture(
    desk: &mut Desk,
    resize: bool,
    lay: impl FnOnce(&mut Desk),
) -> gpui::Point<gpui::Pixels> {
    use MouseButton::Left;
    let image = desk.cx.debug_bounds("MDLP-IMAGE-a.png").unwrap().center();
    let from = if resize {
        desk.click("MDLP-IMAGE-a.png");
        desk.cx.debug_bounds("mdlp-resize-handle").unwrap().center()
    } else {
        image
    };
    let to = if resize {
        image // The minimum width, regardless of font or window size.
    } else {
        desk.editor.read_with(&desk.cx, |editor, _| {
            point(image.x, editor.last_bounds().unwrap().top() + px(2.))
        })
    };
    desk.cx.simulate_mouse_down(from, Left, Default::default());
    desk.cx
        .simulate_mouse_move(from + point(px(0.), px(8.)), Left, Default::default());
    assert!(desk.cx.update(|_, cx| cx.has_active_drag()));
    if !resize {
        desk.cx.simulate_mouse_move(to, Left, Default::default());
    }
    lay(desk);
    if resize {
        desk.cx
            .simulate_mouse_move(to + point(px(88.), px(0.)), Left, Default::default());
        desk.cx.simulate_mouse_move(to, Left, Default::default());
    }
    to
}

fn press(desk: &mut Desk, control: Control, state: State) {
    use Control::*;
    use MouseButton::{Left, Right};
    let center = |desk: &mut Desk, selector| {
        desk.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{control:?} {state:?} missing {selector}"))
            .center()
    };
    let lay = |desk: &mut Desk| {
        desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            state.lay(editor, window, cx);
        })
    };
    match control {
        Task | Property | Plus | Missing | RowMenu => {
            let at = match control {
                Task => center(desk, "mdlp-task-open"),
                Property => {
                    let field = desk.cx.debug_bounds("mdlp-property-field-0").unwrap();
                    point(field.left() + px(10.), field.center().y)
                }
                Plus => center(desk, "mdlp-add-row"),
                Missing => center(desk, "mdlp-cell-0-1"),
                RowMenu => {
                    let cell = center(desk, "mdlp-cell-0-0");
                    desk.cx.simulate_mouse_down(cell, Right, Default::default());
                    desk.cx.simulate_mouse_up(cell, Right, Default::default());
                    desk.pause(200);
                    let row = center(desk, "MENU_ITEM-Row");
                    desk.cx.simulate_mouse_move(row, None, Default::default());
                    desk.pause(250);
                    center(desk, "MENU_ITEM-Delete")
                }
                _ => unreachable!(),
            };
            // The button is still on the frame that was drawn before the lock.
            desk.cx.update(|window, cx| {
                desk.editor
                    .update(cx, |editor, cx| state.lay(editor, window, cx));
                window.dispatch_event(
                    gpui::MouseDownEvent {
                        position: at,
                        button: Left,
                        modifiers: Default::default(),
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(
                    gpui::MouseUpEvent {
                        position: at,
                        button: Left,
                        modifiers: Default::default(),
                        click_count: 1,
                    }
                    .to_platform_input(),
                    cx,
                );
            });
        }
        Clear | Paste | Letter => {
            let to = drag_cells(desk);
            desk.cx.simulate_mouse_up(to, Left, Default::default());
            desk.settle(150);
            desk.one_key("ctrl-c");
            assert_eq!(desk.look().clipboard.as_deref(), Some("1\t2\n3\t4"));
            if control == Letter {
                desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                    editor.replace_text_in_range(None, "z", window, cx);
                    state.lay(editor, window, cx);
                });
            } else {
                desk.cx.update(|_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string("u\tv\tw".into()))
                });
                lay(desk);
                desk.one_key(if control == Paste {
                    "ctrl-v"
                } else {
                    "backspace"
                });
            }
        }
        Resize | Move => {
            let to = drag_picture(desk, control == Resize, lay);
            desk.cx.simulate_mouse_up(to, Left, Default::default());
        }
        Heading | Citation => {
            let at = if control == Heading {
                1
            } else {
                "See [@ref]".len()
            };
            desk.select(&[at..at]);
            assert_eq!(desk.look().selections, [at..at]);
            lay(desk);
            desk.one_key("backspace");
        }
    }
}

#[gpui::test]
async fn every_control_changes_the_note_or_says_why(cx: &mut TestAppContext) {
    use Control::*;
    init(false, cx);
    let mut faults = vec![];
    for (control, note, changed) in [
        (
            Task,
            "Top.\n\n- [ ] do it\n\nEnd.",
            "Top.\n\n- [x] do it\n\nEnd.",
        ),
        (
            Property,
            "---\ndone: false\n---\n\nVisible.\n\nEnd.",
            "---\ndone: true\n---\n\nVisible.\n\nEnd.",
        ),
        (
            RowMenu,
            TABLE,
            "Top.\n\n| a | b |\n| --- | --- |\n| 3 | 4 |\n\nEnd.",
        ),
        (
            Plus,
            TABLE,
            "Top.\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n|   |   |\n\nEnd.",
        ),
        (
            Missing,
            "Top.\n\n| a | b |\n| --- | --- |\n| 1 |\n| 3 | 4 |\n\nEnd.",
            "Top.\n\n| a | b |\n| --- | --- |\n| 1 |   |\n| 3 | 4 |\n\nEnd.",
        ),
        (Clear, TABLE, EMPTY),
        (
            Letter,
            TABLE,
            "Top.\n\n| a | b |\n| --- | --- |\n| z |  |\n|  |  |\n\nEnd.",
        ),
        (
            Paste,
            TABLE,
            "Top.\n\n| a | b |   |\n| --- | --- | --- |\n| u | v | w |\n| 3 | 4 |   |\n\nEnd.",
        ),
        (Resize, IMAGE, "Top.\n\n![Plot|64](a.png)\n\nEnd."),
        (Move, IMAGE, "![Plot](a.png)\n\nTop.\n\nEnd."),
        (Heading, "\n# Heading\n\nEnd.", "# Heading\n\nEnd."),
        (Citation, "See [@ref] here.\n\nEnd.", "See  here.\n\nEnd."),
    ] {
        for (state, sheet) in [
            (State::Free, None),
            (State::Locked, None),
            (State::Exam, None),
            (State::Paper, None),
            (State::Reading, None),
            (State::Free, Some(false)),
            (State::Free, Some(true)),
        ] {
            let mut desk = open(note, cx).await;
            let covered = sheet.map(|other| {
                let view = if other {
                    let right = field_table::split(&mut desk);
                    std::mem::replace(&mut desk.editor, right)
                } else {
                    desk.editor.clone()
                };
                view.update_in(&mut desk.cx, |editor, window, cx| {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let at =
                        snapshot.anchor_before(MultiBufferOffset(note.rfind("\n\n").unwrap() - 1));
                    markdown_live_preview::lay_sheet(editor, at, window, cx);
                });
                desk.pause(300);
                assert!(
                    view.update(&mut desk.cx, |editor, cx| covered_from(editor, cx))
                        .is_some(),
                    "{control:?} {sheet:?}"
                );
                view
            });
            if control == Task && state == State::Reading {
                desk.does(ToggleReadingMode);
            }
            press(&mut desk, control, state);
            let seen = desk.look();
            let writes = state == State::Free || (state == State::Reading && control == Task);
            let expected = if writes { changed } else { note };
            let kept = desk
                .editor
                .read_with(&desk.cx, |editor, cx| state.still_there(editor, cx));
            let notices = desk.workspace.read_with(&desk.cx, |workspace, _| {
                workspace.notification_views().len()
            });
            if notices != usize::from(!writes) {
                faults.push(format!("{control:?} {state:?} notices={notices}"));
            }
            if let Some(view) = covered {
                let still = view
                    .update(&mut desk.cx, |editor, cx| covered_from(editor, cx))
                    .is_some();
                if Some(still) != sheet {
                    faults.push(format!("{control:?} other={sheet:?} covered={still}"));
                }
            }
            if seen.text != expected || !kept {
                faults.push(format!("{control:?} {state:?} kept={kept} {:?}", seen.text));
            }
            if writes && sheet.is_none() {
                if state == State::Reading {
                    desk.does(ToggleReadingMode);
                }
                desk.one_key("ctrl-z");
                if control == Letter {
                    // The field's own letter, then the control that cleared the cells.
                    assert_eq!(desk.look().text, EMPTY);
                    desk.one_key("ctrl-z");
                }
                let undone = desk.look().text;
                if undone != note {
                    faults.push(format!("{control:?} {state:?} undo {undone:?}"));
                }
            }
            // All the windows use the same path. Leave no cover for the next one.
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn writing_in_a_visible_field_lifts_my_sheet(cx: &mut TestAppContext) {
    init(false, cx);
    let note = "---\ntitle: first\n---\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\nEnd.";
    let mut desk = open_note(note, cx, Desk::settle).await;
    for (selector, from, to) in [
        ("mdlp-cell-0-0", "| 1 |", "| 1z |"),
        ("mdlp-property-field-0", "first", "firstz"),
        ("mdlp-add-property", "first\n", "first\nz: \n"),
    ] {
        desk.reset_field_note(note);
        desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            let text = editor.buffer().read(cx).snapshot(cx);
            let at = text.anchor_before(MultiBufferOffset(note.rfind("\n\n").unwrap() - 1));
            markdown_live_preview::lay_sheet(editor, at, window, cx);
        });
        desk.settle(300);
        desk.press_field(selector);
        let opened = desk.see();
        assert!(
            opened.covered.is_some() && opened.field.is_some(),
            "{selector} {opened:?}"
        );
        desk.one_key("end");
        desk.one_key("z");
        let written = desk.see();
        assert_eq!(written.text, note.replace(from, to), "{selector}");
        assert!(written.covered.is_none());
    }
}

mod landing;
