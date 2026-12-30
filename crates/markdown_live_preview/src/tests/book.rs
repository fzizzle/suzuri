//! Derivations set like a page of a book.

use super::heights::places;
use super::note_files::Vault;
use super::reading_behaviour::{active, frames, open_result, press, read, switch};
use super::*;
use crate::page::{
    ThingKind, bounds_of, formulas_on_page, thing_at, thing_containing, thing_nearest,
};
use crate::reading::{
    book::testing::{TestStep, steps},
    test_screens,
};
use gpui::{Modifiers, point, px, size};

/// Six steps, one of them with a formula that is too wide to stand beside its reason, and a result.
pub(super) const EXERCISE: &str = indoc::indoc! {r"
    # A loaded shelf

    A shelf is held at the wall and carries a load at its free end.

    ## Part a

    The shelf has the length $L$ and is as wide everywhere.

    **Step 1.** Take the moment of the load about the wall.

    $$
    M = F L
    $$

    **Step 2, find the second moment.** Insert the sides $b$ and $h$:

    $$
    I_z = \frac{b h^3}{12} = \frac{0.040 \times 0.060^3}{12}
    $$

    **Step 3.** The outer fibre is half the height away:

    $$
    c = \frac{h}{2}
    $$

    **Step 4.** Insert all three into the bending formula.

    $$
    \sigma = \frac{M c}{I_z} = \frac{1200 \times 0.030}{7.2 \times 10^{-7}} = 5.0 \times 10^{7} + 1.0 \times 10^{3} + 2.0 \times 10^{2} = 50 + 0.0010 + 0.00020 + 0.00003
    $$

    **Step 5.** Compare it with the yield stress.

    $$
    n = \frac{\sigma_y}{\sigma}
    $$

    **Step 6.** This is the factor that is left:

    $$
    \boxed{n = 4.7}
    $$

    ## Part b

    What follows is one thought after the other.

    Start from the curvature:
    $$
    E I \frac{d^2 w}{dx^2} = F (L - x)
    $$
    The load is constant.
    $$
    E I \frac{dw}{dx} = F \left( L x - \frac{x^2}{2} \right)
    $$

    That is all there is to it.
"};

/// Low formulas with reasons of a few lines, where the reasons beside them would be higher.
const LOW: &str = indoc::indoc! {r"
    # Low

    ## One

    Collect everything that has the first unknown in it on the left side of the equals sign:

    $$
    a = b
    $$

    Collect everything that has the second unknown in it on the left side of the equals sign:

    $$
    c = d
    $$

    Collect everything that has the third unknown in it on the left side, where nothing else is left:

    $$
    \begin{aligned}
    e &= f + g \\
      &= h
    \end{aligned}
    $$

    ## End
"};

async fn open<'a>(cx: &'a mut TestAppContext, note: &str, width: f32) -> Vault<'a> {
    let mut vault = read(cx, &[("Note.md", note), ("Other.md", "words\n")], "Note.md").await;
    vault.cx.simulate_resize(size(px(width), px(900.)));
    switch(&mut vault);
    frames(&mut vault);
    vault
}

pub(super) fn set(vault: &mut Vault, is_book: bool) {
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |content| {
                content
                    .markdown_live_preview
                    .get_or_insert_default()
                    .reading
                    .get_or_insert_default()
                    .set_like_a_book = Some(is_book);
            });
        });
    });
    frames(vault);
}

fn set_steps(vault: &mut Vault) -> Vec<TestStep> {
    active(vault).read_with(vault.cx, steps)
}

fn anchors(vault: &mut Vault, text: &str) -> Range<Anchor> {
    active(vault).read_with(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let start = snapshot.text().find(text).expect("it is in the note");
        snapshot.anchor_after(MultiBufferOffset(start))
            ..snapshot.anchor_before(MultiBufferOffset(start + text.len()))
    })
}

/// Where the paragraph or formula with this text is drawn.
pub(super) fn place_of(vault: &mut Vault, text: &str) -> gpui::Bounds<Pixels> {
    let range = anchors(vault, text);
    let editor = active(vault);
    vault.cx.update(|_, cx| {
        let thing = thing_containing(&editor, range, cx).expect("a thing");
        bounds_of(&editor, &thing, cx).unwrap_or_else(|| panic!("{text} is not drawn"))
    })
}

fn number_of_screens(vault: &mut Vault) -> usize {
    active(vault).update_in(vault.cx, |editor, window, cx| {
        test_screens(editor, window, cx).len()
    })
}

#[gpui::test]
async fn test_what_is_a_step(cx: &mut TestAppContext) {
    let formula = |sides: &str| format!("\n\n$$\n{sides}\n$$\n\n");
    // Each stands between two steps, so that it would be set if it were one.
    let is_step = |reason: &str| (format!("{reason}{}", formula("x = \\frac{a}{b}")), true);
    let is_none = |reason: &str| (format!("{reason}{}", formula("x = \\frac{a}{b}")), false);
    let cases = [
        is_step("Divide both sides by $b$."),
        is_step("With the load $F$,"),
        is_step("Diviser les deux côtés par $b$."),
        is_step("Éliminer $b$."),
        is_step("On divise par $b$."),
        is_step("**Step 2.** Nothing is lost here."),
        is_step("**Step 2, solve for $x$.** Nothing is lost here:"),
        (
            String::from("Nothing is lost here.\n$$\nx = 1\n$$\n\n"),
            true,
        ),
        is_none("Nothing is lost here."),
        is_none("Rien ne se perd ici."),
        is_none("On the left nothing changes."),
        is_none("**A moment** is a force times its lever:"),
        is_none("Divide by $b$. The rest is as it was before, which is good to know."),
        is_none("- Divide both sides by $b$:"),
        is_none("![A picture](picture.png)"),
        is_none("Is it so?"),
        is_none("Divide both sides:\n\n---"),
        is_none(&format!("Divide {}:", "again and again ".repeat(10))),
        (format!("Divide both sides:{}", formula("a + b")), false),
        (
            format!("Divide both sides:{}", formula("x = \\frac{a}")),
            false,
        ),
    ];
    let mut note = String::from("# Steps\n\n");
    let mut expected = Vec::new();
    for (case, is_step) in &cases {
        let start = note.matches('\n').count();
        note += "Multiply by two:\n\n$$\ny = \\frac{1}{2}\n$$\n\n";
        note += case;
        note += "Subtract one:\n\n$$\nz = \\frac{3}{2}\n$$\n\n## Next\n\n";
        let line = start
            + 6
            + case[..case.find("$$").expect("a formula")]
                .matches('\n')
                .count();
        expected.push((case.clone(), line as u32, *is_step));
    }
    let mut vault = open(cx, &note, 1400.).await;
    let set = set_steps(&mut vault);
    for (case, line, is_step) in expected {
        let found = set.iter().any(|step| step.line == line);
        assert_eq!(found, is_step, "{case}");
    }
    active(&mut vault).read_with(vault.cx, |editor, cx| assert_eq!(editor.text(cx), note));
}

#[gpui::test]
async fn test_the_signs_of_a_derivation_are_under_each_other(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    let set = set_steps(&mut vault);
    let lines = set.iter().map(|step| step.form).collect::<Vec<_>>();
    assert_eq!(set.len(), 8, "{lines:?}");
    assert!(
        lines.iter().filter(|form| **form == "beside").count() >= 6,
        "{lines:?}"
    );
    for part in [&set[..6], &set[6..]] {
        for step in part {
            let axis = step.axis.zip(part[0].axis);
            let is_same = axis.is_some_and(|(axis, first)| (axis - first).abs() < 0.6);
            assert!(is_same, "{part:?}");
        }
    }
    // The fourth is cut before a sign, and the result has no box.
    let cut = set[3].drawn.clone().expect("it is cut");
    assert!(cut.contains(r"\\ &="), "{cut}");
    assert_eq!(set[5].drawn.as_deref().map(str::trim), Some("n = 4.7"));
    assert!(set[5].scale > 1.1, "{:?}", set[5]);

    // The reason is on the line of its formula, to the right of it.
    for (reason, formula) in [
        ("The outer fibre", r"c = \frac{h}{2}"),
        ("Insert the sides", r"I_z = \frac{b h^3}{12}"),
        ("Start from the curvature", r"E I \frac{d^2 w}"),
    ] {
        let formula = place_of(&mut vault, formula);
        let reason = place_of(&mut vault, reason);
        assert!(reason.left() > formula.right(), "{reason:?} {formula:?}");
        assert!(
            reason.top() < formula.bottom() && formula.top() < reason.bottom(),
            "{reason:?} {formula:?}"
        );
    }
}

/// At several widths, part by part, and by the screens it takes.
async fn assert_no_part_is_higher(cx: &mut TestAppContext, note: &str) {
    let mut vault = open(cx, note, 1400.).await;
    for width in [1400., 900., 620., 420.] {
        vault.cx.simulate_resize(size(px(width), px(900.)));
        set(&mut vault, false);
        let before = places(&mut vault);
        let screens_before = number_of_screens(&mut vault);
        set(&mut vault, true);
        let after = places(&mut vault);
        let screens = number_of_screens(&mut vault);
        for (part, (before, after)) in before.windows(2).zip(after.windows(2)).enumerate() {
            assert!(
                after[1] - after[0] <= before[1] - before[0] + 0.05,
                "part {part} at {width}: {after:?}, before {before:?}"
            );
        }
        assert!(screens <= screens_before, "{screens} at {width}");
        // Nothing was guessed wrong before it was drawn.
        for _ in 0..4 {
            press(&mut vault, "space");
        }
        for (known, drawn) in after.into_iter().zip(places(&mut vault)) {
            assert!(
                (known - drawn).abs() < 0.05,
                "{known} was {drawn} at {width}"
            );
        }
    }
}

#[gpui::test]
async fn test_no_part_of_an_exercise_is_higher(cx: &mut TestAppContext) {
    assert_no_part_is_higher(cx, EXERCISE).await;
}

#[gpui::test]
async fn test_an_exercise_takes_fewer_screens(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    let mut both = Vec::new();
    for height in [400., 500., 600., 700., 800., 900., 1000.] {
        vault.cx.simulate_resize(size(px(1400.), px(height)));
        set(&mut vault, false);
        let before = number_of_screens(&mut vault);
        set(&mut vault, true);
        both.push((before, number_of_screens(&mut vault)));
    }
    assert!(
        both.iter().all(|(before, after)| after <= before),
        "{both:?}"
    );
    let fewer = both.iter().filter(|(before, after)| after < before);
    assert!(fewer.count() >= 3, "{both:?}");
}

#[gpui::test]
async fn test_low_formulas_are_no_higher(cx: &mut TestAppContext) {
    assert_no_part_is_higher(cx, LOW).await;
}

#[gpui::test]
async fn test_a_course_without_steps_is_no_higher(cx: &mut TestAppContext) {
    assert_no_part_is_higher(cx, &super::heights::course(1, true)).await;
}

#[gpui::test]
async fn test_a_formula_beside_its_reason_is_found_where_it_is_drawn(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    let editor = active(&mut vault);
    let formula = place_of(&mut vault, r"c = \frac{h}{2}");
    let reason = place_of(&mut vault, "The outer fibre");
    let found = |position: gpui::Point<Pixels>, vault: &mut Vault| {
        vault.cx.update(|_, cx| {
            let thing = thing_at(&editor, position, cx).expect("a thing");
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            let text: String = snapshot.text_for_range(thing.range).collect();
            (thing.kind, text)
        })
    };
    let (kind, text) = found(formula.center(), &mut vault);
    assert_eq!(kind, ThingKind::Formula);
    assert!(text.contains(r"c = \frac{h}{2}"), "{text}");
    let (kind, text) = found(reason.center(), &mut vault);
    assert_eq!(kind, ThingKind::Text);
    assert!(text.contains("The outer fibre"), "{text}");
    let nearest = vault.cx.update(|_, cx| {
        thing_nearest(&editor, formula.center().y, cx)
            .expect("a thing")
            .kind
    });
    assert_eq!(nearest, ThingKind::Formula);

    // A press goes to what is under it.
    let cursor = |vault: &mut Vault| {
        active(vault).read_with(vault.cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let head = editor.selections.newest_anchor().head();
            let row = head.to_point(&snapshot).row;
            let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
            snapshot
                .text_for_range(Point::new(row, 0)..end)
                .collect::<String>()
        })
    };
    vault.cx.simulate_click(formula.center(), Modifiers::none());
    frames(&mut vault);
    assert_eq!(cursor(&mut vault), "$$");
    vault.cx.simulate_click(reason.center(), Modifiers::none());
    frames(&mut vault);
    assert!(cursor(&mut vault).contains("The outer fibre"));

    // From the reason to the next one: what is copied is what is written.
    let next = place_of(&mut vault, "Insert all three");
    let from = point(reason.left() + px(1.), reason.top() + px(8.));
    let to = point(next.left() + px(1.), next.top() + px(8.));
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
    press(
        &mut vault,
        if cfg!(target_os = "macos") {
            "cmd-c"
        } else {
            "ctrl-c"
        },
    );
    let copied = vault.cx.read_from_clipboard().and_then(|item| item.text());
    let copied = copied.expect("something is copied");
    assert!(EXERCISE.contains(copied.trim()), "{copied:?}");
    assert!(
        copied.contains("half the height away:\n\n$$\nc = \\frac{h}{2}\n$$"),
        "{copied:?}"
    );
}

/// The block of a formula begins below its reason, and so below the window when only the first line
/// of that is in it.
#[gpui::test]
async fn test_a_formula_is_drawn_when_its_reason_begins_at_the_bottom(cx: &mut TestAppContext) {
    let more = "More.\n\n".repeat(60);
    let note = format!("{more}{EXERCISE}\n{more}");
    let mut vault = open(cx, &note, 1400.).await;
    let reason = anchors(&mut vault, "**Step 5.").start;
    active(&mut vault).update_in(vault.cx, |editor, _, cx| {
        let bottom = editor.last_bounds().expect("it is drawn").bottom();
        editor.scroll_text_to_window_y(reason, bottom - px(12.), cx);
    });
    frames(&mut vault);
    let bottom = active(&mut vault).read_with(vault.cx, |editor, _| {
        editor.last_bounds().expect("it is drawn").bottom()
    });
    let formula = place_of(&mut vault, r"n = \frac{\sigma_y}");
    assert!(formula.top() < bottom, "{formula:?} in {bottom:?}");
}

#[gpui::test]
async fn test_a_result_of_a_search_is_marked_on_a_step(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    for words in ["outer fibre", r"\frac{h}{2}"] {
        press(&mut vault, "ctrl-home");
        open_result(&mut vault, "Note.md", words).await;
        let place = place_of(&mut vault, words);
        let editor = active(&mut vault);
        let window = editor.read_with(vault.cx, |editor, _| *editor.last_bounds().expect("drawn"));
        assert!(window.contains(&place.center()), "{words} at {place:?}");
        if words.starts_with('\\') {
            let mark = vault.cx.debug_bounds("mdlp-found").expect("it is marked");
            assert!(mark.contains(&place.center()), "{mark:?} for {place:?}");
        }
    }
}

#[gpui::test]
async fn test_the_sheet_shows_a_reason_and_then_its_formula(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    let whole = place_of(&mut vault, r"M = F L");
    press(&mut vault, "f7");
    let mut seen = Vec::new();
    let mut stood = Vec::new();
    for _ in 0..14 {
        press(&mut vault, "down");
        let editor = active(&mut vault);
        let shown = [
            "about the wall.",
            r"M = F L",
            "Insert the sides",
            r"I_z = \frac{b h^3}{12}",
        ]
        .map(|text| {
            let range = anchors(&mut vault, text);
            let place = vault.cx.update(|_, cx| {
                let thing = thing_containing(&editor, range, cx)?;
                bounds_of(&editor, &thing, cx)
            });
            if text == r"M = F L" {
                stood.extend(place);
            }
            place.is_some()
        });
        if seen.last() != Some(&shown) {
            seen.push(shown);
        }
    }
    assert_eq!(
        seen,
        [
            [false; 4],
            [true, false, false, false],
            [true, true, false, false],
            [true, true, true, false],
            [true; 4],
        ]
    );
    assert!(stood.iter().all(|place| place.left() == whole.left()));
    assert!(stood.iter().all(|place| place.size == whole.size));
}

#[gpui::test]
async fn test_a_narrow_page_has_the_reasons_above(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 480.).await;
    let set = set_steps(&mut vault);
    assert!(set.len() >= 6, "{set:?}");
    assert!(set.iter().all(|step| step.form == "under"), "{set:?}");
    let reason = place_of(&mut vault, "about the wall.");
    let formula = place_of(&mut vault, "M = F L");
    assert!(reason.bottom() <= formula.top(), "{reason:?} {formula:?}");
}

#[gpui::test]
async fn test_editing_and_back(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    let before = set_steps(&mut vault);
    switch(&mut vault);
    assert_eq!(set_steps(&mut vault), []);
    let editor = active(&mut vault);
    editor.update_in(vault.cx, |editor, window, cx| {
        // Nothing stands in while the note is written.
        let map = editor.display_snapshot(cx);
        assert!(!map.text().contains("     "), "{}", map.text());
        let start = EXERCISE.find("c = ").expect("in the note");
        let range = MultiBufferOffset(start)..MultiBufferOffset(start + 1);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([range])
        });
        editor.insert("a + c", window, cx);
    });
    frames(&mut vault);
    switch(&mut vault);
    frames(&mut vault);
    let after = set_steps(&mut vault);
    assert_eq!(after.len(), before.len());
    assert!(after[0].axis > before[0].axis, "it has moved: {after:?}");
    assert!(after.iter().take(6).all(|step| step.axis.is_some()));

    switch(&mut vault);
    editor.update_in(vault.cx, |editor, window, cx| {
        editor.undo(&Default::default(), window, cx)
    });
    switch(&mut vault);
    set(&mut vault, false);
    assert_eq!(set_steps(&mut vault), []);
    set(&mut vault, true);
    assert_eq!(set_steps(&mut vault), before);
}

/// The line that is read stays at its height when the note is written, and when it is read again.
#[gpui::test]
async fn test_the_line_that_is_read_stays(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        &format!("{EXERCISE}\n{}", "More.\n\n".repeat(60)),
        1400.,
    )
    .await;
    for scrolled in [6., 14., 20.] {
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            let row = editor.display_snapshot(cx).row_for_visual_y(scrolled);
            editor.set_scroll_position(gpui::point(0., row), window, cx);
        });
        frames(&mut vault);
        let editor = active(&mut vault);
        let read = editor.update_in(vault.cx, |editor, window, cx| {
            crate::reading::first_text_on_screen(editor, window, cx).expect("a page")
        });
        switch(&mut vault);
        let y = editor.update_in(vault.cx, |editor, window, cx| {
            crate::reading::screen_y(editor, read.0, window, cx).expect("it is there")
        });
        assert!((y.start - read.1).abs() < px(1.5), "{y:?} for {read:?}");
        switch(&mut vault);
        let y = editor.update_in(vault.cx, |editor, window, cx| {
            crate::reading::screen_y(editor, read.0, window, cx).expect("it is there")
        });
        assert!((y.start - read.1).abs() < px(1.5), "{y:?} for {read:?}");
    }
}

/// Shows the note as it is before its formulas are typeset, until `act` is over.
fn before_typeset<R>(vault: &mut Vault, act: impl FnOnce(&mut Vault) -> R) -> R {
    let editor = active(vault);
    let typeset = vault.cx.update(|_, cx| {
        let cache = cx.global_mut::<MathCache>();
        let pending = cache.entries.keys().cloned();
        let pending = pending.map(|key| (key, MathEntry::Pending)).collect();
        std::mem::replace(&mut cache.entries, pending)
    });
    editor.update(vault.cx, |editor, cx| {
        let addon = editor.addon_mut::<LivePreviewAddon>().expect("a note");
        addon.reading.book = Default::default();
        apply_decorations(editor, cx);
    });
    frames(vault);
    // A result has no box from the start.
    assert!(set_steps(vault).iter().all(|step| step.form == "middle"));
    let result = act(vault);
    // Not from within an update of the window, as there.
    vault.cx.cx.update(|cx| finish_math_batch(typeset, cx));
    frames(vault);
    result
}

/// The page changes once after it was opened, when all its formulas are typeset.
#[gpui::test]
async fn test_the_line_at_the_top_stays_when_the_steps_are_set(cx: &mut TestAppContext) {
    let note = format!("{EXERCISE}\n{}", "More.\n\n".repeat(60));
    let mut vault = open(cx, &note, 1400.).await;
    let editor = active(&mut vault);
    for scrolled in [0., 6., 11., 14., 17.7, 20., 25., 31.4] {
        let read = before_typeset(&mut vault, |vault| {
            editor.update_in(vault.cx, |editor, window, cx| {
                let row = editor.display_snapshot(cx).row_for_visual_y(scrolled);
                editor.set_scroll_position(gpui::point(0., row), window, cx);
            });
            frames(vault);
            editor.update_in(vault.cx, |editor, window, cx| {
                crate::reading::first_text_on_screen(editor, window, cx).expect("a page")
            })
        });
        assert_eq!(set_steps(&mut vault).len(), 8);
        let y = editor.update_in(vault.cx, |editor, window, cx| {
            crate::reading::screen_y(editor, read.0, window, cx).expect("it is there")
        });
        assert!(
            (y.start - read.1).abs() < px(1.5),
            "{y:?} for {read:?} at {scrolled}"
        );
    }
}

/// Neither how a formula is written nor how it is drawn is typeset again when the note goes from
/// one look to the other.
#[gpui::test]
async fn test_switching_typesets_nothing(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    let before = set_steps(&mut vault);
    let drawn = |vault: &mut Vault| {
        vault.cx.update(|_, cx| {
            let cache = cx.global::<MathCache>();
            let entries = cache.entries.iter().filter_map(|(key, entry)| match entry {
                MathEntry::Ready { ink, .. } if cache.readers.contains_key(key) => Some((
                    key.source.clone(),
                    Arc::as_ptr(ink.text_svg()) as *const u8 as usize,
                )),
                _ => None,
            });
            entries.collect::<HashMap<_, _>>()
        })
    };
    // Once in each look, everything is there.
    switch(&mut vault);
    let written = drawn(&mut vault);
    switch(&mut vault);
    let known = drawn(&mut vault);
    let cut = before[3].drawn.clone().expect("it is cut");
    assert!(written.contains_key(&cut) && written.contains_key("\n\\boxed{n = 4.7}\n"));
    assert_eq!(known, written);
    switch(&mut vault);
    assert_eq!(drawn(&mut vault), known);
    switch(&mut vault);
    assert_eq!(drawn(&mut vault), known);
    assert_eq!(set_steps(&mut vault), before);
}

/// A box around a part says which part is the result. The frame stays, and nothing is larger.
#[gpui::test]
async fn test_a_box_around_a_part_keeps_its_frame(cx: &mut TestAppContext) {
    let result = r"\boxed{n = 4.7}";
    let mut vault = open(cx, EXERCISE, 1400.).await;
    let whole = set_steps(&mut vault);
    let whole = &whole[5];
    assert!(whole.scale > 1. && whole.drawn.is_some());
    for (part, is_part) in [
        (r"\boxed{n = 4.7}, \quad k = 2", true),
        (r"n = \boxed{4.7}", true),
        (r"\boxed{n = 4.7}.", false),
    ] {
        let note = EXERCISE.replace(result, part);
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            editor.set_text(note, window, cx);
        });
        frames(&mut vault);
        let steps = set_steps(&mut vault);
        let step = &steps[5];
        assert_eq!(step.form, whole.form, "{part}");
        assert_eq!(
            (step.scale == 1., step.drawn.is_none()),
            (is_part, is_part),
            "{part}"
        );
        let ink = vault.cx.update(|_, cx| {
            let cache = cx.global::<MathCache>();
            let of = |source: &str| format!("\n{source}\n").into();
            let source = step.drawn.clone().unwrap_or_else(|| of(part));
            let entry = cache.entries.get(&MathKey {
                source,
                style: MathStyle::Display,
            });
            match entry {
                Some(MathEntry::Ready { ink, .. }) => ink.clone(),
                _ => panic!("{part} is not drawn"),
            }
        });
        assert_eq!(ink.has_frame(), is_part, "{part}");
    }
}

/// Two em from the formula, level with its row, and never in the words of a reason.
#[gpui::test]
async fn test_a_number_is_at_the_edge_whatever_the_form_is(cx: &mut TestAppContext) {
    let cut = r"+ 0.00020 + 0.00003";
    // Short enough to leave room for a number on their line.
    let exercise = [
        (
            "Take the moment of the load about the wall.",
            "Take moments.",
        ),
        ("Insert all three into the bending formula.", "Insert them."),
        ("This is the factor that is left:", "It is safe:"),
    ]
    .iter()
    .fold(EXERCISE.to_string(), |note, (long, short)| {
        assert!(note.contains(long));
        note.replace(long, short)
    });
    let mut vault = open(cx, &exercise, 1400.).await;
    for (width, step, last_words, form) in [
        (1400., 0, "M = F L", "beside"),
        (1400., 3, cut, "beside"),
        (1400., 5, r"\boxed{n = 4.7}", "beside"),
        (480., 0, "M = F L", "under"),
    ] {
        let what = format!("{last_words} at {width}");
        vault.cx.simulate_resize(size(px(width), px(900.)));
        let show = |note: &str, vault: &mut Vault| {
            active(vault).update_in(vault.cx, |editor, window, cx| {
                editor.set_text(note, window, cx);
                editor.set_scroll_position(point(0., 0.), window, cx);
            });
            frames(vault);
            set_steps(vault)
        };
        let before = show(&exercise, &mut vault);
        let numbered = format!(r"{last_words} \tag{{7}}");
        assert_eq!(exercise.matches(last_words).count(), 1);
        let note = exercise.replace(last_words, &numbered);
        let after = show(&note, &mut vault);
        assert_eq!(after[step].form, form, "{what}");
        for (index, (before, after)) in before.iter().zip(&after).enumerate() {
            assert_eq!(
                (before.form, before.axis),
                (after.form, after.axis),
                "{what}"
            );
            if index == step && last_words.contains(r"\boxed") {
                assert!(before.drawn.is_some() && after.drawn.is_none(), "{what}");
            } else {
                assert_eq!(before.drawn.is_some(), after.drawn.is_some(), "{what}");
            }
        }

        let range = anchors(&mut vault, &numbered);
        let editor = active(&mut vault);
        editor.update_in(vault.cx, |editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let row = range.start.to_display_point(&map).row();
            let top = (f64::from(row.0) - 6.).max(0.);
            editor.set_scroll_position(point(0., top), window, cx);
        });
        frames(&mut vault);
        let formula = formula_with(&mut vault, r"\tag{7}");
        let number = vault.cx.debug_bounds("mdlp-math-number").expect(&what);
        let em = formula.picture.size.width / formula.width_em;
        let scale = after[step].scale;
        // A cut formula has the number beside its last row only.
        let pieces = {
            let theme = math_render::MathTheme {
                text_color: gpui::black(),
                font_size: 64.,
            };
            math_render::cut(&formula.source, MathStyle::Display, &theme, &[]).expect(&what)
        };
        let last_row = pieces.rows.last().map_or(0., |row| row.top_em);
        let right_em = pieces
            .signs
            .iter()
            .filter(|sign| sign.area.bottom_em > last_row)
            .fold(0., |right: f32, sign| right.max(sign.area.right_em));
        let end = formula.picture.left() + em * right_em;
        assert!(
            number.left() - end > em * (1.8 / scale),
            "{what}: {number:?} {formula:?}"
        );
        if let Some(drawn) = &formula.redrawn {
            assert_eq!(drawn.source.matches(r"\tag{7}").count(), 1, "{what}");
        }
        let is_cut = last_words == cut;
        assert_eq!(
            formula.source.contains(r"\\"),
            is_cut,
            "{what}: {}",
            formula.source
        );
        if is_cut {
            let last_row = formula.source.rsplit(r"\\").next();
            assert!(
                last_row.is_some_and(|row| row.contains(r"\tag{7}")),
                "{what}"
            );
        }
        // As level as in the picture that has them side by side.
        let baseline = vault.cx.update(|_, cx| {
            let key = MathKey {
                source: formula.source.clone(),
                style: MathStyle::Display,
            };
            match cx.global::<MathCache>().entries.get(&key) {
                Some(MathEntry::Ready { numbers, .. }) => numbers.expect(&what).baseline_em,
                _ => panic!("{what} is not typeset"),
            }
        });
        let of_formula = formula.picture.top() + em * baseline;
        let of_number = number.top() + em * (baseline / scale);
        assert!(
            (of_formula - of_number).abs() < px(1.),
            "{what}: {of_formula} {of_number}"
        );

        // The edge is where that of a formula is that is no step.
        set(&mut vault, false);
        let plain = vault.cx.debug_bounds("mdlp-math-number").expect(&what);
        assert!(
            (plain.right() - number.right()).abs() < px(1.),
            "{what}: {plain:?} {number:?}"
        );
        set(&mut vault, true);
    }

    // Beside these words there is no room for it.
    vault.cx.simulate_resize(size(px(1400.), px(900.)));
    let numbered = EXERCISE.replace("M = F L", r"M = F L \tag{7}");
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        editor.set_text(numbered, window, cx);
    });
    frames(&mut vault);
    let set = set_steps(&mut vault);
    assert_eq!([set[0].form, set[1].form], ["under", "beside"]);
}

fn formula_with(vault: &mut Vault, text: &str) -> crate::page::FormulaOnPage {
    let editor = active(vault);
    let formulas = vault.cx.update(|_, cx| formulas_on_page(&editor, cx));
    let mut formulas = formulas.into_iter();
    formulas
        .find(|formula| formula.written.contains(text))
        .unwrap_or_else(|| panic!("{text} is not drawn"))
}

/// However many rows are drawn: a sheet uncovers it at once, and whoever draws it again learns
/// where the signs of the note are.
#[gpui::test]
async fn test_a_cut_formula_is_one_row_of_the_note(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    let editor = active(&mut vault);
    let cut = formula_with(&mut vault, r"\sigma = \frac{M c}");
    assert!(cut.source.contains(r"\\"), "{}", cut.source);
    assert!(cut.rows.is_empty() && cut.rows_shown == 0, "{cut:?}");
    let drawn = cut.redrawn.expect("where its signs are");
    let last = cut.written.rfind("0.00003").expect("it is in the note");
    let places = drawn.places_of(&(last..last + "0.00003".len()));
    let texts = places.iter().map(|place| &drawn.source[place.clone()]);
    assert_eq!(texts.collect::<Vec<_>>(), ["0.00003"]);

    let is_drawn = |text: &str, vault: &mut Vault| {
        let range = anchors(vault, text);
        vault.cx.update(|_, cx| {
            thing_containing(&editor, range, cx)
                .and_then(|thing| bounds_of(&editor, &thing, cx))
                .map(|bounds| bounds.size)
        })
    };
    press(&mut vault, "f7");
    let mut seen = Vec::new();
    for _ in 0..12 {
        press(&mut vault, "down");
        if is_drawn("Compare it with", &mut vault).is_some() {
            break;
        }
        if is_drawn("Insert all three", &mut vault).is_some() {
            seen.push(is_drawn(r"\sigma = \frac{M c}", &mut vault));
        }
    }
    assert_eq!(seen, [None, Some(cut.picture.size)]);
}

/// A layer has a formula typeset while the page stands in the middle of a tall callout, and then
/// one is typeset that makes the note above longer. No frame shows the page elsewhere.
#[gpui::test]
async fn test_no_frame_jumps_when_formulas_are_typeset(cx: &mut TestAppContext) {
    let lines = |what: &str, before: &str| {
        (0..40)
            .map(|line| format!("{before}The {what} has a line {line}.\n{before}\n"))
            .collect::<String>()
    };
    let note = format!(
        "# Pipes\n\n{}> [!note] Tall\n{}\n{}",
        lines("start", ""),
        lines("box", "> "),
        lines("end", ""),
    );
    let mut vault = open(cx, &note, 1000.).await;
    let editor = active(&mut vault);
    let callout = anchors(&mut vault, "[!note] Tall");
    editor.update_in(vault.cx, |editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let row = callout.start.to_display_point(&map).row();
        editor.set_scroll_position(point(0., f64::from(row.0) + 30.), window, cx);
    });
    frames(&mut vault);
    let place = |vault: &mut Vault| {
        let lines = (0..40).map(|line| format!("The box has a line {line}."));
        lines
            .filter_map(|line| {
                let range = anchors(vault, &line);
                let editor = active(vault);
                vault.cx.update(|_, cx| {
                    let thing = thing_containing(&editor, range, cx)?;
                    Some(bounds_of(&editor, &thing, cx)?.bottom())
                })
            })
            .nth(3)
    };
    let before = place(&mut vault).expect("the line is drawn");
    let above = anchors(&mut vault, "The start has a line 3.");
    for is_longer in [false, true] {
        if is_longer {
            // Not from inside the window, as when a formula was typeset.
            TestAppContext::update(vault.cx, |cx| {
                crate::reading::hold_page(&editor, cx, |editor, cx| {
                    let block = BlockProperties {
                        placement: BlockPlacement::Above(above.start),
                        height: Some(4),
                        style: BlockStyle::Fixed,
                        render: Arc::new(|_| gpui::Empty.into_any_element()),
                        priority: 0,
                    };
                    editor.insert_blocks([block], None, cx);
                });
            });
        } else {
            editor.update(vault.cx, |editor, cx| {
                let latex = r"\frac{a}{b}".into();
                crate::formula_text::set_layer_formulas(
                    editor,
                    crate::page_layer::LayerOwner::Voice,
                    &[],
                    &[latex],
                    cx,
                );
            });
        }
        for frame_number in 0..12 {
            vault.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            let now = place(&mut vault).expect("the line is drawn");
            assert!(
                (now - before).abs() <= px(1.),
                "{is_longer}, frame {frame_number}: {now}, not {before}"
            );
            vault.cx.update(|window, cx| window.simulate_next_frame(cx));
        }
    }
}

/// Formulas are typeset, and before the page has settled text comes in above the line in the middle
/// that nobody wrote here. That line stays, and not the one at the top.
#[gpui::test]
async fn test_text_that_comes_in_while_the_page_is_held_moves_no_line(cx: &mut TestAppContext) {
    let lines = (0..80).map(|line| format!("The note has a line {line}.\n\n"));
    let note = format!("# Pipes\n\n{}", lines.collect::<String>());
    let mut vault = open(cx, &note, 1000.).await;
    let editor = active(&mut vault);
    editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(point(0., 40.), window, cx);
    });
    frames(&mut vault);
    let y_of = |line: usize, vault: &mut Vault| {
        let range = anchors(vault, &format!("The note has a line {line}."));
        vault.cx.update(|_, cx| {
            let thing = thing_containing(&editor, range, cx)?;
            Some(bounds_of(&editor, &thing, cx)?.center().y)
        })
    };
    let middle = editor.read_with(vault.cx, |editor, _| {
        editor.last_bounds().expect("it is drawn").center().y
    });
    let drawn = (0..80).filter_map(|line| Some((line, y_of(line, &mut vault)?)));
    let mut drawn = drawn.collect::<Vec<_>>();
    drawn.sort_by_key(|(_, y)| (y.as_f32() - middle.as_f32()).abs() as u32);
    let (line, before) = drawn[0];

    let start = anchors(&mut vault, "The note has a line 3.").start;
    TestAppContext::update(vault.cx, |cx| {
        crate::reading::hold_page(&editor, cx, |editor, cx| {
            let block = BlockProperties {
                placement: BlockPlacement::Above(start),
                height: Some(4),
                style: BlockStyle::Fixed,
                render: Arc::new(|_| gpui::Empty.into_any_element()),
                priority: 0,
            };
            editor.insert_blocks([block], None, cx);
        });
    });
    let above = anchors(&mut vault, &format!("The note has a line {}.", line - 2)).start;
    editor.update(vault.cx, |editor, cx| {
        editor.hold_line(false, cx);
        editor.buffer().update(cx, |buffer, cx| {
            buffer.edit([(above..above, "One.\n\nTwo.\n\nThree.\n\n")], None, cx);
        });
    });
    for frame_number in 0..12 {
        vault.cx.run_until_parked();
        vault.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let now = y_of(line, &mut vault).expect("the line is drawn");
        assert!(
            (now - before).abs() <= px(1.),
            "frame {frame_number}: {now}, not {before}"
        );
        vault.cx.update(|window, cx| window.simulate_next_frame(cx));
    }
}

fn keep_off_page(vault: &mut Vault, hidden: &[&str]) {
    let hidden = hidden.iter().map(|text| anchors(vault, text)).collect();
    let editor = active(vault);
    vault.cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            crate::lay_cover(
                editor,
                crate::CoverOf::Exam,
                crate::Cover::parts(hidden, vec![]),
                window,
                cx,
            )
        });
    });
    frames(vault);
}

/// An exam keeps a part of the note off the page. No picture is drawn for a formula in it, cut or
/// not, and what stands beside it has no formula drawn up beside itself either.
#[gpui::test]
async fn test_what_is_kept_off_the_page_is_no_step(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    vault.cx.simulate_resize(size(px(1400.), px(1600.)));
    frames(&mut vault);
    let editor = active(&mut vault);
    let drawn = |vault: &mut Vault| {
        let formulas = vault.cx.update(|_, cx| formulas_on_page(&editor, cx));
        let formulas = formulas.into_iter();
        formulas
            .map(|formula| (formula.written.to_string(), formula.picture))
            .collect::<Vec<_>>()
    };
    let before = drawn(&mut vault);
    let steps = set_steps(&mut vault);
    let wide = EXERCISE.lines().find(|line| line.starts_with(r"\sigma ="));
    let wide = wide.expect("the formula that is cut");
    let fourth = before
        .iter()
        .position(|(written, _)| written.trim() == wide);
    let fourth = fourth.expect("it is drawn");

    // Only the formula, only its reason, and both of them.
    let formula = format!("$$\n{wide}\n$$");
    let reason = "**Step 4.** Insert all three into the bending formula.";
    for hidden in [vec![formula.as_str()], vec![reason], vec![reason, &formula]] {
        keep_off_page(&mut vault, &hidden);
        let is_hidden = hidden.contains(&formula.as_str());
        let now = drawn(&mut vault);
        let is_there = now.iter().any(|(written, _)| written.trim() == wide);
        assert_eq!(is_there, !is_hidden, "{hidden:?}");
        assert!(set_steps(&mut vault).len() < steps.len());
        // Nothing lies on anything else.
        for (index, (_, one)) in now.iter().enumerate() {
            for (_, other) in &now[index + 1..] {
                assert!(!one.intersects(other), "{one:?} {other:?}");
            }
        }
    }
    keep_off_page(&mut vault, &[]);
    assert_eq!(drawn(&mut vault), before, "all of it is back");
    assert_eq!(set_steps(&mut vault).len(), steps.len());
    assert!(fourth > 0);
}

/// Where the reason that begins with these words begins.
fn reason_left(vault: &mut Vault, words: &str) -> Pixels {
    place_of(vault, words).left()
}

#[gpui::test]
async fn test_a_kept_answer_leaves_the_page_set_as_it_was(cx: &mut TestAppContext) {
    let reason = "**Step 3.** The outer fibre is half the height away:";
    let with_mark = |mark: &str, definition: &str| {
        let marked = format!("{reason}{mark}");
        format!("{}\n{definition}\n", EXERCISE.replace(reason, &marked))
    };
    let set_of = |set: Vec<TestStep>| {
        set.into_iter()
            .map(|step| (step.line, step.form, step.axis, step.drawn))
            .collect::<Vec<_>>()
    };
    let mut vault = open(cx, EXERCISE, 1400.).await;
    let before = set_of(set_steps(&mut vault));
    let left = reason_left(&mut vault, "The outer fibre");

    let kept = with_mark(
        "[^sz-ask-1]",
        "[^sz-ask-1]: $c$ is the distance to the fibre",
    );
    let editor = active(&mut vault);
    editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_text(kept, window, cx)
    });
    frames(&mut vault);
    assert_eq!(set_of(set_steps(&mut vault)), before);
    assert!((reason_left(&mut vault, "The outer fibre") - left).abs() < px(0.5));

    let ordinary = with_mark("[^1]", "[^1]: from the neutral axis");
    editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_text(ordinary, window, cx)
    });
    frames(&mut vault);
    let third = EXERCISE[..EXERCISE.find(r"c = \frac{h}{2}").expect("it is there")]
        .matches('\n')
        .count() as u32
        - 1;
    let now = set_steps(&mut vault);
    assert!(now.iter().all(|step| step.line != third), "{now:?}");
}

#[gpui::test]
async fn test_french_labels_are_labels(cx: &mut TestAppContext) {
    let note = |labels: [&str; 4], colon: &str| {
        let [one, two, three, four] = labels;
        format!(
            "# Beam\n\n**{one}** Start from the curvature{colon}\n\n$$\na = \\frac{{b}}{{c}}\n$$\n\n\
             **{two}** Integrate both sides once, the slope being zero at the wall{colon}\n\n\
             $$\nd = e\n$$\n\n**{three}** Integrate again{colon}\n\n$$\nf = g\n$$\n\n\
             **{four}** Nothing is lost here.\n\n$$\nh = i\n$$\n"
        )
    };
    let forms = |set: Vec<TestStep>| {
        set.into_iter()
            .map(|step| (step.form, step.quiet_from))
            .collect::<Vec<_>>()
    };
    let english = note(["Step 1.", "Step 2, once.", "Step 3.", "Step 4."], ":");
    let mut vault = open(cx, &english, 1400.).await;
    let english = forms(set_steps(&mut vault));
    assert_eq!(english.len(), 4, "{english:?}");
    for words in [
        ["Étape 1.", "Étape 2, une fois.", "ÉTAPE 3 :", "Partie 4."],
        ["Etape 1.", "Étape 2, une fois.", "Cas 3.", "Étape 4."],
    ] {
        let french = note(words, " :");
        let editor = active(&mut vault);
        editor.update_in(vault.cx, |editor, window, cx| {
            editor.set_text(french, window, cx)
        });
        frames(&mut vault);
        assert_eq!(forms(set_steps(&mut vault)), english, "{words:?}");
    }
}

#[gpui::test]
async fn test_a_wide_formula_in_a_reason_stays_in_the_column(cx: &mut TestAppContext) {
    let note =
        "With $x$:\n\n$$a = x$$\n\nHere $12+23+34+45+56+67+78+89+90+101+112+123$\n\n$$b = 830$$\n";
    let mut vault = open(cx, note, 1280.).await;
    for width in [1280., 700.] {
        vault.cx.simulate_resize(size(px(width), px(900.)));
        frames(&mut vault);
        let inline = vault
            .cx
            .debug_bounds("mdlp-formula-12+23+34+45+56+67+78+89+90+101+112+123")
            .expect("the sum is drawn");
        let (left, right) = active(&mut vault).read_with(vault.cx, |editor, cx| {
            let bounds = editor.last_bounds().expect("the page is drawn");
            let column = editor.page_column(cx).expect("a reading column");
            let half = column.text_width(bounds.size.width) / 2.;
            (bounds.center().x - half, bounds.center().x + half)
        });
        assert!(
            inline.left() >= left && inline.right() <= right,
            "{inline:?} outside {left}..{right} at {width}"
        );
        let display = formula_with(&mut vault, "b = 830").picture;
        assert!(display.top() >= inline.bottom(), "{inline:?} {display:?}");
        if width == 1280. {
            let short = vault.cx.debug_bounds("mdlp-formula-x").expect("x");
            let first = formula_with(&mut vault, "a = x").picture;
            assert!(short.left() > first.right() && short.top() < first.bottom());
        }
    }
}

/// The page keeps the lines of a paragraph, so each of them has to stand in the column of reasons.
#[gpui::test]
async fn test_no_line_of_a_reason_is_under_its_formula(cx: &mut TestAppContext) {
    for reason in [
        "**Step 2.** The slope of the moment vanishes\nwhere it is largest:",
        "**Step 2.** The slope of the moment\nvanishes\nwhere it is largest:",
        "**Step 2.** The slope of the moment vanishes\nwhere $x$ is largest:",
        "**Step 2.** The slope of the moment vanishes\nwhere it is largest:[^sz-ask-1]",
    ] {
        let note = format!(
            "# Beam\n\n**Step 1.** Take the moment:\n\n$$\nM = F x\n$$\n\n{reason}\n$$\n\
             \\begin{{aligned}}\nM'(x) &= F - q x \\\\\nx &= \\frac{{L}}{{2}}\n\\end{{aligned}}\n$$\n\n\
             [^sz-ask-1]: the slope\n"
        );
        let mut vault = open(cx, &note, 1400.).await;
        let set = set_steps(&mut vault);
        assert_eq!(set.len(), 2, "{reason:?}");
        assert_eq!(set[1].form, "beside", "{reason:?}");
        let editor = active(&mut vault);
        let mut starts = Vec::new();
        for (index, line) in reason.split('\n').enumerate() {
            let word = if index == 0 {
                "**Step 2."
            } else {
                line.split(' ').next().expect("a word")
            };
            let range = anchors(&mut vault, word);
            let start = editor.update_in(vault.cx, |editor, window, cx| {
                let snapshot = editor.snapshot(window, cx);
                editor.to_pixel_point(range.start, &snapshot, window, cx)
            });
            starts.push(f32::from(start.expect("it is drawn").x));
        }
        assert!(
            starts.iter().all(|start| (start - starts[0]).abs() < 1.),
            "{reason:?}: {starts:?}"
        );
    }
}

/// By offsets, since an anchor in the source of a formula would select all of it.
fn select_range(vault: &mut Vault, range: Range<Anchor>) {
    active(vault).update_in(vault.cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let range = range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot);
        let effects = editor::SelectionEffects::no_scroll();
        editor.change_selections(effects, window, cx, |selections| {
            selections.select_ranges([range]);
        });
    });
    frames(vault);
}

/// The areas that are painted as selected.
pub(super) fn painted_areas(vault: &mut Vault) -> Vec<gpui::Bounds<Pixels>> {
    vault.cx.update(|window, _| {
        let scale = window.scale_factor();
        let paths = window.painted_path_bounds().into_iter();
        let paths = paths.map(|path| gpui::Bounds {
            origin: path.origin.map(|length| px(length.as_f32() / scale)),
            size: path.size.map(|length| px(length.as_f32() / scale)),
        });
        paths
            .filter(|path| path.size.width > px(12.))
            .collect::<Vec<_>>()
    })
}

/// The reason is to the right of its formula, but its rows and those of the formula are above each
/// other for the editor, whose selection went through the formulas and left strips between them.
#[gpui::test]
async fn test_a_selection_is_even_over_the_steps(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    set(&mut vault, true);
    let step = |vault: &mut Vault, reason: &str, formula: &str| {
        [place_of(vault, reason), place_of(vault, formula)]
    };
    let steps = [
        step(&mut vault, "**Step 1.** Take the moment", "M = F L"),
        step(&mut vault, "**Step 2, find", r"I_z = \frac{b h^3}{12} ="),
        step(&mut vault, "**Step 3.** The outer", r"c = \frac{h}{2}"),
    ];
    for [reason, formula] in steps {
        assert!(formula.right() < reason.left(), "{formula:?} {reason:?}");
    }
    let select = |vault: &mut Vault, from: &str, to: &str| {
        let range = anchors(vault, from).start..anchors(vault, to).end;
        select_range(vault, range);
        painted_areas(vault)
    };
    let holds = |path: &gpui::Bounds<Pixels>, place: &gpui::Bounds<Pixels>| {
        path.contains(&place.origin) && path.contains(&place.bottom_right())
    };

    // From the first reason to the third formula it is one area without a gap.
    let whole = select(&mut vault, "**Step 1.** Take", "c = \\frac{h}{2}\n$$");
    assert_eq!(whole.len(), 1, "{whole:?}");
    for place in steps.iter().flatten() {
        assert!(holds(&whole[0], place), "{place:?} is cut by {whole:?}");
    }

    // Some words of a reason, over the end of its row, leave its formula alone.
    let [reason, formula] = steps[1];
    let words = select(&mut vault, "find the second", "sides $b$ and");
    assert!(!words.is_empty());
    for path in &words {
        assert!(path.left() >= reason.left() - px(1.), "{path:?} {reason:?}");
    }

    // From the middle of a reason on, its formula is selected as a whole.
    let from_middle = select(&mut vault, "second moment", "**Step 3.** The outer");
    assert!(from_middle.iter().any(|path| holds(path, &formula)));
    let [_, next] = steps[2];
    assert!(
        from_middle.iter().all(|path| !path.intersects(&next)),
        "the third formula is not selected: {from_middle:?}"
    );
}

/// Only the steps in view are looked at, wherever that is in a long derivation.
#[gpui::test]
async fn test_a_selection_is_even_in_the_middle_of_many_steps(cx: &mut TestAppContext) {
    let steps = (1..=40).map(|step| {
        format!(
            "**Step {step}.** Take the moment\nof the load.\n\n\
             $$\nM_{{{step}}} = {step} F L\n$$\n\n"
        )
    });
    let note = format!(
        "# Many steps\n\nA start.\n\n{}End\n",
        steps.collect::<String>()
    );
    let mut vault = open(cx, &note, 1400.).await;
    set(&mut vault, true);
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        editor.select_all(&Default::default(), window, cx);
    });
    for part in [0.3, 0.5, 0.52, 0.54, 0.8] {
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let row = f64::from(map.max_point().row().0) * part;
            editor.set_scroll_position(gpui::point(0., row), window, cx);
        });
        frames(&mut vault);
        let paths = vault.cx.update(|window, _| window.painted_path_bounds());
        let wide = paths.iter().filter(|path| path.size.width.as_f32() > 12.);
        assert_eq!(wide.count(), 1, "at {part}: {paths:?}");
    }
}

/// A selection that ends where a reason or a formula begins has nothing of it.
#[gpui::test]
async fn test_a_selection_that_ends_at_a_step_leaves_it_alone(cx: &mut TestAppContext) {
    let mut vault = open(cx, EXERCISE, 1400.).await;
    set(&mut vault, true);
    let first = place_of(&mut vault, "M = F L");
    let reason = place_of(&mut vault, "**Step 2, find");
    let formula = place_of(&mut vault, r"I_z = \frac{b h^3}{12} =");
    let second = "**Step 2, find the second moment.** Insert the sides $b$ and $h$:";
    let start_of_formula = |vault: &mut Vault| {
        let blank = anchors(vault, "$h$:\n\n$$\nI_z");
        active(vault).read_with(vault.cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let start = blank.start.to_offset(&snapshot) + "$h$:\n\n".len();
            snapshot.anchor_before(start)
        })
    };
    let is_free = |areas: &[gpui::Bounds<Pixels>], place: &gpui::Bounds<Pixels>| {
        // Half a pixel can be shared by two rows.
        let place = place.dilate(px(-1.));
        areas.iter().all(|area| !area.intersects(&place))
    };

    // The line above the step, up to the first sign of its reason.
    let words = anchors(&mut vault, "The shelf has the length");
    let first_reason = place_of(&mut vault, "**Step 1.** Take the moment");
    let end = anchors(&mut vault, "**Step 1.** Take").start;
    select_range(&mut vault, words.start..end);
    let areas = painted_areas(&mut vault);
    assert!(!areas.is_empty());
    assert!(is_free(&areas, &first), "{first:?}: {areas:?}");
    assert!(
        is_free(&areas, &first_reason),
        "{first_reason:?}: {areas:?}"
    );

    // The first step, up to the first sign of the second.
    let start = anchors(&mut vault, "**Step 1.** Take").start;
    let end = anchors(&mut vault, second).start;
    select_range(&mut vault, start..end);
    let areas = painted_areas(&mut vault);
    assert!(!is_free(&areas, &first), "{first:?}: {areas:?}");
    assert!(is_free(&areas, &reason), "{reason:?}: {areas:?}");
    assert!(is_free(&areas, &formula), "{formula:?}: {areas:?}");

    // A reason, up to where its formula begins.
    let start = anchors(&mut vault, second).start;
    let end = start_of_formula(&mut vault);
    select_range(&mut vault, start..end);
    let areas = painted_areas(&mut vault);
    assert!(!is_free(&areas, &reason), "{reason:?}: {areas:?}");
    assert!(is_free(&areas, &formula), "{formula:?}: {areas:?}");
    vault.cx.dispatch_action(editor::actions::Copy);
    let copied = vault.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(format!("{second}\n\n")));
}

#[gpui::test]
async fn numbered_results_keep_their_frames_in_both_views(cx: &mut TestAppContext) {
    let mut vault = open(cx, "Results\n", 1200.).await;
    let mut missing = Vec::new();
    for source in [
        r"\boxed{a = \frac{b}{c}} \tag{2.1}",
        r"\tag{3} \boxed{p = q}",
        r"\boxed{k = 2} \tag*{A}",
        r"\tag*{B} \boxed{k = 3}",
        r"\begin{aligned} &\boxed{a=b}\tag{1} \\ &\tag{2}\boxed{c=d} \end{aligned}",
        r"\begin{align} &\tag{1}\boxed{a=b} \\ &\boxed{c=d}\tag{2} \end{align}",
        r"\begin{align} &\boxed{a=b} \\ &\boxed{c=d} \end{align}",
        r"\boxed{\begin{aligned} a &= b \\ c &= d \end{aligned}} \tag{5}",
        r"\boxed{a=b\tag{6}}",
    ] {
        let note = format!("Results\n\n$${source}$$\n\nEnd\n");
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            editor.set_text(note.clone(), window, cx);
        });
        frames(&mut vault);
        for view in ["reading", "writing"] {
            let editor = active(&mut vault);
            let Some(formula) = vault.cx.update(|_, cx| formulas_on_page(&editor, cx)).pop() else {
                missing.push(format!("{view}: {source} (no formula)"));
                switch(&mut vault);
                continue;
            };
            let framed = vault.cx.update(|_, cx| {
                let key = MathKey {
                    source: formula.source.clone(),
                    style: MathStyle::Display,
                };
                matches!(cx.global::<MathCache>().entries.get(&key),
                    Some(MathEntry::Ready { ink, .. }) if ink.has_frame())
            });
            let outside = vault
                .cx
                .debug_bounds("mdlp-math-number")
                .is_some_and(|number| number.left() > formula.picture.right());
            if !framed
                || !outside
                || formula.source.matches(r"\boxed").count() != source.matches(r"\boxed").count()
            {
                missing.push(format!(
                    "{view}: {source} (frame {framed}, outside {outside})"
                ));
            }
            assert_eq!(
                active(&mut vault).read_with(vault.cx, |editor, cx| editor.text(cx)),
                note
            );
            switch(&mut vault);
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}
