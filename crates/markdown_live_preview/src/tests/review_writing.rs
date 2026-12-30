//! Edits in the drawing and the exact bytes that reach the file.
use super::beside::{drag, drawn, set_note, type_text};
use super::column::{bounds, draw, open};
use super::deleting::save_and_read;
use super::note_files::Vault;
use super::note_menu::place_of;
use super::*;
use editor::actions::{
    Backspace, Copy, Cut, Delete, DeleteToNextWordEnd, DeleteToPreviousWordStart, MoveToEndOfLine,
    Newline, Paste, Redo, SelectDown, Tab, Undo,
};

fn text(vault: &mut Vault) -> String {
    vault
        .editor
        .read_with(vault.cx, |editor, cx| editor.text(cx))
}

fn select(vault: &mut Vault, places: &[Range<usize>]) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.finalize_last_transaction(cx);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges(
                places
                    .iter()
                    .map(|r| MultiBufferOffset(r.start)..MultiBufferOffset(r.end)),
            )
        });
    });
    draw(vault);
}

fn cursors(vault: &mut Vault) -> Vec<Range<usize>> {
    vault.editor.read_with(vault.cx, |editor, cx| {
        selection_offset_ranges(editor, &editor.buffer().read(cx).snapshot(cx))
    })
}

fn key(vault: &mut Vault, name: &str) {
    match name {
        "back" => vault.cx.dispatch_action(Backspace),
        "delete" => vault.cx.dispatch_action(Delete),
        "ctrl-back" => vault
            .cx
            .dispatch_action(DeleteToPreviousWordStart::default()),
        "ctrl-delete" => vault.cx.dispatch_action(DeleteToNextWordEnd::default()),
        "enter" => vault.cx.dispatch_action(Newline),
        "end" => vault.cx.dispatch_action(MoveToEndOfLine::default()),
        "tab" => vault.cx.dispatch_action(Tab),
        "undo" => vault.cx.dispatch_action(Undo),
        "redo" => vault.cx.dispatch_action(Redo),
        "copy" => vault.cx.dispatch_action(Copy),
        "cut" => vault.cx.dispatch_action(Cut),
        "paste" => {
            vault
                .cx
                .update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("π".into())));
            vault.cx.dispatch_action(Paste);
        }
        other => vault.cx.simulate_input(other),
    }
    draw(vault);
}

fn clipboard(vault: &mut Vault) -> String {
    vault
        .cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("copied text")
}

fn cell(vault: &mut Vault) -> String {
    // Beside the words: a click on a link opens it.
    let cell = bounds(vault, "mdlp-cell-0-1");
    let at = gpui::point(cell.right() - px(3.), cell.center().y);
    vault.cx.simulate_click(at, Modifiers::none());
    draw(vault);
    vault.editor.read_with(vault.cx, |editor, cx| {
        active_cell_editor(editor).expect("cell").read(cx).text(cx)
    })
}

fn table(value: &str) -> String {
    format!(
        "Above\n\n| A | B | C |\n| - | - | - |\n| first | {value} | last |\n| 2 | 3 | 4 |\n\nBelow\n"
    )
}

const CELLS: &[&str] = &[
    r"$\|x\|$",
    r"$\\|x\\|$",
    r"$\\\|x\\\|$",
    r"$x\\|y$",
    r"$x\\\|y$",
    r"one\|two",
    r"two\\\|three",
    r"`a\|b`",
    r"`a\\\|b`",
    r"[[roof\|top]]",
    r"$\begin{array}{c\|c}a&b\end{array}$",
];

#[gpui::test]
async fn tab_with_no_edit_preserves_every_bar(cx: &mut TestAppContext) {
    for value in CELLS
        .iter()
        .copied()
        .chain([r"$|x|$", r"$a|b$", r"`a\\|b`"])
    {
        let source = table(value);
        let mut vault = open(cx, &source).await;
        for leave in ["tab", "enter"] {
            let field = cell(&mut vault);
            key(&mut vault, leave);
            assert_eq!(text(&mut vault), source, "field {field:?}");
            assert_eq!(save_and_read(&mut vault).await, source, "field {field:?}");
        }
    }
}

#[gpui::test]
async fn typing_one_letter_keeps_the_other_signs_of_a_cell(cx: &mut TestAppContext) {
    let mut wrong = Vec::new();
    for &value in CELLS {
        let source = table(value);
        let mut vault = open(cx, &source).await;
        let mut expected = value.to_owned();
        for pass in 0..2 {
            let previous = text(&mut vault);
            let field = cell(&mut vault);
            key(&mut vault, "end");
            key(&mut vault, "z");
            key(&mut vault, "enter");
            expected.push('z');
            let got = save_and_read(&mut vault).await;
            if got != table(&expected) {
                wrong.push(format!(
                    "{value:?} pass {pass} field {field:?} got {:?}",
                    got.lines().nth(4)
                ));
            }
            key(&mut vault, "undo");
            assert_eq!(save_and_read(&mut vault).await, previous, "undo {value}");
            key(&mut vault, "redo");
            assert_eq!(save_and_read(&mut vault).await, got, "redo {value}");
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn dragging_a_selection_moves_all_of_the_table_and_undo_selects_it_again(
    cx: &mut TestAppContext,
) {
    let source = "Above\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\nBelow\n";
    let mut vault = open(cx, source).await;
    let start = source.find('b').expect("above");
    let end = source.rfind('|').expect("table") + 1;
    select(&mut vault, &[start..source.find('-').expect("inside")]);
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let selection = *editor.selections.newest_anchor();
        let target = editor.display_snapshot(cx).max_point();
        editor.move_selection_on_drop(&selection, target, true, window, cx);
    });
    draw(&mut vault);
    assert_eq!(
        text(&mut vault),
        format!(
            "{}{}{}",
            &source[..start],
            &source[end..],
            &source[start..end]
        )
    );
    key(&mut vault, "undo");
    assert_eq!(save_and_read(&mut vault).await, source);
    assert_eq!(cursors(&mut vault), [start..end]);
}

#[gpui::test]
async fn copy_and_replacement_use_the_visible_selection(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let mut wrong = Vec::new();
    for block in [
        "$$\nx=5\n$$",
        "| a | b |\n| - | - |\n| c | d |",
        "![[chart.svg]]",
        "> [!note]- Box\n> words",
    ] {
        let source = format!("Top\n\n{block}\n\nEnd\n");
        let start = 1;
        let edge = 5 + block.len() / 2;
        set_note(&mut vault, &source);
        select(&mut vault, &[start..edge]);
        // Resolve through the display map while the block is still on the page.
        // Copy and the editing commands may take it off before reading the range.
        let shown = vault.editor.update(vault.cx, |editor, cx| {
            let selection = editor
                .selections
                .newest::<MultiBufferOffset>(&editor.display_snapshot(cx));
            selection.start.0..selection.end.0
        });
        // The drag handler takes the raw anchors when the mouse goes down.
        assert_eq!(
            cursors(&mut vault),
            std::slice::from_ref(&shown),
            "drag {block}"
        );
        key(&mut vault, "copy");
        let copied = clipboard(&mut vault);
        if copied != source[shown.clone()] {
            wrong.push(format!(
                "{block:?} shows {:?} but copies {copied:?}",
                &source[shown.clone()]
            ));
        }
        for action in [
            "back",
            "delete",
            "ctrl-back",
            "ctrl-delete",
            "cut",
            "Z",
            "paste",
            "enter",
        ] {
            set_note(&mut vault, &source);
            select(&mut vault, &[start..edge]);
            let replacement = match action {
                "Z" => "Z",
                "paste" => "π",
                "enter" => "\n",
                _ => "",
            };
            let mut expected = source.clone();
            expected.replace_range(shown.clone(), replacement);
            key(&mut vault, action);
            let got = save_and_read(&mut vault).await;
            if got != expected
                || (action == "cut" && clipboard(&mut vault) != source[shown.clone()])
            {
                wrong.push(format!(
                    "{block:?} {action} copied {copied:?} got {got:?}, clipboard {:?}",
                    clipboard(&mut vault)
                ));
            }
            if got != source {
                key(&mut vault, "undo");
                assert_eq!(save_and_read(&mut vault).await, source, "undo {action}");
                assert_eq!(
                    cursors(&mut vault),
                    std::slice::from_ref(&shown),
                    "undo {action} in {block}"
                );
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn the_whole_property_card_shows_its_selection(cx: &mut TestAppContext) {
    use theme::ActiveTheme as _;

    let source = "---\ntitle: One\ncourse: Statics\n---\nBody text.\n";
    let mut vault = open(cx, source).await;
    let body = source.find("Body").unwrap();
    for (range, selected) in [
        (0..0, false),
        (0..1, false),
        (body..0, true),
        (body..body, false),
    ] {
        select(&mut vault, std::slice::from_ref(&range));
        let field = bounds(&mut vault, "mdlp-property-field-1");
        let highlighted = vault.cx.update(|window, cx| {
            let theme = cx.theme();
            let color = theme
                .colors()
                .editor_background
                .blend(theme.players().local().selection);
            let at = field.center().scale(window.scale_factor());
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.bounds.contains(&at) && quad.background == color.into())
        });
        assert_eq!(highlighted, selected, "{range:?}");
        let words = painted_text(vault.cx);
        assert!(
            words.contains("course") && words.contains("Statics"),
            "{words:?}"
        );
    }
}

fn drag_over_delimiter(vault: &mut Vault, backwards: bool) {
    let mut start = place_of("---", &vault.editor, vault.cx);
    start.x -= gpui::px(4.);
    let end = start + gpui::point(gpui::px(60.), gpui::px(0.));
    if backwards {
        drag(vault, end, start);
    } else {
        drag(vault, start, end);
    }
}

#[gpui::test]
async fn saved_property_delimiter_stays_visible_during_selection(cx: &mut TestAppContext) {
    let source = "---\ntitle: One\ncourse: Statics\n---\nBody text.\n";
    for gesture in ["shift-home", "drag"] {
        let mut vault = open(cx, source).await;
        super::reading_behaviour::put_cursor(&mut vault, 1);
        key(&mut vault, "end");
        key(&mut vault, "x");
        if gesture == "shift-home" {
            vault.cx.dispatch_action(zed_actions::editor::MoveUp);
            draw(&mut vault);
            assert_eq!(cursors(&mut vault), [3..3]);
        }
        let changed = std::rc::Rc::new(std::cell::Cell::new(false));
        let _events = vault.cx.update(|_, cx| {
            let changed = changed.clone();
            cx.subscribe(&vault.editor, move |_, event: &EditorEvent, _| {
                if matches!(event, EditorEvent::FileHandleChanged) {
                    changed.set(true);
                }
            })
        });
        let saved = source.replace("One", "Onex");
        assert_eq!(save_and_read(&mut vault).await, saved);
        draw(&mut vault);
        assert!(changed.get(), "save must report FileHandleChanged");
        assert!(vault.cx.debug_bounds("mdlp-add-property").is_none());
        if gesture == "shift-home" {
            vault
                .cx
                .dispatch_action(editor::actions::SelectToBeginningOfLine::default());
        } else {
            drag_over_delimiter(&mut vault, false);
        }
        draw(&mut vault);
        assert_eq!(cursors(&mut vault), [0..3], "{gesture}");
        assert!(
            vault.cx.debug_bounds("mdlp-add-property").is_none(),
            "{gesture}"
        );
        key(&mut vault, "X");
        assert_eq!(text(&mut vault), saved.replacen("---", "X", 1), "{gesture}");
    }
}

#[gpui::test]
async fn selecting_the_opening_property_delimiter_keeps_it_visible(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for (gesture, last) in [
        ("shift-home", "course: Statics"),
        ("shift-home", "tags:\n  - one\n  - two"),
        ("drag", "course: Statics"),
        ("reverse drag", "course: Statics"),
        ("find", "course: Statics"),
    ] {
        let source = format!("---\ntitle: One\n{last}\n---\nBody text.\n");
        for (action, replacement) in [("X", "X"), ("paste", "π"), ("cut", "")] {
            set_note(&mut vault, &source);
            if gesture != "find" {
                select(&mut vault, &[4..4]);
            }
            match gesture {
                "shift-home" => {
                    key(&mut vault, "end");
                    vault.cx.dispatch_action(zed_actions::editor::MoveUp);
                    draw(&mut vault);
                    vault
                        .cx
                        .dispatch_action(editor::actions::SelectToBeginningOfLine::default());
                }
                "find" => super::reading_hits::go_to(&mut vault, "---"),
                _ => drag_over_delimiter(&mut vault, gesture == "reverse drag"),
            }
            draw(&mut vault);
            assert_eq!(cursors(&mut vault), [0..3], "{gesture}");
            assert!(
                vault.cx.debug_bounds("mdlp-add-property").is_none(),
                "{gesture}"
            );
            key(&mut vault, action);
            assert_eq!(
                text(&mut vault),
                source.replacen("---", replacement, 1),
                "{gesture} {action}"
            );
            key(&mut vault, "undo");
            assert_eq!(text(&mut vault), source, "undo {gesture} {action}");
            assert_eq!(cursors(&mut vault), [0..3], "undo {gesture} {action}");
            assert!(
                vault.cx.debug_bounds("mdlp-add-property").is_none(),
                "undo {gesture} {action}"
            );
            key(&mut vault, "Y");
            assert_eq!(
                text(&mut vault),
                source.replacen("---", "Y", 1),
                "after undo {gesture} {action}"
            );
        }
    }
}

#[gpui::test]
async fn property_delimiter_commands_show_each_replacement(cx: &mut TestAppContext) {
    use editor::actions::{SelectNext, SelectToBeginningOfLine, UndoSelection};

    let source = "---\ntitle: One\ncourse: Statics\n---\nBody --- text.\n";
    let end = source.rfind("---").unwrap() + 3;
    for (command, len) in [
        ("start", 0),
        ("next", 3),
        ("next", 2),
        ("next", 1),
        ("skip", 1),
        ("undo", 3),
        ("undo", 2),
        ("undo", 1),
    ] {
        let mut vault = open(cx, source).await;
        bounds(&mut vault, "mdlp-add-property");
        let mut expected = source.to_string();
        let mut ranges = vec![0..len];
        match command {
            "start" => {
                assert_eq!(cursors(&mut vault), [0..0]);
                vault.cx.dispatch_action(SelectNext::default());
                draw(&mut vault);
                assert_eq!(cursors(&mut vault), [0..0]);
                bounds(&mut vault, "mdlp-add-property");
                key(&mut vault, "X");
                assert_eq!(text(&mut vault), source.replace("Body", "X\nBody"));
                continue;
            }
            "undo" => {
                select(&mut vault, &[len..len]);
                vault.cx.dispatch_action(SelectToBeginningOfLine::default());
                draw(&mut vault);
                assert_eq!(cursors(&mut vault), [0..len]);
                assert!(vault.cx.debug_bounds("mdlp-add-property").is_none());
                let body = place_of("Body", &vault.editor, vault.cx);
                vault.cx.simulate_click(body, Modifiers::none());
                draw(&mut vault);
                bounds(&mut vault, "mdlp-add-property");
                for _ in 0..3 {
                    vault.cx.dispatch_action(UndoSelection);
                    draw(&mut vault);
                    if cursors(&mut vault) == [0..len] {
                        break;
                    }
                }
            }
            _ => {
                let at = end - len;
                select(&mut vault, &[at..end]);
                vault.cx.dispatch_action(SelectNext {
                    replace_newest: command == "skip",
                });
                if command == "next" {
                    ranges.push(at..end);
                    expected.replace_range(at..end, "X");
                }
            }
        }
        draw(&mut vault);
        assert_eq!(cursors(&mut vault), ranges, "{command} {len}");
        assert!(
            vault.cx.debug_bounds("mdlp-add-property").is_none(),
            "{command} {len}"
        );
        expected.replace_range(0..len, "X");
        key(&mut vault, "X");
        assert_eq!(text(&mut vault), expected, "{command} {len}");
    }
}

#[gpui::test]
async fn a_selection_from_a_property_into_the_body_keeps_its_ends(cx: &mut TestAppContext) {
    let source = "---\ntitle: One\ncourse: Statics\n---\nBody text.\n";
    let field = source.find("course").unwrap();
    let body = source.find("Body").unwrap();
    let mut vault = open(cx, "").await;
    let fence = body - 1;
    for (step, expected) in [
        ("extend", field..body),
        ("reverse", field..body),
        ("home", 0..field),
        ("fence", field..fence),
        ("whole", 0..fence),
        ("up", 0..body),
    ] {
        set_note(&mut vault, source);
        match step {
            "extend" | "up" => {
                let from = if step == "up" { body } else { field };
                select(&mut vault, &[from..from]);
                for _ in 0..2 {
                    if step == "up" {
                        vault.cx.dispatch_action(editor::actions::SelectUp);
                    } else {
                        vault.cx.dispatch_action(SelectDown);
                    }
                    draw(&mut vault);
                }
            }
            "home" => {
                select(&mut vault, &[field..field]);
                vault.cx.dispatch_action(editor::actions::SelectToBeginning);
                draw(&mut vault);
            }
            "reverse" => select(&mut vault, &[body..field]),
            _ => select(&mut vault, std::slice::from_ref(&expected)),
        }
        assert_eq!(
            cursors(&mut vault),
            std::slice::from_ref(&expected),
            "{step}"
        );
        assert_eq!(
            vault.cx.debug_bounds("mdlp-add-property").is_some(),
            matches!(step, "whole" | "up"),
            "{step}"
        );
        let mut wanted = source.to_string();
        wanted.replace_range(expected, "X");
        key(&mut vault, "X");
        assert_eq!(text(&mut vault), wanted, "{step}");
    }
}

/// Without Vim a drawing that the mouse or shift and the arrows reach is
/// selected whole.
#[gpui::test]
async fn a_drag_and_shift_with_an_arrow_take_a_drawing_whole(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let mut wrong = Vec::new();
    for block in ["| a | b |\n| - | - |\n| c | d |", "![[chart.svg]]"] {
        let source = format!("Top\n\n{block}\n\nEnd\n");
        let whole = &source[..5 + block.len()];
        for by_mouse in [true, false] {
            set_note(&mut vault, &source);
            select(&mut vault, &[0..0]);
            if by_mouse {
                let from = place_of("Top", &vault.editor, vault.cx);
                let (drawing, _) = drawn(&mut vault);
                drag(&mut vault, from, drawing.center());
            } else {
                for _ in 0..3 {
                    vault.cx.dispatch_action(SelectDown);
                    draw(&mut vault);
                }
            }
            key(&mut vault, "copy");
            let copied = clipboard(&mut vault);
            if copied.trim_end() != whole {
                wrong.push(format!("by mouse {by_mouse}, {block:?}: {copied:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn backspace_reaches_nested_ends_and_can_cross_the_line(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let mut wrong = Vec::new();
    for (mark, inside) in [
        ("**$x$**", "x"),
        ("[a $x$ b](link)", "b"),
        ("***word***", "d"),
        ("$a*b$", "b"),
        ("[**x**](url)", "x"),
        ("[[abc|$x$]]", "x"),
        ("**é**", "é"),
        ("$x$", "x"),
    ] {
        let source = format!("A {mark} tail\n");
        set_note(&mut vault, &source);
        let mut end = 2 + mark.len();
        select(&mut vault, &[end..end]);
        let mut reached = false;
        for _ in 0..(2 * end + 1) {
            key(&mut vault, "back");
            let now = cursors(&mut vault)[0].start;
            let file = text(&mut vault);
            if now >= end {
                wrong.push(format!("{mark} stuck {now}: {file:?}"));
                break;
            }
            if !reached {
                if file != source {
                    wrong.push(format!("{mark} outside inner end {now}: {file:?}"));
                }
                reached = now == source.find(inside).expect("letter") + inside.len();
            }
            end = now;
            if end == 0 {
                break;
            }
        }
        let got = save_and_read(&mut vault).await;
        if !reached || !got.ends_with(" tail\n") {
            wrong.push(format!("{mark} reached {reached}, left {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn a_second_cursor_can_erase_a_plain_letter(cx: &mut TestAppContext) {
    let source = "A $x$ and ABC.\n";
    let mut vault = open(cx, source).await;
    select(&mut vault, &[5..5, 13..13]);
    key(&mut vault, "back");
    let places = cursors(&mut vault);
    assert_eq!(
        save_and_read(&mut vault).await,
        "A $x$ and AB.\n",
        "{places:?}"
    );
}

#[gpui::test]
async fn two_links_leave_their_automatic_brackets(cx: &mut TestAppContext) {
    let mut vault = open(cx, "\n\n\n\nEnd\n").await;
    select(&mut vault, &[0..0, 2..2]);
    for letter in "![[a.svg".chars() {
        type_text(&mut vault, &letter.to_string());
    }
    assert_eq!(text(&mut vault), "![[a.svg]]\n\n![[a.svg]]\n\nEnd\n");
    key(&mut vault, "enter");
    key(&mut vault, "Q");
    assert_eq!(
        save_and_read(&mut vault).await,
        "![[a.svg]]\nQ\n\n![[a.svg]]\nQ\n\nEnd\n"
    );
}

/// A fresh sequence of key presses on each note. Undo must retrace every change,
/// including edits across two ranges. Check the file at both ends of the trip.
#[gpui::test]
#[ignore = "long fixed-seed check of saved notes, undo and redo"]
async fn random_edits_leave_the_rest_alone_and_undo_byte_for_byte(cx: &mut TestAppContext) {
    use rand::{Rng as _, SeedableRng as _, rngs::StdRng};
    let mut random = StdRng::seed_from_u64(0x5e_a1_ed);
    let mut vault = open(cx, "").await;
    // Exercise the editing keys without an extra whitespace edit on save.
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .project
                    .all_languages
                    .defaults
                    .remove_trailing_whitespace_on_save = Some(false);
            })
        })
    });
    let blocks = [
        "$$\na+b\n$$",
        "![[a.svg]]",
        "| a | b |\n| - | - |\n| 1 | $\\|x\\|$ |",
        "> [!note]- Box\n> text",
        "%% hidden %%",
        "![](x.html)",
        "~~~\nbody\n~~~",
        "[[文|title]]",
    ];
    let marks = [
        "**$x$**",
        "[a $x$ b](link)",
        "***word***",
        "$a*b$",
        "~word~",
        "![[a.svg]]",
        "$α$",
        "`ø`",
    ];
    let keys = [
        "back",
        "delete",
        "ctrl-back",
        "ctrl-delete",
        "enter",
        "tab",
        "cut",
        "paste",
        "星",
        "$",
        "[",
        "*",
        "|",
    ];
    const ABOVE: &str = "雪 first\n\none two three four five six\n\n";
    const BELOW: &str = "\n\nsix five four three two one\n\nlast 雪\n";
    for case in 0..64 {
        let block = blocks[random.random_range(0..blocks.len())];
        let first = marks[random.random_range(0..marks.len())];
        let last = marks[random.random_range(0..marks.len())];
        let source = format!("{ABOVE}Left {first}.\n\n{block}\n\nRight {last}.{BELOW}");
        let mut places = Vec::new();
        for mark in [first, last] {
            let at = if places.is_empty() {
                ABOVE.len() + 5
            } else {
                source.len() - BELOW.len() - 1 - last.len()
            };
            places.push(match random.random_range(0..4) {
                0 => at..at,
                1 => at + mark.len()..at + mark.len(),
                2 => at - 2..at + mark.len(),
                _ => at..at + mark.len() + 1,
            });
        }
        match case % 4 {
            0 => places.truncate(1),
            1 => places = vec![places[1].clone()],
            2 => {
                let at = source.find(block).expect("block");
                let end = at + block.len();
                places = vec![if random.random_bool(0.5) {
                    at..at
                } else {
                    end..end
                }];
            }
            _ => {}
        }
        set_note(&mut vault, &source);
        select(&mut vault, &places);
        let mut history = vec![source.clone()];
        let mut steps = Vec::new();
        for _ in 0..6 {
            let action = keys[random.random_range(0..keys.len())];
            steps.push(action);
            vault
                .editor
                .update(vault.cx, |editor, cx| editor.finalize_last_transaction(cx));
            key(&mut vault, action);
            let now = text(&mut vault);
            assert!(
                now.starts_with("雪 first\n\n") && now.ends_with("\n\nlast 雪\n"),
                "{case} {source:?} {places:?} {steps:?} {now:?}"
            );
            if history.last() != Some(&now) {
                history.push(now);
            }
        }
        let trace = format!("{case} {source:?} {places:?} {steps:?}");
        assert_eq!(
            &save_and_read(&mut vault).await,
            history.last().expect("after"),
            "save {trace}"
        );
        for before in history.iter().rev().skip(1) {
            key(&mut vault, "undo");
            assert_eq!(&text(&mut vault), before, "undo {trace}");
        }
        assert_eq!(save_and_read(&mut vault).await, source, "restored {trace}");
        for after in history.iter().skip(1) {
            key(&mut vault, "redo");
            assert_eq!(&text(&mut vault), after, "redo {trace}");
        }
        assert_eq!(
            &save_and_read(&mut vault).await,
            history.last().expect("after"),
            "again {trace}"
        );
    }
}

#[gpui::test]
async fn word_deletion_across_spaces_never_leaves_a_lone_delimiter(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let mut wrong = Vec::new();
    for mark in [
        "$x$",
        "**hey**",
        "[word](url)",
        "***bold***",
        "$a*b$",
        "**$x$**",
    ] {
        for gap in ["", " ", "  ", "\t", "   "] {
            for forward in [true, false] {
                let source = format!("A {gap}{mark}{gap} B\n");
                set_note(&mut vault, &source);
                let at = if forward { 2 } else { source.len() - 3 };
                select(&mut vault, &[at..at]);
                key(
                    &mut vault,
                    if forward { "ctrl-delete" } else { "ctrl-back" },
                );
                let got = save_and_read(&mut vault).await;
                if !got.contains(mark) && got.contains(&mark[0..1]) {
                    wrong.push(format!("{source:?} forward {forward} left {got:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn several_cursors_reach_the_inside_of_each_formula(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for mark in ["**$x$**", "[a $x$ b](link)", "***word***", "$a*b$"] {
        let line = format!("A {mark}");
        let at = line.len();
        let other = at * 2 + 1;
        let source = format!("{line}\n{line}\n");
        set_note(&mut vault, &source);
        select(&mut vault, &[at..at, other..other]);
        key(&mut vault, "back");
        if mark == "**$x$**" {
            key(&mut vault, "back");
        }
        key(&mut vault, "Z");
        let body = match mark {
            "**$x$**" => "x",
            "***word***" => "d",
            _ => "b",
        };
        let expected = source.replace(body, &format!("{body}Z"));
        assert_eq!(save_and_read(&mut vault).await, expected);
        key(&mut vault, "undo");
        assert_eq!(save_and_read(&mut vault).await, source);
    }
}

#[gpui::test]
async fn enter_after_a_non_link_and_a_multibyte_letter(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for (typed, end) in [
        ("α(foo", ")"),
        ("雪[abc", "]"),
        ("雪![[例.svg", "]]"),
        ("λ[link](α", ")"),
    ] {
        set_note(&mut vault, "");
        for letter in typed.chars() {
            type_text(&mut vault, &letter.to_string());
        }
        assert_eq!(text(&mut vault), format!("{typed}{end}"));
        key(&mut vault, "enter");
        key(&mut vault, "Z");
        let expected = if typed.contains("[[") || typed.contains("](") {
            format!("{typed}{end}\nZ\n")
        } else {
            format!("{typed}\nZ{end}\n")
        };
        assert_eq!(save_and_read(&mut vault).await, expected);
    }
}

#[gpui::test]
async fn only_new_norms_are_spelled_out(cx: &mut TestAppContext) {
    let source = table(r"  $\\|x\\|$ and $||b||$   ");
    let mut vault = open(cx, &source).await;
    // The test buffer normally separates every keystroke. Type both norms in one step.
    vault.editor.update(vault.cx, |editor, cx| {
        editor.buffer().update(cx, |buffer, cx| {
            buffer.set_group_interval(std::time::Duration::from_secs(5), cx)
        });
    });
    cell(&mut vault);
    key(&mut vault, "end");
    key(&mut vault, r" $||a||$ and $\|b\|$");
    key(&mut vault, "enter");
    let expected = table(r"  $\\|x\\|$ and $||b||$ $\Vert a\Vert$ and $\Vert b\Vert$   ");
    assert_eq!(save_and_read(&mut vault).await, expected);
    key(&mut vault, "undo");
    assert_eq!(save_and_read(&mut vault).await, source);
    key(&mut vault, "redo");
    assert_eq!(save_and_read(&mut vault).await, expected);
}

#[gpui::test]
async fn enter_leaves_only_the_link_among_two_automatic_pairs(cx: &mut TestAppContext) {
    let mut vault = open(cx, "[a]\nB\n").await;
    select(&mut vault, &[3..3, 5..5]);
    for letter in "(x".chars() {
        type_text(&mut vault, &letter.to_string());
    }
    assert_eq!(text(&mut vault), "[a](x)\nB(x)\n");
    key(&mut vault, "enter");
    key(&mut vault, "Q");
    assert_eq!(save_and_read(&mut vault).await, "[a](x)\nQ\nB(x\nQ)\n");
}

#[gpui::test]
async fn a_selection_and_a_formula_can_share_a_delete(cx: &mut TestAppContext) {
    let source = "A $x$ and ABC.\n";
    let mut vault = open(cx, source).await;
    for (action, place, inside) in [("delete", 2, 3), ("ctrl-delete", 2, 3), ("ctrl-back", 5, 4)] {
        select(&mut vault, &[place..place, 10..13]);
        key(&mut vault, action);
        assert_eq!(save_and_read(&mut vault).await, "A $x$ and .\n");
        assert_eq!(cursors(&mut vault), [inside..inside, 10..10]);
        key(&mut vault, "undo");
        assert_eq!(save_and_read(&mut vault).await, source);
        assert_eq!(cursors(&mut vault), [place..place, 10..13]);
    }
}
