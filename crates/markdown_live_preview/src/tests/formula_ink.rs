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
