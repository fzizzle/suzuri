//! A click on a sign of a drawn formula puts the cursor at that sign in the source.

use super::column;
use super::note_files::Vault;
use super::*;
use crate::reading::ToggleReadingMode;
use gpui::EntityInputHandler as _;
use gpui::{MouseButton, VisualTestContext};

const FORMULA: &str = "M(x) = -P(L-x)";
const ALIGNED: &str = "\n\\begin{aligned}\nM &= P(x-L) \\\\\n  &= -(PL-Px)\n\\end{aligned}\n";

#[derive(Clone, Copy)]
enum Half {
    Left,
    Right,
}
use Half::{Left, Right};

async fn open(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(note);
    draw(&mut cx);
    cx
}

fn draw(cx: &mut EditorTestContext) {
    for _ in 0..3 {
        cx.executor().run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.executor().run_until_parked();
}

/// A point near the middle of the sign that is written at `sign` of the formula, on the given
/// side of that middle.
fn point_on(
    source: &'static str,
    style: MathStyle,
    sign: usize,
    half: Half,
    cx: &mut VisualTestContext,
) -> gpui::Point<Pixels> {
    let bounds = cx
        .debug_bounds(Box::leak(format!("mdlp-formula-{source}").into_boxed_str()))
        .expect("the formula is drawn");
    let (width_em, height_em) = cx.update(|_, cx| {
        let entry = cx.try_global::<MathCache>().and_then(|cache| {
            cache.entries.get(&MathKey {
                source: source.into(),
                style,
            })
        });
        match entry {
            Some(MathEntry::Ready {
                width_em,
                height_em,
                ..
            }) => (*width_em, *height_em),
            _ => panic!("the formula is typeset"),
        }
    });
    let place = match half {
        Left => sign,
        Right => sign + 1,
    };
    const STEPS: usize = 120;
    let mut found = Vec::new();
    for row in 1..12 {
        let y = row as f32 / 12.;
        for column in 0..=STEPS {
            let x = column as f32 / STEPS as f32;
            let leads_to = math_render::source_position(source, style, x * width_em, y * height_em);
            if leads_to == Some(place) {
                found.push((x, y));
            }
        }
    }
    // The sign beside it leads to the same place from its other half.
    let (x, y) = found
        .into_iter()
        .reduce(|one, other| match half {
            Left if other.0 > one.0 => other,
            Right if other.0 < one.0 => other,
            _ => one,
        })
        .expect("the sign is drawn");
    gpui::point(
        bounds.left() + bounds.size.width * x,
        bounds.top() + bounds.size.height * y,
    )
}

fn press(at: gpui::Point<Pixels>, cx: &mut EditorTestContext) {
    cx.cx
        .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
}

fn release(at: gpui::Point<Pixels>, cx: &mut EditorTestContext) {
    cx.cx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
}

fn click(
    source: &'static str,
    style: MathStyle,
    sign: usize,
    half: Half,
    cx: &mut EditorTestContext,
) {
    let at = point_on(source, style, sign, half, &mut cx.cx);
    press(at, cx);
    release(at, cx);
}

fn nth(text: &str, sign: &str, index: usize) -> usize {
    text.match_indices(sign)
        .nth(index)
        .expect("the sign is in the formula")
        .0
}

#[gpui::test]
async fn test_a_click_on_a_sign_in_a_sentence(cx: &mut TestAppContext) {
    let note = format!("ˇtop\n\nSo ${FORMULA}$ holds.\n");
    let mut cx = open(&note, cx).await;

    click(
        FORMULA,
        MathStyle::Inline,
        nth(FORMULA, "-", 0),
        Left,
        &mut cx,
    );
    cx.assert_editor_state("top\n\nSo $M(x) = ˇ-P(L-x)$ holds.\n");

    cx.set_state(&note);
    draw(&mut cx);
    click(
        FORMULA,
        MathStyle::Inline,
        nth(FORMULA, "-", 0),
        Right,
        &mut cx,
    );
    cx.assert_editor_state("top\n\nSo $M(x) = -ˇP(L-x)$ holds.\n");

    cx.set_state(&note);
    draw(&mut cx);
    click(
        FORMULA,
        MathStyle::Inline,
        nth(FORMULA, "-", 1),
        Left,
        &mut cx,
    );
    cx.assert_editor_state("top\n\nSo $M(x) = -P(Lˇ-x)$ holds.\n");

    // The student corrects it right away.
    cx.update_editor(|editor, window, cx| {
        editor.delete(&editor::actions::Delete, window, cx);
        editor.insert("+", window, cx);
    });
    cx.assert_editor_state("top\n\nSo $M(x) = -P(L+ˇx)$ holds.\n");
}

/// The source only shows when the button comes up, and ending the click looks at what is drawn.
#[gpui::test]
async fn test_a_click_on_a_sign_from_another_part_of_the_window(cx: &mut TestAppContext) {
    let mut cx = open(&format!("ˇtop\n\nSo ${FORMULA}$ holds.\n"), cx).await;
    cx.update(|window, _| window.activate_window());
    let editor = cx.editor.clone();
    cx.update(|window, cx| crate::reveal_source_only_while_focused(&editor, window, cx));
    draw(&mut cx);
    cx.update(|window, cx| window.blur(cx));
    draw(&mut cx);
    draw(&mut cx);

    let at = point_on(
        FORMULA,
        MathStyle::Inline,
        nth(FORMULA, "-", 0),
        Right,
        &mut cx.cx,
    );
    press(at, &mut cx);
    draw(&mut cx);
    release(at, &mut cx);
    cx.assert_editor_state("top\n\nSo $M(x) = -ˇP(L-x)$ holds.\n");
}

#[gpui::test]
async fn test_a_click_on_a_sign_of_a_formula_on_its_own(cx: &mut TestAppContext) {
    let note = format!("ˇtop\n\n$${ALIGNED}$$\n\nend\n");
    let mut cx = open(&note, cx).await;
    // Plain source distinguishes the halves of a minus. In the drawn row both
    // can lead behind it (see open_row::click_every_sign).
    source_rows(&mut cx);
    for (index, half) in [(0, Left), (0, Right), (1, Left), (1, Right), (2, Left)] {
        let sign = nth(ALIGNED, "-", index);
        click(ALIGNED, MathStyle::Display, sign, half, &mut cx);
        let place = match half {
            Left => sign,
            Right => sign + 1,
        };
        let (before, after) = ALIGNED.split_at(place);
        cx.assert_editor_state(&format!("top\n\n$${before}ˇ{after}$$\n\nend\n"));
        cx.set_state(&note);
        draw(&mut cx);
    }
}

/// While the source is open the formula is drawn below it, and the next sign is a click away too.
#[gpui::test]
async fn test_a_click_on_the_drawing_below_open_source(cx: &mut TestAppContext) {
    let mut cx = open(&format!("top\n\n$$ˇ{ALIGNED}$$\n\nend\n"), cx).await;
    let sign = nth(ALIGNED, "-", 1);
    click(ALIGNED, MathStyle::Display, sign, Right, &mut cx);
    let (before, after) = ALIGNED.split_at(sign + 1);
    cx.assert_editor_state(&format!("top\n\n$${before}ˇ{after}$$\n\nend\n"));
}

#[gpui::test]
async fn test_a_click_on_a_sign_in_a_callout(cx: &mut TestAppContext) {
    let quoted = ALIGNED.replace('\n', "\n> ");
    let note = format!("ˇtop\n\n> [!note] Beam\n> So ${FORMULA}$ holds.\n>\n> $${quoted}$$\n");
    let mut cx = open(&note, cx).await;
    only_callout_body(&mut cx);
    click(
        FORMULA,
        MathStyle::Inline,
        nth(FORMULA, "-", 0),
        Right,
        &mut cx,
    );
    cx.assert_editor_state(&format!(
        "top\n\n> [!note] Beam\n> So $M(x) = -ˇP(L-x)$ holds.\n>\n> $${quoted}$$\n"
    ));

    // Check the exact source position of the left half, as above.
    source_rows(&mut cx);
    cx.set_state(&note);
    only_callout_body(&mut cx);
    let sign = nth(ALIGNED, "-", 2);
    click(ALIGNED, MathStyle::Display, sign, Left, &mut cx);
    let (before, after) = quoted.split_at(nth(&quoted, "-", 2));
    cx.assert_editor_state(&format!(
        "top\n\n> [!note] Beam\n> So ${FORMULA}$ holds.\n>\n> $${before}ˇ{after}$$\n"
    ));
}

/// With the source of a callout open the formulas in it are drawn from the note, where every line
/// has the marks of the quote.
#[gpui::test]
async fn test_no_quote_marks_in_a_formula_of_an_open_callout(cx: &mut TestAppContext) {
    let sources = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, _| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            let keys = addon.math_keys.iter();
            let mut sources = keys.map(|key| key.source.to_string()).collect::<Vec<_>>();
            sources.sort();
            sources
        })
    };
    let mut cx = markdown_test_context(cx).await;
    for (note, expected) in [
        (
            "> [!note] Beam\n> teˇxt\n>\n> $$\n> a\n> = b\n> $$\n> end\n",
            "\na\n= b\n",
        ),
        ("> teˇxt\n>\n> $$\n> a\n> = b\n> $$\n", "\na\n= b\n"),
        ("> teˇxt\n>\n> so \\(a\n> = b\\) here\n", "a\n= b"),
        (
            "> teˇxt\n>\n> > in\n> > $$\n> > a\n> > = b\n> > $$\n",
            "\na\n= b\n",
        ),
        ("teˇxt\n\n$$\na\n\\> 0\n$$\n", "\na\n\\> 0\n"),
        ("teˇxt so $a\n= b$ here\n", "a\n= b"),
    ] {
        cx.set_state(note);
        draw(&mut cx);
        assert_eq!(sources(&mut cx), [expected], "in {note}");
    }
}

#[gpui::test]
async fn test_a_click_on_a_sign_in_an_open_callout(cx: &mut TestAppContext) {
    let quoted = ALIGNED.replace('\n', "\n> ");
    let mut cx = open(
        &format!("top\n\n> [!note] Beam\n> teˇxt\n>\n> $${quoted}$$\n"),
        cx,
    )
    .await;
    let sign = nth(ALIGNED, "-", 2);
    click(ALIGNED, MathStyle::Inline, sign, Left, &mut cx);
    let (before, after) = quoted.split_at(nth(&quoted, "-", 2));
    cx.assert_editor_state(&format!(
        "top\n\n> [!note] Beam\n> text\n>\n> $${before}ˇ{after}$$\n"
    ));
}

#[gpui::test]
async fn test_a_click_on_a_sign_in_the_title_of_a_callout(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\n> [!note] Case $n-e$ here\n> text\n", cx).await;
    click("n-e", MathStyle::Inline, 1, Right, &mut cx);
    cx.assert_editor_state("top\n\n> [!note] Case $n-ˇe$ here\n> text\n");
}

#[gpui::test]
async fn test_a_click_on_a_sign_in_a_table_cell(cx: &mut TestAppContext) {
    let table = "| a | b |\n| - | - |\n| one | so $u-v$ and $v-u$ |\n";
    let mut cx = open(&format!("ˇtop\n\n{table}"), cx).await;
    click("v-u", MathStyle::Inline, 1, Right, &mut cx);
    let cell = cx.update_editor(|editor, _, _| {
        let cell = editor.addon::<LivePreviewAddon>()?.open_cell()?;
        Some(cell.editor.clone())
    });
    let cell = cell.expect("the cell is being edited");
    let cursor = cell.update_in(&mut cx.cx, |cell, _, cx| {
        let snapshot = cell.buffer().read(cx).snapshot(cx);
        let cursor = cell.selections.newest_anchor().head();
        snapshot
            .text_for_range(Anchor::Min..cursor)
            .collect::<String>()
    });
    assert_eq!(cursor, "so $u-v$ and $v-");
}

#[gpui::test]
async fn test_a_click_on_a_sign_in_a_table_cell_of_a_callout(cx: &mut TestAppContext) {
    let mut cx = open(
        "ˇtop\n\n> [!note] Table\n> | a | b |\n> | - | - |\n> | one | so $u-v$ |\n",
        cx,
    )
    .await;
    only_callout_body(&mut cx);
    click("u-v", MathStyle::Inline, 1, Left, &mut cx);
    cx.assert_editor_state(
        "top\n\n> [!note] Table\n> | a | b |\n> | - | - |\n> | one | so $uˇ-v$ |\n",
    );
}

/// The press shows the source, which puts other text under the mouse.
#[gpui::test]
async fn test_a_hand_that_shakes_selects_nothing(cx: &mut TestAppContext) {
    let mut cx = open(&format!("ˇtop\n\nSo ${FORMULA}$ holds.\n"), cx).await;
    let sign = nth(FORMULA, "-", 0);
    let at = point_on(FORMULA, MathStyle::Inline, sign, Left, &mut cx.cx);
    press(at, &mut cx);
    draw(&mut cx);
    let nudged = at + gpui::point(gpui::px(2.), gpui::px(1.));
    cx.cx
        .simulate_mouse_move(nudged, MouseButton::Left, Modifiers::none());
    release(nudged, &mut cx);
    cx.assert_editor_state("top\n\nSo $M(x) = ˇ-P(L-x)$ holds.\n");
}

#[gpui::test]
async fn test_dragging_from_a_formula_still_selects(cx: &mut TestAppContext) {
    let mut cx = open(&format!("ˇtop\n\nSo ${FORMULA}$ holds.\n"), cx).await;
    let sign = nth(FORMULA, "-", 0);
    let at = point_on(FORMULA, MathStyle::Inline, sign, Left, &mut cx.cx);
    press(at, &mut cx);
    draw(&mut cx);
    let end = cx.pixel_position("top\n\nSo $M(x) = -P(L-x)$ holˇds.\n");
    cx.cx
        .simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    release(end, &mut cx);
    cx.assert_editor_state("top\n\nSo «$M(x) = -P(L-x)$ holˇ»ds.\n");
}

/// The page stays drawn under a sheet and while it is read, so the cursor has no place in it.
#[gpui::test]
async fn test_a_click_on_a_formula_that_stays_drawn(cx: &mut TestAppContext) {
    let mut cx = open(
        &format!("tˇop\n\nSo ${FORMULA}$ holds.\n\nend\n\nlast\n"),
        cx,
    )
    .await;
    cx.set_state(&format!("top\n\nSo ${FORMULA}$ holds.\n\neˇnd\n\nlast\n"));
    draw(&mut cx);
    cx.dispatch_action(ToggleSheet);
    draw(&mut cx);
    let sign = nth(FORMULA, "-", 0);
    click(FORMULA, MathStyle::Inline, sign, Right, &mut cx);
    cx.assert_editor_state(&format!("top\n\nSo ˇ${FORMULA}$ holds.\n\nend\n\nlast\n"));
    cx.dispatch_action(ToggleSheet);
    draw(&mut cx);

    cx.set_state(&format!("tˇop\n\nSo ${FORMULA}$ holds.\n\nend\n\nlast\n"));
    cx.dispatch_action(ToggleReadingMode);
    draw(&mut cx);
    let page = cx.display_text();
    click(FORMULA, MathStyle::Inline, sign, Right, &mut cx);
    assert_eq!(cx.display_text(), page);
}

/// In the column formulas have the size of the words beside them, and stand in the middle or after
/// the hanging mark of a list. `-` stands for the sign that is clicked, the only one of its kind.
#[gpui::test]
async fn test_a_click_on_a_sign_in_the_column(cx: &mut TestAppContext) {
    const IN_A_FONT: &str = r"\mathrm{A + B \to C - D}";
    let words = "**bold** word ".repeat(12);
    let notes = [
        (
            format!("So {words}${IN_A_FONT}$ holds.\n"),
            MathStyle::Inline,
        ),
        (
            format!("- one\n  - {words}${IN_A_FONT}$ holds.\n"),
            MathStyle::Inline,
        ),
        (
            format!("12. {words}${IN_A_FONT}$ holds.\n"),
            MathStyle::Inline,
        ),
        (format!("$${IN_A_FONT}$$\n\nend\n"), MathStyle::Display),
        (
            format!("- one\n\n  $${IN_A_FONT}$$\n\nend\n"),
            MathStyle::Display,
        ),
        (
            format!("> [!note] **Case** ${IN_A_FONT}$ here\n> text\n"),
            MathStyle::Inline,
        ),
    ];
    let sign = nth(IN_A_FONT, "-", 0);
    let mut cx = open("ˇtop\n", cx).await;
    // Both halves of the minus have distinct positions in plain source.
    source_rows(&mut cx);
    cx.update_editor(|editor, _, cx| editor.set_show_gutter(false, cx));
    cx.cx
        .simulate_resize(gpui::size(gpui::px(1100.), gpui::px(900.)));
    for (note, style) in notes {
        for half in [Left, Right] {
            cx.set_state(&format!("ˇtop\n\n{note}"));
            draw(&mut cx);
            let column = cx.update_editor(|editor, _, cx| editor.page_column(cx));
            assert!(column.is_some(), "the note stands in its column");
            click(IN_A_FONT, style, sign, half, &mut cx);
            let place = match half {
                Left => sign,
                Right => sign + 1,
            };
            let (before, after) = IN_A_FONT.split_at(place);
            let clicked = note.replace(IN_A_FONT, &format!("{before}ˇ{after}"));
            cx.assert_editor_state(&format!("top\n\n{clicked}"));
        }
    }
}

/// Presses and releases `at` as the `click_count`th click of a row. The press shows the marks of
/// the text under it, which moves what is drawn.
fn click_again(at: gpui::Point<Pixels>, click_count: usize, cx: &mut EditorTestContext) {
    cx.cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count,
        first_mouse: false,
    });
    draw(cx);
    cx.cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count,
    });
    draw(cx);
}

const MARKED: &str = "top\n\nsome **work** here and *there*\n";

/// The middle of the sign at `column` of the line "some work here and there", as it is drawn with
/// the marks hidden. A point worked out from the text with its marks lies somewhere else.
fn in_sign(column: f32, cx: &mut EditorTestContext) -> gpui::Point<Pixels> {
    let start = cx.pixel_position("top\n\nˇsome **work** here and *there*\n");
    let next = cx.pixel_position("top\n\nsˇome **work** here and *there*\n");
    gpui::point(start.x + (next.x - start.x) * (column + 0.5), start.y)
}

#[gpui::test]
async fn test_a_double_click_on_a_marked_word_selects_the_word(cx: &mut TestAppContext) {
    let mut cx = open(&format!("ˇ{MARKED}"), cx).await;
    assert!(cx.display_text().contains("some work here"));
    // On the first letter, before the stars are shown.
    let at = in_sign(5., &mut cx);
    click_again(at, 1, &mut cx);
    click_again(at, 2, &mut cx);
    cx.assert_editor_state("top\n\nsome **«workˇ»** here and *there*\n");
    click_again(at, 3, &mut cx);
    cx.assert_editor_state("top\n\n«some **work** here and *there*\nˇ»");
}

#[gpui::test]
async fn test_a_double_click_on_a_word_in_italics_selects_the_word(cx: &mut TestAppContext) {
    let mut cx = open(&format!("ˇ{MARKED}"), cx).await;
    let at = in_sign(19., &mut cx);
    click_again(at, 1, &mut cx);
    click_again(at, 2, &mut cx);
    cx.assert_editor_state("top\n\nsome **work** here and *«thereˇ»*\n");
}

#[gpui::test]
async fn test_a_double_click_in_the_title_of_a_callout_selects_the_word(cx: &mut TestAppContext) {
    let mut cx = open("ˇtop\n\n> [!note] Some **bold** title\n> text\n", cx).await;
    let title = cx
        .cx
        .debug_bounds("mdlp-callout-title-Some **bold** title-piece-0")
        .expect("the title is drawn");
    let at = gpui::point(
        title.left() + title.size.width * (5.3 / 15.),
        title.center().y,
    );
    click_again(at, 1, &mut cx);
    click_again(at, 2, &mut cx);
    cx.assert_editor_state("top\n\n> [!note] Some **«boldˇ»** title\n> text\n");
}

/// Presses and releases `at` as the `click_count`th click of a row, in a note on the centred page.
fn click_page(vault: &mut Vault, at: gpui::Point<Pixels>, click_count: usize) {
    vault.cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count,
        first_mouse: false,
    });
    column::draw(vault);
    vault.cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count,
    });
    column::draw(vault);
}

/// The text the note has selected.
fn selected_in(vault: &mut Vault) -> String {
    vault.editor.update(vault.cx, |editor, cx| {
        let map = editor.display_snapshot(cx);
        let range = editor.selections.newest::<Point>(&map).range();
        editor
            .buffer()
            .read(cx)
            .snapshot(cx)
            .text_for_range(range)
            .collect()
    })
}

/// Double clicks on the first letter of the bold word `**strong**` in the drawn body of a callout
/// or a quote, on the centred page. The body is drawn by an editor of its own, and has the lines
/// of the note.
async fn double_click_on_strong(note: &str, third_click: &str, cx: &mut TestAppContext) {
    let mut vault = column::open(cx, note).await;
    let editor = vault.editor.clone();
    // The innermost body is the one that holds the word.
    let mut bodies = callout_body_editors(&editor, vault.cx);
    for outer in bodies.clone() {
        bodies.extend(callout_body_editors(&outer, vault.cx));
    }
    let body = bodies
        .into_iter()
        .filter(|body| body.read_with(vault.cx, |body, cx| body.text(cx).contains("**strong**")))
        .min_by_key(|body| body.read_with(vault.cx, |body, cx| body.text(cx).len()))
        .expect("the body is drawn by an editor of its own");
    let text = body.read_with(vault.cx, |body, cx| body.text(cx));
    let word = text.find("strong").expect("the word is in the body");
    let newline = text[..word].rfind('\n').expect("a line before the word");
    let mut drawn = |offset: usize| {
        body.update_in(vault.cx, |editor, window, cx| {
            let bounds = *editor.last_bounds().expect("the body is drawn");
            editor
                .bounds_for_range(offset..offset + 1, bounds, window, cx)
                .expect("the text has a position")
        })
    };
    let letter = drawn(word);
    let end_of_line_before = drawn(newline);
    assert!(
        letter.left() < end_of_line_before.left() && letter.top() >= end_of_line_before.bottom(),
        "it is on the next line: {letter:?} after {end_of_line_before:?}"
    );
    let at = gpui::point(letter.left() + px(2.), letter.center().y);
    click_page(&mut vault, at, 1);
    click_page(&mut vault, at, 2);
    assert_eq!(selected_in(&mut vault), "strong");
    vault.cx.dispatch_action(editor::actions::Copy);
    let copied = vault.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("strong"));
    click_page(&mut vault, at, 3);
    assert_eq!(selected_in(&mut vault), third_click);
}

#[gpui::test]
async fn test_a_double_click_in_the_body_of_a_callout_selects_the_word(cx: &mut TestAppContext) {
    double_click_on_strong(
        "before\n\n> [!note] Beam\n> line one of the callout\n> a **strong** line two\n\nafter\n",
        "> a **strong** line two\n",
        cx,
    )
    .await;
}

#[gpui::test]
async fn test_a_double_click_in_a_plain_quote_selects_the_word(cx: &mut TestAppContext) {
    double_click_on_strong(
        "before\n\n> line one of the quote\n> a **strong** line two\n\nafter\n",
        "> a **strong** line two\n",
        cx,
    )
    .await;
}

#[gpui::test]
async fn test_a_hand_that_shakes_in_a_double_click_selects_only_the_word(cx: &mut TestAppContext) {
    let mut cx = open(&format!("ˇ{MARKED}"), cx).await;
    let at = in_sign(5., &mut cx);
    click_again(at, 1, &mut cx);
    cx.cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    draw(&mut cx);
    // The stars are under the mouse by now.
    let beside = at + gpui::point(gpui::px(1.), gpui::px(1.));
    cx.cx
        .simulate_mouse_move(beside, MouseButton::Left, Modifiers::none());
    draw(&mut cx);
    cx.assert_editor_state("top\n\nsome **«workˇ»** here and *there*\n");
    // A mouse that is really dragged goes on from the word.
    let far = at + gpui::point(gpui::px(150.), gpui::px(0.));
    cx.cx
        .simulate_mouse_move(far, MouseButton::Left, Modifiers::none());
    draw(&mut cx);
    let selected = cx.update_editor(|editor, _, cx| {
        let map = editor.display_snapshot(cx);
        let range = editor.selections.newest::<Point>(&map).range();
        editor
            .buffer()
            .read(cx)
            .snapshot(cx)
            .text_for_range(range)
            .collect::<String>()
    });
    assert!(selected.starts_with("work** here"), "{selected}");
}

/// The first press keeps the selection, in case it is dragged, and only letting go ends it.
#[gpui::test]
async fn test_a_double_click_on_selected_text_selects_the_word(cx: &mut TestAppContext) {
    let mut cx = open("top\n\n«some **work** here and *there*ˇ»\n", cx).await;
    // The last letter, with the marks of both words shown.
    let start = cx.pixel_position("top\n\nˇsome **work** here and *there*\n");
    let next = cx.pixel_position("top\n\nsˇome **work** here and *there*\n");
    cx.set_state("top\n\n«some **work** here and *there*ˇ»\n");
    draw(&mut cx);
    let shown = cx.display_text();
    let line = shown.lines().nth(2).expect("the line is drawn");
    let letter = line.rfind("re").expect("the word is drawn") + 1;
    let at = gpui::point(
        start.x + (next.x - start.x) * (letter as f32 + 0.3),
        start.y,
    );
    click_again(at, 1, &mut cx);
    click_again(at, 2, &mut cx);
    cx.assert_editor_state("top\n\nsome **work** here and *«thereˇ»*\n");
}

#[gpui::test]
async fn test_a_click_and_an_edit_after_an_escaped_bar(cx: &mut TestAppContext) {
    let table = "| a | b |\n| - | - |\n| one | ==$P(A\\|B)+x$== |\n";
    let mut cx = open(&format!("ˇtop\n\n{table}"), cx).await;
    click("P(A|B)+x", MathStyle::Inline, 6, Right, &mut cx);
    cx.cx.simulate_input("2");
    cx.executor().run_until_parked();
    assert_eq!(
        cx.buffer_text(),
        format!("top\n\n{}", table.replace("+x", "+2x"))
    );
}

const ABOVE_TABLE: &str = "Readings\n\nForce $F = 6$ here.\n\n| $t$ | $x$ |\n| --: | --: |\n| 1 | $2$ |\n| 3 | 4 |\n\n## End\n";

fn open_six(vault: &mut Vault) {
    let at = point_on("F = 6", MathStyle::Inline, 4, Left, vault.cx);
    vault.cx.simulate_click(at, Modifiers::none());
    column::draw(vault);
    assert!(vault.cx.debug_bounds("mdlp-formula-F = 6").is_none());
}

fn click_control(vault: &mut Vault, selector: &'static str) {
    let at = column::bounds(vault, selector).center();
    vault.cx.simulate_mouse_move(at, None, Modifiers::none());
    column::draw(vault);
    use gpui::InputEvent as _;
    vault.cx.update(|window, cx| {
        window.dispatch_event(
            gpui::MouseDownEvent {
                position: at,
                button: MouseButton::Left,
                click_count: 1,
                modifiers: Modifiers::none(),
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
    });
    vault.cx.update(|window, cx| window.draw(cx).clear(cx));
    vault
        .cx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    column::draw(vault);
}

#[gpui::test]
async fn adding_to_a_table_after_opening_an_inline_formula_keeps_the_keys(cx: &mut TestAppContext) {
    for add in ["mdlp-add-row", "mdlp-add-column"] {
        let mut vault = column::open(cx, ABOVE_TABLE).await;
        open_six(&mut vault);
        click_control(&mut vault, "mdlp-cell-0-1");
        // Force a background parse, as on a long note. Draw before it finishes.
        vault.editor.update(vault.cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("note");
            buffer.update(cx, |buffer, _| buffer.set_sync_parse_timeout(None));
        });
        click_control(&mut vault, add);
        vault.cx.simulate_input("QQ");
        column::draw(&mut vault);
        let note = super::beside::note_text(&mut vault);
        assert!(note.contains("Force $F = 6$"), "{add}: {note}");
        let expected = if add == "mdlp-add-row" {
            "| QQ |   |"
        } else {
            "| $t$ | $x$ | QQ |"
        };
        assert!(note.contains(expected), "{add}: {note}");
    }
}

#[gpui::test]
async fn deleting_a_table_row_does_not_send_keys_to_the_formula(cx: &mut TestAppContext) {
    for action in ["mdlp-unit-delete", "key", "backspace", "cut"] {
        let mut vault = column::open(cx, ABOVE_TABLE).await;
        open_six(&mut vault);
        click_control(&mut vault, "mdlp-row-handle-0");
        match action {
            "key" => vault.cx.dispatch_action(editor::actions::Delete),
            "backspace" => vault.cx.dispatch_action(editor::actions::Backspace),
            "cut" => vault.cx.dispatch_action(editor::actions::Cut),
            _ => click_control(&mut vault, action),
        }
        column::draw(&mut vault);
        vault.cx.simulate_input("QQ");
        column::draw(&mut vault);
        let note = super::beside::note_text(&mut vault);
        assert_eq!(
            note,
            ABOVE_TABLE
                .replace("| 1 | $2$ |\n", "")
                .replace("## End", "QQ\n\n## End"),
            "{action}"
        );
    }
}

#[gpui::test]
async fn a_tick_leaves_no_keys_in_the_formula(cx: &mut TestAppContext) {
    let mut vault = column::open(cx, "Top\n\nForce $F = 6$ here.\n\n- [ ] check\n\nEnd\n").await;
    open_six(&mut vault);
    let (top, bottom) = column::line_of(&mut vault, "- [ ]");
    let at = gpui::point(gpui::px(110.), gpui::px((top + bottom) / 2.));
    vault.cx.simulate_click(at, Modifiers::none());
    column::draw(&mut vault);
    vault.cx.simulate_input("QQ");
    column::draw(&mut vault);
    let note = super::beside::note_text(&mut vault);
    assert!(note.contains("[x]"), "{note}");
    assert!(note.contains("Force $F = 6$"), "{note}");
    vault
        .cx
        .dispatch_action(editor::actions::MoveToEndOfLine::default());
    column::draw(&mut vault);
    vault.cx.simulate_input("Z");
    let note = super::beside::note_text(&mut vault);
    assert!(note.contains("Force $F = 6$ here.Z"), "{note}");
}

#[gpui::test]
async fn a_property_field_keeps_keys_out_of_a_formula(cx: &mut TestAppContext) {
    let mut vault = column::open(
        cx,
        "---\nstatus: dry\nflag: false\n---\n\nForce $F = 6$ here.\n\nEnd\n",
    )
    .await;
    open_six(&mut vault);
    click_control(&mut vault, "mdlp-property-field-0");
    vault.cx.simulate_input("QQ");
    let note = super::beside::note_text(&mut vault);
    assert!(
        note.contains("dryQQ") && note.contains("Force $F = 6$"),
        "{note}"
    );
}

#[gpui::test]
async fn a_property_tick_keeps_keys_out_of_a_formula(cx: &mut TestAppContext) {
    let mut vault = column::open(
        cx,
        "---\nstatus: dry\nflag: false\n---\n\nForce $F = 6$ here.\n\nEnd\n",
    )
    .await;
    open_six(&mut vault);
    let field = column::bounds(&mut vault, "mdlp-property-field-1");
    let x = vault
        .cx
        .update(|window, _| window.rem_size() / 2. + gpui::px(10.));
    let tick = gpui::point(field.left() + x, field.center().y);
    let (left, none) = (MouseButton::Left, Modifiers::none());
    vault.cx.simulate_mouse_down(tick, left, none);
    let to = tick + gpui::point(gpui::px(3.), gpui::px(3.));
    vault.cx.simulate_mouse_up(to, left, none);
    column::draw(&mut vault);
    let note = super::beside::note_text(&mut vault);
    assert!(note.contains("flag: false"), "a drag ticks nothing: {note}");
    vault.cx.simulate_click(tick, none);
    column::draw(&mut vault);
    vault.cx.simulate_input("QQ");
    let note = super::beside::note_text(&mut vault);
    assert!(note.contains("flag: true"), "{note}");
    assert!(note.contains("Force $F = 6$"), "{note}");
}

#[gpui::test]
async fn a_callout_fold_leaves_no_keys_in_the_formula(cx: &mut TestAppContext) {
    let mut vault = column::open(
        cx,
        "Top\n\nForce $F = 6$ here.\n\n> [!note]+ Example\n> Try this\n\nEnd\n",
    )
    .await;
    open_six(&mut vault);
    click_control(&mut vault, "mdlp-callout-title-Example");
    vault.cx.simulate_input("QQ");
    column::draw(&mut vault);
    let note = super::beside::note_text(&mut vault);
    assert!(note.contains("Force $F = 6$"), "{note}");
}

#[gpui::test]
async fn a_diagram_control_keeps_keys_out_of_a_formula(cx: &mut TestAppContext) {
    let mut vault = column::open(cx, "Top\n\nForce $F = 6$ here.\n\n![[x.html]]\n\nEnd\n").await;
    open_six(&mut vault);
    let track = super::slider_page::track(&mut vault, 0);
    super::slider_page::click(&mut vault, track.center());
    vault.cx.simulate_input("QQ");
    assert!(super::beside::note_text(&mut vault).contains("Force $F = 6$"));
}

#[gpui::test]
async fn enter_and_escape_from_a_cell_put_the_cursor_below_the_table(cx: &mut TestAppContext) {
    for cancel in [false, true] {
        let mut vault = column::open(cx, ABOVE_TABLE).await;
        open_six(&mut vault);
        click_control(&mut vault, "mdlp-cell-1-1");
        vault.cx.simulate_input("A");
        if cancel {
            vault.cx.dispatch_action(editor::actions::Cancel);
        } else {
            vault.cx.dispatch_action(editor::actions::Newline);
        }
        column::draw(&mut vault);
        vault.cx.simulate_input("QQ");
        let note = super::beside::note_text(&mut vault);
        assert!(note.contains("|\n\nQQ\n\n## End"), "{note}");
        assert_eq!(note.contains('A'), !cancel);
    }
}

#[gpui::test]
async fn tab_in_the_last_table_cell_adds_one_row(cx: &mut TestAppContext) {
    let mut vault = column::open(cx, ABOVE_TABLE).await;
    open_six(&mut vault);
    click_control(&mut vault, "mdlp-cell-1-1");
    vault.cx.simulate_input("A");
    vault.cx.dispatch_action(editor::actions::Tab);
    column::draw(&mut vault);
    vault.cx.simulate_input("9");
    vault.cx.dispatch_action(editor::actions::Tab);
    column::draw(&mut vault);
    vault.cx.simulate_input("10");
    vault.cx.dispatch_action(editor::actions::Newline);
    column::draw(&mut vault);
    vault.cx.simulate_input("11");
    let note = super::beside::note_text(&mut vault);
    assert!(note.contains("| 9 | 10 |\n\n11\n\n## End"), "{note}");
    assert!(note.contains("Force $F = 6$"), "{note}");
}

#[gpui::test]
async fn one_undo_removes_the_empty_row_added_by_tab_in_a_cell(cx: &mut TestAppContext) {
    let mut vault = column::open(cx, ABOVE_TABLE).await;
    click_control(&mut vault, "mdlp-cell-1-1");
    vault.cx.simulate_input("A");
    vault.cx.dispatch_action(editor::actions::Tab);
    column::draw(&mut vault);
    column::bounds(&mut vault, "mdlp-cell-2-0");
    vault.cx.dispatch_action(editor::actions::Undo);
    column::draw(&mut vault);
    let note = super::beside::note_text(&mut vault);
    assert_eq!(note, ABOVE_TABLE.replace(" 4 |", " 4A |"));
}

#[gpui::test]
async fn backtab_in_the_first_cell_keeps_the_keys_there(cx: &mut TestAppContext) {
    let mut vault = column::open(cx, ABOVE_TABLE).await;
    open_six(&mut vault);
    click_control(&mut vault, "mdlp-cell-h-0");
    vault.cx.dispatch_action(editor::actions::Backtab);
    column::draw(&mut vault);
    vault.cx.simulate_input("QQ");
    let note = super::beside::note_text(&mut vault);
    assert!(
        note.contains("Force $F = 6$") && note.lines().nth(4).expect("header").contains("QQ"),
        "{note}"
    );
}

#[gpui::test]
async fn closing_a_property_field_keeps_keys_out_of_a_formula(cx: &mut TestAppContext) {
    for leave in ["enter", "tab", "escape"] {
        let mut vault =
            column::open(cx, "---\nstatus: dry\n---\n\nForce $F = 6$ here.\n\nEnd\n").await;
        open_six(&mut vault);
        click_control(&mut vault, "mdlp-property-field-0");
        match leave {
            "enter" => vault.cx.dispatch_action(editor::actions::Newline),
            "tab" => vault.cx.dispatch_action(editor::actions::Tab),
            _ => vault.cx.dispatch_action(editor::actions::Cancel),
        }
        column::draw(&mut vault);
        vault.cx.simulate_input("QQ");
        let note = super::beside::note_text(&mut vault);
        assert!(note.contains("Force $F = 6$"), "{leave}: {note}");
    }
}

#[gpui::test]
async fn a_cell_menu_does_not_send_keys_to_an_open_formula(cx: &mut TestAppContext) {
    let mut vault = column::open(cx, ABOVE_TABLE).await;
    open_six(&mut vault);
    let at = column::bounds(&mut vault, "mdlp-formula-2").center();
    vault
        .cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vault
        .cx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    column::draw(&mut vault);
    let copy = column::bounds(&mut vault, "MENU_ITEM-Copy LaTeX").center();
    vault.cx.simulate_click(copy, Modifiers::none());
    column::draw(&mut vault);
    vault.cx.simulate_input("QQ");
    assert_eq!(
        super::beside::note_text(&mut vault),
        ABOVE_TABLE.replace("## End", "QQ\n\n## End")
    );
}

#[gpui::test]
async fn enter_after_a_new_table_row_at_the_end_keeps_the_next_text_outside(
    cx: &mut TestAppContext,
) {
    let mut vault = column::open(cx, ABOVE_TABLE.trim_end_matches("\n\n## End\n")).await;
    open_six(&mut vault);
    click_control(&mut vault, "mdlp-cell-1-1");
    vault.cx.dispatch_action(editor::actions::Tab);
    column::draw(&mut vault);
    vault.cx.simulate_input("99");
    vault.cx.dispatch_action(editor::actions::Newline);
    column::draw(&mut vault);
    vault.cx.simulate_input("QQ");
    let note = super::beside::note_text(&mut vault);
    assert!(note.ends_with("| 99 |   |\n\nQQ"), "{note}");
}

#[gpui::test]
async fn undo_in_a_new_cell_takes_its_own_text_back_first(cx: &mut TestAppContext) {
    let mut vault = column::open(cx, ABOVE_TABLE).await;
    click_control(&mut vault, "mdlp-cell-1-1");
    vault.cx.dispatch_action(editor::actions::Tab);
    column::draw(&mut vault);
    vault.cx.simulate_input("9");
    vault.cx.dispatch_action(editor::actions::Undo);
    column::draw(&mut vault);
    assert_eq!(
        vault
            .editor
            .read_with(vault.cx, |editor, cx| {
                active_cell_editor(editor).map(|field| field.read(cx).text(cx))
            })
            .as_deref(),
        Some("")
    );
    column::bounds(&mut vault, "mdlp-cell-2-0");
    vault.cx.dispatch_action(editor::actions::Undo);
    column::draw(&mut vault);
    vault.cx.simulate_input("Z");
    let note = super::beside::note_text(&mut vault);
    assert_eq!(note, ABOVE_TABLE.replace(" 4 |", " 4Z |"));
}

#[gpui::test]
async fn deleting_a_column_leaves_the_cursor_below_the_table(cx: &mut TestAppContext) {
    let mut vault = column::open(cx, ABOVE_TABLE).await;
    open_six(&mut vault);
    click_control(&mut vault, "mdlp-column-handle-1");
    click_control(&mut vault, "mdlp-unit-delete");
    vault.cx.dispatch_action(editor::actions::Newline);
    vault.cx.dispatch_action(editor::actions::Backspace);
    vault.cx.simulate_input("QQ");
    column::draw(&mut vault);
    let note = super::beside::note_text(&mut vault);
    assert!(
        !note.contains("$x$") && note.contains("Force $F = 6$"),
        "{note}"
    );
    vault.cx.dispatch_action(editor::actions::MoveRight);
    column::draw(&mut vault);
    vault.cx.simulate_input("Z");
    let note = super::beside::note_text(&mut vault);
    assert!(
        note.contains("Force $F = 6$") && note.contains("QQ\nZ\n## End"),
        "{note}"
    );
}

#[gpui::test]
async fn tab_in_a_short_last_row_adds_a_row_and_keeps_other_edits_on_undo(cx: &mut TestAppContext) {
    let source = ABOVE_TABLE.replace("| 3 | 4 |", "| 3 |");
    let mut vault = column::open(cx, &source).await;
    click_control(&mut vault, "mdlp-cell-1-0");
    vault.cx.dispatch_action(editor::actions::Tab);
    column::draw(&mut vault);
    column::bounds(&mut vault, "mdlp-cell-2-0");
    vault.editor.update(vault.cx, |editor, cx| {
        editor.buffer().update(cx, |buffer, cx| {
            buffer.edit(
                [(MultiBufferOffset(0)..MultiBufferOffset(0), "Other ")],
                None,
                cx,
            )
        });
    });
    column::draw(&mut vault);
    vault.cx.dispatch_action(editor::actions::Undo);
    column::draw(&mut vault);
    let note = super::beside::note_text(&mut vault);
    assert!(
        note.starts_with("Other Readings") && note.contains("|   |   |"),
        "{note}"
    );
}

#[gpui::test]
async fn returning_to_the_same_line_below_a_table_takes_the_keys_back(cx: &mut TestAppContext) {
    for add in ["mdlp-add-row", "mdlp-add-column"] {
        let mut vault = column::open(cx, ABOVE_TABLE).await;
        click_control(&mut vault, "mdlp-cell-0-0");
        vault.cx.dispatch_action(editor::actions::Newline);
        column::draw(&mut vault);
        click_control(&mut vault, "mdlp-cell-0-0");
        click_control(&mut vault, add);
        vault.cx.dispatch_action(editor::actions::Newline);
        column::draw(&mut vault);
        vault.cx.simulate_input("QQ");
        let note = super::beside::note_text(&mut vault);
        assert!(note.contains("|\n\nQQ\n\n## End"), "{add}: {note}");
    }
}

#[gpui::test]
async fn returning_to_the_same_cursor_after_a_table_command(cx: &mut TestAppContext) {
    let mut errors = Vec::new();
    for action in ["left", "home", "end", "undo", "click"] {
        let mut vault = column::open(cx, ABOVE_TABLE).await;
        let at = super::note_menu::place_of("Readings", &vault.editor, vault.cx);
        vault.cx.simulate_click(at, Modifiers::none());
        column::draw(&mut vault);
        if action == "end" {
            vault
                .cx
                .dispatch_action(editor::actions::MoveToEndOfLine::default());
            column::draw(&mut vault);
        }
        if action == "click" {
            let cell = column::bounds(&mut vault, "mdlp-cell-0-0").center();
            vault
                .cx
                .simulate_mouse_down(cell, MouseButton::Right, Modifiers::none());
            vault
                .cx
                .simulate_mouse_up(cell, MouseButton::Right, Modifiers::none());
            column::draw(&mut vault);
            for _ in 0..2 {
                vault.cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                });
            }
            vault.cx.dispatch_action(menu::Cancel);
            column::draw(&mut vault);
            vault.cx.simulate_click(at, Modifiers::none());
        } else {
            click_control(&mut vault, "mdlp-row-handle-0");
            click_control(&mut vault, "mdlp-unit-delete");
            match action {
                "left" => vault.cx.dispatch_action(editor::actions::MoveLeft),
                "home" => vault
                    .cx
                    .dispatch_action(editor::actions::MoveToBeginningOfLine::default()),
                "end" => vault
                    .cx
                    .dispatch_action(editor::actions::MoveToEndOfLine::default()),
                _ => vault.cx.dispatch_action(editor::actions::Undo),
            }
        }
        column::draw(&mut vault);
        vault.cx.simulate_input("QQ");
        let note = super::beside::note_text(&mut vault);
        let deleted = ABOVE_TABLE.replace("| 1 | $2$ |\n", "");
        let expected = match action {
            "click" => format!("QQ{ABOVE_TABLE}"),
            "left" => deleted.replace("| 3 | 4 |", "| 3 | 4QQ |"),
            "undo" => ABOVE_TABLE.replace("## End", "QQ\n\n## End"),
            _ => deleted.replace("## End", "QQ\n\n## End"),
        };
        if note != expected {
            errors.push((action, note));
        }
    }
    assert!(errors.is_empty(), "{errors:?}");
}

#[gpui::test]
async fn click_the_third_line_of_a_nested_quote(cx: &mut TestAppContext) {
    double_click_on_strong(
        "before\n\n> [!note] Outer\n> > [!tip] Inner\n> > top  \n> > middle line with $x$\n> > a **strong** last line\n\nafter\n",
        "> > a **strong** last line\n",
        cx,
    ).await;
}
