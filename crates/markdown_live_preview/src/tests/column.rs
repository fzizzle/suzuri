//! The column a note stands in while it is written and while it is read, and what stands in its
//! middle.

use super::note_files::Vault;
use super::slider_page::five;
use super::*;
use crate::reading::ToggleReadingMode;
use gpui::{Bounds, Modifiers, Pixels, point, px, size};
use workspace::Item as _;

const NOTE: &str = "\
Above the drawing

![[x.html]]

Below the drawing

$$a = b$$

Below the formula

| a | b |
| --- | --- |
| 1 | 2 |

Below the table
";

/// A note without anything in the gutter, whose text is 700 points wide where there is room for it.
pub(super) async fn open<'a>(cx: &'a mut TestAppContext, note: &str) -> Vault<'a> {
    let drawing = five("a");
    let files = [
        ("Note.md", note),
        ("x.html", &drawing),
        ("code.rs", "fn main() {}\n"),
    ];
    let mut vault = Vault::open(cx, &files, "Note.md", "").await;
    show_gutter(&mut vault, false);
    resize(&mut vault, 900.);
    vault
}

/// Everything there can be in the gutter, or nothing, without which a note has its column.
pub(super) fn show_gutter(vault: &mut Vault, is_shown: bool) {
    settings(vault, |content| {
        content.editor.gutter = Some(settings::GutterContent {
            line_numbers: Some(is_shown),
            runnables: Some(is_shown),
            breakpoints: Some(is_shown),
            bookmarks: Some(is_shown),
            folds: Some(is_shown),
            ..Default::default()
        });
        content.git.get_or_insert_default().git_gutter = Some(if is_shown {
            settings::GitGutterSetting::TrackedFiles
        } else {
            settings::GitGutterSetting::Hide
        });
    });
}

fn settings(vault: &mut Vault, change: impl FnOnce(&mut settings::SettingsContent)) {
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| store.update_user_settings(cx, change));
    });
    draw(vault);
}

pub(super) fn resize(vault: &mut Vault, width: f32) {
    vault.cx.simulate_resize(size(px(width), px(1500.)));
    draw(vault);
}

pub(super) fn toggle_reading(vault: &mut Vault) {
    vault.cx.dispatch_action(ToggleReadingMode);
    draw(vault);
}

thread_local! {
    /// How many frames `draw` takes. A test that draws thousands of times and is deterministic
    /// with fewer sets it.
    pub(super) static FRAMES: std::cell::Cell<u8> = const { std::cell::Cell::new(3) };
}

pub(super) fn draw(vault: &mut Vault) {
    for _ in 0..FRAMES.get() {
        vault.cx.run_until_parked();
        vault.cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    vault.cx.run_until_parked();
}

#[track_caller]
pub(super) fn bounds(vault: &mut Vault, selector: &'static str) -> Bounds<Pixels> {
    vault
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not on the screen"))
}

/// The top and the bottom of the line of `text`.
#[track_caller]
pub(super) fn line_of(vault: &mut Vault, text: &str) -> (f32, f32) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let offset = editor.text(cx).find(text).expect("it is in the note");
        let map = editor.display_snapshot(cx);
        let place = map
            .buffer_snapshot()
            .anchor_after(MultiBufferOffset(offset));
        let y = editor
            .window_y_of_text(place, &map, window, cx)
            .expect("it is on the screen");
        (f32::from(y.start), f32::from(y.end))
    })
}

/// How much is free to the left and to the right of a table as wide as the text.
fn free_sides(vault: &mut Vault) -> (f32, f32) {
    let window = vault.cx.update(|window, _| window.viewport_size().width);
    let first = bounds(vault, "mdlp-cell-h-0");
    let last = bounds(vault, "mdlp-cell-h-1");
    (f32::from(first.left()), f32::from(window - last.right()))
}

fn wide_table() -> String {
    let words = "word ".repeat(60);
    format!("Text\n\n| {words} | {words} |\n| --- | --- |\n| 1 | 2 |\n")
}

#[track_caller]
fn assert_near(value: f32, expected: f32, what: &str) {
    assert!(
        (value - expected).abs() <= 1.,
        "{what}: {value}, not {expected}"
    );
}

#[gpui::test]
async fn test_a_note_is_written_where_it_is_read(cx: &mut TestAppContext) {
    let mut vault = open(cx, &wide_table()).await;
    for (width, free) in [(1200., 250.), (900., 100.), (780., 62.4), (200., 24.)] {
        resize(&mut vault, width);
        for mode in ["writing", "reading"] {
            let (left, right) = free_sides(&mut vault);
            assert_near(left, free, &format!("the left of {width} in {mode}"));
            assert_near(right, free, &format!("the right of {width} in {mode}"));
            toggle_reading(&mut vault);
        }
    }
}

#[gpui::test]
async fn test_a_note_goes_without_a_column(cx: &mut TestAppContext) {
    let mut vault = open(cx, &wide_table()).await;
    let set_column = |vault: &mut Vault, column| {
        settings(vault, |content| {
            content.markdown_live_preview.get_or_insert_default().column = Some(column);
        });
    };
    let set_line_numbers = |vault: &mut Vault, shown| {
        settings(vault, |content| {
            content.editor.gutter.get_or_insert_default().line_numbers = Some(shown);
        });
    };
    set_column(&mut vault, false);
    assert!(free_sides(&mut vault).0 < 24., "the setting is off");
    toggle_reading(&mut vault);
    assert_near(free_sides(&mut vault).0, 100., "the setting is for writing");
    toggle_reading(&mut vault);
    set_column(&mut vault, true);
    assert_near(free_sides(&mut vault).0, 100., "the setting is on");

    set_line_numbers(&mut vault, true);
    assert!(free_sides(&mut vault).1 < 50., "there are line numbers");
    set_line_numbers(&mut vault, false);
    assert_near(free_sides(&mut vault).0, 100., "there are none");

    let has_column = |vault: &mut Vault| {
        let editor = vault.editor.clone();
        editor.read_with(vault.cx, |editor, cx| editor.is_in_column(cx))
    };
    assert!(has_column(&mut vault));
    vault.cx.dispatch_action(ToggleLivePreview);
    draw(&mut vault);
    assert!(!has_column(&mut vault), "the source is shown");
}

#[gpui::test]
async fn test_the_centred_layout_adds_nothing_to_a_column(cx: &mut TestAppContext) {
    let mut vault = open(cx, "Text\n").await;
    vault
        .workspace
        .update(vault.cx, |workspace, _| workspace.centered_layout = true);
    draw(&mut vault);
    let width = |vault: &mut Vault| {
        vault.workspace.read_with(vault.cx, |workspace, cx| {
            let editor = workspace.active_item_as::<Editor>(cx);
            let editor = editor.expect("a file is open").read(cx);
            f32::from(editor.last_bounds().expect("it is drawn").size.width)
        })
    };
    assert_eq!(width(&mut vault), 900.);

    let code = vault.folder.join("code.rs");
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(code, Default::default(), window, cx)
        })
        .await
        .expect("the file opens");
    draw(&mut vault);
    assert!(width(&mut vault) < 700., "a file of code is still centred");
}

#[gpui::test]
async fn test_a_click_beside_the_column_goes_to_its_line(cx: &mut TestAppContext) {
    let mut vault = open(cx, "First line\n\nSecond line\n\nThird line\n").await;
    let (top, bottom) = line_of(&mut vault, "Second");
    let y = px((top + bottom) / 2.);
    let head = |vault: &mut Vault| {
        vault.editor.update(vault.cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            editor.selections.newest::<Point>(&map).head()
        })
    };
    for (x, column) in [(3., 0), (95., 0), (103., 0), (700., 11), (897., 11)] {
        vault
            .cx
            .simulate_click(point(px(x), y), Modifiers::default());
        draw(&mut vault);
        assert_eq!(head(&mut vault), Point::new(2, column), "clicked at {x}");
    }
}

#[gpui::test]
async fn test_the_question_box_stands_at_the_text(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
    let mut vault = open(cx, "First line\n\nSecond line\n").await;
    let (top, bottom) = line_of(&mut vault, "Second");
    let place = point(px(150.), px((top + bottom) / 2.));
    vault.cx.simulate_click(place, Modifiers::default());
    draw(&mut vault);
    vault.cx.dispatch_action(crate::ask_again::AskMeLater);
    draw(&mut vault);
    let left = f32::from(bounds(&mut vault, "mdlp-question-box").left());
    assert!((100. ..120.).contains(&left), "{left}");
}

#[gpui::test]
async fn test_figures_formulas_and_tables_stand_in_the_middle(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    vault.cx.run_until_parked();
    let around = [
        ("mdlp-page-x", "Above the drawing", "Below the drawing"),
        ("mdlp-math", "Below the drawing", "Below the formula"),
        ("mdlp-table-scroll", "Below the formula", "Below the table"),
    ];
    for mode in ["writing", "reading"] {
        for (selector, above, below) in around {
            let what = format!("{selector} in {mode}");
            let mut thing = bounds(&mut vault, selector);
            // Around the lines of a table there is room for its handles.
            if selector == "mdlp-table-scroll" {
                let first = bounds(&mut vault, "mdlp-cell-h-0");
                thing = first.union(&bounds(&mut vault, "mdlp-cell-0-1"));
            }
            assert_near(f32::from(thing.center().x), 450., &what);
            if mode == "writing" {
                let room_above = f32::from(thing.top()) - line_of(&mut vault, above).1;
                let room_below = line_of(&mut vault, below).0 - f32::from(thing.bottom());
                assert_near(room_above, room_below, &format!("the room around {what}"));
            }
        }
        toggle_reading(&mut vault);
    }
}

#[gpui::test]
async fn test_a_picture_made_narrower_leaves_no_room_under_it(cx: &mut TestAppContext) {
    let mut vault = open(cx, "Above\n\n![[wide.svg]]\n\nBelow\n").await;
    let picture = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1400" height="800"/>"#;
    vault.write("wide.svg", picture).await;
    resize(&mut vault, 901.);
    for mode in ["writing", "reading"] {
        let picture = bounds(&mut vault, "MDLP-IMAGE-wide.svg").size;
        // The line that shows it is selected goes around it.
        assert_near(f32::from(picture.width), 704., mode);
        assert_near(f32::from(picture.height), 404., mode);
        toggle_reading(&mut vault);
    }
}

#[gpui::test]
async fn test_a_box_has_its_own_middle(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "Text\n\n> [!note] Box\n> ![[x.html]]\n\n- An item\n\n  $$a = b$$\n",
    )
    .await;
    for mode in ["writing", "reading"] {
        let callout = bounds(&mut vault, "mdlp-callout-Box");
        let drawing = bounds(&mut vault, "mdlp-page-x");
        let left = drawing.left() - callout.left();
        let right = callout.right() - drawing.right();
        assert!(
            left > px(100.) && right > px(100.),
            "{mode}: {left} {right}"
        );
        assert!((left - right).abs() < px(40.), "{mode}: {left} {right}");
        let formula = f32::from(bounds(&mut vault, "mdlp-math").center().x);
        assert!(
            (452. ..480.).contains(&formula),
            "{formula} is in the middle of the item in {mode}"
        );
        toggle_reading(&mut vault);
    }
}

#[test]
fn test_a_cell_takes_the_alignment_of_its_column() {
    let style = MarkdownStyle::default();
    for (alignment, expected) in [
        (CellAlignment::Right, gpui::TextAlign::Right),
        (CellAlignment::Center, gpui::TextAlign::Center),
        (CellAlignment::Left, gpui::TextAlign::Left),
        (CellAlignment::None, gpui::TextAlign::Left),
    ] {
        assert_eq!(
            aligned(&style, alignment).base_text_style.text_align,
            expected,
            "{alignment:?}"
        );
    }
}

#[gpui::test]
async fn test_the_rows_of_a_wrapped_cell_stand_where_its_column_aligns_them(
    cx: &mut TestAppContext,
) {
    // The first text fills a row of the narrow cell, so the formula and the
    // short text after it are on a row of their own, with room beside them.
    let words = "many words that fill a whole row of this narrow cell and then more";
    let note = format!("| Name | Number |\n| --- | ---: |\n| x | {words} $a$ end |\n");
    let mut vault = open(cx, &note).await;
    resize(&mut vault, 300.);
    for mode in ["writing", "reading"] {
        let cell = bounds(&mut vault, "mdlp-cell-0-1");
        let last = bounds(&mut vault, "mdlp-cell-0-1-piece-2");
        let first = bounds(&mut vault, "mdlp-cell-0-1-piece-0");
        assert!(
            last.top() >= first.bottom() - px(1.),
            "{mode}: the last piece is on a row below the first: {first:?} {last:?}"
        );
        let beside = cell.right() - last.right();
        assert!(
            beside >= px(-1.) && beside < px(20.),
            "{mode}: the last row ends at the right of the cell, not {beside} before it: \
             {cell:?} {last:?}"
        );
        toggle_reading(&mut vault);
    }
}

#[gpui::test]
async fn test_typing_never_moves_the_column_sideways(cx: &mut TestAppContext) {
    // A paragraph of formulas that was never on the screen is measured much wider than the
    // column, since the width of a formula is only known once it was drawn. The formula in the
    // typed line is needed too: the signs of the test font have one width, and without it the
    // typed row would be the longest one.
    let far = "a $b+c+d+e+f+g+h+i+j$ ".repeat(80);
    let short = "short\n\n".repeat(100);
    let note = format!("{short}{far}\n\n{short}Start $b+c+d+e+f+g+h+i+j$ ");
    let mut vault = open(cx, &note).await;
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.move_to_end(&editor::actions::MoveToEnd, window, cx);
        window.focus(&editor.focus_handle(cx), cx);
    });
    draw(&mut vault);
    let state = |vault: &mut Vault| {
        vault.editor.update(vault.cx, |editor, cx| {
            (editor.scroll_position(cx).x, editor.window_x_of_lines())
        })
    };
    let (_, lines) = state(&mut vault);
    for index in 0..160 {
        vault
            .cx
            .simulate_input(if index % 2 == 0 { " " } else { "m" });
        draw(&mut vault);
        let (scrolled, now) = state(&mut vault);
        assert_eq!(scrolled, 0., "after {index} signs");
        assert_eq!(now, lines, "after {index} signs");
    }
}

/// Where the middle of the line of `text` is.
fn middle_of(vault: &mut Vault, text: &str) -> f32 {
    let (top, bottom) = line_of(vault, text);
    (top + bottom) / 2.
}

/// The first line of a note stands as high on the page as when it is written, and does not move
/// when the note is read and written again.
async fn assert_title_stands_still(cx: &mut TestAppContext, note: &str) {
    let mut vault = open(cx, note).await;
    let written = line_of(&mut vault, "Title");
    toggle_reading(&mut vault);
    let on_page = line_of(&mut vault, "Title");
    assert_near(
        (written.0 + written.1) / 2.,
        (on_page.0 + on_page.1) / 2.,
        "the middle of the title in writing and on the page",
    );
    toggle_reading(&mut vault);
    assert_eq!(line_of(&mut vault, "Title"), written);
}

#[gpui::test]
async fn test_a_title_stands_where_it_is_read(cx: &mut TestAppContext) {
    assert_title_stands_still(cx, "# Title\n\nText\n").await;
}

#[gpui::test]
async fn test_a_small_title_stands_where_it_is_read(cx: &mut TestAppContext) {
    assert_title_stands_still(cx, "### Title\nText\n").await;
}

#[gpui::test]
async fn test_a_first_line_stands_where_it_is_read(cx: &mut TestAppContext) {
    assert_title_stands_still(cx, "Title\n\nText\n").await;
}

#[gpui::test]
async fn test_properties_stand_where_they_were(cx: &mut TestAppContext) {
    let mut vault = open(cx, "---\nkey: value\n---\n\nText\n").await;
    // Without a column nothing is put above the first line.
    show_gutter(&mut vault, true);
    let without = middle_of(&mut vault, "Text");
    show_gutter(&mut vault, false);
    assert_near(
        middle_of(&mut vault, "Text"),
        without,
        "the line below them",
    );
    let written = line_of(&mut vault, "Text");
    toggle_reading(&mut vault);
    toggle_reading(&mut vault);
    assert_eq!(line_of(&mut vault, "Text"), written);
}

#[gpui::test]
async fn test_the_first_line_of_a_new_note_does_not_move(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        window.focus(&editor.focus_handle(cx), cx);
    });
    let empty = line_of(&mut vault, "");
    vault.cx.simulate_input("T");
    draw(&mut vault);
    assert_eq!(line_of(&mut vault, "T"), empty);
}

#[gpui::test]
async fn the_right_border_of_a_small_table_in_a_box_is_painted(cx: &mut TestAppContext) {
    let note = "Scale\n\n> [!important] Calibration\n> | Symbol | Measure |\n> | --- | --- |\n> | $s$ | cm |\n> | $v$ | cm/s |\n";
    let mut vault = open(cx, note).await;
    vault.cx.simulate_resize(size(px(1280.), px(900.)));
    for scale in [1., 1.25, 2.] {
        vault.cx.simulate_scale_factor_change(scale);
        for size in [16., 17., 18., 20., 21.] {
            vault.cx.update(|_, cx| {
                SettingsStore::update_global(cx, |store, cx| {
                    store.update_user_settings(cx, |content| {
                        content.theme.buffer_font_size = Some(size.into());
                    });
                });
            });
            draw(&mut vault);
            let last = bounds(&mut vault, "mdlp-cell-h-1").scale(scale);
            let quads = vault.cx.update(|window, _| window.painted_quads());
            // GPUI paints each side as a separate strip of the same quad.
            let right = quads.iter().any(|q| {
                let strip = q.content_mask.bounds;
                q.bounds.contains(&last.center())
                    && (q.bounds.right().0 - last.right().0).abs() <= 1.
                    && strip.right() == q.bounds.right()
                    && strip.size.width.0 <= scale.ceil()
                    && strip.size.width.0 > 0.
                    && strip.top() < last.center().y
                    && strip.bottom() > last.center().y
            });
            assert!(
                right,
                "missing right border at font {size} and scale {scale}: {last:?}"
            );
        }
    }
    assert_eq!(
        std::fs::read_to_string(vault.folder.join("Note.md")).expect("file"),
        note
    );
}
