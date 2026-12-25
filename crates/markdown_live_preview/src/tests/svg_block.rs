//! Drawings that are written in the note itself.

use super::column::{bounds, draw, line_of, open, toggle_reading};
use super::*;

const SHAPES: &str = "<rect x=\"5\" y=\"5\" width=\"110\" height=\"30\" fill=\"#335577\"/>";

/// Which rows of `note` are drawn as drawings, and which as other blocks.
fn blocks(note: &str, cx: &mut EditorTestContext) -> Vec<(bool, u32, u32)> {
    cx.set_state(note);
    cx.executor().run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let addon = editor.addon::<LivePreviewAddon>().expect("the addon");
        let markers = addon.markers.as_ref().expect("markers");
        markers
            .blocks
            .iter()
            .chain(&markers.pictures)
            .map(|block| {
                (
                    matches!(block.kind, BlockRenderKind::Svg),
                    block.range.start.to_point(&snapshot).row,
                    block.range.end.to_point(&snapshot).row,
                )
            })
            .collect()
    })
}

#[gpui::test]
async fn test_which_drawings_are_drawn(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let cx = &mut cx;
    let whole = format!("<svg width=\"120\" height=\"40\">{SHAPES}</svg>");
    // On one line it is no block of HTML for Markdown, and with a blank line it is several.
    for (note, expected) in [
        (format!("ˇa\n\n{whole}\n\nb\n"), vec![(true, 2, 2)]),
        (
            format!("ˇa\n\n<svg width=\"9\">\n  {SHAPES}\n\n    <g/>\n</svg>\n\nb\n"),
            vec![(true, 2, 6)],
        ),
        (
            format!("ˇa\n\n<svg>\n{SHAPES}\n</svg>\n<p>more</p>\n\nb\n"),
            vec![(true, 2, 4), (false, 5, 5)],
        ),
        (format!("ˇa\n\nwords {whole} words\n"), vec![(true, 2, 2)]),
        (format!("ˇa\n\n- item\n\n  {whole}\n"), vec![(true, 4, 4)]),
        // Code stays code, and what is not whole stays text.
        (
            format!("ˇa\n\n```html\n{whole}\n```\n\n`{whole}`\n"),
            vec![(false, 2, 4)],
        ),
        (format!("ˇa\n\n    {whole}\n\nb <svg> c\n"), vec![]),
        (
            format!("ˇa\n\n<div>\n{whole}\n</div>\n\nb\n"),
            // With the blank line behind it, as any block of HTML.
            vec![(false, 2, 5)],
        ),
        (
            format!("ˇa\n\n> [!note] T\n> {whole}\n\nb\n"),
            vec![(false, 2, 3)],
        ),
    ] {
        assert_eq!(blocks(&note, cx), expected, "{note}");
    }
}

#[gpui::test]
async fn test_a_written_drawing_is_a_picture(cx: &mut TestAppContext) {
    let note = format!(
        "Behind here\n\nBefore\n\n<svg width=\"120\" height=\"40\">\n{SHAPES}\n\
         <text x=\"9\" y=\"20\">[[no link]]</text>\n</svg>\n\nAfter\n"
    );
    let mut vault = open(cx, &note).await;
    for mode in ["writing", "reading"] {
        draw(&mut vault);
        let picture = bounds(&mut vault, "MDLP-IMAGE-Drawing");
        // With the border that shows it is selected.
        let size = (
            f32::from(picture.size.width),
            f32::from(picture.size.height),
        );
        assert!(
            (size.0 - 124.).abs() < 1. && (size.1 - 44.).abs() < 1.,
            "{mode}: {size:?}"
        );
        let (before, after) = (line_of(&mut vault, "Before"), line_of(&mut vault, "After"));
        assert!(before.1 <= f32::from(picture.top()) + 2., "{mode}");
        assert!(f32::from(picture.bottom()) <= after.0 + 2., "{mode}");
        let text = vault
            .editor
            .update(vault.cx, |editor, cx| editor.display_text(cx));
        assert!(
            !text.contains("rect") && !text.contains("link"),
            "{mode}: {text}"
        );
        toggle_reading(&mut vault);
    }
}
