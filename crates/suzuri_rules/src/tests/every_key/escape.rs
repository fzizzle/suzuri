//! Try each control, then leave it with Escape or Enter. A mouse button held
//! through the key is released afterwards, even when the drag was cancelled.

use super::{
    controls::{EMPTY, IMAGE, TABLE},
    *,
};
use Control::*;
use gpui::{
    MouseButton::{Left, Right},
    Pixels, Point, point,
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Control {
    Cell,
    Value,
    Name,
    Resize,
    Picture,
    Row,
    Column,
    CellPress,
    Cells,
    Menu,
    Question,
}

const CARD: &str = "---\ntitle: Rods\n---\n\nTop.\n\nEnd.";
const WORDS: &str = "Top.\n\nAfter it.\n\nEnd.";

#[gpui::test]
async fn escape_leaves_the_note_and_enter_acts_once(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Vec::new();
    for (control, note, confirmed) in [
        (Cell, TABLE, TABLE.replace("1 |", "1z |")),
        (Value, CARD, CARD.replace("Rods", "Rodsz")),
        (Name, CARD, CARD.replace("Rods\n", "Rods\nz: \n")),
        (Resize, IMAGE, IMAGE.replace("Plot", "Plot|64")),
        (Picture, IMAGE, "![Plot](a.png)\n\nTop.\n\nEnd.".into()),
        (
            Row,
            TABLE,
            TABLE.replace("| 1 | 2 |\n| 3 | 4 |", "| 3 | 4 |\n| 1 | 2 |"),
        ),
        (
            Column,
            TABLE,
            "Top.\n\n| b | a |\n| --- | --- |\n| 2 | 1 |\n| 4 | 3 |\n\nEnd.".into(),
        ),
        (CellPress, TABLE, TABLE.into()),
        (Cells, TABLE, TABLE.into()),
        (Menu, TABLE, TABLE.replace("| 1 | 2 |\n", "")),
        (Question, WORDS, WORDS.into()),
    ] {
        let release_alone = matches!(control, Row | Column | Resize | Picture).then_some("release");
        for key in ["escape", "enter"].into_iter().chain(release_alone) {
            if control == CellPress && key != "escape" {
                continue;
            }
            let name = format!("{control:?}-{key}.md");
            let mut desk = open_in(note, &name, cx, Desk::settle).await;
            let right = field_table::split(&mut desk);
            let other = std::mem::replace(&mut desk.editor, right);
            other.update_in(&mut desk.cx, |editor, window, cx| {
                markdown_live_preview::lay_sheet(editor, multi_buffer::Anchor::Min, window, cx)
            });
            let cursor = note.find("Top.").unwrap();
            desk.select(&[cursor..cursor]);
            let cover = |desk: &mut Desk| other.update(&mut desk.cx, |e, cx| covered_from(e, cx));
            let edge = cover(&mut desk);
            assert!(edge.is_some(), "{name}");
            let before = desk.look();
            let last = |desk: &Desk| {
                desk.editor.read_with(&desk.cx, |e, cx| {
                    e.buffer().read(cx).last_transaction_id(cx)
                })
            };
            let step = last(&desk);
            let release = try_control(control, &mut desk);
            if release.is_some() && (desk.seen().text != note || last(&desk) != step) {
                faults.push(format!("{name}: wrote before the drop"));
            }
            let cancel = key == "escape";
            let expected = if cancel { note } else { &confirmed };
            if key != "release" {
                desk.one_key(key);
                if release.is_some() && desk.seen().text != expected {
                    faults.push(format!("{name}: key had no effect until mouse up"));
                }
            }
            if let Some(mut at) = release {
                if key != "release" {
                    at = at + point(px(2.), px(0.));
                    desk.cx.simulate_mouse_move(at, Left, Default::default());
                }
                desk.cx.simulate_mouse_up(at, Left, Default::default());
            }
            desk.settle(500);
            let after = desk.seen();
            let covered = cover(&mut desk);
            if after.text != expected
                || after.clipboard != before.clipboard
                || (cancel && (after.scroll != before.scroll || after.field.is_some()))
                || (cancel
                    && matches!(control, Picture | CellPress | Cells)
                    && after.selections != before.selections)
                || after.covered != before.covered
                || covered.is_none()
                || (cancel && covered != edge)
                || (control == Picture && !cancel && covered.is_some_and(|p| p.row != 0))
                || (control == Menu && desk.cx.debug_bounds("MENU_ITEM-Delete").is_some())
            {
                faults.push(format!(
                    "{name}: wanted {expected:?}, saw {after:?}, scroll was {}, cover {edge:?} now {covered:?}",
                    before.scroll
                ));
            }
            if control == Question {
                desk.one_key("shift-f7");
                let wanted = if cancel { "" } else { "why" };
                let found = desk.look().field.map(|f| f.0);
                if found.as_deref() != Some(wanted) {
                    faults.push(format!(
                        "{name}: expected {wanted:?} on reopening, got {found:?}"
                    ));
                }
            } else if control == Cells {
                // A selection changes no words. Enter leaves it ready for the next command.
                desk.one_key("ctrl-c");
                if (desk.look().clipboard.as_deref() == Some("1\t2\n3\t4")) == cancel {
                    faults.push(format!("{name}: wrong rectangle"));
                }
                if !cancel {
                    desk.one_key("backspace");
                    if desk.look().text != EMPTY {
                        faults.push(format!("{name}: Backspace missed the selection"));
                    }
                }
            }
            // Giving up a live edit is itself one step. The first Undo restores
            // the words, the second takes the visit back to where it started.
            let field = matches!(control, Cell | Value | Name);
            if cancel && field {
                desk.one_key("ctrl-z");
                if desk.look().text != confirmed {
                    faults.push(format!("{name}: Undo did not bring the words back"));
                }
            }
            if field || expected != note || (control == Cells && !cancel) {
                desk.one_key("ctrl-z");
                let back = desk.look();
                if back.text != note {
                    faults.push(format!("{name}: after Undo {:?}", back.text));
                }
            }
            if last(&desk) != step {
                faults.push(format!("{name}: extra undo step"));
            }
            if cancel && matches!(control, CellPress | Cells | Picture) {
                desk.one_key("q");
                let written = desk.seen().text;
                if written != format!("q{note}") {
                    faults.push(format!("{name}: next letter gave {written:?}"));
                }
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

fn try_control(control: Control, desk: &mut Desk) -> Option<Point<Pixels>> {
    let bounds = |d: &mut Desk, id: &'static str| {
        d.cx.debug_bounds(id)
            .unwrap_or_else(|| panic!("{control:?}: missing {id}"))
    };
    let center = |d: &mut Desk, id| bounds(d, id).center();
    let (from, to) = match control {
        Cell | Value | Name => {
            desk.press_field(match control {
                Cell => "mdlp-cell-0-0",
                Value => "mdlp-property-field-0",
                _ => "mdlp-add-property",
            });
            desk.one_key("end");
            desk.one_key("z");
            assert!(desk.see().field.unwrap().0.ends_with('z'));
            return None;
        }
        Question => {
            desk.one_key("shift-f7");
            desk.settle(300);
            desk.cx.simulate_input("why");
            assert_eq!(desk.see().field.unwrap().0, "why");
            return None;
        }
        Menu => {
            let at = center(desk, "mdlp-cell-0-0");
            desk.cx.simulate_mouse_down(at, Right, Default::default());
            desk.cx.simulate_mouse_up(at, Right, Default::default());
            desk.settle(200);
            // Copy, Row, Column. Choose Delete in the Row submenu.
            for key in ["home", "down", "right", "end"] {
                desk.one_key(key);
                desk.settle(150);
            }
            bounds(desk, "MENU_ITEM-Delete");
            return None;
        }
        CellPress => {
            let from = center(desk, "mdlp-cell-0-0");
            let to = center(desk, "mdlp-cell-1-1");
            desk.cx.simulate_mouse_down(from, Left, Default::default());
            desk.settle(150);
            return Some(to);
        }
        Cells => return Some(controls::drag_cells(desk)),
        Resize | Picture => return Some(controls::drag_picture(desk, control == Resize, |_| {})),
        Row => {
            let target = bounds(desk, "mdlp-cell-1-0");
            (
                center(desk, "mdlp-row-handle-0"),
                target.center() + point(px(0.), target.size.height * 0.3),
            )
        }
        Column => {
            let target = bounds(desk, "mdlp-column-handle-1");
            (
                center(desk, "mdlp-column-handle-0"),
                target.center() + point(target.size.width * 0.3, px(0.)),
            )
        }
    };
    desk.cx.simulate_mouse_down(from, Left, Default::default());
    let start = if control == Column {
        point(px(8.), px(0.))
    } else {
        point(px(0.), px(8.))
    };
    desk.cx
        .simulate_mouse_move(from + start, Left, Default::default());
    assert!(desk.cx.update(|_, cx| cx.has_active_drag()), "{control:?}");
    desk.cx.simulate_mouse_move(to, Left, Default::default());
    Some(to)
}

/// The block that started the drag can disappear before the drop.
#[gpui::test]
async fn a_drag_outlives_its_drawing(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Vec::new();
    let long = TABLE
        .replace("Top.", "Top.\n\n![Plot](a.png)")
        .replace("End.", &"Line.\n\n".repeat(60));
    let scroll = |desk: &mut Desk, row| {
        desk.editor
            .clone()
            .update_in(&mut desk.cx, |editor, window, cx| {
                editor.set_scroll_position(gpui::point(0., row), window, cx);
            });
        desk.settle(400);
    };
    for control in [Picture, Resize] {
        let gone = "Top.\n\nEnd.";
        let replaced = "Top.\n\n![Other](b.png)\n\nEnd.";
        for (key, changed) in [
            ("enter", gone),
            ("release", gone),
            ("enter", replaced),
            ("release", replaced),
            ("scroll away", long.as_str()),
        ] {
            let away = key == "scroll away";
            let mut desk = open_note(if away { &long } else { IMAGE }, cx, Desk::settle).await;
            let mut at = try_control(control, &mut desk).unwrap();
            if away {
                scroll(&mut desk, 60.);
                assert!(desk.cx.debug_bounds("MDLP-IMAGE-a.png").is_none());
                at = at + point(px(0.), px(90.));
                desk.cx.simulate_mouse_move(at, Left, Default::default());
            } else {
                desk.comes_in(changed).await;
                desk.settle(400);
                if key == "enter" {
                    desk.one_key(key);
                }
            }
            desk.cx.simulate_mouse_up(at, Left, Default::default());
            desk.settle(500);
            let mut expected = changed.to_string();
            if desk.seen().text != expected {
                faults.push(format!("{control:?} {key} changed {expected:?}"));
            }
            if away {
                scroll(&mut desk, 0.);
                let at = try_control(Row, &mut desk).unwrap();
                desk.cx.simulate_mouse_up(at, Left, Default::default());
                desk.settle(500);
                expected = expected.replace("| 1 | 2 |\n| 3 | 4 |", "| 3 | 4 |\n| 1 | 2 |");
                if desk.seen().text != expected {
                    faults.push(format!("{control:?} changed a later row drag"));
                }
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn escape_after_an_outside_edit_keeps_the_page_still(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Vec::new();
    let long = "\n\nLine.".repeat(80);
    let tail = long.as_str();
    let replaced = TABLE.replace("Top.", "![Other](b.png)");
    for (control, note, changed, type_first, tail) in [
        (Picture, IMAGE, IMAGE.replace("Top.\n\n", ""), true, tail),
        (CellPress, TABLE, replaced.clone(), true, tail),
        (CellPress, TABLE, replaced, false, tail),
        (
            Picture,
            "Top.\n\n![Plot](a.png)",
            "![Plot](a.png)".into(),
            true,
            "",
        ),
    ] {
        let mut desk = open_note(&format!("{note}{tail}"), cx, Desk::settle).await;
        desk.select(&[3..3]);
        let at = try_control(control, &mut desk).unwrap();
        let changed = changed + tail;
        desk.comes_in(&changed).await;
        desk.settle(400);
        let before = desk.seen();
        assert_eq!(before.text, changed);
        desk.one_key("escape");
        desk.cx.simulate_mouse_up(at, Left, Default::default());
        desk.settle(500);
        let after = desk.seen();
        let end = changed.len();
        if after.text != changed
            || after.field.is_some()
            || after.selections != [end..end]
            || after.scroll != before.scroll
        {
            faults.push(format!(
                "{control:?} left {:?}, scroll {} to {}",
                after.selections, before.scroll, after.scroll
            ));
        }
        let mut expected = changed;
        if type_first {
            desk.one_key("q");
            desk.settle(500);
            let typed = desk.seen();
            if typed.text != format!("{expected}q")
                || !tail.is_empty() && typed.scroll <= after.scroll
            {
                faults.push(format!(
                    "{control:?} typed at {:?}, scroll {}",
                    typed.selections, typed.scroll
                ));
            }
        } else {
            expected.pop();
        }
        desk.one_key("backspace");
        if desk.look().text != expected {
            faults.push(format!(
                "{control:?} Backspace failed after typing={type_first}, end={end}"
            ));
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn escape_obeys_a_lock_or_cover_that_arrives_during_a_picture_drag(cx: &mut TestAppContext) {
    use controls::State::{Locked, Paper};
    init(false, cx);
    let mut faults = Vec::new();
    for state in [Locked, Paper] {
        let mut desk = open_note(IMAGE, cx, Desk::settle).await;
        desk.select(&[3..3]);
        let at = try_control(Picture, &mut desk).unwrap();
        desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            state.lay(editor, window, cx)
        });
        let before = desk.look();
        desk.one_key("escape");
        desk.cx.simulate_mouse_up(at, Left, Default::default());
        let after = desk.look();
        if after.selections != before.selections || after.text != IMAGE {
            faults.push(format!(
                "{state:?} moved {:?} to {:?}",
                before.selections, after.selections
            ));
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
