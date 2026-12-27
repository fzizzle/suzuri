//! Each step seen from the note, the same cell, the next cell and the properties.

use super::*;
use crate::tests::{
    beside::{note_text, type_text},
    column::{draw, open},
    note_files::Vault,
    reading_behaviour::active,
    table_keys::{act, click, put_cursor},
};
use editor::actions::{Redo, Undo};
use strum::IntoEnumIterator as _;

const TEXT: &str = "---\ntitle: One\n---\n\ntop\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n$$\nx = y\n$$\n\nend\n\nhidden\n";
const VALUE: &str = "mdlp-property-field-0";
const CELL: &str = "mdlp-cell-0-0";

fn field(vault: &Vault) -> Option<FieldKind> {
    vault
        .editor
        .read_with(vault.cx, |editor, _| open_kind(editor))
}

#[gpui::test]
async fn undo_goes_from_each_field_into_the_note(cx: &mut TestAppContext) {
    for kind in FieldKind::iter() {
        let mut vault = open(cx, TEXT).await;
        put_cursor(&mut vault, TEXT.find("top").unwrap());
        type_text(&mut vault, "a");
        let prose = TEXT.replace("top", "atop");
        assert_eq!(note_text(&mut vault), prose);
        let (selector, written) = match kind {
            FieldKind::Cell => (CELL, prose.replace("| 1 |", "| 1b |")),
            FieldKind::Value => (VALUE, prose.replace("One", "Oneb")),
            FieldKind::Name => ("mdlp-add-property", prose.replace("One\n", "One\nb: \n")),
        };
        click(&mut vault, selector);
        assert_eq!(field(&vault), Some(kind));
        type_text(&mut vault, "b");
        assert_eq!(note_text(&mut vault), written, "{kind:?}");
        for (index, (expected, open)) in [(&prose[..], Some(kind)), (TEXT, None), (TEXT, None)]
            .into_iter()
            .enumerate()
        {
            act(&mut vault, Undo);
            assert_eq!(note_text(&mut vault), expected, "{kind:?}, undo {index}");
            assert_eq!(field(&vault), open, "{kind:?}, undo {index}");
        }
        for expected in [&prose, &written, &written] {
            act(&mut vault, Redo);
            assert_eq!(note_text(&mut vault), *expected, "{kind:?}, redo");
        }
        vault.cx.update(|window, _| window.remove_window());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, strum::EnumIter)]
enum Step {
    Cell,
    Row,
    Column,
    Property,
    Formula,
    Prose,
    OtherTable,
    OtherView,
    OtherProgram,
}

#[derive(Clone, Copy, Debug, PartialEq, strum::EnumIter)]
enum Place {
    SameCell,
    NextCell,
    Property,
    Note,
}

#[gpui::test]
async fn undo_takes_back_my_last_step_and_only_that(cx: &mut TestAppContext) {
    for step in Step::iter() {
        let mut before = TEXT.to_owned();
        if step == Step::OtherTable {
            before.push_str("\n| c | d |\n| --- | --- |\n| 5 | 6 |\n");
        }
        let mut vault = open(cx, &before).await;
        make_step(&mut vault, step).await;
        let after = note_text(&mut vault);
        assert_ne!(before, after, "{step:?}");
        // Return to the same history with Redo, so every place meets the same step.
        for sheet in [false, true] {
            for place in Place::iter() {
                eprintln!("{step:?} from {place:?}, sheet {sheet}");
                if sheet {
                    cover_below_end(&mut vault);
                }
                move_to(&mut vault, place, step);
                assert_eq!(note_text(&mut vault), after);
                assert_eq!(covered(&mut vault), sheet);
                act(&mut vault, Undo);
                // Only the note itself offers Undo of a change made outside this view.
                let outside = matches!(step, Step::OtherProgram | Step::OtherView);
                let refused = outside && place != Place::Note;
                let expected = if refused { &after } else { &before };
                assert_eq!(note_text(&mut vault), *expected);
                assert_eq!(covered(&mut vault), sheet && refused);
                act(&mut vault, Redo);
                assert_eq!(note_text(&mut vault), after);
                if covered(&mut vault) {
                    vault
                        .editor
                        .update_in(vault.cx, |e, window, cx| lift_sheet(e, window, cx));
                    draw(&mut vault);
                }
            }
        }
        vault.cx.update(|window, _| window.remove_window());
    }
}

async fn make_step(vault: &mut Vault<'_>, step: Step) {
    match step {
        Step::Cell => click(vault, CELL),
        Step::Row => return click(vault, "mdlp-add-row"),
        Step::Column => return click(vault, "mdlp-add-column"),
        Step::Property => click(vault, VALUE),
        Step::Prose => put_cursor(vault, TEXT.find("top").unwrap()),
        Step::Formula => {
            put_cursor(vault, TEXT.find("x = y").unwrap() + 1);
            assert!(
                vault
                    .editor
                    .read_with(vault.cx, |e, _| crate::open_row::open_now(e).is_some())
            );
        }
        Step::OtherTable => cell_at(vault, "| 5 |"),
        Step::OtherView => {
            let pane = vault
                .workspace
                .update_in(vault.cx, |workspace, window, cx| {
                    workspace.split_and_clone(
                        workspace.active_pane().clone(),
                        workspace::SplitDirection::Right,
                        window,
                        cx,
                    )
                })
                .await
                .unwrap();
            draw(vault);
            let other = active(vault);
            assert_ne!(other.entity_id(), vault.editor.entity_id());
            other.update_in(vault.cx, |editor, window, cx| {
                let position = MultiBufferOffset(TEXT.find("top").unwrap());
                editor.change_selections(Default::default(), window, cx, |s| {
                    s.select_ranges([position..position])
                });
            });
            type_text(vault, "Q");
            pane.update_in(vault.cx, |pane, window, cx| {
                pane.remove_item(other.entity_id(), true, true, window, cx);
            });
            return draw(vault);
        }
        Step::OtherProgram => {
            vault.write("Note.md", &TEXT.replace("top", "Qtop")).await;
            return draw(vault);
        }
    }
    type_text(vault, "Q");
}

// Both tables have the same cell selectors.
fn cell_at(vault: &mut Vault, row: &str) {
    let at = MultiBufferOffset(note_text(vault).find(row).expect("row") + 2);
    let cell = vault.editor.read_with(vault.cx, |e, cx| {
        let text = e.buffer().read(cx).snapshot(cx);
        text.anchor_before(at)..text.anchor_after(at)
    });
    let editor = vault.editor.downgrade();
    vault
        .cx
        .update(|window, cx| start_cell_edit(editor, cell, None, window, cx));
    draw(vault);
}

fn move_to(vault: &mut Vault, place: Place, step: Step) {
    let expected = match place {
        Place::SameCell | Place::NextCell => {
            let first = place == Place::SameCell;
            if step == Step::OtherTable {
                cell_at(vault, if first { "| 1 |" } else { "| 2 |" });
            } else if !(first
                && matches!(step, Step::Cell | Step::Row | Step::Column)
                && field(vault) == Some(FieldKind::Cell))
            {
                let selector = match (step, first) {
                    (Step::Row, true) => "mdlp-cell-1-0",
                    (Step::Row, false) => "mdlp-cell-1-1",
                    (Step::Column, true) => "mdlp-cell-h-2",
                    (Step::Column, false) => "mdlp-cell-0-2",
                    (_, true) => CELL,
                    (_, false) => "mdlp-cell-0-1",
                };
                click(vault, selector);
            }
            Some(FieldKind::Cell)
        }
        Place::Property => {
            click(vault, VALUE);
            Some(FieldKind::Value)
        }
        Place::Note => {
            vault.editor.update_in(vault.cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx)
            });
            draw(vault);
            let at = note_text(vault).find("top").unwrap();
            put_cursor(vault, at);
            None
        }
    };
    assert_eq!(field(vault), expected);
}

fn cover_below_end(vault: &mut Vault) {
    let at = MultiBufferOffset(note_text(vault).find("end\n").unwrap());
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let at = editor.buffer().read(cx).snapshot(cx).anchor_before(at);
        lay_sheet(editor, at, window, cx);
    });
    draw(vault);
}

fn covered(vault: &mut Vault) -> bool {
    vault
        .editor
        .update(vault.cx, |e, cx| covered_from(e, cx).is_some())
}
