//! The colours that a formula has of its own, wherever it is drawn, on a dark and on a light page.

use super::drawings::themed;
use super::*;
use gpui::{Hsla, rgb};
use theme::GlobalTheme;

/// In a sentence, on a line of its own, in a table and in the name of a chapter.
const NOTE: &str = "Top\n\n\
    # Heat $\\color{#8a2be2}{h}$\n\n\
    A sum $\\color{red}{q} + r$ here.\n\n\
    $$\nk = \\textcolor{blue}{m} + \\colorbox{yellow}{$n$}\n$$\n\n\
    | one | two |\n| --- | --- |\n| $\\color{green}{x} = 1$ | 2 |\n\nEnd\n";

pub(super) fn turn_page(ground: u32, ink: u32, cx: &mut EditorTestContext) {
    cx.update(|_, cx| {
        let theme = themed(&GlobalTheme::theme(cx).clone(), ground, ink);
        GlobalTheme::update_theme(cx, theme);
        cx.refresh_windows();
    });
    cx.executor().run_until_parked();
}

pub(super) fn is_painted(color: Hsla, painted: &[Hsla]) -> bool {
    let parts = |color: Hsla| {
        let color = gpui::Rgba::from(color);
        [color.r, color.g, color.b, color.a]
    };
    painted.iter().any(|other| {
        let mut parts = parts(color).into_iter().zip(parts(*other));
        parts.all(|(one, other)| (one - other).abs() < 0.01)
    })
}

pub(super) fn painted(cx: &mut EditorTestContext) -> Vec<Hsla> {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let sprites = window.painted_monochrome_sprites();
        sprites.iter().map(|sprite| sprite.color).collect()
    })
}

#[gpui::test]
async fn test_the_frame_of_a_part_is_quiet_on_every_page(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇTop\n\n$$\n\\boxed{a = b}, \\quad c = d\n$$\n\nEnd\n");
    cx.executor().run_until_parked();
    for is_read in [false, true] {
        if is_read {
            cx.dispatch_action(crate::reading::ToggleReadingMode);
            cx.executor().run_until_parked();
        }
        for (ground, ink) in [(0x121314, 0xe4e3ec), (0xffffff, 0x1b1b2b)] {
            turn_page(ground, ink, &mut cx);
            let page = cx.update(|_, cx| page_colors(cx));
            let quiet = page.ink.opacity(crate::formula_ink::FRAME_SHARE);
            let colors = painted(&mut cx);
            assert!(is_painted(page.ink, &colors), "{ground:x}, {is_read}");
            assert!(is_painted(quiet, &colors), "{ground:x}, {is_read}");
            // It is still to be seen.
            let seen = page.ground.blend(quiet);
            assert!(suzuri_ink::contrast(seen, page.ground) >= 3., "{ground:x}");
        }
    }
}

#[gpui::test]
async fn test_a_formula_has_its_colors_on_every_page(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.cx
        .simulate_resize(gpui::size(gpui::px(900.), gpui::px(1600.)));
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    for is_read in [false, true] {
        if is_read {
            cx.dispatch_action(crate::reading::ToggleReadingMode);
            cx.executor().run_until_parked();
        }
        for (ground, ink) in [(0x121314, 0xe4e3ec), (0xffffff, 0x1b1b2b)] {
            turn_page(ground, ink, &mut cx);
            let page = cx.update(|_, cx| page_colors(cx));
            let colors = painted(&mut cx);
            for (name, color) in [
                ("violet", 0x8a2be2),
                ("red", 0xff0000),
                ("blue", 0x0000ff),
                ("green", 0x008000),
            ] {
                let color = suzuri_ink::readable(rgb(color).into(), 1., page.ground, 4.5);
                assert!(suzuri_ink::contrast(color, page.ground) >= 4.4, "{name}");
                assert!(
                    is_painted(color, &colors),
                    "{name} on {ground:x}, is read: {is_read}"
                );
            }
            // The ground of a box is behind the sign on it, which can be read there.
            let place = colors.iter().find(|color| {
                let hue = theme::hsla_to_oklch(**color).hue;
                color.s > 0.3 && (95. ..125.).contains(&hue)
            });
            let ground = place.expect("the ground of the box is painted");
            assert!(suzuri_ink::contrast(page.ink, *ground) >= 4.5, "{ground:?}");
        }
    }
}

#[gpui::test]
async fn test_a_part_of_a_formula_in_the_text_is_lit(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(
        "ˇTop\n\nA sum $a + b$ here.\n\n> [!note] In words\n> The sum $c + d$ too.\n\nEnd\n",
    );
    cx.executor().run_until_parked();
    let picture = |left: u32| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 10" width="40pt" height="10pt"><path d="M{left} 1h8v8h-8z"/></svg>"#
        )
    };
    let part = LitPart::new(picture(20), picture(1));
    for is_read in [false, true] {
        if is_read {
            cx.dispatch_action(crate::reading::ToggleReadingMode);
            cx.executor().run_until_parked();
        }
        let mut lit_signs = |formulas: &[(&str, Option<LitPart>)]| {
            cx.update_editor(|editor, _, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let text = snapshot.text();
                let formulas = formulas.iter().map(|(formula, part)| LitFormula {
                    start: snapshot
                        .anchor_after(MultiBufferOffset(text.find(formula).expect("in the note"))),
                    part: part.clone(),
                });
                light_formulas(editor, formulas.collect(), cx);
            });
            cx.executor().run_until_parked();
            let accent = cx.update(|_, cx| cx.theme().colors().text_accent);
            let colors = painted(&mut cx);
            let is_lit = |color: &&Hsla| is_painted(accent, &[**color]);
            (colors.iter().filter(is_lit).count(), colors.len())
        };
        let (accents, all) = lit_signs(&[]);
        // Two pictures instead of one, and one of them is lit.
        let part = Some(part.clone());
        let in_text = lit_signs(&[("$a + b$", part.clone())]);
        assert_eq!(in_text, (accents + 1, all + 1), "is read: {is_read}");
        let in_box = lit_signs(&[("$c + d$", part)]);
        assert_eq!(in_box, (accents + 1, all + 1), "is read: {is_read}");
        assert_eq!(lit_signs(&[("$c + d$", None)]), (accents + 1, all));
        assert_eq!(lit_signs(&[]), (accents, all));
    }
}
