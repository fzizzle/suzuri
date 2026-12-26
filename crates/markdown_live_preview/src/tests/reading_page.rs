//! What a note being read looks like, as far as it can be told without looking.

use super::*;
use crate::reading::ToggleReadingMode;
use editor::RowExt as _;
use gpui::{Pixels, Point, point, px};

async fn page(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let mut cx = markdown_test_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(1000.), px(3000.)));
    cx.set_state(&format!("ˇ{note}"));
    cx.executor().run_until_parked();
    toggle(&mut cx);
    cx
}

fn toggle(cx: &mut EditorTestContext) {
    cx.dispatch_action(ToggleReadingMode);
    cx.executor().run_until_parked();
}

/// Where the first `text` of the note is drawn. A place is the start of its line and the top of
/// its row.
pub(super) fn place_of(text: &str, cx: &mut EditorTestContext) -> Point<Pixels> {
    let offset = cx.update_editor(|editor, _, cx| {
        let note = editor.buffer().read(cx).snapshot(cx).text();
        note.find(text).expect("the text is in the note")
    });
    place_at(offset, cx)
}

pub(super) fn place_at(offset: usize, cx: &mut EditorTestContext) -> Point<Pixels> {
    cx.update_editor(|editor, window, cx| {
        let details = editor.text_layout_details(window, cx);
        let line_height = editor
            .style(cx)
            .text
            .line_height_in_pixels(window.rem_size());
        let snapshot = editor.snapshot(window, cx);
        let place = MultiBufferOffset(offset).to_display_point(&snapshot);
        let y = snapshot.visual_viewport_y(place.row().as_f64(), 0., line_height)
            + line_height * snapshot.row_space(place.row()).above;
        point(snapshot.x_for_display_point(place, &details), y)
    })
}

pub(super) fn assert_near(actual: Pixels, expected: f32, what: &str) {
    assert!(
        (actual - px(expected)).abs() < px(1.),
        "{what}: {actual:?} instead of {expected}"
    );
}

/// The room is that of the parts, however many blank lines there are, and also where there is none.
#[gpui::test]
async fn test_parts_stand_as_far_apart_as_they_should(cx: &mut TestAppContext) {
    let note = "one\n\ntwo\n\n\n\nthree\n## Heading\nfour\n- five\n- six\n  - seven\n\neight\n\n\
        %%hidden%%\nnine\n\n%%hidden%%\n\nten\n\n<!-- hidden -->\n\neleven\n<!-- hidden -->\ntwelve";
    let mut cx = page(note, cx).await;
    let mut above = place_of("one", &mut cx).y;
    let heading = 40. + 16. * 1.462 * 1.2 + 16.;
    for (text, room) in [
        ("two", 16.),
        ("three", 16.),
        ("four", heading),
        ("five", 16.),
        ("six", 2.5),
        ("seven", 2.5),
        ("eight", 16.),
        ("nine", 16.),
        ("ten", 16.),
        ("eleven", 16.),
        ("twelve", 16.),
    ] {
        let top = place_of(text, &mut cx).y;
        assert_near(top - above, 24. + room, text);
        above = top;
    }
}

#[gpui::test]
async fn test_the_page_is_zoomed_like_any_text(cx: &mut TestAppContext) {
    let mut cx = page("one\n\ntwo\n\nthree", cx).await;
    let distance = |cx: &mut EditorTestContext| place_of("two", cx).y - place_of("one", cx).y;
    assert_near(distance(&mut cx), 40., "before");
    let zoom = cx.update(|_, cx| {
        for _ in 0..6 {
            theme_settings::increase_buffer_font_size(cx);
        }
        let theme = theme_settings::ThemeSettings::get_global(cx);
        theme.buffer_font_size(cx) / theme.buffer_font_size_settings()
    });
    cx.executor().run_until_parked();
    assert!(zoom > 1.2);
    assert_near(distance(&mut cx), 40. * zoom, "larger");
    cx.update(|_, cx| theme_settings::reset_buffer_font_size(cx));
    cx.executor().run_until_parked();
    assert_near(distance(&mut cx), 40., "back again");
}

#[gpui::test]
async fn test_the_rows_of_an_item_stand_in_alike(cx: &mut TestAppContext) {
    let long = "word ".repeat(60);
    let note = format!("plain\n\n- first {long}last\n  - inner {long}end");
    let mut cx = page(&note, cx).await;
    let margin = place_of("plain", &mut cx).x;
    let mut stands_in = margin;
    for start in ["first", "inner"] {
        let first = place_of(start, &mut cx);
        assert!(first.x > stands_in + px(20.), "{start}: {first:?}");
        stands_in = first.x;
        let mut rows = 1;
        let mut row = first.y;
        for index in 1..61 {
            let offset = note.find(start).unwrap_or_default() + 6 + (index - 1) * 5;
            let place = place_at(offset, &mut cx);
            if place.y > row + px(1.) {
                rows += 1;
                row = place.y;
                assert_near(place.x, f32::from(first.x), "a wrapped row");
            }
        }
        assert!(rows > 1, "{start} was not wrapped");
    }
}

#[gpui::test]
async fn test_writing_looks_as_before_when_reading_ends(cx: &mut TestAppContext) {
    let note = "# Title\n\ntext\n\n\n- item\n- [x] done\n\n> [!note] Box\n> inside\n\n\
        | a | b |\n|---|---|\n| 1 | 2 |\n\n---\n\nend";
    let mut cx = page(note, cx).await;
    let look = |cx: &mut EditorTestContext| {
        let places = ["text", "item", "done", "end"].map(|text| place_of(text, cx));
        let blocks = ["mdlp-callout-Box", "mdlp-cell-0-1"].map(|name| cx.cx.debug_bounds(name));
        assert!(blocks.iter().all(Option::is_some));
        (places, blocks, cx.display_text())
    };
    let reading = look(&mut cx);
    toggle(&mut cx);
    let writing = look(&mut cx);
    assert_ne!(reading, writing);

    // A note that was never read, in the same place.
    toggle(&mut cx);
    assert_eq!(look(&mut cx), reading);
    toggle(&mut cx);
    assert_eq!(look(&mut cx), writing);
    cx.set_state("ˇ");
    cx.set_state(&format!("ˇ{note}"));
    cx.executor().run_until_parked();
    assert_eq!(look(&mut cx), writing);
}

#[gpui::test]
async fn test_only_what_is_done_is_struck(cx: &mut TestAppContext) {
    let note = "- [x] done\n  - [ ] open inside\n- [ ] open\n- [x] done too";
    let mut cx = page(note, cx).await;
    let editor = cx.editor.clone();
    let struck = |cx: &mut EditorTestContext| {
        highlighted_texts(&editor, crate::reading::page::DONE, &mut cx.cx)
            .iter()
            .map(|text| text.trim().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(struck(&mut cx), ["done", "done too"]);
    toggle(&mut cx);
    assert!(struck(&mut cx).is_empty());
}

/// The line goes through all of a task, not only through its letters.
#[gpui::test]
async fn test_what_is_drawn_in_a_done_task_is_struck_too(cx: &mut TestAppContext) {
    let note = "- [x] find $a+b$ in [[Other]]\n  - [ ] find $c+d$\n- [ ] find $e+f$ in [[More]]\n\n\
        $g+h$ and [[Last]]";
    let mut cx = page(note, cx).await;
    let line = |name: &'static str, cx: &mut EditorTestContext| cx.cx.debug_bounds(name);
    let formula = line("mdlp-formula-a+b", &mut cx).expect("it is drawn");
    let struck = line("mdlp-struck-a+b", &mut cx).expect("the formula is struck");
    assert!(struck.top() > formula.top() && struck.bottom() < formula.bottom());
    assert!(struck.left() <= formula.left() && struck.right() >= formula.right());
    assert!(line("mdlp-struck-Other", &mut cx).is_some());
    for open in ["mdlp-struck-c+d", "mdlp-struck-e+f", "mdlp-struck-More"] {
        assert!(line(open, &mut cx).is_none(), "{open}");
    }
    for beside in ["mdlp-struck-g+h", "mdlp-struck-Last"] {
        assert!(line(beside, &mut cx).is_none(), "{beside}");
    }

    // Taking the tick away takes the line away, over the same formula.
    cx.update_buffer(|buffer, cx| {
        let at = note.find("[x]").expect("a tick") + 1;
        buffer.edit([(at..at + 1, " ")], None, cx);
    });
    cx.executor().run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(line("mdlp-formula-a+b", &mut cx).is_some());
    assert!(line("mdlp-struck-a+b", &mut cx).is_none());
    assert!(line("mdlp-struck-Other", &mut cx).is_none());
}

#[gpui::test]
async fn test_an_address_looks_like_the_link_it_is(cx: &mut TestAppContext) {
    let note = "see https://example.org/a, not `https://example.org/b`\n\n\
        [http://example.org/c *d*](http://example.org/d)";
    let mut cx = page(note, cx).await;
    let editor = cx.editor.clone();
    let links = highlighted_texts(&editor, LINK, &mut cx.cx);
    assert!(
        links.contains(&"https://example.org/a".to_string()),
        "{links:?}"
    );
    assert!(!links.iter().any(|link| link.contains("/b")), "{links:?}");
    toggle(&mut cx);
    let links = highlighted_texts(&editor, LINK, &mut cx.cx);
    assert!(!links.iter().any(|link| link.contains("/a")), "{links:?}");
}

/// Some themes, and settings that ask for calm, have borders that are not there. A box has one
/// frame, so that nothing lies over the one that answers to the mouse.
#[gpui::test]
async fn test_a_task_box_has_one_clear_frame_in_every_theme(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇtext\n\n- [ ] open\n- [x] done");
    cx.executor().run_until_parked();
    for (background, muted, border) in [
        ("#1c1d28ff", "#b1b3b5ff", "#00000000"),
        ("#1c1d28ff", "#b1b3b5ff", "#2f303dff"),
        ("#fcfcfcff", "#6f6e6bff", "#00000000"),
        ("#fcfcfcff", "#6f6e6bff", "#dcdfebff"),
    ] {
        cx.update(|_, cx| {
            cx.update_global::<SettingsStore, _>(|store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.theme.experimental_theme_overrides =
                        Some(settings::ThemeStyleContent {
                            colors: settings::ThemeColorsContent {
                                border: Some(border.to_string().into()),
                                border_variant: Some(border.to_string().into()),
                                text_muted: Some(muted.to_string().into()),
                                editor_background: Some(background.to_string().into()),
                                ..Default::default()
                            },
                            ..Default::default()
                        });
                });
            });
        });
        for look in ["writing", "reading"] {
            cx.executor().run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            let (quads, scale) =
                cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
            let paper = gpui::Hsla::from(gpui::Rgba::try_from(background).expect("a colour"));
            let frames = quads
                .iter()
                .filter(|quad| {
                    let width = quad.bounds.size.width.0 / scale;
                    let height = quad.bounds.size.height.0 / scale;
                    quad.border_widths.left > gpui::ScaledPixels(0.)
                        && (12.0..=20.0).contains(&width)
                        && (width - height).abs() < 1.
                })
                .collect::<Vec<_>>();
            // A frame is painted in pieces, each with its own mask.
            let is_twice = frames.iter().enumerate().any(|(index, quad)| {
                frames[..index].iter().any(|other| {
                    other.bounds == quad.bounds && other.content_mask == quad.content_mask
                })
            });
            assert!(!is_twice, "{look}, {background}, {border}: twice");
            let mut tops = frames
                .iter()
                .map(|quad| quad.bounds.origin.y.0 as i32)
                .collect::<Vec<_>>();
            tops.dedup();
            assert_eq!(tops.len(), 2, "{look}, {background}, {border}: {tops:?}");
            for quad in frames {
                let contrast = super::frames_page::contrast(paper.blend(quad.border_color), paper);
                assert!(
                    contrast >= 2.5,
                    "{look}, {background}, {border}: {contrast}"
                );
            }
            toggle(&mut cx);
        }
    }
}

#[gpui::test]
async fn test_a_rule_is_seen_in_every_theme(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇabove\n\n---\n\nbelow");
    for (background, muted, border) in [
        // The last is that of a theme or of settings that hide all borders.
        ("#1c1d28ff", "#b1b3b5ff", "#00000000"),
        ("#1c1d28ff", "#b1b3b5ff", "#2f303dff"),
        ("#fcfcfcff", "#8a8986ff", "#00000000"),
        ("#282c33ff", "#a9afbcff", "#464b57ff"),
    ] {
        cx.update(|_, cx| {
            cx.update_global::<SettingsStore, _>(|store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.theme.experimental_theme_overrides =
                        Some(settings::ThemeStyleContent {
                            colors: settings::ThemeColorsContent {
                                border: Some(border.to_string().into()),
                                border_variant: Some(border.to_string().into()),
                                text_muted: Some(muted.to_string().into()),
                                editor_background: Some(background.to_string().into()),
                                ..Default::default()
                            },
                            ..Default::default()
                        });
                });
            });
        });
        for look in ["writing", "reading"] {
            cx.executor().run_until_parked();
            cx.update_editor(|_, _, cx| cx.notify());
            cx.executor().run_until_parked();
            let rule = cx.cx.debug_bounds("mdlp-rule").expect("the rule is drawn");
            assert!(rule.size.height <= px(1.), "{look}: {rule:?}");
            let (quads, scale) =
                cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
            let color = quads
                .iter()
                .find(|quad| {
                    // Painted on whole pixels.
                    let place = quad.bounds.origin - rule.scale(scale).origin;
                    let size = quad.bounds.size - rule.size.scale(scale);
                    [place.x, place.y, size.width, size.height]
                        .iter()
                        .all(|difference| difference.0.abs() <= 1.)
                })
                .and_then(|quad| quad.background.as_solid())
                .expect("the rule has a colour");
            let paper = gpui::Hsla::from(
                gpui::Rgba::try_from(background).expect("the background is a colour"),
            );
            let seen = super::frames_page::contrast(paper.blend(color), paper);
            assert!(
                (1.25..2.).contains(&seen),
                "{look} on {background}: {seen}, neither hidden nor loud"
            );
            toggle(&mut cx);
        }
    }
}

#[gpui::test]
async fn test_an_empty_task_box_is_visible_and_uncut_on_a_light_page(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let background = "#efeff7ff";
    cx.update(|window, cx| {
        window.set_rem_size(px(24.));
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.ui_font_size = Some(24.0.into());
                settings.theme.experimental_theme_overrides = Some(settings::ThemeStyleContent {
                    colors: settings::ThemeColorsContent {
                        border: Some("#cdd0dcff".to_string().into()),
                        border_variant: Some("#dcdfebff".to_string().into()),
                        text_muted: Some("#5c5f77ff".to_string().into()),
                        editor_background: Some(background.to_string().into()),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            });
        });
    });
    cx.set_state("ˇtop\n\n> [!todo] Tasks\n> - [ ] review the notes\n");
    cx.executor().run_until_parked();
    cx.update_editor(|_, _, cx| cx.notify());
    cx.executor().run_until_parked();

    let callout = cx
        .cx
        .debug_bounds("mdlp-callout-Tasks")
        .expect("the todo box is drawn");
    let title = cx
        .cx
        .debug_bounds("mdlp-callout-title-Tasks")
        .expect("the todo title is drawn");
    let (quads, scale) = cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
    let paper = gpui::Hsla::from(gpui::Rgba::try_from(background).expect("a colour"));
    let box_quad = quads
        .iter()
        .find(|quad| {
            let top = quad.bounds.origin.y.0 / scale;
            let height = quad.bounds.size.height.0 / scale;
            let width = quad.bounds.size.width.0 / scale;
            quad.border_widths.left > gpui::ScaledPixels(0.)
                && top >= f32::from(title.bottom()) - 4.
                && top <= f32::from(callout.bottom())
                && (12.0..=30.0).contains(&width)
                && (12.0..=30.0).contains(&height)
        })
        .expect("the task box border is painted");

    let left_edge = box_quad.bounds.origin.x.0 / scale;
    assert!(
        left_edge >= f32::from(callout.origin.x),
        "the task box overflows the left edge of the Todo box: {left_edge} < {:?}",
        callout.origin.x
    );
    let contrast = super::frames_page::contrast(paper.blend(box_quad.border_color), paper);
    assert!(
        contrast >= 2.5,
        "an empty task box on a light page needs clear contrast, got {contrast}"
    );
}

#[gpui::test]
async fn test_html_table_and_embed_borders_are_seen_on_dark_page(cx: &mut TestAppContext) {
    let background = "#1c1d28ff";
    let paper = gpui::Hsla::from(gpui::Rgba::try_from(background).expect("a colour"));
    let apply_dark_borderless = |cx: &mut gpui::App| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.experimental_theme_overrides = Some(settings::ThemeStyleContent {
                    colors: settings::ThemeColorsContent {
                        border: Some("#00000000".to_string().into()),
                        border_variant: Some("#00000000".to_string().into()),
                        text_muted: Some("#b1b3b5ff".to_string().into()),
                        editor_background: Some(background.to_string().into()),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            });
        });
    };

    let vault = super::note_files::Vault::open(
        cx,
        &[
            (
                "Note.md",
                "Top\n\n<table><tr><td>first<br>second</td><td>third</td></tr></table>\n\n![[Other]]\n",
            ),
            ("Other.md", "Content inside.\n"),
        ],
        "Note.md",
        "Note.md",
    )
    .await;
    vault.cx.update(|_, cx| apply_dark_borderless(cx));
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.focus_handle(cx).focus(window, cx);
    });
    vault.cx.dispatch_action(ToggleReadingMode);
    vault.cx.run_until_parked();
    vault.cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    vault.cx.run_until_parked();

    let table = vault
        .cx
        .debug_bounds("html_table")
        .expect("the HTML table is drawn");
    let header = vault
        .cx
        .debug_bounds("mdlp-embed-header-Other")
        .expect("the embedded note is drawn");
    let (quads, scale) = vault
        .cx
        .update(|window, _| (window.painted_quads(), window.scale_factor()));

    let table_quad = quads
        .iter()
        .find(|quad| {
            let place = quad.bounds.origin - table.scale(scale).origin;
            let size = quad.bounds.size - table.size.scale(scale);
            quad.border_widths.top > gpui::ScaledPixels(0.)
                && [place.x, place.y, size.width, size.height]
                    .iter()
                    .all(|difference| difference.0.abs() <= 2.)
        })
        .expect("the HTML table border quad is painted");
    let table_contrast = super::frames_page::contrast(paper.blend(table_quad.border_color), paper);
    assert!(
        table_contrast >= 1.25,
        "HTML table lines cannot be seen on dark page: contrast {table_contrast}"
    );

    let scaled_header = header.scale(scale);
    let embed_quad = quads
        .iter()
        .find(|quad| {
            quad.border_widths.top > gpui::ScaledPixels(0.)
                && quad.bounds.origin.x <= scaled_header.origin.x
                && quad.bounds.origin.y <= scaled_header.origin.y
                && quad.bounds.right() >= scaled_header.right()
                && quad.bounds.bottom() >= scaled_header.bottom()
                && quad.bounds.size.width < gpui::ScaledPixels(900. * scale)
        })
        .expect("the embedded note frame quad is painted");
    let embed_contrast = super::frames_page::contrast(paper.blend(embed_quad.border_color), paper);
    assert!(
        embed_contrast >= 1.25,
        "embedded note frame cannot be seen on dark page: contrast {embed_contrast}"
    );
}

#[gpui::test]
async fn test_a_formula_in_a_highlight_has_highlight_behind_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇtop\n\n==marked words with $a + b$ inside.== and plain $c + d$.\n");
    cx.executor().run_until_parked();

    for look in ["writing", "reading"] {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.executor().run_until_parked();

        let marked = cx
            .cx
            .debug_bounds("mdlp-formula-a + b")
            .expect("the marked formula is drawn");
        let plain = cx
            .cx
            .debug_bounds("mdlp-formula-c + d")
            .expect("the plain formula is drawn");
        let (quads, scale, mark_bg) = cx.update(|window, cx| {
            (
                window.painted_quads(),
                window.scale_factor(),
                cell_text::mark_background(cx),
            )
        });
        let has_mark_behind = |bounds: gpui::Bounds<Pixels>| {
            let center = bounds.center().scale(scale);
            quads.iter().any(|quad| {
                quad.background.as_solid() == Some(mark_bg) && quad.bounds.contains(&center)
            })
        };
        assert!(
            has_mark_behind(marked),
            "{look}: formula inside ==highlight== has no highlight behind it"
        );
        assert!(
            !has_mark_behind(plain),
            "{look}: plain formula should not have a highlight behind it"
        );
        toggle(&mut cx);
    }
}

/// Words and formulas of one row have a band of one height behind them, also where a fraction
/// has made the row taller.
#[gpui::test]
async fn test_the_highlight_is_as_tall_behind_a_formula_as_behind_words(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(
        "ˇtop\n\n==some $x$ words $\\frac{\\frac{a}{b}}{\\frac{c}{d}}$ end==\n\n==short $y$ row==\n",
    );
    cx.executor().run_until_parked();
    for look in ["writing", "reading"] {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.executor().run_until_parked();
        let bands = cx.update(|window, cx| {
            let mark = cell_text::mark_background(cx);
            let scale = window.scale_factor();
            window
                .painted_quads()
                .iter()
                .filter(|quad| quad.background.as_solid() == Some(mark))
                .map(|quad| {
                    let top = quad.bounds.origin.y.0 / scale;
                    (top, top + quad.bounds.size.height.0 / scale)
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(bands.len(), 8, "{look}: {bands:?}");
        for (top, bottom) in &bands {
            let is_like_its_row = bands
                .iter()
                .filter(|(other_top, other_bottom)| other_top < bottom && top < other_bottom)
                .all(|(other_top, other_bottom)| {
                    (top - other_top).abs() < 1. && (bottom - other_bottom).abs() < 1.
                });
            assert!(is_like_its_row, "{look}: {top}..{bottom} in {bands:?}");
        }
        toggle(&mut cx);
    }
}
