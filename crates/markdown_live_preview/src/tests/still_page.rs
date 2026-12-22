//! The page stays still: line breaks do not rewrap the note.

use super::*;

fn move_to(cx: &mut EditorTestContext, row: u32, column: u32) {
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(row, column)..Point::new(row, column)]);
        });
    });
    cx.executor().run_until_parked();
}

#[gpui::test]
async fn test_enter_around_headings_keeps_the_wrapping(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let words = "words that go on for long enough to wrap ".repeat(8);
    let note = format!("# One {words}\n\nbody {words}\n\n## Two {words}\n\n### Three (x)\n\nend");
    cx.set_state(&format!("ˇ{note}"));
    cx.executor().run_until_parked();
    let rewraps = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| editor.display_map.read(cx).rewrap_count(cx))
    };
    let before = rewraps(&mut cx);

    for (name, row, column) in [
        ("in the text above", 2, 10),
        ("before a heading", 5, 0),
        ("after a heading", 8, 13),
        ("before the first heading", 0, 0),
    ] {
        move_to(&mut cx, row, column);
        cx.dispatch_action(editor::actions::Newline);
        cx.executor().run_until_parked();
        assert_eq!(rewraps(&mut cx), before, "{name}");
    }

    // The rows wrap as they do in a note opened with this text.
    move_to(&mut cx, 11, 0);
    let edited = cx.display_text();
    let text = cx.buffer_text();
    cx.set_state("ˇ");
    cx.executor().run_until_parked();
    cx.set_state(&format!("{text}ˇ"));
    cx.executor().run_until_parked();
    pretty_assertions::assert_eq!(cx.display_text(), edited);
}
