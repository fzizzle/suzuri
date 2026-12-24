//! The right-click menu of a note has what a student uses, and at most eight lines.

use super::note_files::Vault;
use super::*;
use crate::reading::ToggleReadingMode;
use gpui::{MouseButton, VisualTestContext};

/// The lines a menu can have, those of the editor's own among them.
const LINES: [&str; 25] = [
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

fn choose(line: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(line)
        .unwrap_or_else(|| panic!("{line} is not in the menu"));
    click(bounds.center(), MouseButton::Left, cx);
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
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
}

#[gpui::test]
async fn test_a_page_that_is_read_is_not_cut(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\nSo $a-b$ holds.\n\nend\n", cx).await;
    cx.dispatch_action(ToggleReadingMode);
    draw(&mut cx.cx);
    right_click_on("mdlp-formula-a-b", &mut cx.cx);
    assert_eq!(lines(&mut cx.cx), ["Copy", "Copy LaTeX"]);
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
