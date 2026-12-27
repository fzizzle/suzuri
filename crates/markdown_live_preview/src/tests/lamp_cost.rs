//! What a step of the lamp, which is a change of the theme, does again in a long note: only what
//! depends on colour, and only as far as it is in sight.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Hsla, TestAppContext, rgb};
use theme::{GlobalTheme, Theme};

use super::note_files::Vault;
use super::reading_behaviour::{active, frames, read, switch};
use super::*;

fn note_with_formulas(count: usize) -> String {
    let mut note = String::from("# Equilibrium of a bar\n\nAn invented note.\n\n");
    for step in 1..=count {
        note += &format!("##### Step {step}\n\nThe segment to the left of the cut is in balance.");
        for _ in 0..[0, 1, 0, 2][step % 4] {
            note += " Its load is $w x$, acting at the *center*, and the **moment** grows with distance.";
        }
        note += "\n\n$$\n\\begin{aligned}\n";
        let rows = [1, 3, 2, 5, 1, 4, 2][step % 7];
        for row in 1..=rows {
            let end = if row < rows { " \\\\" } else { "" };
            note += &format!("M_{{{step}}} &= \\frac{{w_{{{row}}} L^2}}{{{step}}} + R a{end}\n");
        }
        note += "\\end{aligned}\n$$\n\n";
    }
    note
}

fn lit(base: &Theme, ground: u32, ink: u32, title: u32) -> Arc<Theme> {
    let mut theme = base.clone();
    let colors = &mut theme.styles.colors;
    let (ground, ink) = (Hsla::from(rgb(ground)), Hsla::from(rgb(ink)));
    colors.background = ground;
    colors.editor_background = ground;
    colors.editor_foreground = ink;
    colors.text = ink;
    colors.text_muted = ink.opacity(0.7);
    theme.styles.syntax = theme::SyntaxTheme::merge(
        theme.styles.syntax.clone(),
        vec![(
            "title".into(),
            gpui::HighlightStyle {
                color: Some(Hsla::from(rgb(title))),
                ..Default::default()
            },
        )],
    );
    Arc::new(theme)
}

/// What was done so far, in passes over the whole note and in formulas drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Work {
    rewraps: usize,
    decorations: usize,
    emphasis: usize,
    headings: usize,
    formulas: usize,
}

fn work(vault: &mut Vault) -> Work {
    active(vault).read_with(vault.cx, |editor, cx| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        Work {
            rewraps: editor.display_map.read(cx).rewrap_count(cx),
            decorations: addon.decoration_passes,
            emphasis: addon.emphasis_passes,
            headings: addon.heading_passes,
            formulas: addon.math_blocks_rendered.get(),
        }
    })
}

/// Where the page stands, and how long the note is.
fn place(vault: &mut Vault) -> (f64, f64) {
    active(vault).update(vault.cx, |editor, cx| {
        let row = editor.scroll_position(cx).y;
        let map = editor.display_snapshot(cx);
        let end = f64::from(map.max_point().row().0) + 1.;
        (map.visual_y_for_row(row), map.visual_y_for_row(end))
    })
}

fn color(kind: usize, vault: &mut Vault) -> Option<Hsla> {
    active(vault).read_with(vault.cx, |editor, cx| {
        let key = HighlightKey::MarkdownLivePreview(kind);
        editor.text_highlights(key, cx).expect("marked").0.color
    })
}

fn time_to_draw(vault: &mut Vault, change: impl FnOnce(&mut App)) -> Duration {
    let start = Instant::now();
    vault.cx.update(|_, cx| {
        change(cx);
        cx.refresh_windows();
    });
    start.elapsed()
}

#[gpui::test]
async fn test_step_of_the_lamp_does_nothing_for_the_whole_note(cx: &mut TestAppContext) {
    const STEPS: [(u32, u32, u32); 6] = [
        (0xeeeff8, 0x1d1e28, 0x5c44b8),
        (0xd0d1e1, 0x15161e, 0x452f9e),
        (0x2b2c3d, 0xf0eff2, 0xdac8ff),
        (0x242533, 0xe6e5e6, 0xdac8ff),
        (0x1c1d28, 0xdddad8, 0xdac8ff),
        (0x16161e, 0xcdc8c2, 0xdac8ff),
    ];

    let mut vault = read(cx, &[("Bar.md", &note_with_formulas(300))], "Bar.md").await;
    switch(&mut vault);
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        let row = editor.display_snapshot(cx).row_for_visual_y(40.);
        editor.set_scroll_position(gpui::point(0., row), window, cx);
    });
    frames(&mut vault);
    let before_place = place(&mut vault);
    let base = vault.cx.update(|_, cx| GlobalTheme::theme(cx).clone());

    let (mut steps, mut plain) = (Vec::new(), Vec::new());
    for (ground, ink, title) in STEPS {
        let before = work(&mut vault);
        let theme = lit(&base, ground, ink, title);
        steps.push(time_to_draw(&mut vault, |cx| {
            GlobalTheme::update_theme(cx, theme);
        }));
        let after = work(&mut vault);
        let formulas = after.formulas - before.formulas;
        assert!((1..30).contains(&formulas), "{formulas} formulas drawn");
        assert_eq!(
            after,
            Work {
                formulas: after.formulas,
                ..before
            }
        );
        assert_eq!(color(BOLD, &mut vault), Some(rgb(ink).into()));
        let heading = HEADING_STYLE_BASE + 5;
        assert_eq!(color(heading, &mut vault), Some(rgb(title).into()));
        assert_eq!(place(&mut vault), before_place);
        plain.push(time_to_draw(&mut vault, |_| {}));
    }
    steps.sort();
    plain.sort();
    let (step, plain) = (steps[steps.len() / 2], plain[plain.len() / 2]);
    eprintln!("300 formulas: a step takes {step:?}, a picture without one {plain:?}");
}

#[gpui::test]
async fn test_the_lamp_lights_every_picture_of_a_note(cx: &mut TestAppContext) {
    use pdf_viewer::lamp_pictures::{self, Lines, PictureLight};

    const NOTE: &str = "Words\n\n![[a.svg]]\n\n> [!note] One\n> ![[a.svg]]\n\n\
        <table><tr><td><img src=\"a.svg\"></td></tr></table>\n\nEnd\n";
    const DRAWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#fff"/></svg>"##;
    let files = [("Note.md", NOTE), ("a.svg", DRAWING)];
    let vault = Vault::open(cx, &files, "Note.md", "Note.md").await;
    let card = Hsla::from(rgb(0x12ab34));
    vault.cx.update(|_, cx| {
        let light = PictureLight {
            lines: Lines::Light,
            paper: gpui::white(),
            rim: None,
            card,
            drawing_opacity: 0.9,
            photo_opacity: 0.6,
            both: false,
        };
        lamp_pictures::set_light(Some(light), cx);
        cx.refresh_windows();
    });
    for _ in 0..2 {
        vault.cx.run_until_parked();
        vault.cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    // A card with round corners is painted in several pieces.
    let mut cards = vault.cx.update(|window, _| window.painted_quads());
    cards.retain(|quad| quad.background == card.into());
    let mut places = cards.iter().map(|quad| quad.bounds).collect::<Vec<_>>();
    places.dedup();
    assert_eq!(places.len(), 3, "{places:?}");
}

/// A derivation that is set like a page of a book stays as it is set, down to the signs in the
/// second row of a formula that the page has cut, and only its colours are others.
#[gpui::test]
async fn test_a_step_of_the_lamp_recolours_the_reasons_of_a_book(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Shelf.md", super::book::EXERCISE)], "Shelf.md").await;
    vault.cx.simulate_resize(gpui::size(px(1400.), px(1600.)));
    switch(&mut vault);
    frames(&mut vault);
    let editor = active(&mut vault);
    let last_sign = |vault: &mut Vault| {
        let formulas = vault
            .cx
            .update(|_, cx| crate::page::formulas_on_page(&editor, cx));
        let cut = formulas
            .into_iter()
            .find(|formula| formula.source.contains(r"\\"))
            .expect("one is cut");
        let redrawn = cut.redrawn.as_ref().expect("where its signs are");
        let last = cut.written.rfind("0.00003").expect("it is in the note");
        let places = redrawn.places_of(&(last..last + "0.00003".len()));
        let [place] = places.as_slice() else {
            panic!("it is there once: {places:?}");
        };
        let second_row = cut.source.find(r"\\").expect("it has rows");
        assert!(place.start > second_row);
        (cut.source, place.clone(), cut.picture)
    };
    let before = (last_sign(&mut vault), work(&mut vault));
    let base = vault.cx.update(|_, cx| GlobalTheme::theme(cx).clone());
    for ink in [0x1d1e28, 0xf0eff2] {
        let theme = lit(&base, 0x808080, ink, 0x5c44b8);
        time_to_draw(&mut vault, |cx| GlobalTheme::update_theme(cx, theme));
        let muted = Hsla::from(rgb(ink)).opacity(0.7);
        assert_eq!(
            color(crate::reading::book::REASON, &mut vault),
            Some(muted),
            "the ink of a reason"
        );
        assert_eq!(last_sign(&mut vault), before.0);
        let after = work(&mut vault);
        assert_eq!(after.decorations, before.1.decorations);
        assert_eq!(after.rewraps, before.1.rewraps);
    }
}
