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

#[gpui::test]
async fn redo_reaches_the_last_letter_after_undo_left_the_field(cx: &mut TestAppContext) {
    use editor::actions::Tab;
    let text = TEXT.replace("title: One", "title: One\nauthor: Two");
    let mut wrong = Vec::new();
    for (selector, first) in [(CELL, "x"), (VALUE, "x"), ("mdlp-add-property", "k")] {
        let mut vault = open(cx, &text).await;
        let mut steps = vec![text.clone()];
        put_cursor(&mut vault, text.find("top").unwrap());
        type_text(&mut vault, "z");
        steps.push(note_text(&mut vault));
        click(&mut vault, selector);
        type_text(&mut vault, first);
        act(&mut vault, Tab);
        steps.push(note_text(&mut vault));
        type_text(&mut vault, "a");
        steps.push(note_text(&mut vault));
        vault
            .cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(600));
        type_text(&mut vault, "b");
        steps.push(note_text(&mut vault));
        assert!(steps.windows(2).all(|pair| pair[0] != pair[1]), "{steps:?}");
        for (index, expected) in steps.iter().rev().skip(1).enumerate() {
            act(&mut vault, Undo);
            if selector == VALUE && index == 2 {
                let previous = vault.editor.read_with(vault.cx, |editor, cx| {
                    let property = editor.addon::<LivePreviewAddon>()?.open_property()?;
                    Some(property.editor.read(cx).text(cx))
                });
                assert_eq!(previous.as_deref(), Some("One"));
            }
            let actual = note_text(&mut vault);
            if actual != *expected {
                wrong.push(format!(
                    "{selector} Undo {}: {actual:?} instead of {expected:?}",
                    index + 1
                ));
            }
        }
        for (index, expected) in steps.iter().skip(1).enumerate() {
            act(&mut vault, Redo);
            let actual = note_text(&mut vault);
            if actual != *expected {
                wrong.push(format!(
                    "{selector} Redo {}: {actual:?} instead of {expected:?}",
                    index + 1
                ));
            }
        }
        vault.cx.update(|window, _| window.remove_window());
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn escape_gives_up_the_visit_even_after_undo(cx: &mut TestAppContext) {
    for selector in [CELL, VALUE, "mdlp-add-property"] {
        let mut vault = open(cx, TEXT).await;
        click(&mut vault, selector);
        type_text(&mut vault, "a");
        type_text(&mut vault, "b");
        let kept = note_text(&mut vault);
        type_text(&mut vault, "c");
        act(&mut vault, Undo);
        assert_eq!(note_text(&mut vault), kept);
        act(&mut vault, editor::actions::Cancel);
        assert_eq!(note_text(&mut vault), TEXT);
        act(&mut vault, Undo);
        assert_eq!(note_text(&mut vault), kept);
        act(&mut vault, Redo);
        assert_eq!(note_text(&mut vault), TEXT);
        vault.cx.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
async fn undo_from_the_note_keeps_a_visible_cell_in_place_and_closed(cx: &mut TestAppContext) {
    let mut vault = open(cx, TEXT).await;
    click(&mut vault, CELL);
    type_text(&mut vault, "a");
    type_text(&mut vault, "b");
    move_to(&mut vault, Place::Note, Step::Cell);
    let at = vault.cx.debug_bounds(CELL).unwrap().top();
    for (back, word) in [(true, "1a"), (true, "1"), (false, "1a"), (false, "1ab")] {
        if back {
            act(&mut vault, Undo);
        } else {
            act(&mut vault, Redo);
        }
        assert_eq!(
            note_text(&mut vault),
            TEXT.replace("| 1 |", &format!("| {word} |"))
        );
        assert_eq!(field(&vault), None);
        assert_eq!(vault.cx.debug_bounds(CELL).unwrap().top(), at);
    }
}

#[gpui::test]
async fn undo_of_tab_returns_to_the_last_cell(cx: &mut TestAppContext) {
    let mut vault = open(cx, TEXT).await;
    click(&mut vault, "mdlp-cell-0-1");
    act(&mut vault, editor::actions::Tab);
    assert_ne!(note_text(&mut vault), TEXT);
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), TEXT);
    type_text(&mut vault, "x");
    assert_eq!(note_text(&mut vault), TEXT.replace("| 2 |", "| 2x |"));
}

#[gpui::test]
async fn undo_from_a_field_recognises_joined_letters_of_this_view_only(cx: &mut TestAppContext) {
    for shared in [false, true] {
        let mut vault = open(cx, TEXT).await;
        put_cursor(&mut vault, TEXT.find("top").unwrap());
        vault.editor.update(vault.cx, |editor, cx| {
            editor.buffer().update(cx, |buffer, cx| {
                buffer.set_group_interval(std::time::Duration::from_secs(5), cx)
            });
        });
        type_text(&mut vault, "a");
        if shared {
            // A second writer adds to the same unfinalized transaction.
            let at = MultiBufferOffset(TEXT.find("top").unwrap() + 1);
            vault.editor.update(vault.cx, |editor, cx| {
                editor
                    .buffer()
                    .update(cx, |buffer, cx| buffer.edit([(at..at, "b")], None, cx));
            });
            draw(&mut vault);
        } else {
            type_text(&mut vault, "b");
        }
        let written = TEXT.replace("top", "abtop");
        assert_eq!(note_text(&mut vault), written);
        click(&mut vault, CELL);
        act(&mut vault, Undo);
        assert_eq!(
            note_text(&mut vault),
            if shared { written.as_str() } else { TEXT }
        );
        vault.cx.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
async fn undo_from_a_property_shows_the_folded_place_it_changed(cx: &mut TestAppContext) {
    for table in [true, false] {
        let mut vault = open(cx, TEXT).await;
        if table {
            click(&mut vault, CELL);
        } else {
            put_cursor(&mut vault, TEXT.find("top").unwrap() + 1);
        }
        type_text(&mut vault, "z");
        click(&mut vault, VALUE);
        let start = MultiBufferOffset(TEXT.find("top").unwrap());
        let end = MultiBufferOffset(TEXT.find("$$").unwrap());
        let inside = MultiBufferOffset(TEXT.find(if table { "1 |" } else { "op\n" }).unwrap());
        let folded = |vault: &mut Vault| {
            vault.editor.update(vault.cx, |editor, cx| {
                editor
                    .display_snapshot(cx)
                    .folds_in_range(inside..inside)
                    .next()
                    .is_some()
            })
        };
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.fold_ranges(vec![start..end], false, window, cx);
        });
        draw(&mut vault);
        assert!(folded(&mut vault));
        assert_eq!(field(&vault), Some(FieldKind::Value));
        act(&mut vault, Undo);
        assert_eq!(note_text(&mut vault), TEXT);
        assert!(!folded(&mut vault), "table {table}");
        if table {
            assert_eq!(field(&vault), Some(FieldKind::Cell));
        }
        vault.cx.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
async fn typing_after_redo_continues_at_the_restored_letter(cx: &mut TestAppContext) {
    for selector in [CELL, VALUE, "mdlp-add-property"] {
        let mut vault = open(cx, TEXT).await;
        click(&mut vault, selector);
        type_text(&mut vault, "a");
        type_text(&mut vault, "b");
        act(&mut vault, Undo);
        act(&mut vault, Redo);
        type_text(&mut vault, "c");
        let text = note_text(&mut vault);
        assert!(text.contains("abc"), "{selector}: {text:?}");
        vault.cx.update(|window, _| window.remove_window());
    }
}
