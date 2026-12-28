//! The right-click menu of a note has what a student uses: at most eight lines for what was
//! clicked, and at its end the ways on from the note.

use super::note_files::Vault;
use super::reading_behaviour::{frames, long_note, read, switch, y_of};
use super::*;
use crate::reading::ToggleReadingMode;
use gpui::{MouseButton, VisualTestContext};

/// The lines a menu can have, those of the editor's own among them.
const LINES: [&str; 32] = [
    "MENU_ITEM-Go to Definition",
    "MENU_ITEM-Go to Declaration",
    "MENU_ITEM-Go to Type Definition",
    "MENU_ITEM-Go to Implementation",
    "MENU_ITEM-Find All References",
    "MENU_ITEM-Rename Symbol",
    "MENU_ITEM-Format Buffer",
    "MENU_ITEM-Show Code Actions",
    "MENU_ITEM-Add to Agent Thread",
    "MENU_ITEM-Cut",
    "MENU_ITEM-Copy",
    "MENU_ITEM-Copy and Trim",
    "MENU_ITEM-Paste",
    "MENU_ITEM-Open",
    "MENU_ITEM-Open Beside",
    "MENU_ITEM-Copy LaTeX",
    "MENU_ITEM-Show in Folder",
    "MENU_ITEM-Cover the Page Below",
    "MENU_ITEM-Uncover the Page",
    "MENU_ITEM-Ask Me About This Line…",
    "MENU_ITEM-Open Markdown Preview",
    "MENU_ITEM-Open in Terminal",
    "MENU_ITEM-Copy Permalink to Line",
    "MENU_ITEM-View File History",
    "MENU_ITEM-Show Incoming Calls",
    "MENU_ITEM-Row",
    "MENU_ITEM-Column",
    "MENU_ITEM-Add Above",
    "MENU_ITEM-Add Below",
    "MENU_ITEM-Add Before",
    "MENU_ITEM-Add After",
    "MENU_ITEM-Delete",
];

/// The lines of the open menu, from the top down.
fn lines(cx: &mut VisualTestContext) -> Vec<&'static str> {
    let mut lines = LINES
        .iter()
        .filter_map(|line| {
            Some((
                cx.debug_bounds(line)?.top(),
                line.strip_prefix("MENU_ITEM-")?,
            ))
        })
        .collect::<Vec<_>>();
    lines.sort_by(|(one, _), (other, _)| one.partial_cmp(other).expect("a place on the screen"));
    lines.into_iter().map(|(_, line)| line).collect()
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn click(at: gpui::Point<Pixels>, button: MouseButton, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, button, Modifiers::none());
    cx.simulate_mouse_up(at, button, Modifiers::none());
    draw(cx);
}

fn right_click_on(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"));
    click(bounds.center(), MouseButton::Right, cx);
}

/// A menu gets the keys two frames after it was opened.
fn close_menu(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
    }
    cx.dispatch_action(menu::Cancel);
    draw(cx);
    assert!(lines(cx).is_empty());
}

fn choose(line: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(line)
        .unwrap_or_else(|| panic!("{line} is not in the menu"));
    click(bounds.center(), MouseButton::Left, cx);
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// In the first letter of `text`. No cursor has to be drawn there.
pub(super) fn place_of(
    text: &str,
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
) -> gpui::Point<Pixels> {
    editor.update_in(cx, |editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let start = editor.text(cx).find(text).expect("in the note");
        let start = map.buffer_snapshot().anchor_after(MultiBufferOffset(start));
        let y = editor.window_y_of_text(start, &map, window, cx);
        let x = editor.window_x_of_lines().expect("the note is drawn");
        gpui::point(
            x + gpui::px(4.),
            y.expect("the note is drawn").start + gpui::px(4.),
        )
    })
}

async fn open(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(note);
    draw(&mut cx.cx);
    cx
}

#[gpui::test]
async fn test_the_menu_of_a_line(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\nsome words here\n\nend\n", cx).await;
    let words = cx.pixel_position("top\n\nsome wˇords here\n\nend\n");
    click(words, MouseButton::Right, &mut cx.cx);
    assert_eq!(
        lines(&mut cx.cx),
        ["Cut", "Copy", "Paste", "Cover the Page Below"]
    );
    cx.assert_editor_state("top\n\nsome wˇords here\n\nend\n");

    choose("MENU_ITEM-Cover the Page Below", &mut cx.cx);
    assert!(!cx.display_text().contains("end"));
    let words = cx.pixel_position("top\n\nsome wordˇs here\n\nend\n");
    click(words, MouseButton::Right, &mut cx.cx);
    assert_eq!(
        lines(&mut cx.cx),
        ["Cut", "Copy", "Paste", "Uncover the Page"]
    );
}

#[gpui::test]
async fn test_selected_words_stay_selected(cx: &mut TestAppContext) {
    let note = "top\n\n«some wordsˇ» here\n";
    let mut cx = open(note, cx).await;
    let words = cx.pixel_position("top\n\nsoˇme words here\n");
    click(words, MouseButton::Right, &mut cx.cx);
    cx.assert_editor_state(note);
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("some words"));
}

#[gpui::test]
async fn test_a_line_can_be_asked_about(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
    let note = "top\n\nsome words\n\nend\n";
    let vault = Vault::open(cx, &[("Note.md", note)], "Note.md", "").await;
    draw(vault.cx);
    // The note opens with the cursor at the start of its first line.
    let start = vault
        .editor
        .read_with(vault.cx, |editor, cx| {
            workspace::Item::pixel_position_of_cursor(editor, cx)
        })
        .expect("the cursor is in view");
    let line = start + gpui::point(gpui::px(4.), gpui::px(4.));
    click(line, MouseButton::Right, vault.cx);
    assert_eq!(
        lines(vault.cx),
        [
            "Cut",
            "Copy",
            "Paste",
            "Cover the Page Below",
            "Ask Me About This Line…"
        ]
    );
    choose("MENU_ITEM-Ask Me About This Line…", vault.cx);
    assert!(vault.cx.debug_bounds("mdlp-question-box").is_some());
}

#[gpui::test]
async fn test_the_menu_of_a_formula(cx: &mut TestAppContext) {
    let mut cx = open(
        "ˇtop\n\nSo $a-b$ holds.\n\n$$\nc-d\n$$\n\n> [!note] Box\n> with $e-f$\n",
        cx,
    )
    .await;
    only_callout_body(&mut cx);
    right_click_on("mdlp-formula-a-b", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Cut", "Copy", "Paste", "Copy LaTeX"]);
    choose("MENU_ITEM-Copy LaTeX", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("a-b"));

    right_click_on("mdlp-formula-\nc-d\n", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Cut", "Copy", "Paste", "Copy LaTeX"]);
    choose("MENU_ITEM-Copy LaTeX", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("c-d"));

    // The text in a callout is a copy of the note's.
    right_click_on("mdlp-formula-e-f", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Copy LaTeX"]);
    choose("MENU_ITEM-Copy LaTeX", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("e-f"));
}

#[gpui::test]
async fn test_the_menu_of_a_link(cx: &mut TestAppContext) {
    let files = [
        ("Note.md", "top\n\nSee [[Method]] first.\n"),
        ("Method.md", "# Method\n"),
    ];
    let mut vault = Vault::open(cx, &files, "Note.md", "").await;
    draw(vault.cx);
    let shown = |vault: &mut Vault<'_>| {
        vault.workspace.read_with(vault.cx, |workspace, cx| {
            workspace
                .panes()
                .iter()
                .map(|pane| {
                    pane.read(cx)
                        .active_item()
                        .map(|item| item.tab_content_text(0, cx).to_string())
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
        })
    };
    // A right click puts the cursor there, which shows the link as it is written.
    let right_click_on_link = |vault: &mut Vault<'_>| {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([Point::zero()..Point::zero()]);
            });
        });
        draw(vault.cx);
        right_click_on("mdlp-link", vault.cx);
    };
    for _ in 0..2 {
        right_click_on_link(&mut vault);
        assert_eq!(
            lines(vault.cx),
            ["Cut", "Copy", "Paste", "Open", "Open Beside"]
        );
        choose("MENU_ITEM-Open Beside", vault.cx);
        // The second time it takes the place that is there.
        assert_eq!(shown(&mut vault), ["Note.md", "Method.md"]);
    }

    right_click_on_link(&mut vault);
    choose("MENU_ITEM-Open", vault.cx);
    assert_eq!(shown(&mut vault), ["Method.md", "Method.md"]);
}

#[gpui::test]
async fn test_only_a_link_to_a_file_opens_beside(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\nSee [the site](https://example.com) first.\n", cx).await;
    right_click_on("mdlp-link", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Cut", "Copy", "Paste", "Open"]);
    choose("MENU_ITEM-Open", &mut cx.cx);
    assert_eq!(cx.cx.opened_url().as_deref(), Some("https://example.com"));
}

#[gpui::test]
async fn test_the_menu_of_a_figure(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\n![shot](a.png)\n\nbottom", cx).await;
    right_click_on("MDLP-IMAGE-a.png", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Copy", "Show in Folder"]);
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("![shot](a.png)"));

    // Nobody who only has a mouse is stuck on a page of drawings.
    right_click_on("MDLP-IMAGE-a.png", &mut cx.cx);
    assert_eq!(ways_on(&mut cx.cx), ["Undo", "Read"]);
    choose("MENU_ITEM-Read", &mut cx.cx);
    let is_read =
        |cx: &mut EditorTestContext| cx.editor(|editor, _, _| crate::reading::is_reading(editor));
    assert!(is_read(&mut cx));
    right_click_on("MDLP-IMAGE-a.png", &mut cx.cx);
    assert_eq!(ways_on(&mut cx.cx), ["Write"]);
    choose("MENU_ITEM-Write", &mut cx.cx);
    assert!(!is_read(&mut cx));
}

/// One that is moved through with a slider has a menu of its own.
#[gpui::test]
async fn test_the_menu_of_a_drawing_with_a_slider(cx: &mut TestAppContext) {
    let page = super::slider_page::five("a");
    let note = "Intro\n\n![[x.html]]\n\nEnd\n";
    let mut vault = super::slider_page::open(cx, note, &[("x.html", &page)]).await;
    let is_read = |vault: &mut Vault<'_>| {
        let note = vault.editor.clone();
        note.read_with(vault.cx, |note, _| crate::reading::is_reading(note))
    };
    for (way, is_read_then) in [("MENU_ITEM-Read", true), ("MENU_ITEM-Write", false)] {
        right_click_on("mdlp-page-x", vault.cx);
        assert!(vault.cx.debug_bounds("MENU_ITEM-Copy Picture").is_some());
        assert_eq!(ways_on(vault.cx), [way.trim_start_matches("MENU_ITEM-")]);
        choose(way, vault.cx);
        assert_eq!(is_read(&mut vault), is_read_then);
        draw(vault.cx);
    }
}

#[gpui::test]
async fn test_a_page_that_is_read_is_not_cut(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\nSo $a-b$ holds.\n\nend\n", cx).await;
    cx.dispatch_action(ToggleReadingMode);
    draw(&mut cx.cx);
    right_click_on("mdlp-formula-a-b", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Copy LaTeX"]);
    choose("MENU_ITEM-Copy LaTeX", &mut cx.cx);

    // Copy is there once there is something to copy.
    cx.set_state("top\n\n«some wordsˇ» here\n\nend\n");
    draw(&mut cx.cx);
    let editor = cx.editor.clone();
    let words = place_of("some words", &editor, &mut cx.cx);
    click(words, MouseButton::Right, &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Copy", "Cover the Page Below"]);
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("some words"));
}

#[gpui::test]
async fn test_a_formula_is_cut_and_copied_whole(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\n$$\na-b\n$$\n\nend\n", cx).await;
    right_click_on("mdlp-formula-\na-b\n", &mut cx.cx);
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("$$\na-b\n$$"));
    cx.assert_editor_state("ˇtop\n\n$$\na-b\n$$\n\nend\n");

    cx.set_state("ˇtop\n\n$$\na-b\n$$\n\nend\n");
    draw(&mut cx.cx);
    right_click_on("mdlp-formula-\na-b\n", &mut cx.cx);
    choose("MENU_ITEM-Cut", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("$$\na-b\n$$"));
    cx.assert_editor_state("top\n\nˇ\n\nend\n");
}

/// Written out it is a lot longer than drawn, and the page would go away from the mouse.
#[gpui::test]
async fn test_a_formula_stays_drawn_under_its_menu(cx: &mut TestAppContext) {
    let rows = (0..12)
        .map(|row| format!("a_{{{row}}} &= b_{{{row}}}\\\\\n"))
        .collect::<String>();
    let formula = format!("$$\n\\begin{{aligned}}\n{rows}\\end{{aligned}}\n$$");
    let note = format!("ˇtop\n\n{formula}\n\nend\n");
    let mut cx = open(&note, cx).await;
    let drawn = cx.debug_bounds("mdlp-math").expect("a formula");
    let at = drawn.center() + gpui::point(px(7.), px(9.));
    click(at, MouseButton::Right, &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Cut", "Copy", "Paste", "Copy LaTeX"]);
    assert_eq!(cx.debug_bounds("mdlp-math"), Some(drawn));
    cx.assert_editor_state(&note);
    let (x, y) = menu_from(at, "MENU_ITEM-Cut", &mut cx.cx);
    assert!(
        (0. ..20.).contains(&x) && (0. ..20.).contains(&y),
        "{x} {y}"
    );
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some(formula.as_str()));
    cx.assert_editor_state(&note);

    // What is pasted there does not go to where the cursor was.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("new\n\n".to_string()));
    click(at, MouseButton::Right, &mut cx.cx);
    choose("MENU_ITEM-Paste", &mut cx.cx);
    cx.assert_editor_state(&format!("top\n\nnew\n\nˇ{formula}\n\nend\n"));
}

#[gpui::test]
async fn test_the_keys_go_on_to_the_note_after_the_menu_of_a_callout(cx: &mut TestAppContext) {
    let mut cx = open("topˇ\n\n> [!note] Box\n> with $e-f$ in it\n", cx).await;
    cx.update(|window, _| window.activate_window());
    draw(&mut cx.cx);
    let body = only_callout_body(&mut cx);
    right_click_on("mdlp-formula-e-f", &mut cx.cx);
    choose("MENU_ITEM-Copy LaTeX", &mut cx.cx);
    cx.simulate_input("x");
    cx.assert_editor_state("topxˇ\n\n> [!note] Box\n> with $e-f$ in it\n");

    // Its text has the menu of the note, and Escape puts the cursor of the note where it was pressed.
    let word = place_of("with", &body, &mut cx.cx);
    click(word, MouseButton::Right, &mut cx.cx);
    close_menu(&mut cx.cx);
    cx.simulate_input("y");
    cx.assert_editor_state("topx\n\n> [!note] Box\n> yˇwith $e-f$ in it\n");
}

/// The box is still drawn under its menu, and the cursor is elsewhere.
#[gpui::test]
async fn test_the_menu_of_the_text_of_a_callout_works_in_the_note(cx: &mut TestAppContext) {
    const NOTE: &str = "topˇ\n\n> [!note] Box\n> one\n> two\n\nend\n";
    let mut cx = open(NOTE, cx).await;
    for (choice, expected) in [
        ("MENU_ITEM-Cut", "top\n\n> [!note] Box\nˇ> two\n\nend\n"),
        (
            "MENU_ITEM-Copy",
            "top\n\n> [!note] Box\n> ˇone\n> two\n\nend\n",
        ),
        (
            "MENU_ITEM-Paste",
            "top\n\n> [!note] Box\n> newˇone\n> two\n\nend\n",
        ),
    ] {
        cx.set_state(NOTE);
        draw(&mut cx.cx);
        cx.write_to_clipboard(ClipboardItem::new_string("new".into()));
        let body = only_callout_body(&mut cx);
        let word = place_of("one", &body, &mut cx.cx);
        click(word, MouseButton::Right, &mut cx.cx);
        assert!(cx.debug_bounds("mdlp-callout-title-Box").is_some());
        cx.assert_editor_state(NOTE);
        assert_eq!(
            lines(&mut cx.cx),
            ["Cut", "Copy", "Paste", "Cover the Page Below"]
        );
        choose(choice, &mut cx.cx);
        cx.assert_editor_state(expected);
        if choice != "MENU_ITEM-Paste" {
            assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("> one\n"));
        }
    }
}

/// Another program or the other window can write in the note while its menu is open.
#[gpui::test]
async fn test_cut_takes_the_words_that_were_pressed_after_a_change(cx: &mut TestAppContext) {
    let callout = "top\n\n> [!note] Box\n> one\n> two\n";
    let rule = "top\n\n---\n\nend\n";
    let formula = "top\n\n$$\na = b\n$$\n\nend\n";
    let mut cx = open("ˇ", cx).await;
    let mut wrong = Vec::new();
    // The line that is written above others, or the lines that are taken out, and what Cut leaves.
    for (note, added, others, left) in [
        (
            callout,
            "new\n",
            "top\n",
            "new\ntop\n\n> [!note] Box\n> two\n",
        ),
        (
            callout,
            "> new\n",
            "> one\n",
            "top\n\n> [!note] Box\n> new\n> two\n",
        ),
        (callout, "", "> one\n", "top\n\n> [!note] Box\n> two\n"),
        (rule, "new\n", "---\n", "top\n\nnew\n\nend\n"),
        (formula, "new\n", "$$\na", "top\n\nnew\n\n\nend\n"),
        (formula, "", "$$\na = b\n$$\n", "top\n\n\nend\n"),
    ] {
        cx.set_state(&format!("ˇ{note}"));
        draw(&mut cx.cx);
        let at = if note == callout {
            place_of("one", &only_callout_body(&mut cx), &mut cx.cx)
        } else {
            let name = if note == rule {
                "mdlp-rule"
            } else {
                "mdlp-math"
            };
            cx.debug_bounds(name).expect("it is drawn").center()
        };
        click(at, MouseButton::Right, &mut cx.cx);
        cx.update_buffer(|buffer, cx| {
            let start = note.find(others).unwrap();
            let taken_out = if added.is_empty() { others.len() } else { 0 };
            buffer.edit([(start..start + taken_out, added)], None, cx);
        });
        draw(&mut cx.cx);
        choose("MENU_ITEM-Cut", &mut cx.cx);
        let after = cx.buffer_text();
        if after != left {
            wrong.push(format!("{added:?} at {others:?} of {note:?}: {after:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn test_only_what_has_something_below_is_covered(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\nend\n", cx).await;
    let end = cx.pixel_position("top\n\neˇnd\n");
    click(end, MouseButton::Right, &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Cut", "Copy", "Paste"]);
}

#[gpui::test]
async fn test_the_question_box_opens_at_the_line_of_a_page(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
    let mut vault = read(cx, &[("Note.md", &long_note())], "Note.md").await;
    switch(&mut vault);
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(1400.), gpui::px(800.)));
    frames(&mut vault);
    let line = y_of(&mut vault, "para006");
    // The column of the page is in the middle of the window.
    let left = vault.editor.read_with(vault.cx, |editor, cx| {
        let column = f32::from(crate::reading::measures::Measures::new(cx).column_width());
        let bounds = editor.last_bounds().expect("the page is drawn");
        f32::from(bounds.left()) + (f32::from(bounds.size.width) - column) / 2.
    });
    assert!(left > 100., "{left}");
    let word = gpui::point(gpui::px(left + 8.), gpui::px(line + 8.));
    click(word, MouseButton::Right, vault.cx);
    choose("MENU_ITEM-Ask Me About This Line…", vault.cx);
    let question = vault
        .cx
        .debug_bounds("mdlp-question-box")
        .expect("the box is open");
    assert!(
        (f32::from(question.left()) - left).abs() < 2.,
        "{question:?}"
    );
    // The page opens below the line, so that the box covers neither it nor the next one.
    frames(&mut vault);
    let question = vault
        .cx
        .debug_bounds("mdlp-question-box")
        .expect("the box is open");
    let line = y_of(&mut vault, "para006");
    let next = y_of(&mut vault, "para007");
    let (top, bottom) = (f32::from(question.top()), f32::from(question.bottom()));
    assert!(
        line + 16. < top && bottom <= next,
        "{question:?} between {line} and {next}"
    );
}

#[gpui::test]
async fn test_the_menu_key_leaves_the_page_where_it_is(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &long_note())], "Note.md").await;
    switch(&mut vault);
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 40.), window, cx);
    });
    frames(&mut vault);
    let before = y_of(&mut vault, "para030");
    vault.cx.dispatch_action(editor::actions::OpenContextMenu);
    frames(&mut vault);
    assert!(lines(vault.cx).contains(&"Cover the Page Below"));
    assert_eq!(y_of(&mut vault, "para030"), before);
}

#[gpui::test]
async fn test_code_keeps_its_menu(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.update_buffer(|buffer, cx| buffer.set_language(Some(language::rust_lang()), cx));
    cx.set_state("ˇfn main() {}\n");
    draw(&mut cx.cx);
    let name = cx.pixel_position("fn maˇin() {}\n");
    click(name, MouseButton::Right, &mut cx.cx);
    let lines = lines(&mut cx.cx);
    assert!(lines.contains(&"Go to Definition"), "{lines:?}");
    assert!(!lines.contains(&"Cover the Page Below"), "{lines:?}");
}

const TABLE: &str = "| Name | Value |\n| --- | --- |\n| one | $k-1$ |\n| two | [[two]] |\n";

/// Which cell was clicked is known, but not to the commands that work on the line of the cursor.
#[gpui::test]
async fn test_a_table_is_not_cut_by_its_menu(cx: &mut TestAppContext) {
    let note = format!("topˇ\n\n{TABLE}\nend\n");
    let mut cx = open(&note, cx).await;
    for cell in ["mdlp-cell-h-1", "mdlp-cell-0-0", "mdlp-cell-1-0"] {
        right_click_on(cell, &mut cx.cx);
        let expected = ["Copy", "Row", "Column", "Cover the Page Below"];
        assert_eq!(lines(&mut cx.cx), expected);
        cx.assert_editor_state(&format!("top\n\n{TABLE}ˇ\nend\n"));
        close_menu(&mut cx.cx);
    }
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    choose("MENU_ITEM-Cover the Page Below", &mut cx.cx);
    assert!(!cx.display_text().contains("end"));
    assert!(cx.cx.debug_bounds("mdlp-cell-1-0").is_some());

    // What is selected can be copied, the table with it.
    cx.set_state(&format!("«top\n\n{TABLE}\nenˇ»d\n"));
    draw(&mut cx.cx);
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    assert!(lines(&mut cx.cx).contains(&"Copy"));
    choose("MENU_ITEM-Copy", &mut cx.cx);
    let expected = format!("top\n\n{TABLE}\nen");
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some(expected.as_str()));
}

/// Opens the menu of a cell and chooses `line` in the part of it that is called `part`.
fn choose_for_cell(
    cell: &'static str,
    part: &'static str,
    line: &'static str,
    cx: &mut VisualTestContext,
) {
    right_click_on(cell, cx);
    let part = cx.debug_bounds(part).expect("a line of the menu").center();
    cx.simulate_mouse_move(part, None, Modifiers::none());
    draw(cx);
    choose(line, cx);
}

/// All that can be done to a row or a column is a right click away.
#[gpui::test]
async fn the_menu_of_a_cell_changes_its_table(cx: &mut TestAppContext) {
    let table = "| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n";
    let note = |table: &str| format!("top\n\n{table}\nend\n");
    let mut cx = open(&format!("topˇ\n\n{table}\nend\n"), cx).await;
    let (row, column) = ("MENU_ITEM-Row", "MENU_ITEM-Column");
    // What is typed next goes into the new row or column.
    for (cell, part, line, expected) in [
        (
            "mdlp-cell-1-1",
            row,
            "MENU_ITEM-Add Above",
            "| a | b |\n| --- | --- |\n| 1 | 2 |\n| x |   |\n| 3 | 4 |\n",
        ),
        (
            "mdlp-cell-0-1",
            row,
            "MENU_ITEM-Add Below",
            "| a | b |\n| --- | --- |\n| 1 | 2 |\n| x |   |\n| 3 | 4 |\n",
        ),
        (
            "mdlp-cell-h-0",
            row,
            "MENU_ITEM-Add Below",
            "| a | b |\n| --- | --- |\n| x |   |\n| 1 | 2 |\n| 3 | 4 |\n",
        ),
        (
            "mdlp-cell-1-1",
            column,
            "MENU_ITEM-Add Before",
            "| a | x | b |\n| --- | --- | --- |\n| 1 |   | 2 |\n| 3 |   | 4 |\n",
        ),
        (
            "mdlp-cell-1-1",
            column,
            "MENU_ITEM-Add After",
            "| a | b | x |\n| --- | --- | --- |\n| 1 | 2 |   |\n| 3 | 4 |   |\n",
        ),
        (
            "mdlp-cell-0-0",
            row,
            "MENU_ITEM-Delete",
            "| a | b |\n| --- | --- |\n| 3 | 4 |\n",
        ),
        (
            "mdlp-cell-0-0",
            column,
            "MENU_ITEM-Delete",
            "| b |\n| --- |\n| 2 |\n| 4 |\n",
        ),
    ] {
        cx.set_state(&format!("topˇ\n\n{table}\nend\n"));
        draw(&mut cx.cx);
        choose_for_cell(cell, part, line, &mut cx.cx);
        cx.cx.simulate_input("x");
        draw(&mut cx.cx);
        let expected = if line == "MENU_ITEM-Delete" {
            note(expected).replace("\nend", "\nx\n\nend")
        } else {
            note(expected)
        };
        assert_eq!(cx.buffer_text(), expected, "{cell} {line}");
    }
}

/// The header stays the first row, and a table keeps its last column.
#[gpui::test]
async fn the_menu_of_a_cell_offers_only_what_can_be_done(cx: &mut TestAppContext) {
    let note = "topˇ\n\n| Name |\n| --- |\n| one |\n\nend\n";
    let mut cx = open(note, cx).await;
    for (cell, part, expected) in [
        ("mdlp-cell-h-0", "MENU_ITEM-Row", &["Add Below"] as &[&str]),
        (
            "mdlp-cell-0-0",
            "MENU_ITEM-Row",
            &["Add Above", "Add Below", "Delete"],
        ),
        (
            "mdlp-cell-0-0",
            "MENU_ITEM-Column",
            &["Add Before", "Add After"],
        ),
    ] {
        right_click_on(cell, &mut cx.cx);
        let whole = lines(&mut cx.cx);
        assert_eq!(whole, ["Copy", "Row", "Column", "Cover the Page Below"]);
        let part = cx.cx.debug_bounds(part).expect("it is drawn").center();
        cx.cx.simulate_mouse_move(part, None, Modifiers::none());
        draw(&mut cx.cx);
        let mut opened = lines(&mut cx.cx);
        opened.retain(|line| !whole.contains(line));
        assert_eq!(opened, expected, "{cell}");
        cx.update_editor(|editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([MultiBufferOffset(1)..MultiBufferOffset(1)]);
            });
        });
        cx.set_state(note);
        draw(&mut cx.cx);
    }
    cx.assert_editor_state(note);
}

/// A cell that is being written has the same menu, and nothing of what was typed is lost.
#[gpui::test]
async fn an_open_cell_has_the_menu_of_its_table(cx: &mut TestAppContext) {
    let mut cx = open(&format!("topˇ\n\n{TABLE}\nend\n"), cx).await;
    let cell = cx.cx.debug_bounds("mdlp-cell-0-0").expect("it is drawn");
    click(cell.center(), MouseButton::Left, &mut cx.cx);
    cx.cx.simulate_input("x");
    draw(&mut cx.cx);
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    let expected = ["Copy", "Row", "Column", "Cover the Page Below"];
    assert_eq!(lines(&mut cx.cx), expected);
    choose("MENU_ITEM-Copy", &mut cx.cx);
    let copied = clipboard(&mut cx.cx).expect("the cell was copied");
    assert!(copied.contains('x') && copied.len() == 4, "{copied}");
    assert!(cx.buffer_text().contains(&copied));

    // One cell is pasted at the cursor of another, as its words.
    let cell = cx.cx.debug_bounds("mdlp-cell-1-0").expect("it is drawn");
    click(cell.center(), MouseButton::Left, &mut cx.cx);
    cx.dispatch_action(editor::actions::MoveToEnd);
    cx.dispatch_action(editor::actions::Paste);
    let text = cx.buffer_text();
    assert!(text.contains(&format!("| two{copied} |")), "{text}");
}

/// The grip of a row or a column is the row or the column.
#[gpui::test]
async fn a_grip_has_the_menu_of_its_row_or_column(cx: &mut TestAppContext) {
    let note = format!("topˇ\n\n{TABLE}\nend\n");
    let mut cx = open(&note, cx).await;
    for with_cell in [false, true] {
        cx.set_state(&note);
        draw(&mut cx.cx);
        if with_cell {
            let at = cx.cx.debug_bounds("mdlp-cell-0-0").unwrap().center();
            click(at, MouseButton::Left, &mut cx.cx);
        }
        right_click_on("mdlp-row-handle-1", &mut cx.cx);
        let expected = ["Cut", "Copy", "Row", "Cover the Page Below"];
        assert_eq!(lines(&mut cx.cx), expected);
        choose("MENU_ITEM-Copy", &mut cx.cx);
        assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("two\t[[two]]"));

        if with_cell {
            let at = cx.cx.debug_bounds("mdlp-cell-0-0").unwrap().center();
            click(at, MouseButton::Left, &mut cx.cx);
        }
        right_click_on("mdlp-column-handle-1", &mut cx.cx);
        let expected = ["Cut", "Copy", "Column", "Cover the Page Below"];
        assert_eq!(lines(&mut cx.cx), expected);
        choose("MENU_ITEM-Cut", &mut cx.cx);
        let text = cx.buffer_text();
        assert!(
            !text.contains("Value") && text.contains("| two |"),
            "{text}"
        );
    }
}

fn first_table(addon: &LivePreviewAddon) -> Range<Anchor> {
    addon
        .applied_blocks
        .iter()
        .find(|block| matches!(block.kind, BlockRenderKind::Table(_)))
        .map(|block| block.range.clone())
        .expect("a table is drawn")
}

fn select_unit(unit: TableUnit, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, _, cx| {
        let table_range = first_table(editor.addon::<LivePreviewAddon>().expect("a note"));
        let selection = TableUnitSelection::new(editor, table_range, unit, cx);
        keys::set(editor, KeysAt::Unit(selection), cx);
        cx.notify();
    });
    draw(&mut cx.cx);
}

#[gpui::test]
async fn test_a_selected_row_or_column_is_cut_and_copied(cx: &mut TestAppContext) {
    let other = "| Other |\n| --- |\n| three |\n";
    let note = format!("topˇ\n\n{TABLE}\nend\n");
    let mut cx = open(&note, cx).await;
    select_unit(TableUnit::Column(0), &mut cx);
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    assert_eq!(
        lines(&mut cx.cx),
        ["Cut", "Copy", "Column", "Cover the Page Below"]
    );
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("Name\none\ntwo"));
    cx.assert_editor_state(&note);

    // Also on something with lines of its own.
    right_click_on("mdlp-formula-k-1", &mut cx.cx);
    let expected = ["Cut", "Copy", "Column", "Copy LaTeX"];
    assert_eq!(lines(&mut cx.cx), expected);
    close_menu(&mut cx.cx);

    select_unit(TableUnit::Row(0), &mut cx);
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    choose("MENU_ITEM-Cut", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("one\t$k-1$"));
    let text = cx.buffer_text();
    assert!(!text.contains("one") && text.contains("| two |"), "{text}");
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    let nothing_selected = ["Copy", "Row", "Column", "Cover the Page Below"];
    assert_eq!(lines(&mut cx.cx), nothing_selected);
    close_menu(&mut cx.cx);

    // What is selected in one table is not offered in another.
    cx.set_state(&format!("topˇ\n\n{other}\n{TABLE}\nend\n"));
    draw(&mut cx.cx);
    select_unit(TableUnit::Row(0), &mut cx);
    right_click_on("mdlp-cell-1-0", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), nothing_selected);
}

#[gpui::test]
async fn test_cells_the_mouse_was_dragged_over_are_cut_and_copied(cx: &mut TestAppContext) {
    let note = format!("topˇ\n\n{TABLE}\nend\n");
    let mut cx = open(&note, cx).await;
    let mut center = |cell| cx.cx.debug_bounds(cell).expect("a cell is drawn").center();
    let (from, to) = (center("mdlp-cell-0-0"), center("mdlp-cell-1-0"));
    let (left, none) = (MouseButton::Left, Modifiers::none());
    cx.cx.simulate_mouse_down(from, left, none);
    cx.cx.simulate_mouse_move(to, left, none);
    cx.cx.simulate_mouse_up(to, left, none);
    draw(&mut cx.cx);

    right_click_on("mdlp-cell-1-0", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Cut", "Copy", "Cover the Page Below"]);
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("one\ntwo"));
    cx.assert_editor_state(&note);

    cx.write_to_clipboard(ClipboardItem::new_string("nothing".into()));
    right_click_on("mdlp-cell-1-0", &mut cx.cx);
    choose("MENU_ITEM-Cut", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("one\ntwo"));
    let text = cx.buffer_text();
    assert!(!text.contains("one") && !text.contains("| two"), "{text}");
    assert!(text.contains("| Name | Value |") && text.contains("[[two]]"));
}

/// Moving a row selects it, and nothing else is selected then.
#[gpui::test]
async fn test_a_row_that_was_moved_is_cut_and_not_the_cells_before_it(cx: &mut TestAppContext) {
    let mut cx = open(&format!("topˇ\n\n{TABLE}\nend\n"), cx).await;
    let mut drag = |from: &'static str, to: &'static str| {
        let from = cx.cx.debug_bounds(from).expect("it is drawn").center();
        let to = cx.cx.debug_bounds(to).expect("it is drawn");
        let to = to.center() + gpui::point(gpui::px(0.), to.size.height * 0.3);
        let (left, none) = (MouseButton::Left, Modifiers::none());
        cx.cx.simulate_mouse_down(from, left, none);
        let start = from + gpui::point(gpui::px(0.), gpui::px(6.));
        cx.cx.simulate_mouse_move(start, left, none);
        cx.cx.simulate_mouse_move(to, left, none);
        cx.cx.simulate_mouse_up(to, left, none);
        draw(&mut cx.cx);
    };
    drag("mdlp-cell-0-0", "mdlp-cell-1-0");
    drag("mdlp-row-handle-0", "mdlp-cell-1-0");
    let text = cx.buffer_text();
    assert!(text.find("| one") > text.find("| two"), "{text}");

    right_click_on("mdlp-cell-1-0", &mut cx.cx);
    choose("MENU_ITEM-Cut", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("one\t$k-1$"));
    let text = cx.buffer_text();
    assert!(!text.contains("one") && text.contains("| two"), "{text}");
}

#[gpui::test]
async fn test_the_only_column_of_a_table_is_not_cut(cx: &mut TestAppContext) {
    let note = "topˇ\n\n|Name|\n|-|\n|one|\n\nend\n";
    let mut cx = open(note, cx).await;
    select_unit(TableUnit::Column(0), &mut cx);
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    assert_eq!(
        lines(&mut cx.cx),
        ["Copy", "Column", "Cover the Page Below"]
    );
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("Name\none"));

    // Its rows are.
    select_unit(TableUnit::Row(0), &mut cx);
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    assert_eq!(
        lines(&mut cx.cx),
        ["Cut", "Copy", "Row", "Cover the Page Below"]
    );
}

#[gpui::test]
async fn test_the_source_of_the_only_column_stays_as_it_is(cx: &mut TestAppContext) {
    let note = "topˇ\n\n|Name|\n|-|\n|one|\n\nend\n";
    let mut cx = open(note, cx).await;
    select_unit(TableUnit::Column(0), &mut cx);
    cx.dispatch_action(editor::actions::Cut);
    draw(&mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("Name\none"));
    cx.assert_editor_state(note);
}

#[gpui::test]
async fn test_a_selected_row_is_only_copied_on_a_page(cx: &mut TestAppContext) {
    let mut cx = open(&format!("topˇ\n\n{TABLE}\nend\n"), cx).await;
    cx.dispatch_action(ToggleReadingMode);
    draw(&mut cx.cx);
    select_unit(TableUnit::Row(1), &mut cx);
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Copy", "Cover the Page Below"]);
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("two\t[[two]]"));

    cx.update_editor(|editor, _, cx| {
        let edits = editor.buffer().read(cx).read(cx).edit_count();
        let addon = editor.addon_mut::<LivePreviewAddon>().expect("a note");
        let selection = crate::cells::TableCellSelection {
            edits,
            table_range: first_table(addon),
            anchor: (0, 0),
            head: (1, 0),
        };
        keys::set(editor, KeysAt::Cells(selection), cx);
        cx.notify();
    });
    draw(&mut cx.cx);
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Copy", "Cover the Page Below"]);
    choose("MENU_ITEM-Copy", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("Name\none"));
}

#[gpui::test]
async fn test_properties_are_not_cut_by_their_menu(cx: &mut TestAppContext) {
    let note = "---\ntitle: Beam\nauthor: nobody\n---\n\ntopˇ\n\nend\n";
    let mut cx = open(note, cx).await;
    let editor = cx.editor.clone();
    let place = place_of("top", &editor, &mut cx.cx);
    let bounds = cx.update_editor(|editor, _, _| *editor.last_bounds().expect("it is drawn"));
    let properties = gpui::point(place.x + gpui::px(30.), (bounds.top() + place.y) / 2.);
    click(properties, MouseButton::Right, &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Cover the Page Below"]);
    cx.assert_editor_state(note);
    choose("MENU_ITEM-Cover the Page Below", &mut cx.cx);
    assert!(!cx.display_text().contains("end"));
    assert!(cx.buffer_text().starts_with("---\ntitle"));
}

#[gpui::test]
async fn test_the_menu_of_what_is_in_a_cell(cx: &mut TestAppContext) {
    the_menu_of_what_is_in_a_cell(false, cx).await;
}

#[gpui::test]
async fn test_the_menu_of_what_is_in_a_cell_of_a_page(cx: &mut TestAppContext) {
    the_menu_of_what_is_in_a_cell(true, cx).await;
}

async fn the_menu_of_what_is_in_a_cell(is_reading: bool, cx: &mut TestAppContext) {
    let mut cx = open(&format!("topˇ\n\n{TABLE}\nend\n"), cx).await;
    if is_reading {
        cx.dispatch_action(ToggleReadingMode);
        draw(&mut cx.cx);
    }
    // A page is not written on.
    let of_the_table: &[&str] = if is_reading {
        &[]
    } else {
        &["Copy", "Row", "Column"]
    };
    right_click_on("mdlp-formula-k-1", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), [of_the_table, &["Copy LaTeX"]].concat());
    choose("MENU_ITEM-Copy LaTeX", &mut cx.cx);
    assert_eq!(clipboard(&mut cx.cx).as_deref(), Some("k-1"));

    let cell = cx.cx.debug_bounds("mdlp-cell-1-1").expect("it is drawn");
    let link = gpui::point(cell.left() + gpui::px(14.), cell.center().y);
    click(link, MouseButton::Right, &mut cx.cx);
    let expected = [of_the_table, &["Open", "Open Beside"]].concat();
    assert_eq!(lines(&mut cx.cx), expected);
    assert_eq!(cx.buffer_text(), format!("top\n\n{TABLE}\nend\n"));
}

/// How far the first line of the open menu is from the mouse.
fn menu_from(
    at: gpui::Point<Pixels>,
    line: &'static str,
    cx: &mut VisualTestContext,
) -> (f32, f32) {
    let bounds = cx
        .debug_bounds(line)
        .unwrap_or_else(|| panic!("{line} is not in the menu"));
    (
        f32::from(bounds.left() - at.x),
        f32::from(bounds.top() - at.y),
    )
}

#[gpui::test]
async fn test_the_menu_of_a_page_opens_at_the_mouse(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &long_note())], "Note.md").await;
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(1400.), gpui::px(800.)));
    frames(&mut vault);
    switch(&mut vault);
    let y = y_of(&mut vault, "para003");
    let word = gpui::point(gpui::px(420.), gpui::px(y + 8.));
    click(word, MouseButton::Right, vault.cx);
    let (x, y) = menu_from(word, "MENU_ITEM-Cover the Page Below", vault.cx);
    assert!(
        (0. ..20.).contains(&x) && (0. ..20.).contains(&y),
        "{x} {y}"
    );
}

/// The text of a callout is not written in where it is drawn, so nothing may look as if it were.
/// Its menu is the note's, and the callout never has the cursor of its own.
#[gpui::test]
async fn test_a_right_click_on_the_text_of_a_callout_opens_the_menu_of_the_note(
    cx: &mut TestAppContext,
) {
    let note = "topˇ\n\n> [!note] Box\n> with words in it\n>\n> | a |\n> |---|\n> | b |\n";
    let mut cx = open(note, cx).await;
    cx.update(|window, _| window.activate_window());
    draw(&mut cx.cx);
    let focused = Rc::new(std::cell::Cell::new(0));
    let mut subscriptions = Vec::new();
    for is_cell in [false, true] {
        cx.set_state(note);
        draw(&mut cx.cx);
        let body = only_callout_body(&mut cx);
        subscriptions.push(cx.update(|_, cx| {
            let focused = focused.clone();
            cx.subscribe(&body, move |_, event: &EditorEvent, _| {
                if matches!(event, EditorEvent::Focused) {
                    focused.set(focused.get() + 1);
                }
            })
        }));
        let at = if is_cell {
            cx.cx
                .debug_bounds("mdlp-cell-0-0")
                .expect("it is drawn")
                .center()
        } else {
            place_of("with words", &body, &mut cx.cx)
        };
        click(at, MouseButton::Right, &mut cx.cx);
        assert_eq!(lines(&mut cx.cx), ["Cut", "Copy", "Paste"]);
        assert_eq!(focused.get(), 0, "the callout has no cursor of its own");
        assert!(cx.update_editor(|editor, window, _| editor.is_focused(window)));
    }
}

#[gpui::test]
async fn test_what_is_selected_in_a_callout_is_copied_from_its_menu(cx: &mut TestAppContext) {
    let note = "top\n\n> with words in it\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    let y = gpui::px(y_of(&mut vault, "with words") + 8.);
    let (from, to) = (
        gpui::point(gpui::px(200.), y),
        gpui::point(gpui::px(400.), y),
    );
    vault
        .cx
        .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vault
        .cx
        .simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    vault
        .cx
        .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    frames(&mut vault);
    click(gpui::point(gpui::px(210.), y), MouseButton::Right, vault.cx);
    assert!(lines(vault.cx).contains(&"Copy"));
    choose("MENU_ITEM-Copy", vault.cx);
    let copied = clipboard(vault.cx).expect("something is copied");
    assert!(
        !copied.is_empty() && "with words in it".contains(copied.trim()),
        "{copied}"
    );
}

/// What is pasted before the `>` would break the callout.
#[gpui::test]
async fn test_the_menu_of_a_title_works_where_it_was_clicked(cx: &mut TestAppContext) {
    let note = "topˇ\n\n> [!note] Box [here](a.md)\n> with words\n\nend\n";
    let mut cx = open(note, cx).await;
    cx.cx
        .write_to_clipboard(ClipboardItem::new_string("new ".into()));
    let piece = "mdlp-callout-title-Box [here](a.md)-piece-0";
    let words = cx.cx.debug_bounds(piece).expect("the title is drawn");
    let at = gpui::point(words.left() + gpui::px(1.), words.center().y);
    click(at, MouseButton::Right, &mut cx.cx);
    assert_eq!(
        lines(&mut cx.cx),
        ["Cut", "Copy", "Paste", "Cover the Page Below"]
    );
    choose("MENU_ITEM-Paste", &mut cx.cx);
    cx.assert_editor_state("top\n\n> [!note] new ˇBox [here](a.md)\n> with words\n\nend\n");

    cx.set_state(note);
    draw(&mut cx.cx);
    let piece = "mdlp-callout-title-Box [here](a.md)-piece-1";
    let link = cx.cx.debug_bounds(piece).expect("the link is drawn");
    let at = gpui::point(link.left() + gpui::px(1.), link.center().y);
    click(at, MouseButton::Right, &mut cx.cx);
    assert_eq!(
        lines(&mut cx.cx),
        ["Cut", "Copy", "Paste", "Open", "Open Beside"]
    );
    choose("MENU_ITEM-Paste", &mut cx.cx);
    cx.assert_editor_state("top\n\n> [!note] Box [new ˇhere](a.md)\n> with words\n\nend\n");
}

#[gpui::test]
async fn the_sheet_in_writing_names_both_clicks(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\none\n\ntwo\n\nend\n", cx).await;
    let top = cx.pixel_position("tˇop\n\none\n\ntwo\n\nend\n");
    click(top, MouseButton::Right, &mut cx.cx);
    choose("MENU_ITEM-Cover the Page Below", &mut cx.cx);
    assert!(!cx.display_text().contains("one"));
    choose("sheet-next", &mut cx.cx);
    assert!(cx.display_text().contains("one") && !cx.display_text().contains("two"));
    let at = top + gpui::point(gpui::px(5.), gpui::px(200.));
    click(at, MouseButton::Left, &mut cx.cx);
    assert!(cx.display_text().contains("two") && !cx.display_text().contains("end"));
    click(top, MouseButton::Right, &mut cx.cx);
    choose("MENU_ITEM-Uncover the Page", &mut cx.cx);
    click(top, MouseButton::Right, &mut cx.cx);
    choose("MENU_ITEM-Cover the Page Below", &mut cx.cx);
    choose("sheet-lift", &mut cx.cx);
    assert!(cx.display_text().contains("end"));
    cx.assert_editor_state("tˇop\n\none\n\ntwo\n\nend\n");
}

/// The last lines of the open menu, which are about the note as a whole.
fn ways_on(cx: &mut VisualTestContext) -> Vec<&'static str> {
    let mut lines = [
        "MENU_ITEM-Undo",
        "MENU_ITEM-Redo",
        "MENU_ITEM-Read",
        "MENU_ITEM-Write",
        "MENU_ITEM-Back",
    ]
    .into_iter()
    .filter_map(|line| Some((cx.debug_bounds(line)?.top(), line)))
    .collect::<Vec<_>>();
    lines.sort_by(|(one, _), (other, _)| one.partial_cmp(other).expect("a place on the screen"));
    let last_other = LINES
        .iter()
        .filter_map(|line| cx.debug_bounds(line))
        .map(|bounds| bounds.top())
        .fold(px(0.), Pixels::max);
    assert!(lines.iter().all(|(top, _)| *top > last_other));
    lines
        .into_iter()
        .map(|(_, line)| line.trim_start_matches("MENU_ITEM-"))
        .collect()
}

/// Everything here is done with the mouse.
#[gpui::test]
async fn test_the_menu_leads_on_from_a_note(cx: &mut TestAppContext) {
    let files = [
        ("Note.md", "top\n\nSee [[Method]] first.\n"),
        ("Method.md", "# Method\n\nThe first row.\n\nThe last row.\n"),
    ];
    let mut vault = Vault::open(cx, &files, "Note.md", "").await;
    draw(vault.cx);
    let note = vault.editor.clone();
    let in_front = |vault: &mut Vault<'_>| {
        vault.workspace.read_with(vault.cx, |workspace, cx| {
            workspace.active_item_as::<Editor>(cx).expect("a note")
        })
    };
    let is_read = |note: &Entity<Editor>, vault: &mut Vault<'_>| {
        note.read_with(vault.cx, |note, _| crate::reading::is_reading(note))
    };
    let right_click = |text: &str, note: &Entity<Editor>, vault: &mut Vault<'_>| {
        let place = place_of(text, note, vault.cx);
        click(place, MouseButton::Right, vault.cx);
    };
    right_click("top", &note, &mut vault);
    assert_eq!(ways_on(vault.cx), ["Read"]);
    choose("MENU_ITEM-Read", vault.cx);
    assert!(is_read(&note, &mut vault));

    let link = vault.cx.debug_bounds("mdlp-link").expect("the link");
    click(link.center(), MouseButton::Left, vault.cx);
    let method = in_front(&mut vault);
    assert_ne!(method, note);
    // A click in it is a place of its own, and not another note.
    for text in ["The first", "The last"] {
        let place = place_of(text, &method, vault.cx);
        click(place, MouseButton::Left, vault.cx);
    }
    right_click("The first", &method, &mut vault);
    assert_eq!(ways_on(vault.cx), ["Write", "Back"]);
    choose("MENU_ITEM-Back", vault.cx);
    assert_eq!(in_front(&mut vault), note);

    right_click("top", &note, &mut vault);
    assert_eq!(ways_on(vault.cx), ["Write"]);
    choose("MENU_ITEM-Write", vault.cx);
    assert!(!is_read(&note, &mut vault));

    note.update_in(vault.cx, |note, window, cx| note.insert("new ", window, cx));
    draw(vault.cx);
    let text = |vault: &mut Vault<'_>| note.read_with(vault.cx, |note, cx| note.text(cx));
    let written = text(&mut vault);
    assert!(written.contains("new "));
    right_click("top", &note, &mut vault);
    assert_eq!(ways_on(vault.cx), ["Undo", "Read"]);
    choose("MENU_ITEM-Undo", vault.cx);
    assert!(!text(&mut vault).contains("new "));
    // What is left there does nothing, however often it is clicked.
    right_click("top", &note, &mut vault);
    assert_eq!(ways_on(vault.cx), ["Undo", "Redo", "Read"]);
    let undone = text(&mut vault);
    choose("MENU_ITEM-Undo", vault.cx);
    assert_eq!(text(&mut vault), undone);
    choose("MENU_ITEM-Redo", vault.cx);
    assert_eq!(text(&mut vault), written);
}

/// The menu of the note is also that of a page of a PDF which is drawn in it, and of the words
/// under the page.
#[gpui::test]
async fn test_the_menu_of_a_page_of_a_pdf(cx: &mut TestAppContext) {
    let source = "![[sheet.pdf|300]]";
    let note = format!("top\n\n{source}\n\nend\n");
    let pdf = super::pdf_page::sheet(&[(300, 100), (300, 100)]);
    let files = [("Note.md", note.as_str()), ("sheet.pdf", &pdf)];
    let vault = Vault::open(cx, &files, "Note.md", "").await;
    draw(vault.cx);
    for part in ["mdlp-pdf-page-1", "mdlp-pdf-pages-words"] {
        right_click_on(part, vault.cx);
        assert_eq!(
            lines(vault.cx),
            ["Cut", "Copy", "Paste", "Cover the Page Below"]
        );
        assert_eq!(ways_on(vault.cx), ["Read"]);
        choose("MENU_ITEM-Copy", vault.cx);
        let copied = clipboard(vault.cx).expect("the line is copied");
        assert_eq!(copied.trim_end(), source);
    }
    let text = vault.editor.read_with(vault.cx, |note, cx| note.text(cx));
    assert_eq!(text, note);

    vault.cx.dispatch_action(ToggleReadingMode);
    draw(vault.cx);
    let page = vault.cx.debug_bounds("mdlp-pdf-page-1");
    for part in ["mdlp-pdf-page-1", "mdlp-pdf-pages-words"] {
        right_click_on(part, vault.cx);
        assert_eq!(lines(vault.cx), ["Cover the Page Below"]);
        assert_eq!(ways_on(vault.cx), ["Write"]);
        assert_eq!(vault.cx.debug_bounds("mdlp-pdf-page-1"), page);
        close_menu(vault.cx);
    }
}

#[gpui::test]
async fn right_clicking_a_diagram_keeps_the_picture_and_menu_in_place(cx: &mut TestAppContext) {
    let vault = super::column::open(cx, &WIDE_MERMAID_NOTE.replace('ˇ', "")).await;
    let before = vault.cx.debug_bounds("mdlp-prose-block").expect("diagram");
    let at = before.center();
    click(at, MouseButton::Right, vault.cx);
    assert_eq!(vault.cx.debug_bounds("mdlp-prose-block"), Some(before));
    let first = LINES
        .iter()
        .filter_map(|line| vault.cx.debug_bounds(line))
        .min_by(|a, b| a.top().partial_cmp(&b.top()).unwrap())
        .expect("menu");
    assert!(
        f32::from(first.top() - at.y).abs() < 40. && f32::from(first.left() - at.x).abs() < 40.,
        "{at:?} {first:?}"
    );
}

#[gpui::test]
async fn a_cell_menu_that_was_open_before_the_note_was_locked(cx: &mut TestAppContext) {
    let note = format!("topˇ\n\n{TABLE}\nend\n");
    let mut cx = open(&note, cx).await;
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    let at = cx.cx.debug_bounds("MENU_ITEM-Row").expect("row").center();
    cx.cx.simulate_mouse_move(at, None, Modifiers::none());
    draw(&mut cx.cx);
    cx.update_editor(|editor, _, _| editor.set_read_only(true));
    choose("MENU_ITEM-Delete", &mut cx.cx);
    cx.assert_editor_state(&format!("top\n\n{TABLE}ˇ\nend\n"));
}

#[gpui::test]
async fn a_cell_menu_does_not_delete_a_different_row(cx: &mut TestAppContext) {
    let note = format!("topˇ\n\n{TABLE}\nend\n");
    let mut cx = open(&note, cx).await;
    right_click_on("mdlp-cell-1-0", &mut cx.cx);
    let at = cx.cx.debug_bounds("MENU_ITEM-Row").expect("row").center();
    cx.cx.simulate_mouse_move(at, None, Modifiers::none());
    draw(&mut cx.cx);
    cx.update_editor(|editor, _, cx| {
        let start = MultiBufferOffset(editor.text(cx).find("| one").expect("row"));
        editor.buffer().update(cx, |buffer, cx| {
            buffer.edit([(start..start, "| zero | 0 |\n")], None, cx)
        });
    });
    let updated = cx.buffer_text();
    choose("MENU_ITEM-Delete", &mut cx.cx);
    assert_eq!(cx.buffer_text(), updated);
}

#[gpui::test]
async fn a_click_on_the_words_opens_the_row_and_column_menus(cx: &mut TestAppContext) {
    let mut cx = open(&format!("topˇ\n\n{TABLE}\nend\n"), cx).await;
    for (name, wait) in [("MENU_ITEM-Row", true), ("MENU_ITEM-Column", false)] {
        right_click_on("mdlp-cell-0-0", &mut cx.cx);
        for _ in 0..3 {
            cx.cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            });
        }
        let bounds = cx.cx.debug_bounds(name).expect(name);
        let at = gpui::point(bounds.left() + px(9.), bounds.center().y);
        cx.cx.simulate_mouse_move(at, None, Modifiers::none());
        if wait {
            draw(&mut cx.cx);
        }
        click(at, MouseButton::Left, &mut cx.cx);
        assert!(cx.cx.debug_bounds("MENU_ITEM-Delete").is_some(), "{name}");
        choose("MENU_ITEM-Delete", &mut cx.cx);
    }
}

#[gpui::test]
async fn a_cell_menu_returns_the_keys_to_the_open_cell(cx: &mut TestAppContext) {
    let mut cx = open(&format!("topˇ\n\n{TABLE}\nend\n"), cx).await;
    let cell = cx.cx.debug_bounds("mdlp-cell-0-0").unwrap();
    click(cell.center(), MouseButton::Left, &mut cx.cx);
    cx.cx.simulate_input("x");
    draw(&mut cx.cx);
    right_click_on("mdlp-cell-0-0", &mut cx.cx);
    close_menu(&mut cx.cx);
    cx.cx.simulate_input("y");
    draw(&mut cx.cx);
    assert!(cx.buffer_text().contains("xy"), "{}", cx.buffer_text());
}
