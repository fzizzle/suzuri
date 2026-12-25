//! Where the number of a formula stands on the page.

use super::column::{bounds, draw, open, resize, toggle_reading};
use super::note_files::Vault;
use super::*;
use gpui::{Bounds, Modifiers, point};

/// The text is between these when the window is 900 wide.
const COLUMN: (f32, f32) = (100., 800.);

fn set_note(vault: &mut Vault, note: &str) {
    let editor = vault.editor.clone();
    editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_text(note, window, cx);
        editor.move_to_beginning(&Default::default(), window, cx);
    });
    draw(vault);
}

#[track_caller]
fn formula(vault: &mut Vault, source: &str) -> Bounds<Pixels> {
    let selector = format!("mdlp-formula-{source}");
    bounds(vault, Box::leak(selector.into_boxed_str()))
}

#[track_caller]
fn number(vault: &mut Vault) -> Bounds<Pixels> {
    bounds(vault, "mdlp-math-number")
}

fn width_em(vault: &mut Vault, source: &str) -> f32 {
    let key = MathKey {
        source: source.to_string().into(),
        style: MathStyle::Display,
    };
    vault
        .cx
        .update(|_, cx| match cx.global::<MathCache>().entries.get(&key) {
            Some(MathEntry::Ready { width_em, .. }) => *width_em,
            _ => panic!("{source} is not typeset"),
        })
}

#[track_caller]
fn assert_near(value: Pixels, expected: Pixels, what: &str) {
    assert!(
        (value - expected).abs() < px(1.),
        "{what}: {value}, not {expected}"
    );
}

#[gpui::test]
async fn test_a_number_moves_no_formula(cx: &mut TestAppContext) {
    let mut vault = open(cx, "Text\n").await;
    let plain = r"\sigma = \frac{F}{A}";
    let derived = r"\begin{aligned} a &= \frac{b}{c} \\ &= d \end{aligned}";
    let derived_with_numbers =
        r"\begin{aligned} a &= \frac{b}{c} \tag{1} \\ &= d \tag{12} \end{aligned}";
    let notes = [
        "Text\n\n$$FORMULA$$\n\nText\n",
        "- An item\n\n  $$FORMULA$$\n",
        "Text\n\n> A quote\n>\n> $$FORMULA$$\n",
        "Text\n\n> [!note] Box\n> $$FORMULA$$\n",
    ];
    for (without, with) in [
        (plain, r"\sigma = \frac{F}{A} \tag{2}"),
        (plain, r"\sigma = \frac{F}{A} \tag*{B.1}"),
        (derived, derived_with_numbers),
    ] {
        for note in notes {
            for (width, column_right) in [(900., COLUMN.1), (420., 420. * 0.92)] {
                resize(&mut vault, width);
                for mode in ["writing", "reading"] {
                    let what = format!("{with} in {note:?}, {width} wide, {mode}");
                    set_note(&mut vault, &note.replace("FORMULA", without));
                    let expected = formula(&mut vault, without);
                    set_note(&mut vault, &note.replace("FORMULA", with));
                    assert_eq!(formula(&mut vault, with), expected, "{what}");

                    let number = number(&mut vault);
                    assert_near(number.top(), expected.top(), &what);
                    assert_near(number.bottom(), expected.bottom(), &what);
                    assert!(number.left() > expected.right(), "{what}");
                    // Only while it is read does a callout have a box, with room inside it.
                    let is_in_box = note.contains("[!note]") && mode == "reading";
                    let room = if is_in_box { 24. } else { 0. };
                    assert_near(number.right(), px(column_right - room), &what);
                    toggle_reading(&mut vault);
                }
            }
        }
    }
}

#[gpui::test]
async fn test_a_wide_formula_makes_room_for_its_number(cx: &mut TestAppContext) {
    let mut vault = open(cx, "Text\n").await;
    let [mut centred, mut moved, mut shrunk] = [0; 3];
    let mut full_height = None;
    for terms in 8..30 {
        let source = format!(r"x = {} b \tag{{3}}", "a + ".repeat(terms));
        set_note(&mut vault, &format!("Text\n\n$${source}$$\n"));
        let formula = formula(&mut vault, &source);
        let number = number(&mut vault);
        let height = *full_height.get_or_insert(formula.size.height);
        let width_em = width_em(&mut vault, &source);
        // Both pictures have a margin, which is a part of the space.
        let least = formula.size.width * ((2. - 0.1) / width_em);
        let space = number.left() - formula.right();
        let what = format!("{terms} terms");
        assert_near(number.right(), px(COLUMN.1), &what);
        assert!(formula.left() >= px(COLUMN.0 - 0.6), "{what}");
        assert!(space > least - px(1.), "{what}: {space}, not {least}");
        if formula.size.height < height - px(0.1) {
            assert_near(formula.left(), px(COLUMN.0), &what);
            assert_near(space, least, &what);
            shrunk += 1;
        } else if (formula.center().x - px(450.)).abs() < px(0.6) {
            centred += 1;
        } else {
            assert_near(space, least, &what);
            moved += 1;
        }
    }
    assert!(
        centred > 0 && moved > 0 && shrunk > 0,
        "{centred} {moved} {shrunk}"
    );
}

#[gpui::test]
async fn test_a_click_on_a_number_at_the_edge(cx: &mut TestAppContext) {
    let mut vault = open(cx, "Text\n").await;
    let source = r"a = b \tag{7}";
    let note = format!("Text\n\n$${source}$$\n");
    let mut click = |is_on_number: bool, share: f32| {
        set_note(&mut vault, &note);
        let formula = formula(&mut vault, source);
        let bounds = if is_on_number {
            number(&mut vault)
        } else {
            formula
        };
        let x = bounds.left() + bounds.size.width * share;
        let place = point(x, formula.center().y);
        vault.cx.simulate_click(place, Modifiers::default());
        draw(&mut vault);
        vault.editor.update(vault.cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            editor.selections.newest::<MultiBufferOffset>(&map).head().0
        })
    };
    let seven = note.find('7').expect("the number");
    assert_eq!(click(true, 0.45), seven);
    assert_eq!(click(true, 0.55), seven + 1);
    // Beside the formula it is still the formula that is meant.
    let behind_b = note.find('b').expect("the last letter") + 1;
    assert_eq!(click(false, 0.98), behind_b);
    assert_eq!(click(false, 2.5), behind_b);
}

#[gpui::test]
async fn test_a_number_stays_while_its_formula_is_written(cx: &mut TestAppContext) {
    let mut vault = open(cx, "Text\n").await;
    set_note(&mut vault, "Text\n\n$$a = b \\tag{7}$$\n");
    let editor = vault.editor.clone();
    for text in ["", r"\frac{"] {
        editor.update_in(vault.cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([Point::new(2, 2)..Point::new(2, 2)]);
            });
            editor.insert(text, window, cx);
        });
        draw(&mut vault);
        assert_near(number(&mut vault).right(), px(COLUMN.1), text);
    }
    let unfinished = bounds(&mut vault, "mdlp-math-unfinished");
    assert_near(unfinished.center().x, px(450.), "the column");
}
