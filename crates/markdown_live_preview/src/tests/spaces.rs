//! Signs without a picture of their own: spaces that break no line, and signs without a width.

use super::reading_page::{assert_near, place_of};
use super::*;
use crate::reading::ToggleReadingMode;
use editor::{
    EditorStyle,
    display_map::{ChunkReplacement, DisplayRow},
};
use language::LanguageAwareStyling;

const NOTE: &str = "First line.\n\nA force of 10\u{a0}kN, 5\u{202f}mm and a\u{2009}thin one.\n\n## With 3\u{a0}bar\n\nzero\u{200b}width and right\u{200e}ward\n\n`in\u{200b}code`\n";

/// What an editor shows in place of a sign, for the whole text.
fn boxes(cx: &mut EditorTestContext) -> usize {
    cx.update_editor(|editor, _, cx| {
        let display = editor.display_snapshot(cx);
        let style = EditorStyle::default();
        let rows = DisplayRow(0)..DisplayRow(display.max_point().row().0 + 1);
        let styling = LanguageAwareStyling {
            tree_sitter: false,
            diagnostics: false,
        };
        display
            .highlighted_chunks(rows, styling, &style)
            .filter(|chunk| matches!(chunk.replacement, Some(ChunkReplacement::Str(_))))
            .count()
    })
}

/// The wide spaces with something drawn behind or under them.
fn marked(cx: &mut EditorTestContext) -> usize {
    cx.update_editor(|editor, _, cx| {
        let display = editor.display_snapshot(cx);
        let style = EditorStyle::default();
        let rows = DisplayRow(0)..DisplayRow(display.max_point().row().0 + 1);
        let styling = LanguageAwareStyling {
            tree_sitter: false,
            diagnostics: false,
        };
        display
            .highlighted_chunks(rows, styling, &style)
            .filter(|chunk| chunk.text.contains(['\u{a0}', '\u{202f}', '\u{2009}']))
            .filter(|chunk| {
                chunk.style.is_some_and(|style| {
                    style.background_color.is_some() || style.underline.is_some()
                })
            })
            .count()
    })
}

fn move_to(text: &str, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, window, cx| {
        let offset = MultiBufferOffset(editor.text(cx).find(text).expect("in the note"));
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([offset..offset]);
        });
    });
    cx.executor().run_until_parked();
}

#[gpui::test]
async fn test_a_wide_space_in_a_note_is_a_space(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    // The one in code could deceive.
    assert_eq!(boxes(&mut cx), 1);
    assert_eq!(marked(&mut cx), 0);

    // On the line that is being edited too, and nothing moves.
    let place = place_of("thin", &mut cx);
    move_to("force", &mut cx);
    assert_eq!(marked(&mut cx), 0);
    assert_eq!(boxes(&mut cx), 1);
    assert_near(place_of("thin", &mut cx).x, f32::from(place.x), "thin");

    move_to("width and", &mut cx);
    assert_eq!(marked(&mut cx), 0);
    assert_eq!(boxes(&mut cx), 3, "both signs without a width show");

    cx.dispatch_action(ToggleReadingMode);
    cx.executor().run_until_parked();
    assert_eq!(boxes(&mut cx), 1);
    assert_eq!(marked(&mut cx), 0);
}

#[gpui::test]
async fn test_the_source_of_a_note_marks_its_spaces(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.dispatch_action(ToggleLivePreview);
    cx.executor().run_until_parked();
    assert_eq!(boxes(&mut cx), 7);
}
