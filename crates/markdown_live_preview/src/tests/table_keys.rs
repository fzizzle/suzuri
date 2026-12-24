//! What is typed while something is selected or open in a table, and the arrow keys around one.

use super::beside::{finished_note, set_note, type_text};
use super::column::{bounds, draw, open};
use super::note_files::Vault;
use super::*;
use editor::actions::{Backspace, MoveLeft, MoveRight, Newline, Paste};
use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, point, px};
use zed_actions::editor::{MoveDown, MoveUp};

const NOTE: &str = "top\n\n| a | b |\n| - | - |\n| 1 | 2 |\n| 3 | 4 |\n\nend\n";

fn click(vault: &mut Vault, selector: &'static str) {
    let at = bounds(vault, selector).center();
    vault.cx.simulate_click(at, Modifiers::none());
    draw(vault);
}

fn text(vault: &mut Vault) -> String {
    vault
        .editor
        .read_with(vault.cx, |editor, cx| editor.text(cx))
}

fn selected_unit(vault: &mut Vault) -> Option<TableUnit> {
    vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>()?;
        Some(addon.selected_table_unit.as_ref()?.unit)
    })
}

/// Selects the cells of the first row that are not the header, and the ones below them.
fn drag_over_cells(vault: &mut Vault) {
    let from = bounds(vault, "mdlp-cell-0-0").center();
    let to = bounds(vault, "mdlp-cell-1-1").center();
    let button = MouseButton::Left;
    vault
        .cx
        .simulate_mouse_down(from, button, Modifiers::none());
    draw(vault);
    vault.cx.simulate_mouse_move(to, button, Modifiers::none());
    vault.cx.simulate_mouse_up(to, button, Modifiers::none());
    draw(vault);
}

#[gpui::test]
async fn test_typing_over_selected_cells_replaces_them(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let replaced = |text: &str| {
        NOTE.replace("| 1 | 2 |", &format!("| {text} |  |"))
            .replace("| 3 | 4 |", "|  |  |")
    };

    set_note(&mut vault, NOTE);
    drag_over_cells(&mut vault);
    type_text(&mut vault, "new");
    assert_eq!(finished_note(&mut vault), replaced("new"));

    set_note(&mut vault, NOTE);
    drag_over_cells(&mut vault);
    vault.cx.dispatch_action(Newline);
    draw(&mut vault);
    assert_eq!(text(&mut vault), NOTE);
    vault
        .cx
        .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("two\nlines".into())));
    vault.cx.dispatch_action(Paste);
    draw(&mut vault);
    assert_eq!(finished_note(&mut vault), replaced("two lines"));
}

#[gpui::test]
async fn test_typing_with_a_selected_column_writes_nothing(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    click(&mut vault, "mdlp-column-handle-1");
    assert_eq!(selected_unit(&mut vault), Some(TableUnit::Column(1)));
    type_text(&mut vault, "x");
    assert_eq!(finished_note(&mut vault), NOTE);

    // Once the cursor moves, the keys are for the text again.
    vault.cx.dispatch_action(MoveRight);
    draw(&mut vault);
    assert_eq!(selected_unit(&mut vault), None);
    vault.cx.dispatch_action(Backspace);
    type_text(&mut vault, "x");
    assert_eq!(finished_note(&mut vault), NOTE.replace("top", "xop"));
}

#[gpui::test]
async fn test_a_field_stays_open_while_another_window_is_in_front(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let note = format!("---\ntitle: One\n---\n\n{NOTE}");
    for (is_cell, away, back) in [
        (true, "| 1AB |", "| 1ABCD |"),
        (false, "title: OneAB\n", "title: OneABCD\n"),
    ] {
        set_note(&mut vault, &note);
        if is_cell {
            click(&mut vault, "mdlp-cell-0-0");
        } else {
            let weak_editor = vault.editor.downgrade();
            let range = vault.editor.read_with(vault.cx, |editor, _| {
                let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
                addon
                    .applied_blocks
                    .iter()
                    .find(|applied| applied.kind == BlockRenderKind::Frontmatter)
                    .map(|applied| applied.range.clone())
                    .expect("the properties are drawn")
            });
            vault.cx.update(|window, cx| {
                start_property_edit(weak_editor, range, "title".into(), window, cx);
            });
            draw(&mut vault);
        }
        vault.cx.dispatch_action(editor::actions::MoveToEndOfLine {
            stop_at_soft_wraps: true,
        });
        type_text(&mut vault, "AB");

        vault.cx.deactivate_window();
        draw(&mut vault);
        let written = text(&mut vault);
        assert!(written.contains(away), "nothing gets lost: {written}");

        vault.cx.update(|window, _| window.activate_window());
        draw(&mut vault);
        type_text(&mut vault, "CD");
        let written = finished_note(&mut vault);
        assert!(written.contains(back), "{written}");
        assert_eq!(written.matches("CD").count(), 1);
    }
}

#[gpui::test]
async fn test_a_double_click_on_a_column_handle_selects_the_column(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    let cell = bounds(&mut vault, "mdlp-cell-0-0");
    let handle = bounds(&mut vault, "mdlp-column-handle-0");
    let position = point(handle.left() + px(6.), handle.center().y);
    for click_count in [1, 2] {
        vault.cx.simulate_event(MouseDownEvent {
            position,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        vault.cx.simulate_event(MouseUpEvent {
            position,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count,
        });
        draw(&mut vault);
        assert_eq!(text(&mut vault), NOTE);
        assert_eq!(selected_unit(&mut vault), Some(TableUnit::Column(0)));
        assert_eq!(
            bounds(&mut vault, "mdlp-cell-0-0"),
            cell,
            "nothing moves under the pointer"
        );
    }
    click(&mut vault, "mdlp-unit-delete");
    let without_column = "top\n\n| b |\n| --- |\n| 2 |\n| 4 |\n\nend\n";
    assert_eq!(text(&mut vault), without_column);
}

#[gpui::test]
async fn test_the_arrow_keys_step_over_a_table(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let table_start = NOTE.find('|').expect("a table");
    let table_end = NOTE.rfind('|').expect("a table") + 1;
    // The empty lines before and after the table.
    let (above, below) = (table_start - 1, table_end + 1);
    for (from, step, to) in [
        (above, &MoveDown as &dyn gpui::Action, below),
        (above, &MoveRight, below),
        (below, &MoveUp, above),
        (below, &MoveLeft, above),
    ] {
        set_note(&mut vault, NOTE);
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([MultiBufferOffset(from)..MultiBufferOffset(from)]);
            });
        });
        draw(&mut vault);
        vault
            .cx
            .update(|window, cx| window.dispatch_action(step.boxed_clone(), cx));
        draw(&mut vault);
        type_text(&mut vault, "x");
        let mut expected = NOTE.to_string();
        expected.insert(to, 'x');
        assert_eq!(text(&mut vault), expected, "{}", step.name());
    }

    // The column is kept on the way.
    set_note(&mut vault, NOTE);
    vault.cx.dispatch_action(MoveRight);
    vault.cx.dispatch_action(MoveRight);
    for _ in 0..3 {
        vault.cx.dispatch_action(MoveDown);
        draw(&mut vault);
    }
    type_text(&mut vault, "x");
    assert_eq!(text(&mut vault), NOTE.replace("end", "enxd"));
}

const SMALL_TABLE: &str = "| a | b |\n| - | - |\n| CH4 | 2 |\n";

/// The editor the cell that is being written is in.
fn cell_editor(vault: &mut Vault) -> Entity<Editor> {
    vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
        addon
            .active_cell
            .as_ref()
            .expect("a cell is open")
            .editor
            .clone()
    })
}

#[gpui::test]
async fn test_a_cell_that_is_written_grows_and_wraps_in_the_letter_of_the_note(
    cx: &mut TestAppContext,
) {
    let mut vault = open(cx, "").await;
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |content| {
                content.markdown_preview.get_or_insert_default().font_family =
                    Some(settings::FontFamilyName("Avenir Next".into()));
            });
        });
    });
    set_note(&mut vault, SMALL_TABLE);
    let closed = bounds(&mut vault, "mdlp-cell-0-0");

    click(&mut vault, "mdlp-cell-0-0");
    vault.cx.dispatch_action(editor::actions::MoveToEndOfLine {
        stop_at_soft_wraps: true,
    });
    type_text(&mut vault, " and some more words");
    let open = bounds(&mut vault, "mdlp-cell-0-0");
    assert!(
        open.size.width > closed.size.width,
        "the column grows while the cell is open: {closed:?} {open:?}"
    );
    let (family, interface) = cell_editor(&mut vault).update(vault.cx, |editor, cx| {
        let family = editor.style(cx).text.font_family.clone();
        let interface = theme_settings::ThemeSettings::get_global(cx)
            .ui_font
            .family
            .clone();
        (family, interface)
    });
    let note_family = vault.cx.update(|_, cx| Look::Writing.font(cx).family);
    assert_eq!(family, note_family, "the letter of the note");
    assert_ne!(family, interface, "not the letter of the interface");

    // What does not fit in the widest column goes on in a second line, and
    // Enter ends the cell without making a line of the note.
    let long = "word ".repeat(30);
    type_text(&mut vault, &long);
    let wrapped = bounds(&mut vault, "mdlp-cell-0-0");
    assert!(
        wrapped.size.height > closed.size.height,
        "the cell is taller: {closed:?} {wrapped:?}"
    );
    vault.cx.dispatch_action(Newline);
    draw(&mut vault);
    let written = text(&mut vault);
    assert_eq!(written.lines().count(), SMALL_TABLE.lines().count());
    assert!(
        written.contains(&format!("and some more words{}", long.trim_end())),
        "{written}"
    );
    assert_eq!(finished_note(&mut vault), written);
}
