//! A formula that is edited where it is drawn, one row at a time.

use super::*;
use crate::open_row::{OpenNow, open_now};
use editor::actions::{
    Backspace, Backtab, Cancel, Copy, Delete, MoveLeft, MoveRight, MoveToBeginningOfLine,
    MoveToEndOfLine, Newline, Paste, Redo, SelectLeft, SelectToBeginningOfLine, Tab, Undo,
};
use gpui::{Action, Bounds, EntityInputHandler as _, MouseButton};
use rand::{Rng as _, rngs::StdRng};
use std::time::Duration;
use zed_actions::editor::{MoveDown, MoveUp};

const DERIVATION: &str = r"
\begin{aligned}
W &= \int_0^H k y^2\,dy \\
  &= \frac{k H^3}{3} - 2 c H \\
  &= 4 k + 7 c - 5
\end{aligned}
";

/// Every kind that opens, with signs of every kind.
const FORMULAS: &[&str] = &[
    DERIVATION,
    r"v = \frac{d}{t} + v_0",
    r"Q = m c (T_2 - T_1)",
    r"\eta = 1 - \frac{T_c}{T_h}",
    r"\sum_{n=1}^{N} n^2 = \frac{N(N+1)}{2}",
    "\n\\begin{gathered}\na^2 + b^2 = c^2 \\\\\nc = \\sqrt{a^2 + b^2}\n\\end{gathered}\n",
    "\n\\begin{align*}\nx + y &= 9 \\\\\nx - y &= 1\n\\end{align*}\n",
    r"\left( u + \frac{w}{2} \right) h' = \dot{q}",
    r"\omega = \sqrt{\frac{g}{l}} \cos\theta",
    "\n\\begin{aligned}\nF &= G \\frac{m M}{r^2} \\\\\n&\\approx 9 m\n\\end{aligned}\n",
];

fn note(formula: &str) -> String {
    format!("top ˇ\n\n$${formula}$$\n\nbelow\n")
}

pub(super) fn turn(is_on: bool, cx: &mut EditorTestContext) {
    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .markdown_live_preview
                    .get_or_insert_default()
                    .open_row = Some(is_on);
            });
        });
    });
    draw(cx);
}

async fn open(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let cx = markdown_test_context(cx).await;
    show(note, cx)
}

/// As [`open`], with `markdown_writing` set up after the live preview, as the app does it. Both
/// have an Enter of their own, and the one set up first comes first.
async fn open_as_the_app_does(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    super::init_test(cx);
    cx.update(markdown_writing::init);
    let cx = super::markdown_editor(cx).await;
    show(note, cx)
}

fn show(note: &str, mut cx: EditorTestContext) -> EditorTestContext {
    cx.set_state(note);
    settle(&mut cx);
    cx
}

fn draw(cx: &mut EditorTestContext) {
    for _ in 0..2 {
        cx.executor().run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.executor().run_until_parked();
}

/// Until nothing moves any more and what is closed is forgotten.
fn settle(cx: &mut EditorTestContext) {
    draw(cx);
    cx.executor().advance_clock(Duration::from_millis(700));
    draw(cx);
    cx.executor().advance_clock(Duration::from_millis(700));
    draw(cx);
}

fn now(cx: &mut EditorTestContext) -> Option<OpenNow> {
    cx.update_editor(|editor, _, _| open_now(editor))
}

fn act(action: impl Action, cx: &mut EditorTestContext) {
    cx.dispatch_action(action);
    draw(cx);
}

fn write(text: &str, cx: &mut EditorTestContext) {
    for character in text.chars() {
        cx.simulate_input(&character.to_string());
    }
    draw(cx);
}

fn text(cx: &mut EditorTestContext) -> String {
    cx.update_editor(|editor, _, cx| editor.text(cx))
}

fn head(cx: &mut EditorTestContext) -> usize {
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        editor
            .selections
            .newest_anchor()
            .head()
            .to_offset(&snapshot)
            .0
    })
}

fn go_to(offset: usize, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(offset)..MultiBufferOffset(offset)]);
        });
    });
    draw(cx);
}

/// Puts the cursor behind the `index`th `sign` of the note.
fn go_behind(sign: &str, index: usize, cx: &mut EditorTestContext) {
    let text = text(cx);
    let (place, _) = text.match_indices(sign).nth(index).expect("it is there");
    go_to(place + sign.len(), cx);
}

fn click(at: gpui::Point<Pixels>, cx: &mut EditorTestContext) {
    cx.cx
        .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.cx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
}

fn formula_bounds(source: &str, cx: &mut EditorTestContext) -> Bounds<Pixels> {
    cx.cx
        .debug_bounds(Box::leak(format!("mdlp-formula-{source}").into_boxed_str()))
        .expect("the formula is drawn as a whole")
}

/// How many rows of the page are above the last line of text.
fn rows_above_the_text_below(cx: &mut EditorTestContext) -> u32 {
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        let below = snapshot.buffer_snapshot().max_point().row - 1;
        editor::display_map::ToDisplayPoint::to_display_point(&Point::new(below, 0), &snapshot)
            .row()
            .0
    })
}

/// Points of the picture and the places in the source they lead to, as the drawing of the whole
/// has them: one for each place in each row.
fn signs(source: &str, cx: &mut EditorTestContext) -> Vec<(f32, f32, usize)> {
    let key = MathKey {
        source: source.to_string().into(),
        style: MathStyle::Display,
    };
    let (width, height) = cx.update(|_, cx| match cx.global::<MathCache>().entries.get(&key) {
        Some(MathEntry::Ready {
            width_em,
            height_em,
            ..
        }) => (*width_em, *height_em),
        _ => panic!("the formula is typeset"),
    });
    let mut found = BTreeMap::<usize, Vec<(f32, f32)>>::new();
    for row in 0..20 {
        for column in 0..80 {
            let (x, y) = ((column as f32 + 0.5) / 80., (row as f32 + 0.5) / 20.);
            let place =
                math_render::source_position(source, MathStyle::Display, x * width, y * height);
            if let Some(place) = place {
                found.entry(place).or_default().push((x, y));
            }
        }
    }
    found
        .into_iter()
        .map(|(place, points)| {
            let (x, y) = points[points.len() / 2];
            (x, y, place)
        })
        .collect()
}

#[gpui::test]
async fn test_a_click_the_cursor_and_the_source_agree(cx: &mut TestAppContext) {
    click_every_sign(&FORMULAS[..1], cx).await;
}

#[gpui::test]
async fn test_a_click_on_signs_of_other_kinds(cx: &mut TestAppContext) {
    click_every_sign(&FORMULAS[1..5], cx).await;
}

#[gpui::test]
async fn test_a_click_on_signs_in_a_single_row(cx: &mut TestAppContext) {
    click_every_sign(&FORMULAS[7..9], cx).await;
}

#[gpui::test]
async fn test_a_click_on_signs_of_other_environments(cx: &mut TestAppContext) {
    click_every_sign(&FORMULAS[5..7], cx).await;
}

#[gpui::test]
async fn test_a_click_on_signs_of_a_short_derivation(cx: &mut TestAppContext) {
    click_every_sign(&FORMULAS[9..], cx).await;
}

async fn click_every_sign(formulas: &[&str], cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    for formula in formulas {
        cx.set_state(&note(formula));
        settle(&mut cx);
        let start = text(&mut cx).find("$$").expect("it is there") + 2;
        let mut count = 0;
        for (x, y, place) in signs(formula, &mut cx) {
            let bounds = formula_bounds(formula, &mut cx);
            let at = gpui::point(
                bounds.left() + bounds.size.width * x,
                bounds.top() + bounds.size.height * y,
            );
            click(at, &mut cx);
            assert!(now(&mut cx).is_some(), "{place} of {formula} opens a row");
            let cursor = head(&mut cx) - start;
            let between = formula[cursor.min(place)..cursor.max(place)].trim();
            // Only of a sign between two others both halves lead behind it.
            assert!(
                matches!(
                    between,
                    "" | "=" | "+" | "-" | "&" | "&=" | r"&\approx" | r"\approx"
                ),
                "{between:?} is between the cursor and {place} of {formula}"
            );
            settle(&mut cx);
            let caret = cx
                .cx
                .debug_bounds("open-row-caret")
                .expect("the cursor is in the drawing");
            let source_caret = cx
                .cx
                .debug_bounds("open-row-source-caret")
                .expect("the cursor is in the source");
            assert!(
                (caret.left() - source_caret.left()).abs() <= px(1.),
                "one cursor goes through both at {place} of {formula}"
            );
            // The empty edge of a picture is far from the nearest sign.
            if (0.06..0.94).contains(&x) {
                assert!(
                    (caret.center().x - at.x).abs() < px(24.),
                    "the cursor is where {place} of {formula} was pressed: {caret:?} {at:?}"
                );
            }
            count += 1;
            go_to(0, &mut cx);
            settle(&mut cx);
        }
        assert!(count > 4, "{formula} has signs");
    }
}

#[gpui::test]
async fn test_only_the_row_grows(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    let closed = rows_above_the_text_below(&mut cx);

    go_behind("4 k", 0, &mut cx);
    settle(&mut cx);
    let open = rows_above_the_text_below(&mut cx);
    assert!((closed..=closed + 1).contains(&open), "{closed} {open}");

    let axis = now(&mut cx).expect("it is open").axes[0];
    for _ in 0..2 {
        act(MoveUp, &mut cx);
        settle(&mut cx);
        assert_eq!(rows_above_the_text_below(&mut cx), open);
    }
    assert_eq!(now(&mut cx).expect("it is open").row, 0);
    write("+ a b", &mut cx);
    assert_eq!(rows_above_the_text_below(&mut cx), open);
    for other in now(&mut cx).expect("it is open").axes {
        assert!((other - axis).abs() < 0.001, "{other} {axis}");
    }

    act(Cancel, &mut cx);
    settle(&mut cx);
    assert!(now(&mut cx).is_none());
    assert_eq!(rows_above_the_text_below(&mut cx), closed);
}

#[gpui::test]
async fn test_frames_are_asked_for_only_while_something_moves(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    let frames = |cx: &mut EditorTestContext| {
        draw(cx);
        let count = cx.update(|window, cx| window.simulate_next_frame(cx));
        draw(cx);
        count
    };
    let is_still = |cx: &mut EditorTestContext| {
        for _ in 0..4 {
            frames(cx);
            cx.executor().advance_clock(Duration::from_millis(700));
        }
        frames(cx) == 0
    };
    let source = |cx: &mut EditorTestContext| cx.cx.debug_bounds("open-row-source");
    assert!(is_still(&mut cx), "a closed formula");

    go_behind("7 c", 0, &mut cx);
    let opening = source(&mut cx).expect("the row is open");
    assert!(frames(&mut cx) > 0, "it opens");
    assert!(is_still(&mut cx), "an open row");
    let is_open = source(&mut cx).expect("the row is open");
    assert!(opening.top() < is_open.top(), "{opening:?} {is_open:?}");

    act(Cancel, &mut cx);
    assert!(frames(&mut cx) > 0, "it closes");
    assert!(is_still(&mut cx), "a formula that was open");
    assert!(source(&mut cx).is_none());

    // With less motion everything is where it belongs at once.
    cx.update(|_, cx| cx.set_reduce_motion(true));
    is_still(&mut cx);
    go_behind("7 c", 0, &mut cx);
    assert_eq!(source(&mut cx), Some(is_open));
    act(Cancel, &mut cx);
    assert!(source(&mut cx).is_none());
}

#[gpui::test]
async fn test_the_drawing_follows_every_key(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    go_behind("7 c", 0, &mut cx);
    let formulas =
        |cx: &mut EditorTestContext| cx.update(|_, cx| cx.global::<MathCache>().entries.len());
    let typeset = formulas(&mut cx);
    write(" z", &mut cx);
    let open = now(&mut cx).expect("it is open");
    assert_eq!(open.text, "&= 4 k + 7 c z - 5");
    assert!(open.is_drawn);

    // What does not read has no drawing. The last one stays, and the cursor in the source.
    write("^2^3", &mut cx);
    let open = now(&mut cx).expect("it stays open");
    assert!(!open.is_drawn);
    assert!(cx.cx.debug_bounds("open-row-caret").is_none());
    assert!(cx.cx.debug_bounds("open-row-source-caret").is_some());
    for _ in 0..4 {
        act(Backspace, &mut cx);
    }

    // Half a command is left out as long as it is written.
    write(r"\fra", &mut cx);
    assert!(now(&mut cx).expect("it stays open").is_drawn);
    assert!(cx.cx.debug_bounds("open-row-caret").is_some());

    write("c{", &mut cx);
    let open = now(&mut cx).expect("it stays open");
    assert_eq!(open.text, r"&= 4 k + 7 c z\frac{}{} - 5");
    write("1", &mut cx);
    act(MoveRight, &mut cx);
    write("8", &mut cx);
    let open = now(&mut cx).expect("it stays open");
    assert_eq!(open.text, r"&= 4 k + 7 c z\frac{1}{8} - 5");
    assert!(open.is_drawn);
    assert!(cx.cx.debug_bounds("open-row-caret").is_some());

    // Neither whole formulas nor pictures of old states pile up.
    assert_eq!(formulas(&mut cx), typeset);
    for _ in 0..40 {
        write("n", &mut cx);
    }
    assert_eq!(formulas(&mut cx), typeset);
    assert!(now(&mut cx).expect("it is open").pictures <= 2);
}

#[gpui::test]
async fn test_pictures_of_old_states_are_thrown_away(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    let held = |cx: &mut EditorTestContext| cx.update(|window, _| window.svgs_held());
    // So narrow that the formula gets smaller as the row grows, and larger again.
    cx.simulate_window_resize(cx.window, gpui::size(px(200.), px(500.)));
    settle(&mut cx);
    go_behind("7 c", 0, &mut cx);
    write("n", &mut cx);
    let before = held(&mut cx);
    assert!(before > 0, "pictures are held at all");
    let mut letters = ('a'..='z').cycle();
    for index in 0..80 {
        if index % 40 < 20 {
            write(&letters.by_ref().take(1).collect::<String>(), &mut cx);
        } else {
            act(Backspace, &mut cx);
        }
    }
    settle(&mut cx);
    let after = held(&mut cx);
    assert!(after <= before + 2, "{before} before and {after} after");

    act(Cancel, &mut cx);
    for _ in 0..3 {
        settle(&mut cx);
    }
    let closed = held(&mut cx);
    assert!(
        closed <= before + 2,
        "{before} before and {closed} when closed"
    );
}

#[gpui::test]
async fn test_the_mouse_selects_in_the_open_row(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    let selected = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let range = editor.selections.newest_anchor().range();
            snapshot.text_for_range(range).collect::<String>()
        })
    };
    let caret_behind = |sign: &str, cx: &mut EditorTestContext| {
        go_behind(sign, 0, cx);
        settle(cx);
        cx.cx
            .debug_bounds("open-row-caret")
            .expect("it is drawn")
            .center()
    };
    let end = caret_behind("7 c", &mut cx);
    let start = caret_behind("4 k", &mut cx);

    // Drawn over with the button down.
    cx.cx
        .simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.cx
        .simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.cx
        .simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    draw(&mut cx);
    assert_eq!(selected(&mut cx), " + 7 c");
    assert!(cx.cx.debug_bounds("open-row-selection").is_some());
    assert!(now(&mut cx).is_some());

    // The button is up, so moving on selects nothing more.
    cx.cx.simulate_mouse_move(start, None, Modifiers::none());
    draw(&mut cx);
    assert_eq!(selected(&mut cx), " + 7 c");

    // From where the cursor is to where one presses with Shift.
    click(start, &mut cx);
    assert_eq!(selected(&mut cx), "");
    cx.cx
        .simulate_mouse_down(end, MouseButton::Left, Modifiers::shift());
    cx.cx
        .simulate_mouse_up(end, MouseButton::Left, Modifiers::shift());
    draw(&mut cx);
    assert_eq!(selected(&mut cx), " + 7 c");
}

#[gpui::test]
async fn test_keys_go_through_the_rows(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    // From the text above and back to it.
    let line_above = text(&mut cx).find("$$").expect("it is there") - 1;
    go_to(line_above, &mut cx);
    act(MoveDown, &mut cx);
    assert_eq!(now(&mut cx).map(|open| open.row), Some(0));
    act(MoveDown, &mut cx);
    assert_eq!(now(&mut cx).map(|open| open.row), Some(1));
    act(MoveDown, &mut cx);
    act(MoveDown, &mut cx);
    assert!(now(&mut cx).is_none());
    let below = text(&mut cx).rfind("$$").expect("it is there") + 3;
    assert!(head(&mut cx) >= below);
    act(MoveUp, &mut cx);
    assert_eq!(now(&mut cx).map(|open| open.row), Some(2));
    for _ in 0..3 {
        act(MoveUp, &mut cx);
    }
    assert!(now(&mut cx).is_none());
    assert_eq!(head(&mut cx), line_above);

    // The same term, one row up.
    go_behind("7 c -", 0, &mut cx);
    act(MoveLeft, &mut cx);
    let open = now(&mut cx).expect("it is open");
    assert_eq!(&open.text[..open.head], "&= 4 k + 7 c");
    act(MoveToBeginningOfLine::default(), &mut cx);
    assert_eq!(now(&mut cx).map(|open| open.head), Some(0));
    act(MoveLeft, &mut cx);
    let open = now(&mut cx).expect("it is open");
    assert_eq!((open.row, open.head), (1, open.text.len()));
}

#[gpui::test]
async fn test_signs_are_put_right(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    go_behind("7 c -", 0, &mut cx);
    write("+", &mut cx);
    assert_eq!(now(&mut cx).expect("open").text, "&= 4 k + 7 c + 5");
    act(Undo, &mut cx);
    assert_eq!(now(&mut cx).expect("open").text, "&= 4 k + 7 c - 5");

    go_behind("&= 4", 0, &mut cx);
    act(MoveLeft, &mut cx);
    write("=", &mut cx);
    assert_eq!(now(&mut cx).expect("open").text, "&= 4 k + 7 c - 5");
}

/// Tab goes to the next row, and from the last one out into the text, as from the last cell of a
/// table. Shift+Tab goes back. Neither writes anything.
#[gpui::test]
async fn test_tab_goes_from_row_to_row_and_writes_nothing(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    let before = text(&mut cx);
    let at_end_of = |cx: &mut EditorTestContext| {
        let open = now(cx).expect("a row is open");
        assert_eq!(open.head, open.text.len(), "{}", open.text);
        open.row
    };
    go_behind("W &=", 0, &mut cx);
    act(Tab, &mut cx);
    assert_eq!(at_end_of(&mut cx), 1);
    act(Tab, &mut cx);
    assert_eq!(at_end_of(&mut cx), 2);
    act(Tab, &mut cx);
    assert!(now(&mut cx).is_none());
    assert_eq!(head(&mut cx), before.find("\nbelow").expect("it is there"));
    assert_eq!(text(&mut cx), before);

    go_behind("4 k", 0, &mut cx);
    act(Backtab, &mut cx);
    assert_eq!(at_end_of(&mut cx), 1);
    act(Backtab, &mut cx);
    assert_eq!(at_end_of(&mut cx), 0);
    act(Backtab, &mut cx);
    assert!(now(&mut cx).is_none());
    assert_eq!(head(&mut cx), before.find("\n$$").expect("it is there"));
    assert_eq!(text(&mut cx), before);
}

/// Enter uses the formula as it is written now, even while the open row still
/// shows a drawing of what was there a few keys ago.
#[gpui::test]
async fn enter_parts_a_row_only_where_it_may(cx: &mut TestAppContext) {
    super::init_test(cx);
    cx.update(markdown_writing::init);
    let mut faults = Vec::new();
    let single = "\\begin{aligned}\nx &= 1 \\\\\n&= 1\n\\end{aligned}";
    let rows = |row: &str| {
        format!("\\begin{{aligned}}\n{row} \\\\\nc &= d \\\\\ne &= f\n\\end{{aligned}}")
    };
    let middle = rows("a &= b \\\\\n&= b");
    let before_command = rows(r"a &= ˇ\beta");
    let bracketed = r"\left( a = b \right)";
    let whole = format!("\\begin{{aligned}}\n{bracketed} \\\\\n&= {bracketed}\n\\end{{aligned}}");
    let carried = |row: &str, rest: &str| {
        format!("\\begin{{aligned}}\n{row} \\\\\n&= {rest}\n\\end{{aligned}}")
    };
    let undo_step = |cx: &mut EditorTestContext| {
        cx.update_buffer(|buffer, _| buffer.peek_undo_stack().map(|step| step.transaction_id()))
    };

    // Type at ˇ, move to ¦ if marked, then compare the entire formula.
    // None leaves the text, cursor and undo stack alone.
    for (place, keys, expected) in [
        ("ˇx = 1", "", Some(single)),
        ("xˇ = 1", "", Some(single)),
        ("x =ˇ 1", "", Some(single)),
        ("x = 1ˇ", "", Some(single)),
        (&rows("ˇa &= b"), "", Some(&middle)),
        (&rows("a &ˇ= b"), "", Some(&middle)),
        (&rows("a &=ˇ b"), "", Some(&middle)),
        (&rows("a &= bˇ"), "", Some(&middle)),
        (
            &rows("a &= bˇ").replacen(r"\\", r"\\¦", 1),
            "",
            Some(&middle),
        ),
        (
            "\\begin{aligned}\na &= bˇ\n\\end{aligned}",
            r" \\",
            Some("\\begin{aligned}\na &= b \\\\\n&= b\n\\end{aligned}"),
        ),
        ("x = 1ˇ", r" \\", None),
        (&rows("a &= bˇ").replacen(r"\\", r"\¦\", 1), "", None),
        (&rows("a &= bˇ").replacen(r"\\", r"\\[4¦pt]", 1), "", None),
        (
            "ˇ+ 1¦",
            r"\begin{aligned} a &= b \end{aligned} ",
            Some("\\begin{aligned} a &= b \\end{aligned} + 1\n"),
        ),
        (
            "ˇ+ 1",
            r"\begin{cases} x =¦ 1 & y \end{cases} ",
            Some("\\begin{cases} x =\n 1 & y \\end{cases} + 1"),
        ),
        (
            "A =ˇ",
            r" \begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}",
            Some("A = \\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}\n"),
        ),
        (
            &rows("a =ˇ"),
            r" \begin{pmatrix} 1 & 2 \end{pmatrix}",
            Some(&rows("a = \\begin{pmatrix} 1 & 2 \\end{pmatrix}\n")),
        ),
        (
            &before_command,
            r"\begin{cases} x & y \\ z & w \end{cases}",
            Some(&rows(
                "a &= \\begin{cases} x & y \\\\ z & w \\end{cases}\n\\beta",
            )),
        ),
        (
            &before_command,
            r"\begin{cases} x & y \¦\ z & w \end{cases}",
            None,
        ),
        ("x = 1ˇ", " % note", Some("x = 1 % note\n")),
        (&rows("a = b & cˇ"), "", Some(&rows("a = b & c \\\\\n&= c"))),
        (
            r"x = \text{step (1}ˇ",
            "",
            Some(&carried(r"x &= \text{step (1}", r"\text{step (1}")),
        ),
        (r"x \in ]0,1[ˇ", "", Some("x \\in ]0,1[\n")),
        ("[0,1[ˇ", "", Some("[0,1[\n")),
        ("[0,1)ˇ", "", Some("[0,1)\n")),
        ("(ˇ", "", Some("(\n")),
        ("f(x=1) = 2ˇ", "", Some(&carried("f(x=1) &= 2", "2"))),
        ("x = (aˇ + b)", "", None),
        (r"x = \{aˇ + b\}", "", None),
        ("x = (yˇ", "", Some("x = (y\n")),
        (&before_command, r"\", None),
        (&rows(r"a &= ˇ\alpha"), r"\", None),
        (&format!("{bracketed}ˇ"), "", Some(&whole)),
        (
            r"\left( a = b \right) =ˇ c",
            "",
            Some("\\begin{aligned}\n\\left( a = b \\right) &= c \\\\\n&= c\n\\end{aligned}"),
        ),
        (
            "\\begin{gathered}\nx = 1ˇ\n\\end{gathered}",
            "",
            Some("\\begin{gathered}\nx = 1 \\\\\n= 1\n\\end{gathered}"),
        ),
        (r"\left( a =ˇ b \right)", "", None),
        (r"x = \frˇac{v}{i}", "", None),
        (r"x = \frac{v}{iˇ}", "", None),
        (
            "a =ˇ",
            r" \frac{V}{I b",
            Some(&carried(r"a &= \frac{V}{I b}", r"\frac{V}{I b}")),
        ),
        ("a =ˇ", " (y", Some(&carried("a &= (y)", "(y)"))),
        (
            "a =ˇ",
            r" \left[ a + b \right",
            Some(&carried(
                r"a &= \left[ a + b \right]",
                r"\left[ a + b \right]",
            )),
        ),
        (
            "a =ˇ",
            r" \left( a + b",
            Some(&carried(
                r"a &= \left( a + b\right)",
                r"\left( a + b\right)",
            )),
        ),
    ] {
        let mut cx = super::markdown_editor(cx).await;
        let note = format!("top\n\n$$\n{place}\n$$\n\nbelow\n");
        open_at(&note.replace('¦', ""), &mut cx);
        if now(&mut cx).is_none() {
            faults.push(format!("not open before typing at {place:?}"));
            continue;
        }
        let typed = keys.replace('¦', "");
        write_lines(&typed, &mut cx);
        let before = text(&mut cx);
        assert!(before[..head(&mut cx)].ends_with(&typed), "{before:?}");
        if let Some(at) = note.replace('ˇ', keys).find('¦') {
            go_to(at, &mut cx);
        }
        let at = head(&mut cx);
        let step = undo_step(&mut cx);
        let case = format!("{place:?} + {keys:?}");
        if now(&mut cx).is_none() {
            faults.push(format!(
                "{case}: expected the typed keys in the open row, got {before:?}"
            ));
        }
        act(Newline, &mut cx);
        let after = text(&mut cx);
        let wanted = expected.map(|source| format!("top\n\n$$\n{source}\n$$\n\nbelow\n"));
        if after != *wanted.as_ref().unwrap_or(&before) {
            faults.push(format!("{case}: got {after:?}"));
        }
        let source = after.split("$$").nth(1).expect("a formula");
        match math_render::render_to_svg(source, MathStyle::Display, &Default::default()) {
            Ok(drawn) if drawn.unknown.is_empty() => {}
            Ok(drawn) => faults.push(format!("{case}: unknown {:?}", drawn.unknown)),
            Err(error) => faults.push(format!("{case}: {error:#}")),
        }
        if expected.is_some() {
            act(Undo, &mut cx);
            if text(&mut cx) != before || head(&mut cx) != at {
                faults.push(format!("{case}: one undo gave {:?}", cx.editor_state()));
            }
        } else if head(&mut cx) != at || undo_step(&mut cx) != step {
            faults.push(format!(
                "{case}: Enter moved the cursor or made an undo step"
            ));
        }
    }

    for drawn in [true, false] {
        for (keys, closed) in [
            (r"\begin{aligned", r"\begin{aligned}"),
            (r"f(x) = \begin{cases", r"f(x) = \begin{cases}"),
            (r"v = \frac{d}{t", r"v = \frac{d}{t}"),
            (r"a = \frac{V}{I b", r"a = \frac{V}{I b}"),
            ("a = (b", "a = (b)"),
            ("a = (", "a = ()"),
        ] {
            let mut cx = show("ˇ", super::markdown_editor(cx).await);
            turn(drawn, &mut cx);
            // Fast typing on both sides of Enter. Tests normally never group edits.
            cx.update_multibuffer(|buffer, cx| {
                buffer.set_group_interval(Duration::from_secs(60), cx)
            });
            write_lines(&format!("$$\n{keys}"), &mut cx);
            let before = text(&mut cx);
            assert_eq!(before, format!("$$\n{closed}"));
            assert_eq!(head(&mut cx), before.len() - 1);
            act(Newline, &mut cx);
            if text(&mut cx) != format!("{before}\n") {
                faults.push(format!("drawn={drawn} {keys}: the closer left the formula"));
            }
            write("x", &mut cx);
            act(Undo, &mut cx);
            if text(&mut cx) != format!("{before}\n") {
                faults.push(format!("drawn={drawn} {keys}: undo of x took Enter too"));
            }
            act(Undo, &mut cx);
            if text(&mut cx) != before || head(&mut cx) != before.len() - 1 {
                faults.push(format!(
                    "drawn={drawn} {keys}: one undo gave {:?}",
                    cx.editor_state()
                ));
            }
            act(Redo, &mut cx);
            write_lines("$$\n\nBelow.", &mut cx);
            if text(&mut cx) != format!("$$\n{closed}\n$$\n\nBelow.") {
                faults.push(format!("drawn={drawn} {keys}: got {:?}", text(&mut cx)));
            }
        }
    }
    let mut sample = show("ˇ", super::markdown_editor(cx).await);
    turn(true, &mut sample);
    open_at("top\n\n> $$\n> F = m a\n> + k xˇ\n> $$\n", &mut sample);
    let initial = (text(&mut sample), head(&mut sample));
    act(Newline, &mut sample);
    if text(&mut sample) != "top\n\n> $$\n> F = m a\n> + k x\n> \n> $$\n" {
        faults.push(format!("continued quote: {:?}", sample.editor_state()));
    }
    act(Undo, &mut sample);
    if (text(&mut sample), head(&mut sample)) != initial {
        faults.push(format!("undo in quote: {:?}", sample.editor_state()));
    }

    // The drawing can finish a command with empty arguments. Enter must
    // leave the real text alone until the arguments are there.
    for keys in ["", r" + \fra", r" + \sqrt", r" + \frac"] {
        open_at("top\n\n$$\nx = 1ˇ\n$$\n", &mut sample);
        if keys.is_empty() {
            act(SelectLeft, &mut sample);
        } else {
            write_lines(keys, &mut sample);
        }
        let state = |cx: &mut EditorTestContext| {
            let selection = cx.update_editor(|editor, _, _| *editor.selections.newest_anchor());
            (text(cx), selection, undo_step(cx))
        };
        let before = state(&mut sample);
        act(Newline, &mut sample);
        if state(&mut sample) != before {
            faults.push(format!(
                "selection or unfinished {keys:?}: {:?}",
                sample.editor_state()
            ));
        }
    }

    for (place, keys, expected) in [
        ("$$\na = {bˇ}", "", "$$\na = {b\n}"),
        ("words ˇ", "(b", "words (b\n)"),
        ("```\n$$\na = ˇ\n```", "(b", "```\n$$\na = (b\n)\n```"),
    ] {
        let mut cx = show(place, super::markdown_editor(cx).await);
        write_lines(keys, &mut cx);
        act(Newline, &mut cx);
        if text(&mut cx) != expected {
            faults.push(format!(
                "{place:?}: ordinary Enter gave {:?}",
                text(&mut cx)
            ));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn test_enter_carries_the_row_on(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    let original = text(&mut cx);
    go_behind("7 c", 0, &mut cx);
    write("d", &mut cx);
    act(Cancel, &mut cx);
    settle(&mut cx);
    let before = text(&mut cx);
    let closed = rows_above_the_text_below(&mut cx);

    // Nobody wrote it, so it was never there.
    go_behind("7 c", 0, &mut cx);
    act(Newline, &mut cx);
    let open = now(&mut cx).expect("the new row is open");
    assert_eq!((open.row, open.text.as_str()), (3, "&= 4 k + 7 cd - 5"));
    assert_ne!(text(&mut cx), before);
    act(Newline, &mut cx);
    assert_eq!(now(&mut cx).map(|open| open.row), Some(3));
    act(Cancel, &mut cx);
    settle(&mut cx);
    assert_eq!(text(&mut cx), before);
    assert_eq!(rows_above_the_text_below(&mut cx), closed);
    // What is undone is what was written before.
    act(Undo, &mut cx);
    assert_eq!(text(&mut cx), original);
    assert!(now(&mut cx).is_some(), "what is undone is seen");
    act(Redo, &mut cx);
    assert_eq!(text(&mut cx), before);

    // The same when the cursor goes to another row.
    go_behind("4 k", 0, &mut cx);
    act(Newline, &mut cx);
    act(MoveUp, &mut cx);
    assert_eq!(text(&mut cx), before);
    assert_eq!(now(&mut cx).map(|open| open.row), Some(2));

    // Written over it is a row like any other, and undone in steps of its own.
    act(Newline, &mut cx);
    write("(9)", &mut cx);
    let written = before.replace("- 5\n", "- 5 \\\\\n  &= (9)\n");
    assert_eq!(text(&mut cx), written);
    act(Cancel, &mut cx);
    settle(&mut cx);
    assert_eq!(text(&mut cx), written);
    let mut steps = 0;
    while text(&mut cx) != before {
        act(Undo, &mut cx);
        steps += 1;
        assert!(steps <= 4, "the row and what was written in it are undone");
    }
}

#[gpui::test]
async fn test_enter_makes_a_derivation_of_one_formula(cx: &mut TestAppContext) {
    let mut cx = open(&note("Q = m c"), cx).await;
    let before = text(&mut cx);
    go_behind("Q = m c", 0, &mut cx);
    act(Newline, &mut cx);
    assert_eq!(now(&mut cx).map(|open| open.row), Some(1));
    act(Cancel, &mut cx);
    assert_eq!(text(&mut cx), before);

    go_behind("Q = m c", 0, &mut cx);
    act(Newline, &mut cx);
    write("6", &mut cx);
    assert_eq!(
        text(&mut cx),
        "top \n\n$$\\begin{aligned}\nQ &= m c \\\\\n&= 6\n\\end{aligned}$$\n\nbelow\n"
    );
    assert_eq!(now(&mut cx).map(|open| open.row), Some(1));
}

/// What another program does to the row that Enter made while nobody has written in it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Meanwhile {
    Nothing,
    AWordInTheFormula,
    AWordInTheRow,
    ABlankBesideTheRow,
    /// Taken out and written again, so that the same is there in other letters.
    TheSame,
}

#[gpui::test]
async fn test_only_what_enter_wrote_is_taken_back(cx: &mut TestAppContext) {
    use Meanwhile::*;
    let mut cx = open(&note(DERIVATION), cx).await;
    for (formula, behind) in [("Q = m c", "m c"), (DERIVATION, "2 c H")] {
        for meanwhile in [
            Nothing,
            AWordInTheFormula,
            AWordInTheRow,
            ABlankBesideTheRow,
            TheSame,
        ] {
            for is_step_gone in [false, true] {
                let case = format!("{formula}: {meanwhile:?}, {is_step_gone}");
                cx.set_state(&note(formula));
                settle(&mut cx);
                let before = text(&mut cx);
                go_behind(behind, 0, &mut cx);
                act(Newline, &mut cx);
                let entered = text(&mut cx);
                assert_ne!(entered, before, "{case}");
                let row = entered.rfind(behind).expect("it is carried down");
                let row = entered[..row].rfind('\n').expect("it is a line") + 1;
                cx.update_buffer(|buffer, cx| {
                    if is_step_gone {
                        let step = buffer.peek_undo_stack().expect("Enter is a step");
                        let step = step.transaction_id();
                        buffer.forget_transaction(step);
                    }
                    let place = match meanwhile {
                        Nothing => return,
                        AWordInTheFormula => entered.find(behind).expect("it is there"),
                        AWordInTheRow => entered.rfind(behind).expect("it is there"),
                        ABlankBesideTheRow => row,
                        TheSame => {
                            let start = entered.rfind(behind).expect("it is there");
                            buffer.edit([(start..start + behind.len(), "")], None, cx);
                            buffer.edit([(start..start, behind)], None, cx);
                            return;
                        }
                    };
                    let word = if meanwhile == ABlankBesideTheRow {
                        " "
                    } else {
                        "9 "
                    };
                    buffer.edit([(place..place, word)], None, cx);
                });
                draw(&mut cx);
                let changed = text(&mut cx);
                act(Cancel, &mut cx);
                settle(&mut cx);
                assert!(now(&mut cx).is_none(), "{case}");
                let expected = match meanwhile {
                    Nothing => before,
                    // Another program replaced the letters, even though they read the same.
                    TheSame => changed,
                    // It is in the row above, which Enter wrote only for a single formula.
                    AWordInTheFormula if formula == DERIVATION => {
                        before.replacen(behind, &format!("9 {behind}"), 1)
                    }
                    _ => changed,
                };
                assert_eq!(text(&mut cx), expected, "{case}");
            }
        }
    }
}

#[gpui::test]
async fn test_completions_are_shown_below_the_open_row(cx: &mut TestAppContext) {
    let mut cx = open(
        &format!("square\n\n{}", note(DERIVATION).replace('ˇ', "")).replacen(
            "square",
            "square ˇ",
            1,
        ),
        cx,
    )
    .await;
    go_behind("7 c", 0, &mut cx);
    settle(&mut cx);
    let bounds = |selector: &'static str, cx: &mut EditorTestContext| {
        cx.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no {selector}"))
    };
    let line_height = cx.update_editor(|editor, window, cx| {
        editor
            .style(cx)
            .text
            .line_height_in_pixels(window.rem_size())
    });
    // Room for five lines, where twelve would be shown.
    let source = bounds("open-row-source", &mut cx);
    assert!(source.top() > line_height * 6., "there is more room above");
    let height = source.bottom() + line_height * 5.;
    cx.simulate_window_resize(cx.window, gpui::size(px(900.), height));
    settle(&mut cx);
    write(r" \sqr", &mut cx);
    settle(&mut cx);
    assert!(cx.update_editor(|editor, _, _| editor.context_menu_visible()));
    let source = bounds("open-row-source", &mut cx);
    let menu = bounds("completions-menu", &mut cx);
    assert!(menu.top() >= source.bottom(), "{menu:?} {source:?}");
}

#[gpui::test]
async fn test_what_cannot_be_mapped_opens_as_before(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    for formula in [
        r"A = \begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}",
        "\n\\begin{cases}\n1 & x > 0 \\\\\n0 & x < 0\n\\end{cases}\n",
        "\n\\begin{aligned}\na &= 1 & b &= 2 \\\\\nc &= 3 & d &= 4\n\\end{aligned}\n",
        "x = 1 % one\n",
        r"\newcommand{\half}[1]{\frac{#1}{2}} \half{x}",
    ] {
        cx.set_state(&note(formula));
        settle(&mut cx);
        let start = text(&mut cx).find("$$").expect("it is there") + 3;
        go_to(start, &mut cx);
        assert!(now(&mut cx).is_none(), "{formula}");
        let shows_source = cx.update_editor(|editor, _, _| {
            editor
                .addon::<LivePreviewAddon>()
                .is_some_and(|addon| addon.applied_blocks.iter().all(|block| block.below))
        });
        assert!(shows_source, "{formula}");
    }

    // With the setting off all do, and so they do with several cursors.
    cx.set_state(&note(DERIVATION));
    settle(&mut cx);
    go_behind("4 k", 0, &mut cx);
    assert!(now(&mut cx).is_some());
    let head = head(&mut cx);
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges(
                [head - 1, head].map(|at| MultiBufferOffset(at)..MultiBufferOffset(at)),
            );
        });
    });
    draw(&mut cx);
    assert!(now(&mut cx).is_none());
    go_to(0, &mut cx);
    settle(&mut cx);
    source_rows(&mut cx);
    go_to(head, &mut cx);
    assert!(now(&mut cx).is_none());
}

#[gpui::test]
async fn test_an_edit_from_elsewhere_leaves_the_row_open(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    go_behind("7 c", 0, &mut cx);
    let head_before = head(&mut cx);
    cx.update_buffer(|buffer, cx| buffer.edit([(0..0, "One more. ")], None, cx));
    draw(&mut cx);
    assert_eq!(head(&mut cx), head_before + 10);
    let open = now(&mut cx).expect("it stays open");
    assert_eq!(&open.text[..open.head], "&= 4 k + 7 c");
    write("8", &mut cx);
    assert_eq!(now(&mut cx).expect("open").text, "&= 4 k + 7 c8 - 5");
}

#[gpui::test]
async fn test_the_page_follows_the_cursor_through_a_long_derivation(cx: &mut TestAppContext) {
    let rows = (0..40)
        .map(|row| format!("y &= {row} + a"))
        .collect::<Vec<_>>()
        .join(" \\\\\n");
    let formula = format!("\n\\begin{{aligned}}\n{rows}\n\\end{{aligned}}\n");
    let mut cx = open(&note(&formula), cx).await;
    cx.simulate_window_resize(cx.window, gpui::size(px(700.), px(300.)));
    settle(&mut cx);
    go_behind("= 0", 0, &mut cx);
    editor::page_counts::take();
    for row in 1..40 {
        cx.executor().advance_clock(Duration::from_millis(16));
        editor::page_counts::input_begins();
        cx.dispatch_action(MoveDown);
        editor::page_counts::first_frame_begins();
        draw(&mut cx);
        cx.update(|window, cx| window.simulate_next_frame(cx));
        draw(&mut cx);
        let counts = editor::page_counts::take();
        assert_eq!(counts[&cx.editor.entity_id()].late_moves, 0, "row {row}");
        assert_eq!(now(&mut cx).map(|open| open.row), Some(row));
        let caret = cx.cx.debug_bounds("open-row-caret").expect("it is drawn");
        assert!(
            caret.top() >= px(0.) && caret.bottom() <= px(300.),
            "the cursor in row {row} is on the screen: {caret:?}"
        );
    }
    act(Cancel, &mut cx);
    settle(&mut cx);
    assert!(now(&mut cx).is_none());
}

#[gpui::test]
async fn test_copy_and_paste_in_the_row(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    go_behind("7 c", 0, &mut cx);
    for _ in 0..2 {
        act(SelectLeft, &mut cx);
    }
    act(Copy, &mut cx);
    act(MoveToEndOfLine::default(), &mut cx);
    act(Paste, &mut cx);
    let open = now(&mut cx).expect("it stays open");
    assert_eq!(open.text, "&= 4 k + 7 c - 5 7 c");
    assert_eq!(open.head, open.text.len());
}

#[gpui::test]
async fn test_a_formula_in_a_list(cx: &mut TestAppContext) {
    let formula = DERIVATION.replace('\n', "\n  ");
    let mut cx = open(&format!("ˇ- one\n\n  $${formula}$$\n\nbelow\n"), cx).await;
    go_behind("7 c", 0, &mut cx);
    assert_eq!(now(&mut cx).map(|open| open.row), Some(2));
    act(Newline, &mut cx);
    write("2", &mut cx);
    assert!(text(&mut cx).contains("- 5 \\\\\n    &= 2\n  \\end{aligned}"));
}

#[gpui::test]
async fn test_a_formula_in_a_callout(cx: &mut TestAppContext) {
    let formula = DERIVATION.replace('\n', "\n> ");
    let note = format!("ˇtop\n\n> [!note] Work\n> So\n>\n> $${formula}$$\n>\n> then\n\nbelow\n");
    let mut cx = open(&note, cx).await;
    let before = text(&mut cx);
    let closed = rows_above_the_text_below(&mut cx);

    // A press on the 7 of the last row.
    let place = DERIVATION.find("7 c").expect("it is there") + 1;
    let (x, y, _) = signs(DERIVATION, &mut cx)
        .into_iter()
        .find(|(.., at)| *at == place)
        .expect("it is drawn");
    let bounds = formula_bounds(DERIVATION, &mut cx);
    let at = gpui::point(
        bounds.left() + bounds.size.width * x,
        bounds.top() + bounds.size.height * y,
    );
    click(at, &mut cx);
    let open = now(&mut cx).expect("it opens in the callout");
    assert_eq!((open.row, &open.text[..open.head]), (2, "&= 4 k + 7"));
    assert_eq!(
        head(&mut cx),
        text(&mut cx).find("+ 7 c").expect("it is there") + 3
    );
    settle(&mut cx);
    assert!(cx.cx.debug_bounds("open-row-caret").is_some());
    assert!(rows_above_the_text_below(&mut cx) <= closed + 2);

    write("2", &mut cx);
    assert_eq!(text(&mut cx), before.replace("+ 7 c", "+ 72 c"));
    assert!(now(&mut cx).expect("it stays open").is_drawn);
    act(Newline, &mut cx);
    write("8", &mut cx);
    let written = before.replace("+ 7 c - 5\n", "+ 72 c - 5 \\\\\n>   &= 8\n");
    assert_eq!(text(&mut cx), written);

    act(Cancel, &mut cx);
    settle(&mut cx);
    assert!(now(&mut cx).is_none());
    assert_eq!(text(&mut cx), written);
    formula_bounds(
        &DERIVATION.replace("+ 7 c - 5\n", "+ 72 c - 5 \\\\\n  &= 8\n"),
        &mut cx,
    );
}

#[derive(Clone, Copy, Debug)]
enum Key {
    Write(char),
    Backspace,
    Delete,
    /// The cursor went there, by whatever key.
    GoTo(usize),
}

/// Keys at random change the text as they do in an editor that shows the source.
#[gpui::test(iterations = 3)]
async fn test_the_text_is_that_of_an_ordinary_editor(cx: &mut TestAppContext, mut random: StdRng) {
    let mut cx = open(&note(DERIVATION), cx).await;
    go_behind("4 k", 0, &mut cx);
    let (first_text, first_head) = (text(&mut cx), head(&mut cx));
    let mut keys = vec![Key::GoTo(first_head)];
    let mut texts = vec![first_text];
    for _ in 0..300 {
        let Some(open) = now(&mut cx) else {
            // It went out into the text.
            go_behind("&=", 0, &mut cx);
            keys.push(Key::GoTo(head(&mut cx)));
            texts.push(text(&mut cx));
            continue;
        };
        let (before, after) = open.text.split_at(open.head);
        let key = match random.random_range(0..20) {
            0..=8 => {
                let letters = ['a', 'k', '2', '7', '^', '_', '\\', ' ', '+'];
                let letter = letters[random.random_range(0..letters.len())];
                // On a sign another takes its place, which is not what an editor does.
                if letter == '+' && before.ends_with(['+', '-']) {
                    continue;
                }
                cx.simulate_input(&letter.to_string());
                Key::Write(letter)
            }
            9..=11 => {
                let is_ordinary = !before.trim_matches(['&', '=', ' ']).is_empty()
                    && !(before.ends_with('{') && after.starts_with('}'));
                if !is_ordinary {
                    continue;
                }
                cx.dispatch_action(Backspace);
                Key::Backspace
            }
            12 => {
                if after.trim().is_empty() {
                    continue;
                }
                cx.dispatch_action(Delete);
                Key::Delete
            }
            motion => {
                match motion {
                    13..=15 => cx.dispatch_action(MoveLeft),
                    16..=17 => cx.dispatch_action(MoveRight),
                    18 => cx.dispatch_action(MoveUp),
                    _ => cx.dispatch_action(MoveDown),
                }
                Key::GoTo(head(&mut cx))
            }
        };
        cx.executor().run_until_parked();
        if random.random_range(0..6) == 0 {
            draw(&mut cx);
        }
        keys.push(key);
        texts.push(text(&mut cx));
    }

    source_rows(&mut cx);
    cx.set_state(&note(DERIVATION));
    draw(&mut cx);
    for (index, (key, expected)) in keys.iter().zip(&texts).enumerate() {
        match key {
            Key::Write(letter) => cx.simulate_input(&letter.to_string()),
            Key::Backspace => cx.dispatch_action(Backspace),
            Key::Delete => cx.dispatch_action(Delete),
            Key::GoTo(offset) => cx.update_editor(|editor, window, cx| {
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections
                        .select_ranges([MultiBufferOffset(*offset)..MultiBufferOffset(*offset)]);
                });
            }),
        }
        cx.executor().run_until_parked();
        assert_eq!(&text(&mut cx), expected, "after key {index}: {key:?}");
    }
}

#[gpui::test]
async fn test_undo_goes_back_in_the_open_row(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    let before = text(&mut cx);
    go_behind("7 c", 0, &mut cx);
    write("xyz", &mut cx);
    act(SelectLeft, &mut cx);
    write("w", &mut cx);
    assert_eq!(now(&mut cx).expect("open").text, "&= 4 k + 7 cxyw - 5");
    for _ in 0..4 {
        act(Undo, &mut cx);
        assert!(now(&mut cx).is_some(), "the row stays open");
    }
    assert_eq!(text(&mut cx), before);
}

#[gpui::test]
async fn test_a_formula_far_down_does_not_move_the_open_row(cx: &mut TestAppContext) {
    let between = "a line of words\n\n".repeat(80);
    let text = format!("{}\n{between}$$z = 1$$\n\nthe end\n", note(DERIVATION));
    let mut cx = open(&text, cx).await;
    go_behind("4 k", 0, &mut cx);
    settle(&mut cx);
    write(" + 123456789", &mut cx);
    settle(&mut cx);
    let below = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let offset = editor.text(cx).find("below").expect("the line below");
            let line = map
                .buffer_snapshot()
                .anchor_before(MultiBufferOffset(offset));
            let y = editor.window_y_of_text(line, &map, window, cx);
            (
                y.expect("it is drawn").start,
                editor.scroll_position(cx).y,
                open_now(editor).is_some(),
            )
        })
    };
    let before = below(&mut cx);
    // Typed by someone else, so that it is typeset anew and its height is told again.
    cx.update_editor(|editor, _, cx| {
        let start = editor.text(cx).find("z = 1").expect("the formula far down");
        let range = MultiBufferOffset(start)..MultiBufferOffset(start + "z = 1".len());
        editor.edit([(range, r"z = \frac{\frac{1}{2}}{\frac{3}{4}}")], cx);
    });
    settle(&mut cx);
    assert_eq!(below(&mut cx), before);
}

#[gpui::test]
async fn test_a_formula_under_a_sheet_does_not_open(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    go_behind("k y^2", 0, &mut cx);
    settle(&mut cx);
    assert!(now(&mut cx).is_some());
    act(crate::ToggleSheet, &mut cx);
    settle(&mut cx);
    let covered = cx.update_editor(|editor, _, cx| crate::sheet::covered_from(editor, cx));
    assert!(covered.is_some(), "the later rows are covered");
    assert!(now(&mut cx).is_none(), "no row of it is open");
}

/// The same for a formula that a page sets like a book, while its row is open and after that.
#[gpui::test]
async fn test_a_formula_of_a_book_that_is_half_covered_does_not_open(cx: &mut TestAppContext) {
    let book = format!(
        "# Shelf\n\ntop ˇ\n\n**Step 1.** Take the sum:\n\n$$\nW = 4 k\n$$\n\n**Step 2.** Insert it:\n\n$${DERIVATION}$$\n\n**Step 3.** This is left:\n\n$$\n\\boxed{{W = 9}}\n$$\n\nbelow\n"
    );
    let mut cx = open(&book, cx).await;
    act(crate::reading::ToggleReadingMode, &mut cx);
    settle(&mut cx);
    let steps = cx.update_editor(|editor, _, cx| crate::reading::book::testing::steps(editor, cx));
    assert!(!steps.is_empty(), "it is set like a book");
    act(crate::reading::ToggleReadingMode, &mut cx);

    go_behind("k y^2", 0, &mut cx);
    settle(&mut cx);
    assert!(now(&mut cx).is_some_and(|open| open.is_drawn));
    assert!(cx.cx.debug_bounds("open-row").is_some());
    act(crate::ToggleSheet, &mut cx);
    // The row that was open would show the later ones for as long as it closes.
    assert!(cx.cx.debug_bounds("open-row").is_none());
    let shown = |cx: &mut EditorTestContext| {
        let editor = cx.editor.clone();
        let formulas = cx.update(|_, cx| crate::page::formulas_on_page(&editor, cx));
        let half = formulas.into_iter().find(|formula| formula.rows.len() == 3);
        half.map(|formula| formula.rows_shown)
    };
    for _ in 0..2 {
        settle(&mut cx);
        assert_eq!(shown(&mut cx), Some(1), "the later rows are covered");
        assert!(now(&mut cx).is_none(), "no row of it is open");
        // Nor when the cursor goes to it once more.
        go_behind("k y^2", 0, &mut cx);
    }
    act(crate::ToggleSheet, &mut cx);
    settle(&mut cx);
    assert_eq!(
        now(&mut cx).map(|open| (open.row, open.is_drawn)),
        Some((0, true))
    );
}

/// `align` numbers its rows. The numbers stay at the edge of the column when a row is open.
#[gpui::test]
async fn test_the_numbers_of_an_open_row_stay_at_the_edge(cx: &mut TestAppContext) {
    let formula = "\n\\begin{align}\nx + y &= 9 \\\\\nx - y &= 1\n\\end{align}\n";
    let mut cx = open(&note(formula), cx).await;
    let number = cx.cx.debug_bounds("mdlp-math-number").expect("a number");

    go_behind("x", 0, &mut cx);
    settle(&mut cx);
    assert!(now(&mut cx).is_some(), "the row is open");
    let open = cx.cx.debug_bounds("open-row-number").expect("a number");
    assert!(
        (open.right() - number.right()).abs() < px(1.),
        "{open:?} and {number:?}"
    );
    assert!(
        (open.size.width - number.size.width).abs() < px(1.),
        "{open:?} and {number:?}"
    );
}

/// Lifting the sheet gives a formula all its rows again, also the one that was open.
#[gpui::test]
async fn test_all_rows_are_back_when_a_sheet_is_lifted(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    go_behind("k y^2", 0, &mut cx);
    settle(&mut cx);
    let whole = rows_above_the_text_below(&mut cx);
    go_behind("k H^3", 0, &mut cx);
    settle(&mut cx);
    assert_eq!(now(&mut cx).map(|open| open.row), Some(1));

    act(crate::ToggleSheet, &mut cx);
    settle(&mut cx);
    assert!(now(&mut cx).is_none(), "the later rows are covered");
    act(crate::ToggleSheet, &mut cx);
    settle(&mut cx);
    let open = now(&mut cx);
    assert_eq!(open.map(|open| (open.row, open.is_drawn)), Some((1, true)));
    assert_eq!(rows_above_the_text_below(&mut cx), whole);
}

#[gpui::test]
async fn test_an_open_row_keeps_its_colors(cx: &mut TestAppContext) {
    let formula = "\n\\begin{aligned}\na &= \\color{red}{b} \\\\\n\
                   &= \\color{blue}{c} + d\n\\end{aligned}\n";
    let mut cx = open(&note(formula), cx).await;
    super::formula_ink::turn_page(0x121314, 0xe4e3ec, &mut cx);
    settle(&mut cx);
    let page = cx.update(|_, cx| page_colors(cx));
    let color = |color| suzuri_ink::readable(gpui::rgb(color).into(), 1., page.ground, 4.5);
    let (red, blue) = (color(0xff0000), color(0x0000ff));
    let painted = super::formula_ink::painted(&mut cx);
    assert!(
        super::formula_ink::is_painted(red, &painted)
            && super::formula_ink::is_painted(blue, &painted)
    );

    // The row at hand is a picture of its own, and the other one a strip of the whole.
    let (x, y, _) = signs(formula, &mut cx)[0];
    let bounds = formula_bounds(formula, &mut cx);
    click(
        bounds.origin + gpui::point(bounds.size.width * x, bounds.size.height * y),
        &mut cx,
    );
    settle(&mut cx);
    assert!(now(&mut cx).is_some());
    let painted = super::formula_ink::painted(&mut cx);
    assert!(
        super::formula_ink::is_painted(red, &painted)
            && super::formula_ink::is_painted(blue, &painted)
    );
}

/// Space goes down and stays down. What no listener takes is typed, as the platform does it.
fn hold_space(repeats: usize, cx: &mut EditorTestContext) {
    cx.simulate_input(" ");
    for _ in 0..repeats {
        let mut keystroke = gpui::Keystroke::parse("space").expect("a key");
        keystroke.key_char = Some(" ".to_string());
        let event = gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
            keystroke,
            is_held: true,
            prefer_character_input: false,
        });
        let result = cx.update(|window, cx| window.dispatch_event(event, cx));
        if result.propagate {
            cx.update_editor(|editor, window, cx| {
                editor.replace_text_in_range(None, " ", window, cx);
            });
        }
    }
    draw(cx);
}

#[gpui::test]
async fn test_a_held_space_does_not_tear_a_formula_apart(cx: &mut TestAppContext) {
    let mut cx = open("top ˇ\n\n$$R =\\frac{qL}{2}$$\n\nbelow $a+b$ it\n", cx).await;
    go_behind("=", 0, &mut cx);
    assert!(now(&mut cx).is_some());
    hold_space(40, &mut cx);
    assert_eq!(
        text(&mut cx),
        "top \n\n$$R = \\frac{qL}{2}$$\n\nbelow $a+b$ it\n"
    );
    // One press after another is somebody who wants them.
    write("  ", &mut cx);
    assert!(text(&mut cx).contains("R =   \\frac"));

    // The source of a formula in the text.
    go_behind("a+", 0, &mut cx);
    hold_space(40, &mut cx);
    assert!(text(&mut cx).contains("$a+ b$"));

    // Outside of formulas Space is what it is everywhere.
    go_behind("top", 0, &mut cx);
    hold_space(5, &mut cx);
    assert!(text(&mut cx).starts_with("top       \n"));
}

/// Types `text` key by key, with Enter at the end of every line.
fn write_lines(text: &str, cx: &mut EditorTestContext) {
    for character in text.chars() {
        if character == '\n' {
            act(Newline, cx);
        } else {
            write(&character.to_string(), cx);
        }
    }
}

/// The keys of somebody who knows how a formula is written, from an empty note on.
#[gpui::test]
async fn test_a_formula_typed_with_all_its_signs(cx: &mut TestAppContext) {
    cx.update(markdown_writing::init);
    let mut cx = open("ˇ", cx).await;
    for typed in [
        "$$\n\\begin{aligned}\na &= 1 \\\\\nb &= 2\n\\end{aligned}\n$$\n",
        "$$\\begin{aligned}\na &= 1 \\\\\nb &= 2 \\\\\nc &= 3\n\\end{aligned}$$\n",
        "$$\n\\begin{gathered}\na = 1 \\\\\nb = 2\n\\end{gathered}\n$$\n",
        "$$\n\\begin{cases}\n1 & x = 0 \\\\\n2 & x = 1\n\\end{cases}\n$$\n",
    ] {
        cx.set_state("ˇ");
        settle(&mut cx);
        write_lines(typed, &mut cx);
        settle(&mut cx);
        assert_eq!(text(&mut cx), typed);
    }
}

#[gpui::test]
async fn test_what_enter_wrote_gives_way(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    let in_aligned = |rows: &str| format!("\n\\begin{{aligned}}\n{rows}\n\\end{{aligned}}\n");
    let in_gathered = |rows: &str| format!("\n\\begin{{gathered}}\n{rows}\n\\end{{gathered}}\n");
    for (before, behind, typed, after) in [
        // A row of one's own in the place of the one that is offered.
        ("a &= 1", "1", "\nb &= 2", "a &= 1 \\\\\nb &= 2"),
        ("a &= 1", "1", "\n&= 2", "a &= 1 \\\\\n&= 2"),
        ("a &= 1", "1", "\n= 2", "a &= 1 \\\\\n&= 2"),
        ("a &= 1", "1", "\n\\approx 2", "a &= 1 \\\\\n&\\approx 2"),
        ("a &\\approx 1", "1", "\n= 2", "a &\\approx 1 \\\\\n&= 2"),
        // Between two rows, where a row break stands behind it.
        (
            "a &= 1 \\\\\nc &= 3",
            "1",
            "\nb &= 2",
            "a &= 1 \\\\\nb &= 2 \\\\\nc &= 3",
        ),
        (
            "a &= 1 \\\\\nc &= 3",
            "1",
            "\nb &= 2 \\\\",
            "a &= 1 \\\\\nb &= 2 \\\\\nc &= 3",
        ),
        (
            "a &= 1 \\\\\nd &= 4",
            "1",
            "\nb &= 2 \\\\\nc &= 3",
            "a &= 1 \\\\\nb &= 2 \\\\\nc &= 3 \\\\\nd &= 4",
        ),
        // With the row breaks typed too.
        (
            "a &= 1",
            "1",
            " \\\\\nb &= 2 \\\\\nc &= 3",
            "a &= 1 \\\\\nb &= 2 \\\\\nc &= 3",
        ),
        // The end takes the place of the one that is there.
        ("a &= 1", "1", "\n\\end{aligned}", "a &= 1"),
        ("a &= 1", "1", " \\\\\n\\end{aligned}", "a &= 1 \\\\"),
        (
            "a &= 1",
            "1",
            "\nb &= 2\n\\end{aligned}",
            "a &= 1 \\\\\nb &= 2",
        ),
    ] {
        cx.set_state(&note(&in_aligned(before)));
        settle(&mut cx);
        go_behind(behind, 0, &mut cx);
        assert!(now(&mut cx).is_some(), "{before}");
        write_lines(typed, &mut cx);
        settle(&mut cx);
        assert_eq!(
            text(&mut cx),
            note(&in_aligned(after)).replace('ˇ', ""),
            "{before} + {typed}"
        );
    }
    for (before, behind, typed, after) in [
        ("a = 1", "1", "\n2", "a = 1 \\\\\n= 2"),
        ("a = 1", "1", "\nP(x = 1)", "a = 1 \\\\\n= P(x = 1)"),
        ("a = 1", "1", "\nb = 2", "a = 1 \\\\\nb = 2"),
        ("a = 1", "1", "\n\\end{gathered}", "a = 1"),
    ] {
        cx.set_state(&note(&in_gathered(before)));
        settle(&mut cx);
        go_behind(behind, 0, &mut cx);
        write_lines(typed, &mut cx);
        settle(&mut cx);
        assert_eq!(
            text(&mut cx),
            note(&in_gathered(after)).replace('ˇ', ""),
            "{before} + {typed}"
        );
    }

    // The derivation that Enter made of one formula has an end already.
    cx.set_state(&note("Q = m c"));
    settle(&mut cx);
    go_behind("m c", 0, &mut cx);
    write_lines("\nR &= 2\n\\end{aligned}", &mut cx);
    settle(&mut cx);
    assert_eq!(
        text(&mut cx),
        note("\\begin{aligned}\nQ &= m c \\\\\nR &= 2\n\\end{aligned}").replace('ˇ', "")
    );
}

#[gpui::test]
async fn test_pasted_rows_take_the_place_of_what_enter_wrote(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    for (pasted, row) in [
        ("6", "  &= 6"),
        ("b &= 6", "  b &= 6"),
        ("&= 6 \\\\\nc &= 7", "  &= 6 \\\\\n  c &= 7"),
        ("b &= 6 \\\\\nc &= 7", "  b &= 6 \\\\\n  c &= 7"),
        // Nothing gives way to this one.
        ("6 \\\\\nc &= 7", "  &= 6 \\\\\n  c &= 7"),
    ] {
        for (behind, above) in [("c - 5", "c - 5 \\\\\n"), ("c H", "2 c H \\\\\n")] {
            cx.set_state(&note(DERIVATION));
            settle(&mut cx);
            let before = text(&mut cx);
            go_behind(behind, 0, &mut cx);
            act(Newline, &mut cx);
            let entered = text(&mut cx);
            assert_ne!(entered, before);
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(pasted.to_string()));
            act(Paste, &mut cx);
            let is_last = behind == "c - 5";
            let expected = format!("{above}{row}{}", if is_last { "\n" } else { " \\\\\n" });
            let written = text(&mut cx);
            assert!(written.contains(&expected), "{expected}: {written}");
            act(Undo, &mut cx);
            // The editor puts a second line under the first in a step of its own, as with all that
            // is pasted.
            if pasted.contains('\n') {
                act(Undo, &mut cx);
            }
            assert_eq!(text(&mut cx), entered, "one step");
            act(Undo, &mut cx);
            assert_eq!(text(&mut cx), before, "and the one before it");
        }
    }
}

#[gpui::test]
async fn test_an_emptied_row_goes_away_with_the_cursor(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    let before = text(&mut cx);
    for behind in ["c - 5", "c H"] {
        go_behind(behind, 0, &mut cx);
        act(Newline, &mut cx);
        act(Backspace, &mut cx);
        assert_eq!(now(&mut cx).expect("it is open").text.trim_end(), "&=");
        act(Cancel, &mut cx);
        settle(&mut cx);
        assert_eq!(text(&mut cx), before, "{behind}");
    }
}

#[gpui::test]
async fn leaving_a_drawn_row_typed_as_offered_keeps_it(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    for formula in ["\n\\begin{aligned}\na &= 1\n\\end{aligned}\n", "a = 1"] {
        cx.set_state(&note(formula));
        settle(&mut cx);
        go_behind("1", 0, &mut cx);
        assert!(now(&mut cx).is_some());
        act(Newline, &mut cx);
        write("1", &mut cx);
        let written = text(&mut cx);
        act(Cancel, &mut cx);
        settle(&mut cx);
        assert_eq!(text(&mut cx), written);
    }
}

#[gpui::test]
async fn a_drawn_row_keeps_its_label_and_its_text(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    for row in [
        r"\text{a & b} &= 1",
        r"x &= 1 \tag{I}",
        r"x &= 1 \label{eq:x}",
    ] {
        let formula = format!("\n\\begin{{aligned}}\n{row}\n\\end{{aligned}}\n");
        cx.set_state(&note(&formula));
        settle(&mut cx);
        go_behind(row, 0, &mut cx);
        let original = text(&mut cx);
        act(Newline, &mut cx);
        let offered = text(&mut cx);
        if offered.contains("\n&") {
            assert_eq!(offered, original.replace(row, &format!("{row} \\\\\n&= 1")));
        }
        act(Undo, &mut cx);
        assert_eq!(text(&mut cx), original);
    }
}

#[gpui::test]
async fn composed_input_in_a_drawn_row_replaces_the_marked_text(cx: &mut TestAppContext) {
    let mut cx = open(&note(DERIVATION), cx).await;
    for (marked, committed) in [("e", "é"), ("´", "é"), ("x", "&= 4")] {
        cx.set_state(&note(DERIVATION));
        settle(&mut cx);
        go_behind("c - 5", 0, &mut cx);
        act(Newline, &mut cx);
        let offered = text(&mut cx);
        cx.update_editor(|editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, marked, None, window, cx)
        });
        draw(&mut cx);
        cx.update_editor(|editor, window, cx| {
            editor.replace_text_in_range(None, committed, window, cx)
        });
        draw(&mut cx);
        let committed_text = text(&mut cx);
        let expected = committed.strip_prefix("&= ").unwrap_or(committed);
        assert!(
            committed_text.contains(&format!("\n  &= {expected}\n\\end")),
            "{committed_text}"
        );
        assert!(
            !committed_text.contains(&format!("{marked}{committed}")),
            "{committed_text}"
        );
        act(Undo, &mut cx);
        assert_eq!(text(&mut cx), offered);
        act(Redo, &mut cx);
        assert_eq!(text(&mut cx), committed_text);
    }
}

/// Check the bytes at each step, including the first undo after walking away.
#[gpui::test]
async fn row_steps_round_trip_at_a_fixed_seed(cx: &mut TestAppContext) {
    use rand::SeedableRng as _;
    let mut random = StdRng::seed_from_u64(0x5eed_741);
    cx.update(markdown_writing::init);
    let mut cx = open("ˇ", cx).await;
    for drawn in [false, true] {
        turn(drawn, &mut cx);
        for environment in [
            "aligned", "align", "align*", "split", "gathered", "cases", "matrix", "",
        ] {
            let formula = match environment {
                "" => "a = 1".to_string(),
                "cases" | "matrix" => {
                    format!("\n\\begin{{{environment}}}\na & 1\n\\end{{{environment}}}\n")
                }
                "gathered" => "\n\\begin{gathered}\na = 1\n\\end{gathered}\n".to_string(),
                _ => format!("\n\\begin{{{environment}}}\na &= 1\n\\end{{{environment}}}\n"),
            };
            let source = note(&formula);
            cx.set_state(&source);
            settle(&mut cx);
            go_behind("1", 0, &mut cx);
            let original = source.replace('ˇ', "");
            for _ in 0..6 {
                match random.random_range(0..4) {
                    0 => act(MoveRight, &mut cx),
                    1 => act(MoveLeft, &mut cx),
                    2 => act(MoveUp, &mut cx),
                    _ => act(MoveDown, &mut cx),
                }
                assert_eq!(text(&mut cx).as_bytes(), original.as_bytes());
            }
            go_behind("1", 0, &mut cx);
            let mut steps = vec![original];
            act(Newline, &mut cx);
            let entered = text(&mut cx);
            if entered != steps[0] {
                steps.push(entered);
            }
            for _ in 0..8 {
                let letters = ["é", "a", "3", "β", "7", "k"];
                let letter = letters[random.random_range(0..letters.len())];
                match random.random_range(0..6) {
                    0 => act(MoveLeft, &mut cx),
                    1 => act(MoveRight, &mut cx),
                    2 => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(letter.into()));
                        act(Paste, &mut cx);
                    }
                    3 if steps.len() > 3 => act(Backspace, &mut cx),
                    _ => write(letter, &mut cx),
                }
                let after = text(&mut cx);
                if steps.last() != Some(&after) {
                    steps.push(after);
                }
            }
            cx.update_editor(|editor, _, cx| {
                let buffer = editor.buffer().read(cx).as_singleton().unwrap();
                editor
                    .project()
                    .unwrap()
                    .update(cx, |project, cx| project.save_buffer(buffer, cx))
            })
            .await
            .unwrap();
            go_to(0, &mut cx);
            settle(&mut cx);
            assert_eq!(
                text(&mut cx),
                *steps.last().unwrap(),
                "{environment} when leaving"
            );
            for expected in steps.iter().rev().skip(1) {
                act(Undo, &mut cx);
                assert_eq!(
                    &text(&mut cx),
                    expected,
                    "{environment}, drawn={drawn}, undo, {steps:?}"
                );
            }
            for expected in steps.iter().skip(1) {
                act(Redo, &mut cx);
                assert_eq!(
                    &text(&mut cx),
                    expected,
                    "{environment}, drawn={drawn}, redo, {steps:?}"
                );
            }
        }
    }
}

#[gpui::test]
async fn backspace_after_an_authored_relation_only_removes_one_sign(cx: &mut TestAppContext) {
    let source = note("\n\\begin{aligned}\nx &= 1 \\\\\n&=\n\\end{aligned}\n");
    let mut cx = open(&source, cx).await;
    go_behind("&=", 1, &mut cx);
    let before = text(&mut cx);
    assert!(now(&mut cx).is_some());
    act(Backspace, &mut cx);
    assert_eq!(text(&mut cx), before.replace("\n&=\n", "\n&\n"));
    act(Undo, &mut cx);
    assert_eq!(text(&mut cx), before);
}

#[gpui::test]
async fn several_cursors_keep_both_edits_in_a_formula(cx: &mut TestAppContext) {
    cx.update(markdown_writing::init);
    let mut cx = open("ˇ", cx).await;
    for drawn in [true, false] {
        turn(drawn, &mut cx);
        let source = "$$\n\\begin{aligned}\nx &= 1ˇ \\\\\ny &= 2ˇ\n\\end{aligned}\n$$";
        for paste in [true, false] {
            cx.set_state(source);
            settle(&mut cx);
            if paste {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string("é".into()));
                act(Paste, &mut cx);
            } else {
                write("é", &mut cx);
            }
            assert_eq!(text(&mut cx), source.replace('ˇ', "é"));
            act(Undo, &mut cx);
            assert_eq!(text(&mut cx), source.replace('ˇ', ""));
            act(Redo, &mut cx);
            assert_eq!(text(&mut cx), source.replace('ˇ', "é"));
        }
    }
}

#[gpui::test]
async fn closing_a_drawn_row_keeps_what_was_appended_to_the_offer(cx: &mut TestAppContext) {
    let source = note(DERIVATION);
    let mut cx = open(&source, cx).await;
    go_behind("c - 5", 0, &mut cx);
    act(Newline, &mut cx);
    let offered = text(&mut cx);
    act(MoveRight, &mut cx);
    let mut steps = vec![offered.clone()];
    let mut appended = String::new();
    for letter in " + 2".chars() {
        write(&letter.to_string(), &mut cx);
        appended.push(letter);
        let written = offered.replace("c - 5\n", &format!("c - 5{appended}\n"));
        assert_eq!(text(&mut cx), written);
        steps.push(written);
    }
    act(Cancel, &mut cx);
    settle(&mut cx);
    assert_eq!(text(&mut cx), *steps.last().unwrap());
    for expected in steps.iter().rev().skip(1) {
        act(Undo, &mut cx);
        assert_eq!(&text(&mut cx), expected);
    }
    for expected in steps.iter().skip(1) {
        act(Redo, &mut cx);
        assert_eq!(&text(&mut cx), expected);
    }
}

/// Formulas as somebody writes them who types every sign, the closing ones too.
const FRACTIONS_AND_ROOTS: &[&str] = &[
    r"\frac{1}{2} m v^2",
    r"\frac{\frac{a}{b}}{c}",
    r"\frac{a}{\frac{b}{c}}",
    r"\dfrac{x+1}{y} \tfrac{1}{3}",
    r"\frac{1} {2}",
    r"\sqrt{2} \sqrt[3]{x}",
    r"\sqrt{\frac{g}{l}}",
    r"e^{-\frac{t}{\tau}}",
    r"x^{2}_{i}",
    r"\text{a b}",
    r"\frac{\text{a b}}{2}",
    r"\vec{u} \cdot \vec{v}",
];

/// Where the row writes `\right)` itself, and where one like it must stay.
const LEFT_AND_RIGHT: &[&str] = &[
    r"\left( x \right)",
    r"\left( \frac{a}{2} \right)",
    r"\left( a \left( b \right) c \right)",
    r"\left( 0, 1 \right]",
    r"\left( \left. x \right| + 1 \right)",
    r"\left( x \right.",
    r"\left( x \right|",
    r"\left( x \right\rangle",
    r"\left( x \right\}",
    r"a \rightarrow \left( b \rightarrow c \right)",
];

/// Where the editor closes a bracket itself, and an environment.
const OTHER_BRACKETS: &[&str] = &[
    r"\left[ \frac{x}{2} \right]",
    r"\left\{ \frac{1}{2} \right\}",
    r"\{ \frac{x}{2} \}",
    r"f(\frac{1}{2})",
    r"\begin{cases}",
];

/// Sets the note, with the cursor outside, and then goes to `ˇ`, once the formula is drawn.
fn open_at(place: &str, cx: &mut EditorTestContext) {
    let at = place.find('ˇ').expect("the place is marked");
    cx.set_state(&format!("ˇ{}", place.replace('ˇ', "")));
    settle(cx);
    go_to(at, cx);
}

/// The middle row of a derivation, where what is typed has a row break behind it.
const ALIGNED_ROW: &str =
    "top\n\n$$\n\\begin{aligned}\na &= b \\\\\nc &= dˇ \\\\\ne &= f\n\\end{aligned}\n$$\n\nbelow\n";

/// Every letter typed into a derivation has it drawn anew, so a long table is typed there in two
/// halves, each well inside the time a test may take.
fn halves(formulas: &'static [&'static str]) -> (&'static [&'static str], &'static [&'static str]) {
    formulas.split_at(formulas.len() / 2)
}

/// Types `lead` and then each formula of the table letter by letter where `ˇ` stands in `place`,
/// with Enter for a new line, and takes it back with Undo. `empties` first takes the one letter of
/// the row away, so that it is empty. In a derivation each letter is followed by a pause, and the
/// row stays open.
async fn type_in_full(
    formulas: &[&str],
    place: &str,
    empties: bool,
    lead: &str,
    cx: &mut TestAppContext,
) {
    let mut cx = open_as_the_app_does("ˇ", cx).await;
    let mut faults = Vec::new();
    for formula in formulas {
        let typed = &format!("{lead}{formula}");
        open_at(place, &mut cx);
        if empties {
            act(Backspace, &mut cx);
        }
        let start = text(&mut cx);
        let at = head(&mut cx);
        assert!(now(&mut cx).is_some(), "the row is open before {typed}");
        if place.contains(r"\begin{aligned}") {
            let mut lost_after = None;
            for (index, character) in typed.char_indices() {
                if character == '\n' {
                    act(Newline, &mut cx);
                } else {
                    write(&character.to_string(), &mut cx);
                }
                // Long enough for a formula that closed to be forgotten. `settle` draws more than
                // this needs, and the tables would come near the time a test may take.
                cx.executor().advance_clock(Duration::from_millis(700));
                draw(&mut cx);
                if now(&mut cx).is_none() {
                    lost_after.get_or_insert(&typed[..index + character.len_utf8()]);
                }
            }
            if let Some(lost_after) = lost_after {
                faults.push(format!("{typed}: the row closed after {lost_after}"));
            }
        } else {
            write(typed, &mut cx);
        }
        let written = text(&mut cx);
        let expected = format!("{}{typed}{}", &start[..at], &start[at..]);
        if written != expected {
            faults.push(format!("{typed}: {written:?}"));
            continue;
        }
        let mut undone = vec![written];
        while undone.last() != Some(&start) && undone.len() <= typed.len() {
            cx.dispatch_action(Undo);
            let now = text(&mut cx);
            if undone.last() == Some(&now) {
                break;
            }
            undone.push(now);
        }
        if undone.last() != Some(&start) {
            faults.push(format!("{typed}: Undo does not get back, {undone:?}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_fractions_in_an_empty_row(cx: &mut TestAppContext) {
    let place = "top\n\n$$\nqˇ\n$$\n\nbelow\n";
    type_in_full(FRACTIONS_AND_ROOTS, place, true, "", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_left_and_right_in_an_empty_row(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$\nqˇ\n$$\n\nbelow\n";
    type_in_full(LEFT_AND_RIGHT, place, true, "", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_brackets_in_an_empty_row(cx: &mut TestAppContext) {
    let place = "top\n\n$$\nqˇ\n$$\n\nbelow\n";
    type_in_full(OTHER_BRACKETS, place, true, "", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_fractions_at_the_end_of_a_row(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$\nE = m c^2ˇ\n$$\n\nbelow\n";
    type_in_full(FRACTIONS_AND_ROOTS, place, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_left_and_right_at_the_end_of_a_row(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$\nE = m c^2ˇ\n$$\n\nbelow\n";
    type_in_full(LEFT_AND_RIGHT, place, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_brackets_at_the_end_of_a_row(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$\nE = m c^2ˇ\n$$\n\nbelow\n";
    type_in_full(OTHER_BRACKETS, place, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_fractions_before_the_dollars(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$E = m c^2ˇ$$\n\nbelow\n";
    type_in_full(FRACTIONS_AND_ROOTS, place, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_left_and_right_before_the_dollars(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$E = m c^2ˇ$$\n\nbelow\n";
    type_in_full(LEFT_AND_RIGHT, place, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_brackets_before_the_dollars(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$E = m c^2ˇ$$\n\nbelow\n";
    type_in_full(OTHER_BRACKETS, place, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_fractions_in_the_middle_of_a_row(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$\na = ˇ + b\n$$\n\nbelow\n";
    type_in_full(FRACTIONS_AND_ROOTS, place, false, "", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_left_and_right_in_the_middle_of_a_row(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$\na = ˇ + b\n$$\n\nbelow\n";
    type_in_full(LEFT_AND_RIGHT, place, false, "", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_brackets_in_the_middle_of_a_row(
    cx: &mut TestAppContext,
) {
    let place = "top\n\n$$\na = ˇ + b\n$$\n\nbelow\n";
    type_in_full(OTHER_BRACKETS, place, false, "", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_fractions_in_an_aligned_row_first_half(
    cx: &mut TestAppContext,
) {
    let formulas = halves(FRACTIONS_AND_ROOTS).0;
    type_in_full(formulas, ALIGNED_ROW, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_fractions_in_an_aligned_row_second_half(
    cx: &mut TestAppContext,
) {
    let formulas = halves(FRACTIONS_AND_ROOTS).1;
    type_in_full(formulas, ALIGNED_ROW, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_left_and_right_in_an_aligned_row_first_half(
    cx: &mut TestAppContext,
) {
    let formulas = halves(LEFT_AND_RIGHT).0;
    type_in_full(formulas, ALIGNED_ROW, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_left_and_right_in_an_aligned_row_second_half(
    cx: &mut TestAppContext,
) {
    let formulas = halves(LEFT_AND_RIGHT).1;
    type_in_full(formulas, ALIGNED_ROW, false, " + ", cx).await;
}

#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_brackets_in_an_aligned_row(cx: &mut TestAppContext) {
    type_in_full(OTHER_BRACKETS, ALIGNED_ROW, false, " + ", cx).await;
}

/// A `\` typed in front of a command reads for one key as a row break.
#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_in_front_of_a_command(cx: &mut TestAppContext) {
    let place =
        "top\n\n$$\n\\begin{aligned}\na &= ˇ\\beta \\\\\nc &= d\n\\end{aligned}\n$$\n\nbelow\n";
    type_in_full(&[r"\alpha + ", r"\sin "], place, false, "", cx).await;
}

/// A whole derivation put into a formula of one row is no row of it: Enter behind it only starts a
/// line, and leaves what was written alone.
#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_a_derivation_in_one_formula(
    cx: &mut TestAppContext,
) {
    let mut cx = open_as_the_app_does("ˇ", cx).await;
    let mut faults = Vec::new();
    for place in [
        "top\n\n$$\nx = 1ˇ\n$$\n\nbelow\n",
        "top\n\n$$x = 1ˇ$$\n\nbelow\n",
    ] {
        for (derivation, is_pasted) in [
            (
                "\\begin{aligned}\na &= b \\\\\nc &= d\n\\end{aligned}",
                true,
            ),
            (r"\begin{aligned} a &= b \end{aligned}", false),
        ] {
            open_at(place, &mut cx);
            assert!(
                now(&mut cx).is_some(),
                "the row is open before {derivation}"
            );
            act(SelectToBeginningOfLine::default(), &mut cx);
            if is_pasted {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(derivation.to_string()));
                act(Paste, &mut cx);
            } else {
                write(derivation, &mut cx);
            }
            act(Newline, &mut cx);
            let expected = place.replace("x = 1ˇ", &format!("{derivation}\n"));
            let written = text(&mut cx);
            if written != expected {
                faults.push(format!("{derivation} in {place:?}: {written:?}"));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// Each help that the row gives, with the keys of somebody who uses it, and each closing sign that
/// is missing where another stands behind the cursor, which has to be written.
#[gpui::test]
async fn what_is_typed_in_full_stands_as_typed_and_the_help_still_helps(cx: &mut TestAppContext) {
    let mut cx = open_as_the_app_does("ˇ", cx).await;
    let mut faults = Vec::new();
    // What the row says, with `ˇ` at the cursor. An empty string stands for an empty row.
    for (start, keys, expected) in [
        ("", r"\frac{1→2", r"\frac{1}{2}"),
        ("", r"\dfrac{1→2", r"\dfrac{1}{2}"),
        ("", r"\tfrac{1→2", r"\tfrac{1}{2}"),
        ("", r"\frac{1}{2", r"\frac{1}{2}"),
        ("", r"\frac{1→2→ x", r"\frac{1}{2} x"),
        ("", r"\left(x→ y", r"\left(x\right) y"),
        ("", r"\left(\frac{1→2→→ y", r"\left(\frac{1}{2}\right) y"),
        // A pair typed inside does not take what was written for the outer one.
        (
            "",
            r"\left(\left[x\right]→ y",
            r"\left(\left[x\right]\right) y",
        ),
        // The arrows keep what the editor closed itself.
        ("", r"f(x←→)", r"f(x)"),
        ("", r"\sqrt{xˆ{2}+1}", r"\sqrt{x^{2}+1}"),
        // Nothing is missing, so the closing sign that stands there is the one that is typed.
        (r"\sqrt{2ˇ}", "}", r"\sqrt{2}"),
        // Braces are set around what is there, in front of the closing sign of an outer pair.
        (r"\frac{x^ˇ10}{2}", "{→→}", r"\frac{x^{10}}{2}"),
        (r"\sqrt{x_ˇ12}", "{→→}", r"\sqrt{x_{12}}"),
        (r"\frac{a}{e^ˇ-x}", "{→→}", r"\frac{a}{e^{-x}}"),
        ("", r"\frac{ab←←{→→}", r"\frac{{ab}}{}"),
        // What the row closed gives way also where an outer brace is still open.
        ("ˇx", r"{\frac{1}{2}", r"{\frac{1}{2}x"),
        // A closing sign that somebody else wrote is left alone while theirs is not whole.
        (
            r"\left\{ x ˇ\right\}",
            r"\right\}",
            r"\left\{ x \right\}\right\}",
        ),
        (
            r"\left\langle x ˇ\right\rangle",
            r"\right\}",
            r"\left\langle x \right\}\right\rangle",
        ),
        // Backspace takes away only a closer the row supplied.
        ("a + {ˇ}", "⌫", "a + }"),
        ("", "a + {⌫b", "a + b"),
        ("", r"\frac{⌫", r"\frac{}"),
        ("", r"\left(⌫(x\right)", r"\left(x\right)"),
        (r"\left(ˇ\right)", "⌫", r"\left\right)"),
        // A closing sign is deleted and typed again.
        (r"\frac{x^{2}ˇ}{3}", "⌫}", r"\frac{x^{2}}{3}"),
        // A dead key behind what the row has just edited replaces its own mark.
        ("", r"\left( a \right)ˆ2", r"\left( a \right)^2"),
        ("", r"\frac{x_{⌫ˆ2→2", r"\frac{x_^2}2{}"),
        ("", r"\frac{x^{2}⌫}", r"\frac{x^{2}}{}"),
        (
            r"\left( \left( a \right)ˇ\right)",
            r"⌫⌫⌫⌫⌫⌫⌫\right)",
            r"\left( \left( a \right)\right)",
        ),
        (
            "",
            r"\left(\left(a\right)⌫⌫⌫⌫⌫⌫⌫\right)",
            r"\left(\left(a\right)\right)",
        ),
    ] {
        let row = if start.is_empty() { "qˇ" } else { start };
        open_at(&format!("top\n\n$$\n{row}\n$$\n\nbelow\n"), &mut cx);
        if start.is_empty() {
            act(Backspace, &mut cx);
        }
        assert!(now(&mut cx).is_some(), "the row is open before {keys}");
        type_keys(keys, &mut cx);
        let written = text(&mut cx);
        if written != format!("top\n\n$$\n{expected}\n$$\n\nbelow\n") {
            faults.push(format!("{start} {keys}: {written:?}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// Arrows move the cursor, `⌫` is Backspace and `ˆ` is the dead key for `^`.
fn type_keys(keys: &str, cx: &mut EditorTestContext) {
    for character in keys.chars() {
        match character {
            '→' => act(MoveRight, cx),
            '←' => act(MoveLeft, cx),
            '⌫' => act(Backspace, cx),
            'ˆ' => {
                cx.update_editor(|editor, window, cx| {
                    editor.replace_and_mark_text_in_range(None, "^", None, window, cx)
                });
                draw(cx);
                cx.update_editor(|editor, window, cx| {
                    editor.replace_text_in_range(None, "^", window, cx)
                });
                draw(cx);
            }
            _ => write(&character.to_string(), cx),
        }
    }
}

#[gpui::test]
async fn brackets_typed_in_full_stand_once_in_every_view(cx: &mut TestAppContext) {
    let mut cx = open_as_the_app_does("ˇ", cx).await;
    let mut faults = Vec::new();
    for (view, preview, row) in [
        ("open row", true, true),
        ("drawn page", true, false),
        ("plain source", false, false),
    ] {
        cx.update(|_, cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    let settings = settings.markdown_live_preview.get_or_insert_default();
                    settings.enabled = Some(preview);
                    settings.open_row = Some(row);
                });
            });
        });
        for keys in [
            "f(xˆ2)",
            r"\left[ xˆ2 \right]",
            r"\{ xˆ2 \}",
            "[0, 1)",
            "]0, 1[",
            "[0, 1[",
            "(0, 1]",
            r"\left[ 0, 1 \right)",
            r"\left( 0, 1 \right]",
            "f([xˆ2, g(1, 2)))",
            "[a, b]",
            "f(g(xˆ2))",
            r"\left] 0, 1 \right[",
            "[α, β)",
            r"f(xˆ{2ˆ3})",
            r"f([x, y], [a, b])",
            r"f(]0, 1[)",
            r"x \in ]0, 1[",
            r"[0, \frac{3}{2})",
        ] {
            open_at("top\n\n$$\nqˇ\n$$\n\nbelow\n", &mut cx);
            act(Backspace, &mut cx);
            assert_eq!(now(&mut cx).is_some(), row, "{view} before {keys}");
            type_keys(keys, &mut cx);
            let formula = keys.replace('ˆ', "^");
            let written = text(&mut cx);
            let at = head(&mut cx);
            if written != format!("top\n\n$$\n{formula}\n$$\n\nbelow\n")
                || at != "top\n\n$$\n".len() + formula.len()
            {
                faults.push(format!("{view} {keys}: {written:?} at {at}"));
            }
        }

        cx.update_multibuffer(|buffer, cx| {
            buffer.set_group_interval(Duration::from_secs(60), cx);
        });
        for (place, keys, formula) in [
            ("", "f((⌫x)", "f(x)"),
            ("", "a + [⌫b", "a + b"),
            ("", r"\left(⌫[x]", r"\left[x]"),
            ("", "[0, 1)⌫]", "[0, 1]"),
            ("", "]0, 1[⌫]", "]0, 1]"),
            ("", "0 < x < L", "0 < x < L"),
            ("ˇ", r"For $x \in [0, 1)$", r"For $x \in [0, 1)$"),
            ("ˇ", r"For $x \in ]0, 1[$", r"For $x \in ]0, 1[$"),
            ("ˇ", r"\([0, 1)\)", r"\([0, 1)\)"),
            ("ˇ", r"\(]0, 1[\)", r"\(]0, 1[\)"),
            ("\\[\nˇ\n\\]", "[0, 1)", "[0, 1)"),
            ("ˇ", "\\[\n[0, 1)\n\\]", "\\[\n[0, 1)\n\\]"),
        ] {
            for pause in [false, true] {
                let expected = if place.is_empty() {
                    open_at("top\n\n$$\nqˇ\n$$\n\nbelow\n", &mut cx);
                    act(Backspace, &mut cx);
                    assert_eq!(now(&mut cx).is_some(), row, "{view} before {keys}");
                    format!("top\n\n$$\n{formula}ˇ\n$$\n\nbelow\n")
                } else {
                    cx.set_state(place);
                    place.replace('ˇ', &format!("{formula}ˇ"))
                };
                cx.update_editor(|editor, _, cx| editor.finalize_last_transaction(cx));
                let mut undo = vec![text(&mut cx)];
                let halfway = keys.chars().count() / 2;
                let mut keys = keys.chars();
                if pause {
                    let first = keys.by_ref().take(halfway).collect::<String>();
                    type_keys(&first, &mut cx);
                    cx.update_editor(|editor, _, cx| editor.finalize_last_transaction(cx));
                    undo.push(text(&mut cx));
                }
                type_keys(keys.as_str(), &mut cx);
                let mut written = text(&mut cx);
                written.insert(head(&mut cx), 'ˇ');
                if written != expected {
                    faults.push(format!("{view} {formula}, pause {pause}: {written:?}"));
                }
                for before in undo.into_iter().rev() {
                    act(Undo, &mut cx);
                    let after = text(&mut cx);
                    if after != before {
                        faults.push(format!(
                            "{view} {formula}, pause {pause}, undo: {after:?}, wanted {before:?}"
                        ));
                        break;
                    }
                }
            }
        }
        cx.set_state("«x + yˇ»");
        type_keys("<", &mut cx);
        if text(&mut cx) != "<x + y>" {
            faults.push(format!("{view}: < did not surround a selection"));
        }
    }
    // Neither an author's closing sign nor one for a pair around a comma is an interval end.
    for (before, keys, expected) in [
        ("$$\n[0, 1ˇ]\n$$", ")", "$$\n[0, 1)ˇ]\n$$"),
        ("$$\nˇ\n$$", "[f(1, 2))", "$$\n[f(1, 2))ˇ]\n$$"),
        ("$$\nˇ\n$$", "[a, b, c)", "$$\n[a, b, c)ˇ]\n$$"),
        ("$$\nˇ\n$$", "[a, [", "$$\n[a, [ˇ]]\n$$"),
        ("A $x=ˇ + 1$.", "[0, 1)", "A $x=[0, 1)ˇ + 1$."),
        ("A $x=ˇ + 1$.", "]0, 1[", "A $x=]0, 1[ˇ + 1$."),
        ("A $x$ and ˇ", "[0, 1)", "A $x$ and [0, 1)ˇ]"),
        (r"A \$x=ˇ", "[0, 1)", r"A \$x=[0, 1)ˇ]"),
        (r"A \\(x=ˇ", "[0, 1)", r"A \\(x=[0, 1)ˇ]"),
        (r"A \(x\) and ˇ", "[0, 1)", r"A \(x\) and [0, 1)ˇ]"),
        ("A `$x=ˇ + 1$`.", "[0, 1)", "A `$x=[0, 1)ˇ] + 1$`."),
        ("ˇ", "[label](url) [", "[label](url) [ˇ]"),
        ("ˇ", "f(xˆ2) + (", "f(x^2) + (ˇ)"),
        ("ˇ\nˇ", "f(xˆ2)", "f(x^2)ˇ\nf(x^2)ˇ"),
        ("ˇ", "[0, 1)", "[0, 1)ˇ]"),
        ("ˇ", "]0, 1[", "]0, 1[ˇ]"),
        ("ˇ", "(0, 1]", "(0, 1]ˇ)"),
        ("ˇ", "[0, 1[", "[0, 1[ˇ]]"),
    ] {
        cx.set_state(before);
        type_keys(keys, &mut cx);
        let written = cx.editor_state();
        if written != expected {
            faults.push(format!("{before} {keys}: {written:?}, wanted {expected:?}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The row may animate away, but the next line must already have its final place.
/// Check the natural height too, since rounding to rows can hide a difference.
#[gpui::test]
async fn closing_a_formula_gives_it_its_final_height_at_once(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let sizes = |cx: &mut EditorTestContext| {
        let below = cx.update_editor(|editor, _, _| {
            let drawn = editor.drawn_text().expect("the note is drawn");
            let map = &drawn.snapshot().display_snapshot;
            let row = map.buffer_snapshot().max_point().row - 1;
            let line = Point::new(row, 0).to_display_point(map).row();
            drawn
                .row_bounds(line)
                .expect("line below the formula")
                .top()
        });
        let measured = super::height_inputs::measure(&cx.editor, &mut cx.cx);
        assert_eq!(measured.len(), 1);
        let height = measured.values().next().expect("the formula")[0];
        (height, below)
    };
    for (formula, sign, reading) in [
        (DERIVATION, "k H", false),
        ("a=b", "a=", false),
        ("a=b", "a=", true),
    ] {
        cx.set_state(&note(formula));
        settle(&mut cx);
        go_behind(sign, 0, &mut cx);
        settle(&mut cx);
        assert!(now(&mut cx).is_some());
        if reading {
            act(crate::reading::ToggleReadingMode, &mut cx);
        } else {
            act(Cancel, &mut cx);
        }
        assert!(now(&mut cx).is_none());
        assert_eq!(
            cx.update_editor(|editor, _, _| crate::reading::is_reading(editor)),
            reading
        );
        // Immediately, then one frame on either side of the 500 ms cleanup.
        let positions = [0, 496, 16].map(|elapsed| {
            cx.executor().advance_clock(Duration::from_millis(elapsed));
            draw(&mut cx);
            sizes(&mut cx)
        });
        settle(&mut cx);
        assert_eq!(
            positions,
            [sizes(&mut cx); 3],
            "{formula}, reading={reading}"
        );
    }
}

#[gpui::test]
async fn an_offered_completion_waits_for_the_cursor(cx: &mut TestAppContext) {
    use editor::actions::{
        ComposeCompletion, ConfirmCompletion, ConfirmCompletionInsert, ConfirmCompletionReplace,
    };
    let mut cx = open("square\n\n$$\nsquˇ\n$$\n", cx).await;
    cx.dispatch_action(editor::actions::ShowWordCompletions);
    settle(&mut cx);
    let text = cx.buffer_text();
    cx.update_editor(|editor, _, cx| keys::set(editor, KeysAt::Nowhere, cx));
    for action in [
        Box::new(ComposeCompletion::default()) as Box<dyn Action>,
        Box::new(ConfirmCompletion::default()),
        Box::new(ConfirmCompletionReplace),
        Box::new(ConfirmCompletionInsert),
    ] {
        assert!(
            cx.update_editor(|editor, _, _| editor.has_visible_completions_menu()),
            "no offer for {}",
            action.name()
        );
        cx.update(|window, cx| window.dispatch_action(action, cx));
        settle(&mut cx);
        assert_eq!(cx.buffer_text(), text);
    }
    cx.update_editor(|editor, _, cx| keys::set(editor, KeysAt::Note, cx));
    cx.dispatch_action(ConfirmCompletion::default());
    settle(&mut cx);
    assert_ne!(cx.buffer_text(), text);
}
