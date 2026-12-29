//! What is typed while something is selected or open in a table, and the arrow keys around one.

use super::beside::{note_text, set_note, type_text};
use super::column::{bounds, draw, open};
use super::note_files::Vault;
use super::*;
use editor::actions::{
    Backspace, Copy, Cut, DeleteLine, DeleteToNextWordEnd, DeleteToPreviousWordStart, MoveLeft,
    MoveRight, Newline, NewlineBelow, Paste, Undo,
};
use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, point, px};
use zed_actions::editor::{MoveDown, MoveUp};

pub(super) const NOTE: &str = "top\n\n| a | b |\n| - | - |\n| 1 | 2 |\n| 3 | 4 |\n\nend\n";

pub(super) fn click(vault: &mut Vault, selector: &'static str) {
    let at = bounds(vault, selector).center();
    vault.cx.simulate_click(at, Modifiers::none());
    draw(vault);
}

#[gpui::test]
async fn each_table_has_its_own_add_row_button(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for index in 0..2 {
        set_note(&mut vault, &format!("{NOTE}\n{NOTE}"));
        let button = bounds(&mut vault, "mdlp-add-row");
        let y = vault.editor.read_with(vault.cx, |editor, _| {
            let addon = editor.addon::<LivePreviewAddon>().unwrap();
            let id = addon.applied_blocks[index].block_id;
            crate::page::drawn_table_row(vault.editor.entity_id(), addon, id, 2)
                .unwrap()
                .end
        });
        let at = point(button.center().x, y + button.size.height / 2.);
        vault.cx.simulate_click(at, Modifiers::none());
        draw(&mut vault);
        type_text(&mut vault, "added");
        let note = note_text(&mut vault);
        let parts: Vec<_> = note.split("end").collect();
        assert!(
            parts[index].contains("added") && !parts[1 - index].contains("added"),
            "{index} {at:?} {button:?}: {note}"
        );
    }
}

fn selected_unit(vault: &mut Vault) -> Option<TableUnit> {
    vault.editor.read_with(vault.cx, |editor, _| {
        Some(crate::keys::selected_unit(editor)?.unit)
    })
}

/// Selects the cells of the first row that are not the header, and the ones below them.
pub(super) fn drag_over_cells(vault: &mut Vault) {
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

    for clear in ["none", "backspace", "delete", "cut"] {
        set_note(&mut vault, NOTE);
        drag_over_cells(&mut vault);
        match clear {
            "backspace" => act(&mut vault, Backspace),
            "delete" => act(&mut vault, editor::actions::Delete),
            "cut" => act(&mut vault, Cut),
            _ => {}
        }
        if clear != "none" {
            assert_eq!(note_text(&mut vault), replaced(""), "{clear}");
        }
        type_text(&mut vault, "new");
        assert_eq!(note_text(&mut vault), replaced("new"), "{clear}");
    }

    set_note(&mut vault, NOTE);
    drag_over_cells(&mut vault);
    vault.cx.dispatch_action(Newline);
    draw(&mut vault);
    assert_eq!(note_text(&mut vault), NOTE);
    vault
        .cx
        .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("two words".into())));
    vault.cx.dispatch_action(Paste);
    draw(&mut vault);
    assert_eq!(note_text(&mut vault), replaced("two words"));

    // A selection takes the lines as cells, even when they look like indented words.
    set_note(&mut vault, NOTE);
    drag_over_cells(&mut vault);
    copy_text(&mut vault, "\tone\n\ttwo");
    act(&mut vault, Paste);
    let cells = NOTE
        .replace("| 1 | 2 |", "|  | one |")
        .replace("| 3 | 4 |", "|  | two |");
    assert_eq!(note_text(&mut vault), cells);
}

fn copy_text(vault: &mut Vault, text: &str) {
    let item = ClipboardItem::new_string(text.into());
    vault.cx.update(|_, cx| cx.write_to_clipboard(item));
}

fn copied_text(vault: &mut Vault) -> String {
    let item = vault.cx.read_from_clipboard();
    item.and_then(|item| item.text()).unwrap_or_default()
}

pub(super) fn act(vault: &mut Vault, action: impl gpui::Action) {
    vault.cx.dispatch_action(action);
    draw(vault);
}

/// The cells land where the cursor is, each in a cell of its own.
#[gpui::test]
async fn cells_that_were_cut_are_pasted_as_cells(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let note = NOTE.replace("| 1 | 2 |", r"| $\|x\|$ | a\|b |");
    set_note(&mut vault, &note);
    drag_over_cells(&mut vault);
    act(&mut vault, Cut);
    let empty = NOTE
        .replace("| 1 | 2 |", "|  |  |")
        .replace("| 3 | 4 |", "|  |  |");
    assert_eq!(note_text(&mut vault), empty);
    act(&mut vault, Paste);
    assert_eq!(note_text(&mut vault), note);

    // Paste also works when the writer clicks a destination first.
    act(&mut vault, Cut);
    assert_eq!(note_text(&mut vault), empty);
    click(&mut vault, "mdlp-cell-0-0");
    act(&mut vault, Paste);
    assert_eq!(note_text(&mut vault), note);

    // What was pasted is selected, so it can be seen and taken along.
    copy_text(&mut vault, "");
    act(&mut vault, Copy);
    assert_eq!(copied_text(&mut vault), "$|x|$\ta|b\n3\t4");

    // One step back takes all of it away.
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), empty);
}

#[gpui::test]
async fn a_table_grows_for_the_cells_pasted_at_its_edge(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    drag_over_cells(&mut vault);
    act(&mut vault, Copy);
    click(&mut vault, "mdlp-cell-1-1");
    act(&mut vault, Paste);
    let grown = "top\n\n| a | b |   |\n| --- | --- | --- |\n| 1 | 2 |   |\n| 3 | 1 | 2 |\n|   | 3 | 4 |\n\nend\n";
    assert_eq!(note_text(&mut vault), grown);
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), NOTE);

    // A short row gets the cells it leaves out.
    let short = "top\n\n| a | b |\n| - | - |\n| 1 | 2 |\n| 3 |\n\nend\n";
    set_note(&mut vault, short);
    drag_over_cells(&mut vault);
    copy_text(&mut vault, "5\t6\r\n7\t8\r\n");
    act(&mut vault, Paste);
    let filled = "top\n\n| a | b |\n| --- | --- |\n| 5 | 6 |\n| 7 | 8 |\n\nend\n";
    assert_eq!(note_text(&mut vault), filled);
}

/// A row has its cells beside each other, a column has them below each other.
#[gpui::test]
async fn a_copied_row_or_column_is_pasted_as_cells(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    click(&mut vault, "mdlp-row-handle-1");
    act(&mut vault, Copy);
    click(&mut vault, "mdlp-cell-0-0");
    act(&mut vault, Paste);
    let note = NOTE.replace("| 1 | 2 |", "| 3 | 4 |");
    assert_eq!(note_text(&mut vault), note);

    set_note(&mut vault, NOTE);
    click(&mut vault, "mdlp-column-handle-0");
    act(&mut vault, Copy);
    click(&mut vault, "mdlp-cell-h-1");
    act(&mut vault, Paste);
    let note = "top\n\n| a | a |\n| - | - |\n| 1 | 1 |\n| 3 | 3 |\n\nend\n";
    assert_eq!(note_text(&mut vault), note);
}

/// Cells copied in the app keep their rows, even when their text looks like indented lines.
#[gpui::test]
async fn copied_cells_that_look_like_indented_lines_stay_cells(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let source = "top\n\n| a | b |\n| - | - |\n|  | foo |\n|  | bar |\n\nend\n";
    set_note(&mut vault, source);
    drag_over_cells(&mut vault);
    act(&mut vault, Copy);
    assert_eq!(copied_text(&mut vault), "\tfoo\n\tbar");
    click(&mut vault, "mdlp-cell-h-0");
    act(&mut vault, Paste);
    let pasted = "top\n\n|  | foo |\n| - | - |\n|  | bar |\n|  | bar |\n\nend\n";
    assert_eq!(note_text(&mut vault), pasted);
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), source);
}

#[gpui::test]
async fn uneven_lines_with_tabs_are_words_inside_a_cell(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    drag_over_cells(&mut vault);
    copy_text(&mut vault, "x|y\tz\n\tw\n");
    act(&mut vault, Paste);
    let note = NOTE
        .replace("| 1 | 2 |", r"| x\|y | z |")
        .replace("| 3 | 4 |", "|  | w |");
    assert_eq!(note_text(&mut vault), note);

    set_note(&mut vault, NOTE);
    click(&mut vault, "mdlp-cell-0-1");
    act(&mut vault, editor::actions::MoveToEnd);
    copy_text(&mut vault, "x\ty\nz");
    act(&mut vault, Paste);
    let finished = note_text(&mut vault);
    assert_eq!(finished, NOTE.replace("| 1 | 2 |", "| 1 | 2x\ty z |"));
}

#[gpui::test]
async fn test_typing_with_a_selected_column_writes_nothing(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    click(&mut vault, "mdlp-column-handle-1");
    assert_eq!(selected_unit(&mut vault), Some(TableUnit::Column(1)));
    type_text(&mut vault, "x");
    assert_eq!(note_text(&mut vault), NOTE);

    // Once the cursor moves, the keys are for the text again.
    vault.cx.dispatch_action(MoveRight);
    draw(&mut vault);
    assert_eq!(selected_unit(&mut vault), None);
    vault.cx.dispatch_action(Backspace);
    type_text(&mut vault, "x");
    assert_eq!(note_text(&mut vault), NOTE.replace("top", "xop"));
}

/// The cursor is somewhere else in the note, where nobody looks.
#[gpui::test]
async fn test_no_key_changes_the_text_elsewhere_while_cells_are_selected(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    put_cursor(&mut vault, 1);
    drag_over_cells(&mut vault);
    vault
        .cx
        .dispatch_action(DeleteToPreviousWordStart::default());
    vault.cx.dispatch_action(DeleteToNextWordEnd::default());
    vault.cx.dispatch_action(NewlineBelow);
    vault.cx.dispatch_action(DeleteLine);
    draw(&mut vault);
    assert_eq!(note_text(&mut vault), NOTE);
}

/// What was selected in a table does not keep the keys once the table is gone from the page.
#[gpui::test]
async fn test_typing_goes_to_the_cursor_once_no_table_is_drawn(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    click(&mut vault, "mdlp-column-handle-1");
    vault.cx.dispatch_action(ToggleLivePreview);
    draw(&mut vault);
    type_text(&mut vault, "x");
    assert_eq!(note_text(&mut vault), format!("x{NOTE}"));
}

pub(super) fn put_cursor(vault: &mut Vault, place: usize) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(place)..MultiBufferOffset(place)]);
        });
    });
    draw(vault);
}

/// At the start of a table, or after its last `|`, a letter would break it or not be shown.
#[gpui::test]
async fn test_what_is_typed_at_an_end_of_a_widget_gets_a_line_of_its_own(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let table = "| a | b |\n| - | - |\n| 1 | 2 |";

    let first = format!("{table}\n\nend\n");
    set_note(&mut vault, &first);
    put_cursor(&mut vault, first.len() - 2);
    // The blank line, both table rows, then the edge of the note.
    for _ in 0..4 {
        vault.cx.dispatch_action(MoveUp);
        draw(&mut vault);
    }
    type_text(&mut vault, "xy");
    assert_eq!(note_text(&mut vault), format!("xy\n\n{first}"));

    let last = format!("top\n\n{table}");
    set_note(&mut vault, &last);
    for _ in 0..4 {
        vault.cx.dispatch_action(MoveDown);
        draw(&mut vault);
    }
    type_text(&mut vault, "xy");
    assert_eq!(note_text(&mut vault), format!("{last}\n\nxy"));

    set_note(&mut vault, &first);
    vault
        .cx
        .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("word".into())));
    vault.cx.dispatch_action(Paste);
    draw(&mut vault);
    assert_eq!(note_text(&mut vault), format!("word\n\n{first}"));

    let properties = "---\ntitle: One\n---";
    set_note(&mut vault, &format!("{properties}\n\nend\n"));
    type_text(&mut vault, "xy");
    assert_eq!(note_text(&mut vault), format!("{properties}\nxy\n\nend\n"));
}

/// A table is drawn from its second line on, while the rest of it is still being typed.
#[gpui::test]
async fn test_a_table_can_be_typed_by_hand(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let lines = ["| a | b |", "| - | - |", "|1|2|", "| 3 | 4 |"];
    set_note(&mut vault, "");
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            vault.cx.dispatch_action(Newline);
        }
        for letter in line.chars() {
            type_text(&mut vault, &letter.to_string());
        }
    }
    assert_eq!(note_text(&mut vault), lines.join("\n"));
}

/// Opens the first cell below the header, or the title of the properties.
fn open_field(vault: &mut Vault, is_cell: bool) {
    if is_cell {
        return click(vault, "mdlp-cell-0-0");
    }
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
        start_property_edit(weak_editor, range, Some("title".into()), window, cx);
    });
    draw(vault);
}

/// The window comes back with the click, so the field has not had the keys again in between.
#[gpui::test]
async fn test_a_field_closes_when_the_window_comes_back_with_a_click_elsewhere(
    cx: &mut TestAppContext,
) {
    let mut vault = open(cx, "").await;
    let note = format!("---\ntitle: One\n---\n\n{NOTE}");
    for is_cell in [true, false] {
        set_note(&mut vault, &note);
        open_field(&mut vault, is_cell);
        vault.cx.deactivate_window();
        draw(&mut vault);
        let focus_handle = vault
            .editor
            .read_with(vault.cx, |editor, cx| editor.focus_handle(cx));
        vault.cx.update(|window, cx| {
            window.activate_window();
            window.focus(&focus_handle, cx);
        });
        draw(&mut vault);
        vault.editor.read_with(vault.cx, |editor, _| {
            let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
            assert!(addon.open.is_none());
        });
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
        assert_eq!(note_text(&mut vault), NOTE);
        assert_eq!(selected_unit(&mut vault), Some(TableUnit::Column(0)));
        assert_eq!(
            bounds(&mut vault, "mdlp-cell-0-0"),
            cell,
            "nothing moves under the pointer"
        );
    }
    click(&mut vault, "mdlp-unit-delete");
    let without_column = "top\n\n| b |\n| --- |\n| 2 |\n| 4 |\n\nend\n";
    assert_eq!(note_text(&mut vault), without_column);
}

#[gpui::test]
async fn the_arrow_keys_enter_and_leave_a_table(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let above = NOTE.find('|').expect("a table") - 1;
    let below = NOTE.rfind('|').expect("a table") + 2;
    for (from, step, back, cell) in [
        (
            above,
            &MoveDown as &dyn gpui::Action,
            &MoveUp as &dyn gpui::Action,
            "a",
        ),
        (above, &MoveRight, &MoveLeft, "a"),
        (below, &MoveUp, &MoveDown, "4"),
        (below, &MoveLeft, &MoveRight, "4"),
    ] {
        set_note(&mut vault, NOTE);
        put_cursor(&mut vault, from);
        vault
            .cx
            .update(|window, cx| window.dispatch_action(step.boxed_clone(), cx));
        draw(&mut vault);
        type_text(&mut vault, "x");
        vault.cx.dispatch_action(Newline);
        draw(&mut vault);
        let expected = NOTE.replace(cell, if from == above { "xa" } else { "4x" });
        assert_eq!(
            super::deleting::save_and_read(&mut vault).await,
            expected,
            "{}",
            step.name()
        );

        set_note(&mut vault, NOTE);
        put_cursor(&mut vault, from);
        for key in [step, back] {
            vault
                .cx
                .update(|window, cx| window.dispatch_action(key.boxed_clone(), cx));
            draw(&mut vault);
        }
        type_text(&mut vault, "z");
        let mut expected = NOTE.to_string();
        // Words need an empty line between them and a table.
        let written = if from == above { "z" } else { "\nz\n" };
        expected.insert_str(from, written);
        assert_eq!(
            super::deleting::save_and_read(&mut vault).await,
            expected,
            "{}",
            back.name()
        );
    }

    set_note(&mut vault, NOTE);
    put_cursor(&mut vault, above);
    vault.cx.dispatch_action(MoveDown);
    draw(&mut vault);
    vault.cx.dispatch_action(MoveRight);
    draw(&mut vault);
    vault.cx.dispatch_action(MoveRight);
    draw(&mut vault);
    type_text(&mut vault, "x");
    for _ in 0..3 {
        vault.cx.dispatch_action(MoveDown);
        draw(&mut vault);
    }
    type_text(&mut vault, "y");
    let mut expected = NOTE.to_string();
    expected.insert_str(below, "\ny\n");
    assert_eq!(
        super::deleting::save_and_read(&mut vault).await,
        expected.replace("b", "xb")
    );
}

const SMALL_TABLE: &str = "| a | b |\n| - | - |\n| CH4 | 2 |\n";

/// The editor the cell that is being written is in.
fn cell_editor(vault: &mut Vault) -> Entity<Editor> {
    vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
        addon.open_cell().expect("a cell is open").editor.clone()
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
    let field = cell_editor(&mut vault);
    vault.cx.dispatch_action(MoveUp);
    draw(&mut vault);
    assert_eq!(field, cell_editor(&mut vault), "up within the cell");
    vault.cx.dispatch_action(MoveDown);
    draw(&mut vault);
    assert_eq!(field, cell_editor(&mut vault), "down within the cell");
    vault.cx.dispatch_action(Newline);
    draw(&mut vault);
    let written = note_text(&mut vault);
    assert_eq!(written.lines().count(), SMALL_TABLE.lines().count());
    assert!(
        written.contains(&format!("and some more words{}", long.trim_end())),
        "{written}"
    );
}

/// Rows with line breaks, so that the table is taller than its estimate.
const TALL_NOTE: &str = "top\n\n| a | b |\n| - | - |\n| 1<br>x<br>y | 2 |\n| 3 | 4 |\n\nend\n";

struct DrawnTable {
    block: editor::display_map::CustomBlockId,
    /// As the page measured it.
    height: u32,
    /// What it was made with, before it was measured again.
    made_at: u32,
    /// How tall it was guessed to be, before it was on the page.
    estimate: u32,
    /// The Markdown of each cell: what it is, whether it is being parsed, and
    /// what it shows.
    cells: Vec<(gpui::EntityId, bool, String)>,
}

fn drawn_table(vault: &mut Vault) -> DrawnTable {
    vault.editor.update(vault.cx, |editor, cx| {
        let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
        let (block, estimate, made_at) = addon
            .applied_blocks
            .iter()
            .find(|applied| matches!(applied.kind, BlockRenderKind::Table(_)))
            .map(|applied| {
                let made_at = applied.properties.height.expect("it has a height");
                (applied.block_id, applied.height_estimate, made_at)
            })
            .expect("a table is drawn");
        let cells = addon
            .table_cells
            .iter()
            .flat_map(|(_, cells)| cells.values())
            .map(|markdown| {
                let id = markdown.entity_id();
                let markdown = markdown.read(cx);
                let shown = markdown.parsed_markdown_snapshot();
                (id, markdown.is_parsing(), shown.source().to_string())
            })
            .collect();
        let height = editor
            .display_snapshot(cx)
            .block_for_id(BlockId::Custom(block))
            .expect("it is on the page")
            .height();
        DrawnTable {
            block,
            height,
            made_at,
            estimate,
            cells,
        }
    })
}

/// Writes into the note and has the addon draw it. The time the frame has for
/// the parsing of the new text is what the caller set with the background
/// executor's ticks.
fn rewrite(vault: &mut Vault, from: &str, to: &str) {
    vault.editor.update(vault.cx, |editor, cx| {
        let at = editor.text(cx).find(from).expect("it is in the note");
        editor.buffer().update(cx, |buffer, cx| {
            buffer.edit(
                [(
                    MultiBufferOffset(at)..MultiBufferOffset(at + from.len()),
                    to,
                )],
                None,
                cx,
            )
        });
        recompute(editor, cx);
    });
}

/// What a table that was drawn again has to be like: made new, with the
/// Markdown of its cells and its height as they were, apart from what the
/// change itself changes.
#[track_caller]
fn assert_drawn_again(
    vault: &mut Vault,
    before: &DrawnTable,
    grown: u32,
    parsing: usize,
    what: &str,
) {
    let after = drawn_table(vault);
    assert!(
        after.block != before.block,
        "{what}: the table is drawn again"
    );
    // The page measures the new block at once, so what shows is the height it
    // was made with. Rows that came or went change it by what the estimate says.
    assert_eq!(
        after.estimate - before.estimate,
        grown,
        "{what}: the estimate"
    );
    assert_eq!(
        after.made_at,
        before.height + after.estimate - before.estimate,
        "{what}: the height it is made with"
    );
    let kept = after
        .cells
        .iter()
        .filter(|(id, ..)| before.cells.iter().any(|(old, ..)| old == id))
        .collect::<Vec<_>>();
    assert_eq!(
        kept.len(),
        before.cells.len(),
        "{what}: every cell keeps its Markdown"
    );
    assert!(
        kept.iter().all(|(_, _, text)| !text.is_empty()),
        "{what}: no cell is shown empty"
    );
    assert_eq!(
        kept.iter().filter(|(_, is_parsing, _)| *is_parsing).count(),
        parsing,
        "{what}: only what was changed is parsed again"
    );
}

#[gpui::test]
async fn test_a_table_drawn_again_keeps_its_cells_and_its_height(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, TALL_NOTE);
    let drawn = drawn_table(&mut vault);
    assert_eq!(drawn.cells.len(), 6);
    assert!(
        drawn
            .cells
            .iter()
            .all(|(_, parsing, text)| !parsing && !text.is_empty())
    );

    // One letter in a cell, with no time in the frame for its parsing: the cell
    // is still being parsed, and the old words stay in view.
    vault.cx.background_executor.set_block_on_ticks(0..=0);
    rewrite(&mut vault, "| 3 |", "| 33 |");
    assert_drawn_again(&mut vault, &drawn, 0, 1, "a letter with no time");
    vault
        .cx
        .background_executor
        .set_block_on_ticks(usize::MAX..=usize::MAX);
    draw(&mut vault);

    // One letter more, with time in the frame: the cell is parsed within the
    // frame and shows its new words in it, and no other cell changes.
    let drawn = drawn_table(&mut vault);
    rewrite(&mut vault, "| 33 |", "| 333 |");
    assert_drawn_again(&mut vault, &drawn, 0, 0, "a letter with time");
    let after = drawn_table(&mut vault);
    let before_text = |id: gpui::EntityId| {
        drawn
            .cells
            .iter()
            .find(|(old, ..)| *old == id)
            .map(|(_, _, text)| text.clone())
    };
    let changed = after
        .cells
        .iter()
        .filter(|(id, _, text)| before_text(*id).as_deref() != Some(text.as_str()))
        .map(|(_, _, text)| text.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        changed,
        ["333"],
        "a letter with time: the changed cell shows its new words"
    );
    draw(&mut vault);

    // The field writes each letter. By Enter the cell has already been parsed.
    let drawn = drawn_table(&mut vault);
    click(&mut vault, "mdlp-cell-1-1");
    vault.cx.dispatch_action(editor::actions::MoveToEndOfLine {
        stop_at_soft_wraps: true,
    });
    type_text(&mut vault, " and more");
    vault.cx.update(|window, cx| {
        let newline: &dyn gpui::Action = &Newline;
        window.dispatch_action(newline.boxed_clone(), cx)
    });
    vault
        .editor
        .update(vault.cx, |editor, cx| recompute(editor, cx));
    assert_drawn_again(&mut vault, &drawn, 0, 0, "Enter");
    assert!(note_text(&mut vault).contains("4 and more"));
    draw(&mut vault);

    // A row at the end, which is a row taller than it was.
    let drawn = drawn_table(&mut vault);
    rewrite(&mut vault, "and more |\n", "and more |\n| 5 | 6 |\n");
    assert_drawn_again(&mut vault, &drawn, 1, 0, "a row");
}

#[gpui::test]
async fn writing_bars_in_a_cell_keeps_them_inside_the_cell(cx: &mut TestAppContext) {
    for (typed, saved) in [
        (r"$|x|$", r"$\|x\|$"),
        (r"$P(A|B)$", r"$P(A\|B)$"),
        (r"$\left|a\right|$", r"$\left\|a\right\|$"),
        (
            r"$\begin{array}{c|c}a&b\end{array}$",
            r"$\begin{array}{c\|c}a&b\end{array}$",
        ),
        (r"$\|x\|$", r"$\Vert x\Vert$"),
        (r"`a|b`", r"`a\|b`"),
        ("[[Boat|sail]]", r"[[Boat\|sail]]"),
        (r"one\|two", r"one\|two"),
    ] {
        let mut vault = open(cx, NOTE).await;
        click(&mut vault, "mdlp-cell-0-1");
        vault
            .cx
            .dispatch_action(editor::actions::MoveToEndOfLine::default());
        if typed.contains("array") || typed.contains("Boat") {
            vault
                .cx
                .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(typed.into())));
            vault.cx.dispatch_action(Paste);
        } else {
            type_text(&mut vault, typed);
        }
        vault.cx.dispatch_action(editor::actions::Tab);
        draw(&mut vault);
        let expected = NOTE.replace("2 |", &format!("2{saved} |"));
        assert_eq!(super::deleting::save_and_read(&mut vault).await, expected);
        click(&mut vault, "mdlp-cell-0-1");
        vault
            .cx
            .dispatch_action(editor::actions::MoveToEndOfLine::default());
        type_text(&mut vault, "!");
        vault.cx.dispatch_action(Backspace);
        vault.cx.dispatch_action(editor::actions::Tab);
        draw(&mut vault);
        assert_eq!(super::deleting::save_and_read(&mut vault).await, expected);
    }
}

#[gpui::test]
async fn adding_a_row_keeps_the_rest_of_the_page_drawn(cx: &mut TestAppContext) {
    let second = "## Next\n\n| c | d |\n| --- | --- |\n| one<br>two | $z$ |";
    let note = format!("{}\n\n{second}", NOTE.trim_end());
    let mut vault = open(cx, &note).await;
    let check = |vault: &mut Vault| {
        vault.editor.update(vault.cx, |editor, cx| {
            let view = editor.display_snapshot(cx);
            let addon = editor.addon::<LivePreviewAddon>().unwrap();
            let tables = addon
                .applied_blocks
                .iter()
                .filter(|block| {
                    matches!(block.kind, BlockRenderKind::Table(_))
                        && view.block_for_id(BlockId::Custom(block.block_id)).is_some()
                })
                .count();
            assert_eq!(tables, 2, "both tables must stay drawn");
            assert!(
                view.text().contains("Next") && !view.text().contains("## Next"),
                "heading in {:?}",
                view.text()
            );
            assert!(addon.math_keys.iter().any(|key| key.source.as_ref() == "z"));
        });
    };
    check(&mut vault);
    let first = bounds(&mut vault, "mdlp-cell-1-0");
    vault.cx.simulate_click(
        point(first.center().x, first.bottom() + px(8.)),
        Modifiers::none(),
    );
    draw(&mut vault);
    let after = note_text(&mut vault);
    assert!(after.contains("|   |   |"), "{after}");
    assert!(after.ends_with(second), "{after}");
    check(&mut vault);
}

#[gpui::test]
async fn leaving_a_cell_draws_the_formula_just_written(cx: &mut TestAppContext) {
    use gpui::InputEvent as _;
    let mut vault = open(cx, &NOTE.replace("| 2 |", "|   |")).await;
    click(&mut vault, "mdlp-cell-0-1");
    type_text(&mut vault, "$z^2$");
    let (top, bottom) = super::column::line_of(&mut vault, "end");
    let position = point(px(225.), px((top + bottom) / 2.));
    // Draw the first frame after the click, before a new task can run.
    for event in [
        MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            modifiers: Modifiers::none(),
            first_mouse: false,
        }
        .to_platform_input(),
        MouseUpEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            modifiers: Modifiers::none(),
        }
        .to_platform_input(),
    ] {
        vault.cx.update(|window, cx| {
            window.dispatch_event(event, cx);
        });
    }
    assert!(note_text(&mut vault).contains("| $z^2$ |"));
    vault.cx.update(|window, cx| {
        window.draw(cx).clear(cx);
    });
    assert!(
        vault.cx.debug_bounds("mdlp-formula-z^2").is_some(),
        "still showing source"
    );
    draw(&mut vault);
    assert!(vault.cx.debug_bounds("mdlp-formula-z^2").is_some());
    vault.cx.update(|_, cx| {
        let key = MathKey {
            source: "z^2".into(),
            style: MathStyle::Inline,
        };
        assert_eq!(
            cx.global::<MathCache>().readers[&key],
            [vault.editor.downgrade()]
        );
    });
}

#[gpui::test]
async fn clicking_a_table_closes_the_open_formula(cx: &mut TestAppContext) {
    let source = "Top\n\n$$\n\\begin{aligned}\nx &= 1 \\\\\n  &= 2\n\\end{aligned}\n$$\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\nEnd\n";
    let mut vault = open(cx, source).await;
    let card_is_open = |vault: &mut Vault| {
        vault.editor.read_with(vault.cx, |editor, _| {
            editor
                .addon::<LivePreviewAddon>()
                .expect("a note")
                .open_row
                .is_open()
        })
    };
    put_cursor(&mut vault, source.find("x &").expect("first row") + 1);
    assert!(card_is_open(&mut vault));
    click(&mut vault, "mdlp-cell-0-0");
    let stayed_open = card_is_open(&mut vault);
    vault.cx.dispatch_action(editor::actions::SelectAll);
    type_text(&mut vault, "new");
    vault.cx.dispatch_action(Newline);
    draw(&mut vault);
    assert_eq!(
        super::deleting::save_and_read(&mut vault).await,
        source.replace("| 1 |", "| new |")
    );
    assert!(
        !stayed_open,
        "the table has the keys but the card stayed open"
    );
    assert!(!card_is_open(&mut vault));
}

#[gpui::test]
async fn an_arrow_stays_in_a_field_with_more_than_one_cursor(cx: &mut TestAppContext) {
    let source = NOTE.replace(" 1 |", " ABC |");
    let mut vault = open(cx, &source).await;
    click(&mut vault, "mdlp-cell-0-0");
    let field = cell_editor(&mut vault);
    field.update_in(vault.cx, |editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([
                MultiBufferOffset(0)..MultiBufferOffset(0),
                MultiBufferOffset(3)..MultiBufferOffset(3),
            ]);
        });
    });
    vault.cx.dispatch_action(MoveRight);
    draw(&mut vault);
    type_text(&mut vault, "z");
    assert_eq!(note_text(&mut vault), source.replace("ABC", "AzBCz"));
}

pub(super) fn active_text(vault: &mut Vault) -> Option<String> {
    vault.editor.read_with(vault.cx, |editor, cx| {
        active_cell_editor(editor).map(|field| field.read(cx).text(cx))
    })
}

#[gpui::test]
async fn arrows_at_the_two_ends_of_a_note_can_return_to_the_table(cx: &mut TestAppContext) {
    let table = "| a | b |\n| - | - |\n| c | d |";
    let mut vault = open(cx, "").await;
    let mut errors = Vec::new();
    for source in [
        table.to_string(),
        format!("{table}\n\nbody"),
        format!("body\n\n{table}"),
    ] {
        for onward in [true, false] {
            if onward && !source.starts_with('|') || !onward && !source.ends_with('|') {
                continue;
            }
            for horizontal in [false, true] {
                set_note(&mut vault, &source);
                let place = if onward { 0 } else { source.len() };
                put_cursor(&mut vault, place);
                let step = |vault: &mut Vault, forward: bool| {
                    match (horizontal, forward) {
                        (true, true) => vault.cx.dispatch_action(MoveRight),
                        (true, false) => vault.cx.dispatch_action(MoveLeft),
                        (false, true) => vault.cx.dispatch_action(MoveDown),
                        (false, false) => vault.cx.dispatch_action(MoveUp),
                    };
                    draw(vault);
                };
                step(&mut vault, onward);
                let target = if onward { "a" } else { "d" };
                if active_text(&mut vault).as_deref() != Some(target) {
                    errors.push(format!(
                        "{source:?}, horizontal {horizontal}, from {place}: {:?}",
                        active_text(&mut vault)
                    ));
                    continue;
                }
                step(&mut vault, !onward);
                assert_eq!(active_text(&mut vault), None);
                step(&mut vault, onward);
                type_text(&mut vault, "z");
                let expected = source.replace(
                    &format!(" {target} |"),
                    if onward { " za |" } else { " dz |" },
                );
                assert_eq!(note_text(&mut vault), expected);
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[gpui::test]
async fn arrows_keep_the_column_across_short_rows_and_commit_the_last_cell(
    cx: &mut TestAppContext,
) {
    let source = "Above\n\n| a | b |\n| - | - |\n| 1 |\n| 2 | 3 |\n\n| x | y |\n| - | - |\n| i | j |\n\nBelow\n";
    let mut vault = open(cx, source).await;
    put_cursor(&mut vault, source.find('|').expect("table") - 1);
    vault.cx.dispatch_action(MoveDown);
    draw(&mut vault);
    assert_eq!(active_text(&mut vault).as_deref(), Some("a"));
    for _ in 0..2 {
        vault.cx.dispatch_action(MoveRight);
        draw(&mut vault);
    }
    assert_eq!(active_text(&mut vault).as_deref(), Some("b"));
    type_text(&mut vault, "Ω");
    vault.cx.dispatch_action(MoveDown);
    draw(&mut vault);
    assert_eq!(active_text(&mut vault).as_deref(), Some("3"));
    type_text(&mut vault, "Z");
    vault.cx.dispatch_action(MoveDown);
    draw(&mut vault);
    assert_eq!(active_text(&mut vault), None);
    vault.cx.dispatch_action(MoveDown);
    draw(&mut vault);
    assert_eq!(active_text(&mut vault).as_deref(), Some("x"));
    vault.cx.dispatch_action(editor::actions::SelectRight);
    draw(&mut vault);
    type_text(&mut vault, "Q");
    assert_eq!(
        note_text(&mut vault),
        source
            .replace(" b ", " Ωb ")
            .replace(" 3 ", " Z3 ")
            .replace(" x ", " Q ")
    );
}

#[gpui::test]
async fn shift_at_a_table_keeps_the_selection_in_the_note(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    for (from, step) in [
        (
            NOTE.find('|').expect("table") - 1,
            &editor::actions::SelectRight as &dyn gpui::Action,
        ),
        (
            NOTE.rfind('|').expect("table") + 2,
            &editor::actions::SelectLeft,
        ),
        (
            NOTE.find('|').expect("table") - 1,
            &editor::actions::SelectDown,
        ),
        (
            NOTE.rfind('|').expect("table") + 2,
            &editor::actions::SelectUp,
        ),
    ] {
        put_cursor(&mut vault, from);
        vault
            .cx
            .update(|window, cx| window.dispatch_action(step.boxed_clone(), cx));
        draw(&mut vault);
        assert!(active_text(&mut vault).is_none());
        let shown = vault.editor.update(vault.cx, |editor, cx| {
            let selection = editor
                .selections
                .newest::<MultiBufferOffset>(&editor.display_snapshot(cx));
            selection.start.0..selection.end.0
        });
        assert!(!shown.is_empty());
        vault.cx.dispatch_action(editor::actions::Copy);
        draw(&mut vault);
        let copied = vault
            .cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .expect("copy");
        assert_eq!(copied, &NOTE[shown.clone()], "{from} {shown:?}");
        type_text(&mut vault, "z");
        let mut wanted = NOTE.to_string();
        wanted.replace_range(shown, "z");
        assert_eq!(note_text(&mut vault), wanted);
        vault.cx.dispatch_action(editor::actions::Undo);
        draw(&mut vault);
        assert_eq!(note_text(&mut vault), NOTE);
    }
}

#[gpui::test]
async fn the_section_after_an_empty_row_keeps_its_positions(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let first = "| a | b |\n| --- | --- |\n| 1 | 2 |\n|   |   |";
    let last = "| c | d |\n| --- | --- |\n| one<br>two | $z$ |";
    let mut wrong = Vec::new();
    for middle in [
        "## Next",
        "~~~md\n| example |\n| --- |\n| 1 |\n~~~",
        "```md\n| example |\n| --- |\n| 1 |\n```",
        "> words\n> more",
        "- one\n- two",
        "> | quote |\n> | --- |\n> | body |",
        "- | list |\n  | --- |\n  | body |",
    ] {
        let source = format!("{first}\n\n{middle}\n\n{last}");
        super::drawing_faults::show(&source, &mut cx);
        for prefix in ["", "é\n", "文"] {
            if !prefix.is_empty() {
                cx.simulate_input(prefix);
                cx.executor().run_until_parked();
            }
            let tables = cx.update_editor(|editor, _, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                extract_markers(editor, cx)
                    .expect("parsed")
                    .blocks
                    .iter()
                    .filter(|block| matches!(block.kind, BlockRenderKind::Table(_)))
                    .map(|block| {
                        snapshot
                            .text_for_range(block.range.clone())
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
            });
            if tables.first().map(|t| t.trim()) != Some(first)
                || tables.last().map(|t| t.trim()) != Some(last)
                || tables.iter().any(|t| t.contains("example"))
            {
                wrong.push(format!("{prefix:?} {middle:?} {tables:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn typing_above_sections_below_an_empty_row_keeps_them(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let between = "A long paragraph of ordinary words.\n\n".repeat(900);
    let note = format!(
        "| a | b |\n| - | - |\n| 1 | 2 |\n| 3 | 4 |\n|   |   |\n\nend\n\n{between}## Next\n\n| c | d |\n| --- | --- |\n| one<br>two | $z$ |"
    );
    super::drawing_faults::show(&note, &mut cx);
    for letter in ["é\n", "文"] {
        cx.simulate_input(letter);
        cx.executor().run_until_parked();
        let tables = cx.update_editor(|editor, _, cx| {
            let markers = extract_markers(editor, cx).expect("parse");
            markers
                .blocks
                .iter()
                .filter(|block| matches!(block.kind, BlockRenderKind::Table(_)))
                .count()
        });
        assert_eq!(tables, 2);
    }
    // An edit inside that very section must replace the old tree.
    cx.update_editor(|editor, _, cx| {
        let start = editor.text(cx).find("## Next").expect("heading");
        editor.buffer().update(cx, |buffer, cx| {
            buffer.edit(
                [(
                    MultiBufferOffset(start)..MultiBufferOffset(start + 2),
                    "###",
                )],
                None,
                cx,
            )
        });
    });
    cx.executor().run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let markers = extract_markers(editor, cx).expect("parsed");
        assert!(markers.blocks.iter().any(|block| {
            matches!(block.kind, BlockRenderKind::Heading { level: 3 })
                && snapshot
                    .text_for_range(block.range.clone())
                    .collect::<String>()
                    == "### Next"
        }));
    });
}

#[gpui::test]
async fn an_arrow_moves_an_existing_selection_without_opening_a_cell(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    let above = NOTE.find('|').expect("table") - 1;
    let below = NOTE.rfind('|').expect("table") + 2;
    for step in [
        &MoveDown as &dyn gpui::Action,
        &MoveUp,
        &MoveLeft,
        &MoveRight,
    ] {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([
                    MultiBufferOffset(above)..MultiBufferOffset(above + 4),
                    MultiBufferOffset(above + 2)..MultiBufferOffset(below),
                ]);
            });
        });
        draw(&mut vault);
        vault
            .cx
            .update(|window, cx| window.dispatch_action(step.boxed_clone(), cx));
        draw(&mut vault);
        assert!(active_text(&mut vault).is_none());
        assert_eq!(note_text(&mut vault), NOTE);
    }
}

#[gpui::test]
async fn moving_past_a_second_header_preserves_the_rows_above(cx: &mut TestAppContext) {
    // Without a blank line Markdown sees one continuous grid.
    let source = "Top\n\n| a | b |\n| - | - |\n| 1 | 2 |\n| c | d |\n| - | - |\n| 3 | 4 |\n\nEnd\n";
    let mut vault = open(cx, source).await;
    put_cursor(&mut vault, source.find('|').expect("table") - 1);
    for expected in ["a", "1", "c", "-", "3"] {
        vault.cx.dispatch_action(MoveDown);
        draw(&mut vault);
        assert_eq!(active_text(&mut vault).as_deref(), Some(expected));
    }
    type_text(&mut vault, "x");
    vault.cx.dispatch_action(MoveDown);
    draw(&mut vault);
    assert_eq!(
        super::deleting::save_and_read(&mut vault).await,
        source.replace("3", "x3")
    );
}

/// Other programs take a line right under a table for one more row of it.
#[gpui::test]
async fn what_is_typed_under_a_table_is_no_row_of_it(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    click(&mut vault, "mdlp-cell-1-1");
    act(&mut vault, Newline);
    type_text(&mut vault, "xy");
    let note = NOTE.replace("\n\nend", "\n\nxy\n\nend");
    assert_eq!(note_text(&mut vault), note);

    let last = NOTE.replace("\nend\n", "");
    set_note(&mut vault, &last);
    click(&mut vault, "mdlp-cell-1-1");
    act(&mut vault, Newline);
    copy_text(&mut vault, "word");
    act(&mut vault, Paste);
    assert_eq!(note_text(&mut vault), format!("{last}\nword"));

    // A row of its own is still one.
    set_note(&mut vault, &last);
    put_cursor(&mut vault, last.len());
    copy_text(&mut vault, "| 5 | 6 |");
    act(&mut vault, Paste);
    assert_eq!(note_text(&mut vault), format!("{last}| 5 | 6 |"));
}

/// The mark was on the row that was moved, and undo puts that row back somewhere else.
#[gpui::test]
async fn undo_leaves_no_mark_on_another_row(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, NOTE);
    let from = bounds(&mut vault, "mdlp-row-handle-0").center();
    let to = bounds(&mut vault, "mdlp-cell-1-0");
    let to = to.center() + point(px(0.), to.size.height * 0.3);
    let (left, none) = (MouseButton::Left, Modifiers::none());
    vault.cx.simulate_mouse_down(from, left, none);
    vault
        .cx
        .simulate_mouse_move(from + point(px(0.), px(6.)), left, none);
    vault.cx.simulate_mouse_move(to, left, none);
    vault.cx.simulate_mouse_up(to, left, none);
    draw(&mut vault);
    let moved = note_text(&mut vault);
    assert!(moved.find("| 3") < moved.find("| 1"), "{moved}");
    assert_eq!(selected_unit(&mut vault), Some(TableUnit::Row(1)));
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), NOTE);
    assert_eq!(selected_unit(&mut vault), None);
    click(&mut vault, "mdlp-row-handle-1");
    act(&mut vault, editor::actions::Redo);
    assert_eq!(note_text(&mut vault), moved);
    assert_eq!(selected_unit(&mut vault), None);
}

/// The words stay where they are drawn when the cell is opened.
#[gpui::test]
async fn a_cell_is_written_on_the_side_it_is_drawn_on(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let wide = "a long heading above it";
    let note = format!("top\n\n| {wide} | {wide} | {wide} |\n| --: | :-: | :-- |\n| 1 | 2 | 3 |\n");
    set_note(&mut vault, &note);
    for (selector, side) in [
        ("mdlp-cell-0-0", gpui::TextAlign::Right),
        ("mdlp-cell-0-1", gpui::TextAlign::Center),
        ("mdlp-cell-0-2", gpui::TextAlign::Left),
    ] {
        click(&mut vault, selector);
        let field = cell_editor(&mut vault);
        let align = field.update_in(vault.cx, |field, _, cx| field.style(cx).text.text_align);
        assert_eq!(align, side, "{selector}");
    }
}

/// The grammar gives up at a row without a word, but the page below is no part of that row.
#[gpui::test]
async fn an_empty_row_leaves_the_page_below_drawn(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let empty = "| a | b |\n| --- | --- |\n| 1 | 2 |\n|   |   |";
    let filled = "| a | b |\n| --- | --- |\n| 1 | 2 |\n| x |   |";
    let below = "\n\n## Next *one*\n\nWords **here** and [a link](https://example.com).\n\n> [!tip]- Folded\n> *inside\n> it*\n\n- [ ] task `code`\n- item $x$\n\n```rust\n|  |\n```";
    let quoted = |table: &str| format!("> {}\n>\n> more *words*", table.replace('\n', "\n> "));
    let listed = |table: &str| format!("- item\n\n  {}\n- next", table.replace('\n', "\n  "));
    let mut kinds = Vec::new();
    let wraps: [&dyn Fn(&str) -> String; 6] = [
        &|table| table.to_string(),
        &quoted,
        &listed,
        &|table| format!("{table}\n|  |  |\n| 3 | 4 |"),
        &|table| format!("{table}\n\nWords.\n\n{table}"),
        &|table| table.replace("|   |   |", "||").replace("| x |   |", "|x"),
    ];
    for wrap in wraps {
        // What is drawn below the row is the same with and without a word in it.
        let [seen, wanted] = [empty, filled].map(|table| {
            let source = format!("{}{below}", wrap(table));
            super::drawing_faults::show(&source, &mut cx);
            cx.update_editor(|editor, _, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let markers = extract_markers(editor, cx).expect("parsed");
                let place = |range: &Range<Anchor>| {
                    range.start.to_offset(&snapshot).0..range.end.to_offset(&snapshot).0
                };
                let places = |ranges: &[Range<Anchor>]| {
                    let mut places = ranges.iter().map(place).collect::<Vec<_>>();
                    places.sort_by_key(|range| (range.start, range.end));
                    places
                };
                let blocks = markers.blocks.iter();
                let inline = markers.inline.iter().map(|marker| marker.range.clone());
                (
                    blocks
                        .map(|block| {
                            let kind = std::mem::discriminant(&block.kind);
                            (kind, place(&block.range))
                        })
                        .collect::<Vec<_>>(),
                    places(&inline.collect::<Vec<_>>()),
                    [
                        places(&markers.bold),
                        places(&markers.italic),
                        places(&markers.link_text),
                        places(&markers.code),
                    ],
                )
            })
        });
        assert!(wanted.0.len() > 3 && wanted.2.iter().all(|places| !places.is_empty()));
        kinds.push((wrap(""), seen == wanted, format!("{seen:?}\n{wanted:?}")));
    }
    kinds.retain(|(_, is_same, _)| !is_same);
    assert!(kinds.is_empty(), "{kinds:#?}");
}

#[gpui::test]
async fn escape_in_a_field_keeps_an_edit_elsewhere(cx: &mut TestAppContext) {
    let note = format!("---\ntitle: One\n---\n\n{NOTE}");
    for cell in [true, false] {
        let mut vault = open(cx, &note).await;
        open_field(&mut vault, cell);
        type_text(&mut vault, "AB");
        rewrite(&mut vault, "top", "a longer heading");
        type_text(&mut vault, "CD");
        let typed = note_text(&mut vault);
        assert!(typed.contains("ABCD"));
        act(&mut vault, editor::actions::Cancel);
        assert_eq!(
            note_text(&mut vault),
            note.replace("top", "a longer heading")
        );

        // The two parts of the visit come back together, even from another cell.
        click(&mut vault, "mdlp-cell-0-1");
        act(&mut vault, Undo);
        assert_eq!(note_text(&mut vault), typed);
    }
}

#[gpui::test]
async fn a_cell_or_property_cannot_write_after_the_note_is_locked(cx: &mut TestAppContext) {
    let note = format!("---\ntitle: One\n---\n\n{NOTE}");
    for cell in [true, false] {
        for sheet in [false, true] {
            let mut vault = open(cx, &note).await;
            open_field(&mut vault, cell);
            let field = vault.editor.read_with(vault.cx, |editor, _| {
                if cell {
                    active_cell_editor(editor).expect("cell")
                } else {
                    editor
                        .addon::<LivePreviewAddon>()
                        .unwrap()
                        .open_property()
                        .unwrap()
                        .editor
                        .clone()
                }
            });
            vault.editor.update_in(vault.cx, |editor, window, cx| {
                if sheet {
                    lay_sheet(editor, Anchor::Min, window, cx);
                    assert!(covered_from(editor, cx).is_some());
                } else {
                    editor.set_read_only(true);
                }
            });
            // A sheet can take the focus. Deliver a late edit to the field itself.
            field.update_in(vault.cx, |field, window, cx| field.insert("AB", window, cx));
            assert_eq!(note_text(&mut vault), note);
        }
    }
}

#[gpui::test]
async fn undo_in_a_field_keeps_the_original_padding(cx: &mut TestAppContext) {
    let note = format!(
        "---\ntitle:   One \n---\n\n{}",
        NOTE.replace("| 1 |", "|   1  |")
    );
    for cell in [true, false] {
        let mut vault = open(cx, &note).await;
        open_field(&mut vault, cell);
        type_text(&mut vault, "A");
        vault.cx.dispatch_action(editor::actions::Undo);
        assert_eq!(note_text(&mut vault), note);
        // Leaving a field that was only undone does not tidy the writer's blanks.
        act(&mut vault, Newline);
        assert_eq!(note_text(&mut vault), note);
    }
}

#[gpui::test]
async fn a_no_break_space_in_a_cell_can_be_taken_away(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for (cell, cleared) in [("\u{a0}", ""), ("word\u{a0}", "word")] {
        let note = format!("top\n\n| a | b |\n| - | - |\n| {cell} | 2 |\n| 3 | 4 |\n\nend\n");
        set_note(&mut vault, &note);
        click(&mut vault, "mdlp-cell-0-0");
        act(&mut vault, editor::actions::MoveToEndOfLine::default());
        assert_eq!(active_text(&mut vault).as_deref(), Some(cell));
        act(&mut vault, Backspace);
        let cleared_note =
            format!("top\n\n| a | b |\n| - | - |\n| {cleared} | 2 |\n| 3 | 4 |\n\nend\n");
        assert_eq!(note_text(&mut vault), cleared_note, "{cell:?}");
        act(&mut vault, Newline);
        assert_eq!(
            super::deleting::save_and_read(&mut vault).await,
            cleared_note,
            "{cell:?}"
        );
        act(&mut vault, Undo);
        assert_eq!(note_text(&mut vault), note, "undo {cell:?}");
        assert_eq!(
            super::deleting::save_and_read(&mut vault).await,
            note,
            "saved undo {cell:?}"
        );
    }
}

/// Undo in an open cell puts back a no-break space that was there before the typing.
#[gpui::test]
async fn a_no_break_space_survives_undo_in_an_open_cell(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for cell in ["word\u{a0}", "\u{a0}word", "\u{a0}"] {
        for letter in [true, false] {
            let note = format!("top\n\n| a | b |\n| - | - |\n| {cell} | 2 |\n| 3 | 4 |\n\nend\n");
            set_note(&mut vault, &note);
            click(&mut vault, "mdlp-cell-0-0");
            act(&mut vault, editor::actions::MoveToEndOfLine::default());
            assert_eq!(active_text(&mut vault).as_deref(), Some(cell));
            if letter {
                type_text(&mut vault, "x");
            } else {
                act(&mut vault, Backspace);
            }
            act(&mut vault, Undo);
            assert_eq!(active_text(&mut vault).as_deref(), Some(cell), "{cell:?}");
            act(&mut vault, Newline);
            assert_eq!(note_text(&mut vault), note, "{cell:?} letter: {letter}");
            assert_eq!(
                super::deleting::save_and_read(&mut vault).await,
                note,
                "saved {cell:?} letter: {letter}"
            );
        }
    }
}

/// Blanks around a cell's words mean nothing; a no-break space is a word.
#[gpui::test]
async fn opening_and_leaving_a_cell_with_blanks_writes_nothing(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for cell in [
        "  word  ",
        "  \u{a0}word\u{a0}  ",
        "  \u{a0}  ",
        "\tword\t",
        "\u{a0}",
        "word\u{a0}",
    ] {
        let note = format!("top\n\n| a | b |\n| - | - |\n|{cell}| 2 |\n| 3 | 4 |\n\nend\n");
        set_note(&mut vault, &note);
        click(&mut vault, "mdlp-cell-0-0");
        act(&mut vault, Newline);
        assert_eq!(note_text(&mut vault), note, "{cell:?}");
        assert_eq!(
            super::deleting::save_and_read(&mut vault).await,
            note,
            "{cell:?}"
        );
    }
}

/// A no-break space in a copied cell is pasted with it.
#[gpui::test]
async fn a_no_break_space_in_a_copied_cell_is_pasted_with_it(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let source = "top\n\n| a | b |\n| - | - |\n| \u{a0} | 2 |\n| 3 | 4 |\n\nend\n";
    set_note(&mut vault, source);
    click(&mut vault, "mdlp-row-handle-0");
    act(&mut vault, Copy);
    click(&mut vault, "mdlp-cell-1-0");
    act(&mut vault, Paste);
    assert_eq!(
        note_text(&mut vault),
        source.replace("| 3 | 4 |", "| \u{a0} | 2 |")
    );
}

#[gpui::test]
async fn a_sheet_keeps_the_hidden_cell_closed_and_allows_the_visible_property(
    cx: &mut TestAppContext,
) {
    let note = format!("---\ntitle: One\n---\n\n{NOTE}\ntitle: Secret\n");
    let mut vault = open(cx, &note).await;
    let (frontmatter, cell) = vault.editor.update_in(vault.cx, |editor, window, cx| {
        let addon = editor.addon::<LivePreviewAddon>().expect("note");
        let range = addon
            .applied_blocks
            .iter()
            .find(|block| block.kind == BlockRenderKind::Frontmatter)
            .expect("properties")
            .range
            .clone();
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let (_, table) = parse_table_at(
            &snapshot,
            MultiBufferOffset(note.find("| 1 |").expect("row")),
        )
        .expect("table");
        lay_sheet(editor, Anchor::Min, window, cx);
        assert!(covered_from(editor, cx).is_some());
        (range, table.rows[0][0].clone())
    });
    let weak = vault.editor.downgrade();
    // A click can still arrive from the last frame before the cover.
    vault.cx.update(|window, cx| {
        start_cell_edit(weak.clone(), cell, None, window, cx);
    });
    assert!(active_text(&mut vault).is_none());
    vault.cx.update(|window, cx| {
        start_property_edit(
            weak.clone(),
            frontmatter.clone(),
            Some("title".into()),
            window,
            cx,
        );
    });
    assert!(vault.editor.read_with(vault.cx, |editor, _| {
        editor
            .addon::<LivePreviewAddon>()
            .unwrap()
            .open_property()
            .is_some()
    }));
    act(&mut vault, editor::actions::Cancel);

    // A reload can move a covered line into the properties. A click
    // left over from the previous drawing must not open it there.
    vault
        .write("Note.md", &note.replace("title: One", "title: Secret"))
        .await;
    draw(&mut vault);
    assert_eq!(
        vault
            .editor
            .update(vault.cx, |editor, cx| covered_from(editor, cx)),
        Some(Point::new(1, 0))
    );
    vault.cx.update(|window, cx| {
        start_property_edit(weak, frontmatter, Some("title".into()), window, cx);
    });
    assert!(vault.editor.read_with(vault.cx, |editor, _| {
        editor
            .addon::<LivePreviewAddon>()
            .unwrap()
            .open_property()
            .is_none()
    }));
}

#[gpui::test]
async fn cell_undo_does_not_take_an_outside_edit_after_tab(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    click(&mut vault, "mdlp-cell-0-0");
    rewrite(&mut vault, "end", "other");
    vault.cx.update(|_, cx| {
        cx.bind_keys([
            gpui::KeyBinding::new("tab", editor::actions::Tab, None),
            gpui::KeyBinding::new("ctrl-z", Undo, None),
        ])
    });
    vault.cx.simulate_keystrokes("tab");
    draw(&mut vault);
    assert_eq!(active_text(&mut vault).as_deref(), Some("2"));
    vault.cx.simulate_keystrokes("ctrl-z");
    draw(&mut vault);
    assert_eq!(note_text(&mut vault), NOTE.replace("end", "other"));
}

#[gpui::test]
async fn cell_redo_cannot_put_back_an_outside_edit(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    rewrite(&mut vault, "end", "other");
    vault.editor.update(vault.cx, |editor, cx| {
        editor.buffer().update(cx, |buffer, cx| buffer.undo(cx));
    });
    draw(&mut vault);
    click(&mut vault, "mdlp-cell-0-0");
    act(&mut vault, editor::actions::Redo);
    assert_eq!(note_text(&mut vault), NOTE);
}

#[gpui::test]
async fn cell_undo_stops_at_a_reload(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    let other = NOTE.replace("end", "other");
    vault.write("Note.md", &other).await;
    draw(&mut vault);
    assert_eq!(note_text(&mut vault), other);
    click(&mut vault, "mdlp-cell-0-0");
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), other);
}

#[gpui::test]
async fn cell_undo_cannot_take_a_letter_from_a_second_column(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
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
        .expect("other column");
    draw(&mut vault);
    let other = super::reading_behaviour::active(&mut vault);
    assert_ne!(other.entity_id(), vault.editor.entity_id());
    type_text(&mut vault, "Q");
    let edited = note_text(&mut vault);
    assert_eq!(edited, format!("Q{NOTE}"));
    pane.update_in(vault.cx, |pane, window, cx| {
        pane.remove_item(other.entity_id(), true, true, window, cx);
    });
    draw(&mut vault);
    click(&mut vault, "mdlp-cell-0-0");
    assert_eq!(active_text(&mut vault).as_deref(), Some("1"));
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), edited);
}

#[gpui::test]
async fn cell_undo_does_not_take_a_shared_step(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    vault.editor.update(vault.cx, |editor, cx| {
        editor.buffer().update(cx, |buffer, cx| {
            buffer.set_group_interval(std::time::Duration::from_secs(5), cx)
        });
    });
    type_text(&mut vault, "Z");
    rewrite(&mut vault, "end", "other");
    let edited = note_text(&mut vault);
    click(&mut vault, "mdlp-cell-0-0");
    act(&mut vault, Undo);
    assert!(note_text(&mut vault).contains("other"), "{edited}");
}

#[gpui::test]
async fn cell_paste_after_refresh_can_be_undone_and_typed_over(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    drag_over_cells(&mut vault);
    act(&mut vault, Copy);
    click(&mut vault, "mdlp-cell-0-0");
    type_text(&mut vault, "x");
    rewrite(&mut vault, "1x", "red");
    draw(&mut vault);
    assert_eq!(active_text(&mut vault).as_deref(), Some("red"));
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), NOTE.replace("1", "red"));
    act(&mut vault, Paste);
    assert_eq!(note_text(&mut vault), NOTE);
    click(&mut vault, "mdlp-cell-1-0");
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), NOTE.replace("1", "red"));
    assert_eq!(active_text(&mut vault).as_deref(), Some("red"));
    type_text(&mut vault, "y");
    assert_eq!(note_text(&mut vault), NOTE.replace("1", "redy"));
}

fn undo_note(vault: &mut Vault) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.undo(&Undo, window, cx);
    });
    draw(vault);
}

#[gpui::test]
async fn cell_redo_after_the_note_took_back_the_previous_cell(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    click(&mut vault, "mdlp-cell-0-0");
    type_text(&mut vault, "x");
    let edited = note_text(&mut vault);
    act(&mut vault, editor::actions::Tab);
    undo_note(&mut vault);
    assert_eq!(note_text(&mut vault), NOTE);
    assert_eq!(active_text(&mut vault).as_deref(), Some("2"));
    act(&mut vault, editor::actions::Redo);
    assert_eq!(note_text(&mut vault), edited);
    assert_eq!(active_text(&mut vault).as_deref(), Some("1x"));
}

#[gpui::test]
async fn cell_redo_after_the_note_took_back_its_own_words(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    click(&mut vault, "mdlp-cell-0-0");
    type_text(&mut vault, "x");
    let edited = note_text(&mut vault);
    undo_note(&mut vault);
    assert_eq!(note_text(&mut vault), NOTE);
    assert_eq!(active_text(&mut vault).as_deref(), Some("1"));
    act(&mut vault, editor::actions::Redo);
    assert_eq!(note_text(&mut vault), edited);
    assert_eq!(active_text(&mut vault).as_deref(), Some("1x"));
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), NOTE);
    assert_eq!(active_text(&mut vault).as_deref(), Some("1"));
    type_text(&mut vault, "z");
    assert_eq!(note_text(&mut vault), NOTE.replace("1", "1z"));
}

#[gpui::test]
async fn cell_refresh_when_the_table_delimiter_is_gone(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    click(&mut vault, "mdlp-cell-0-0");
    rewrite(&mut vault, "| - | - |", "No more table");
    draw(&mut vault);
    type_text(&mut vault, "X");
    assert_eq!(
        note_text(&mut vault),
        NOTE.replace("| - | - |", "No more table")
    );
    assert_eq!(active_text(&mut vault), None);
}

#[gpui::test]
async fn cell_undo_with_a_cover(cx: &mut TestAppContext) {
    for exam in [true, false] {
        let mut vault = open(cx, NOTE).await;
        click(&mut vault, "mdlp-cell-0-0");
        type_text(&mut vault, "x");
        let edited = note_text(&mut vault);
        act(&mut vault, editor::actions::Tab);
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            if exam {
                crate::reading::read(editor, window, cx);
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let from =
                    snapshot.anchor_before(MultiBufferOffset(NOTE.find('|').expect("table")));
                crate::lay_cover(
                    editor,
                    crate::CoverOf::Exam,
                    crate::Cover::parts(vec![from..Anchor::Max], vec![]),
                    window,
                    cx,
                );
            } else {
                lay_sheet(editor, Anchor::Min, window, cx);
            }
        });
        draw(&mut vault);
        let covered = |vault: &mut Vault| {
            vault.editor.read_with(vault.cx, |editor, cx| {
                note_is_covered(editor, cx) || crate::sheet::is_laid(editor)
            })
        };
        assert!(covered(&mut vault));
        assert_eq!(active_text(&mut vault), None);
        vault
            .cx
            .update(|_, cx| cx.bind_keys([gpui::KeyBinding::new("ctrl-z", Undo, None)]));
        vault.cx.simulate_keystrokes("ctrl-z");
        draw(&mut vault);
        assert_eq!(active_text(&mut vault), None);
        if exam {
            assert!(covered(&mut vault));
            assert_eq!(note_text(&mut vault), edited);
            assert!(vault.cx.debug_bounds("mdlp-cell-0-0").is_none());
        } else {
            // As for ordinary words, Undo in the note lifts a writing sheet.
            assert!(!covered(&mut vault));
            assert_eq!(note_text(&mut vault), NOTE);
        }
    }
}

#[gpui::test]
async fn cell_positions_after_empty_rows_and_multibyte_letters(cx: &mut TestAppContext) {
    for row in ["|  |  |", "|\t|\t|", "|||", "||  |"] {
        let note = format!(
            "Café 文\n\n> | a | b |\n> | - | - |\n> {row}\n\n- | a | b |\n  | - | - |\n  {row}\n  | 3 | 4 |\n\n## Été\n\n$λ$"
        );
        let mut vault = open(cx, &note.replace('\n', "\r\n")).await;
        type_text(&mut vault, "È語");
        click(&mut vault, "mdlp-cell-1-1");
        assert_eq!(active_text(&mut vault).as_deref(), Some("4"));
        type_text(&mut vault, "漢");
        assert_eq!(
            note_text(&mut vault),
            format!("È語{}", note.replace("4", "4漢"))
        );
        assert!(vault.cx.debug_bounds("mdlp-formula-λ").is_some(), "{row}");
    }
}

#[gpui::test]
async fn cell_paste_with_a_short_delimiter_and_no_outer_bars(cx: &mut TestAppContext) {
    let source = "top\n\na | b\n- | -\n1 | 2\n3 | 4\n\nend\n";
    let mut vault = open(cx, source).await;
    drag_over_cells(&mut vault);
    copy_text(&mut vault, "a\tb\nc\td");
    act(&mut vault, Paste);
    assert_eq!(
        note_text(&mut vault),
        source.replace("1 | 2\n3 | 4", " a | b \n c | d ")
    );
}

#[gpui::test]
async fn opening_and_closing_a_long_cell_keeps_the_first_draw_still(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    let mut vault = open(cx, "").await;
    for repetitions in [1, 8, 40] {
        let long = "long value ".repeat(repetitions);
        let source =
            format!("top\n\n| a | b |\n| - | - |\n| {long} | 2 |\n| 3 | 4 |\n\nThe end.\n");
        for width in [900., 400., 240.] {
            for way in [
                "top, escape",
                "top, enter",
                "top, x, undo, escape",
                "short, top, short",
                "heading, escape",
            ] {
                set_note(&mut vault, &source);
                super::column::resize(&mut vault, width);
                draw(&mut vault);
                for step in way.split(", ") {
                    let selector = match step {
                        "top" => Some("mdlp-cell-0-0"),
                        "short" => Some("mdlp-cell-1-1"),
                        "heading" => Some("mdlp-cell-h-0"),
                        _ => None,
                    };
                    let place = selector
                        .and_then(|selector| vault.cx.debug_bounds(selector))
                        .map(|cell| point(cell.left() + px(14.), cell.top() + px(12.)));
                    let note = vault.editor.clone();
                    editor::page_counts::take();
                    match (step, place) {
                        ("escape", _) => vault.cx.dispatch_action(editor::actions::Cancel),
                        ("enter", _) => vault.cx.dispatch_action(Newline),
                        ("undo", _) => vault.cx.dispatch_action(Undo),
                        ("x", _) => vault.cx.simulate_input("x"),
                        (_, Some(place)) => vault.cx.simulate_click(place, Modifiers::none()),
                        _ => {
                            failures.push(format!("{repetitions} {width} {way}: missing {step}"));
                            continue;
                        }
                    }
                    let (count, field) = vault.cx.update(|window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                        let count = editor::page_counts::take()
                            .remove(&note.entity_id())
                            .map(|counts| counts.new_heights);
                        let field =
                            active_cell_editor(note.read(cx)).map(|field| field.read(cx).text(cx));
                        (count, field)
                    });
                    let expected = match step {
                        "top" => Some(long.trim()),
                        "short" => Some("4"),
                        "heading" => Some("a"),
                        "escape" | "enter" => None,
                        "x" | "undo" => Some(long.trim()),
                        _ => unreachable!(),
                    };
                    let state_ok = match step {
                        "x" => field.as_deref().is_some_and(|text| {
                            text.matches('x').count() == 1
                                && text.replace('x', "").trim() == long.trim()
                        }),
                        _ => field.as_deref().map(str::trim) == expected,
                    };
                    if count != Some(0) || !state_ok {
                        failures.push(format!("{repetitions} {width} [{way}] {step}: corrections={count:?} state_ok={state_ok}"));
                    }
                    draw(&mut vault);
                }
                vault.cx.dispatch_action(editor::actions::Cancel);
                draw(&mut vault);
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
