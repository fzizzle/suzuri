//! A step of the lamp changes the theme in memory: only what depends on the
//! colour is updated, and only blocks in sight are drawn, without re-walking or
//! re-wrapping the whole note.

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

fn scroll(vault: &mut Vault) -> f64 {
    active(vault).update(vault.cx, |editor, cx| {
        let row = editor.scroll_position(cx).y;
        editor.display_snapshot(cx).visual_y_for_row(row)
    })
}

fn length(vault: &mut Vault) -> f64 {
    active(vault).update(vault.cx, |editor, cx| {
        let map = editor.display_snapshot(cx);
        map.visual_y_for_row(f64::from(map.max_point().row().0) + 1.0)
    })
}

fn drawn_in(vault: &mut Vault, change: impl FnOnce(&mut App)) -> Duration {
    let start = Instant::now();
    vault.cx.update(|_, cx| {
        change(cx);
        cx.refresh_windows();
    });
    start.elapsed()
}

#[gpui::test]
async fn test_lamp_step_recolors_without_whole_note_passes(cx: &mut TestAppContext) {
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
        let map = editor.display_snapshot(cx);
        let row = map.row_for_visual_y(40.0);
        editor.set_scroll_position(gpui::point(0.0, row), window, cx);
    });
    frames(&mut vault);

    let (place, long) = (scroll(&mut vault), length(&mut vault));
    let original_theme = vault.cx.update(|_, cx| GlobalTheme::theme(cx).clone());

    let (rewraps_before, emphasis_before, heading_before, decorations_before, ranges_ptr_before) =
        active(&mut vault).read_with(vault.cx, |editor, cx| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            let ptr = editor
                .text_highlights(HighlightKey::MarkdownLivePreview(BOLD), cx)
                .expect("bold highlights")
                .1
                .as_ptr();
            (
                editor.display_map.read(cx).rewrap_count(cx),
                addon.emphasis_passes,
                addon.heading_passes,
                addon.decoration_passes,
                ptr,
            )
        });

    let mut step_times = Vec::new();
    let mut plain_times = Vec::new();
    let mut max_math_blocks_in_step = 0usize;

    for (ground, ink, title) in STEPS {
        active(&mut vault).read_with(vault.cx, |editor, _| {
            editor
                .addon::<LivePreviewAddon>()
                .expect("live preview")
                .math_blocks_rendered
                .set(0);
        });
        let theme = lit(&original_theme, ground, ink, title);
        step_times.push(drawn_in(&mut vault, |cx| {
            GlobalTheme::update_theme(cx, theme);
        }));
        let rendered = active(&mut vault).read_with(vault.cx, |editor, _| {
            editor
                .addon::<LivePreviewAddon>()
                .expect("live preview")
                .math_blocks_rendered
                .get()
        });
        max_math_blocks_in_step = max_math_blocks_in_step.max(rendered);

        // Verify highlights actually took the new theme's colors.
        active(&mut vault).read_with(vault.cx, |editor, cx| {
            let (bold_style, bold_ranges) = editor
                .text_highlights(HighlightKey::MarkdownLivePreview(BOLD), cx)
                .expect("bold highlights");
            assert_eq!(bold_style.color, Some(Hsla::from(rgb(ink))));
            assert!(
                std::ptr::eq(bold_ranges.as_ptr(), ranges_ptr_before),
                "highlight ranges must stay shared across theme steps"
            );
            let (heading_style, _) = editor
                .text_highlights(
                    HighlightKey::MarkdownLivePreview(HEADING_STYLE_BASE + 5),
                    cx,
                )
                .expect("h5 highlights");
            assert_eq!(heading_style.color, Some(Hsla::from(rgb(title))));
        });

        plain_times.push(drawn_in(&mut vault, |_| {}));
        assert_eq!((scroll(&mut vault), length(&mut vault)), (place, long));
    }

    drawn_in(&mut vault, |cx| {
        GlobalTheme::update_theme(cx, original_theme)
    });

    let (rewraps_after, emphasis_after, heading_after, decorations_after) = active(&mut vault)
        .read_with(vault.cx, |editor, cx| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            (
                editor.display_map.read(cx).rewrap_count(cx),
                addon.emphasis_passes,
                addon.heading_passes,
                addon.decoration_passes,
            )
        });

    assert_eq!(rewraps_after, rewraps_before, "no rewraps on theme steps");
    assert_eq!(
        emphasis_after, emphasis_before,
        "no full-note emphasis passes on theme steps"
    );
    assert_eq!(
        heading_after, heading_before,
        "no full-note heading passes on theme steps"
    );
    assert_eq!(
        decorations_after, decorations_before,
        "no decoration rebuilds on theme steps"
    );
    assert!(
        max_math_blocks_in_step < 30,
        "only visible formulas should be drawn per step, saw {max_math_blocks_in_step} of 300"
    );

    step_times.sort();
    plain_times.sort();
    let step_ms = step_times[step_times.len() / 2].as_secs_f64() * 1000.0;
    let plain_ms = plain_times[plain_times.len() / 2].as_secs_f64() * 1000.0;
    eprintln!(
        "lamp_cost: 300 formulas; step {step_ms:.2} ms vs plain {plain_ms:.2} ms ({:.2}x); \
         max visible formulas drawn per step: {max_math_blocks_in_step}/300; \
         rewraps: 0, emphasis passes: 0, heading passes: 0",
        step_ms / plain_ms.max(0.001)
    );
}
