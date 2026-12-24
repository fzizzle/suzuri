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

/// Some themes, and settings that ask for calm, have borders that are not there.
#[gpui::test]
async fn test_a_task_box_is_seen_without_borders(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇtext\n\n- [ ] open");
    cx.executor().run_until_parked();
    assert!(cx.cx.debug_bounds("mdlp-task-frame").is_none());

    cx.update(|_, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.experimental_theme_overrides = Some(settings::ThemeStyleContent {
                    colors: settings::ThemeColorsContent {
                        border: Some("#00000000".to_string().into()),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            });
        });
    });
    cx.executor().run_until_parked();
    cx.update_editor(|_, _, cx| cx.notify());
    cx.executor().run_until_parked();
    assert!(cx.cx.debug_bounds("mdlp-task-frame").is_some());
}
