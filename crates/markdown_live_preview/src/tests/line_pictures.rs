//! Pictures in a line of text, which are drawn under it.

use super::column::{bounds, draw, line_of, open, toggle_reading};
use super::note_files::Vault;
use super::*;

const NOTE: &str = "Behind here\n\n\
    Before ![[wide.svg|160x100]] and after it.\n\n\
    Two ![[one.svg|100]] and ![a second](two.svg), in a paragraph\nthat goes on in a second line.\n\n\
    - An item ![[item.svg|120]] with words\n\n\
    > A quote ![[quote.svg|120]] with words\n\n\
    | a | b |\n| --- | --- |\n| ![x](cell.svg) y | 2 |\n\n\
    `code ![[code.svg]] in it` and %%not ![[seen.svg]] here%% that\n\n\
    A note ![[Other]] in a line\n\n\
    ![[first.svg|100]] ![[last.svg|100]]\n\n\
    The end\n";

async fn open_pictures<'a>(cx: &'a mut TestAppContext) -> Vault<'a> {
    let mut vault = open(cx, NOTE).await;
    let picture = r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200"/>"#;
    for name in [
        "wide", "one", "two", "item", "quote", "cell", "code", "seen", "first", "last",
    ] {
        vault.write(&format!("{name}.svg"), picture).await;
    }
    draw(&mut vault);
    vault
}

fn shown(vault: &mut Vault) -> String {
    vault
        .editor
        .update(vault.cx, |editor, cx| editor.display_text(cx))
        // It stands for what is hidden.
        .replace('\u{200b}', "")
}

#[gpui::test]
async fn test_a_picture_in_a_line_is_drawn_under_it(cx: &mut TestAppContext) {
    let mut vault = open_pictures(cx).await;
    for mode in ["writing", "reading"] {
        let text = shown(&mut vault);
        for line in ["Before and after it.", "Two and, in a paragraph"] {
            assert!(text.contains(line), "{line} in {mode}: {text}");
        }
        assert!(text.contains("An item with words"), "{mode}: {text}");
        assert!(text.contains("![[code.svg]]"), "{mode}: {text}");
        assert!(text.contains("A note ![[Other]] in a line"), "{mode}");

        for (selector, width) in [
            ("MDLP-IMAGE-wide.svg", 160.),
            ("MDLP-IMAGE-one.svg", 100.),
            ("MDLP-IMAGE-item.svg", 120.),
            ("MDLP-IMAGE-quote.svg", 120.),
            ("MDLP-IMAGE-first.svg", 100.),
        ] {
            // With the border that shows it is selected.
            let drawn = f32::from(bounds(&mut vault, selector).size.width);
            assert!((drawn - width - 4.).abs() < 1., "{selector}: {drawn}");
        }
        for selector in ["MDLP-IMAGE-code.svg", "MDLP-IMAGE-seen.svg"] {
            assert!(vault.cx.debug_bounds(selector).is_none(), "{selector}");
        }

        let line = line_of(&mut vault, "and after it");
        let next = line_of(&mut vault, "Two ");
        let picture = bounds(&mut vault, "MDLP-IMAGE-wide.svg");
        assert!(line.1 <= f32::from(picture.top()) + 2., "{mode}");
        assert!(f32::from(picture.bottom()) <= next.0 + 2., "{mode}");

        let one = bounds(&mut vault, "MDLP-IMAGE-one.svg");
        let two = bounds(&mut vault, "MDLP-IMAGE-two.svg");
        assert!(
            one.bottom() <= two.top(),
            "{mode}: in the order of the line"
        );
        toggle_reading(&mut vault);
    }
}

#[gpui::test]
async fn test_the_picture_of_an_edited_line_stays(cx: &mut TestAppContext) {
    let mut vault = open_pictures(cx).await;
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let offset = editor.text(cx).find("wide.svg").expect("in the note");
        let place = MultiBufferOffset(offset);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([place..place]);
        });
    });
    draw(&mut vault);
    let text = shown(&mut vault);
    assert!(text.contains("Before ![[wide.svg|160x100]] and"), "{text}");
    bounds(&mut vault, "MDLP-IMAGE-wide.svg");

    // A picture written before another is drawn above it.
    vault.editor.update_in(vault.cx, |editor, _, cx| {
        let offset = editor.text(cx).find("Two ").expect("in the note");
        let place = MultiBufferOffset(offset + "Two ".len());
        editor.edit([(place..place, "![[last.svg|90]] and ")], cx);
    });
    draw(&mut vault);
    let orders = vault.editor.update(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let addon = editor.addon::<LivePreviewAddon>().expect("it has one");
        let mut orders = addon
            .applied_blocks
            .iter()
            .filter(|block| block.range.start.to_point(&snapshot).row == 4)
            .map(|block| {
                let column = block.range.start.to_point(&snapshot).column;
                (column, block.properties.priority)
            })
            .collect::<Vec<_>>();
        orders.sort();
        orders
            .into_iter()
            .map(|(_, order)| order)
            .collect::<Vec<_>>()
    });
    assert_eq!(orders, [0, 1, 2]);
}

/// The body of a callout has the lines of a paragraph drawn as one.
#[gpui::test]
async fn test_pictures_are_under_the_whole_of_joined_lines(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(
        "ˇone ![[a.svg]] and ![[b.svg]]\ntwo ![[c.svg]] more\nthree\n\nfour ![[d.svg]] more\n",
    );
    cx.executor().run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let markers = extract_markers(editor, cx).expect("it is a note");
        let places = |joined: &[(u32, u32)]| {
            let joined = joined.iter().copied().collect();
            crate::line_pictures::places(&markers.pictures, &joined, &snapshot)
                .iter()
                .map(|place| (place.under.to_point(&snapshot).row, place.order))
                .collect::<Vec<_>>()
        };
        assert_eq!(places(&[]), [(0, 0), (0, 1), (1, 0), (4, 0)]);
        assert_eq!(places(&[(0, 1), (1, 2)]), [(2, 0), (2, 1), (2, 2), (4, 0)]);
    });
}
