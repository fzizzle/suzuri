//! The first layout uses the available sizes all the way down to the last box.

use super::reading_behaviour::{frames, read, switch};
use super::*;
use gpui::{Pixels, px, size};

fn drawn_editors(note: &Entity<Editor>, cx: &App) -> Vec<Entity<Editor>> {
    let mut editors = vec![note.clone()];
    let mut index = 0;
    while let Some(editor) = editors.get(index).cloned() {
        let addon = editor.read(cx).addon::<LivePreviewAddon>().expect("a note");
        for body in &addon.callout_bodies {
            if let Some(body) = body.state.lock().editor.clone()
                && crate::page::is_drawn(addon, &body)
            {
                editors.push(body);
            }
        }
        index += 1;
    }
    editors
}

fn geometry(note: &Entity<Editor>, cx: &mut App) -> Vec<gpui::Bounds<Pixels>> {
    drawn_editors(note, cx)
        .iter()
        .map(|editor| {
            let drawn = editor.read(cx).drawn_text().expect("text");
            let end = editor.update(cx, |editor, cx| {
                editor.display_snapshot(cx).max_point().row()
            });
            drawn.row_bounds(end).expect("last line in view")
        })
        .collect()
}

#[gpui::test]
async fn nested_heights_before_scroll(cx: &mut TestAppContext) {
    let diagram = super::slider_page::five("load");
    let files = [
        ("Note.md", "Start\n\n![[Inside]]\n\nEnd of note."),
        (
            "Inside.md",
            r#"Start

> [!note] Forces
> Start
>
> > Start
> >
> > | Name | Load |
> > | --- | --- |
> > | Bar | 15 |
> > | Tube | 20 |
> >
> > $$\frac{M}{L}=F$$
> >
> > ![[move.html]]
> >
> > End of quote.
>
> End of callout.

End of embed."#,
        ),
        ("move.html", diagram.as_str()),
    ];
    let mut vault = read(cx, &files, "Note.md").await;
    vault.cx.simulate_resize(size(px(804.), px(1500.)));
    frames(&mut vault);
    let note = vault.editor.clone();
    for look in ["writing", "reading", "writing again"] {
        if look != "writing" {
            switch(&mut vault);
        }
        let expected = vault.cx.update(|_, cx| geometry(&note, cx));
        assert_eq!(expected.len(), 4, "{look}");
        let diagram = super::slider_page::bounds(&mut vault, "mdlp-page-move");
        assert_eq!(diagram.size.height, px(136.));
        for fresh in [false, true] {
            let (counts, shown) = vault.cx.update(|window, cx| {
                // Invalidate all four maps with no executor turn before the first drawing.
                for editor in drawn_editors(&note, cx) {
                    editor.update(cx, |editor, cx| {
                        let addon = editor.addon::<LivePreviewAddon>().expect("preview");
                        let heights = addon
                            .applied_blocks
                            .iter()
                            .map(|block| (block.block_id, 1.))
                            .collect();
                        editor.set_block_heights_ahead(heights, cx);
                    });
                }
                if fresh {
                    let addon = note.read(cx).addon::<LivePreviewAddon>().expect("a note");
                    addon.callout_bodies[0].state.lock().editor = None;
                }
                editor::page_counts::take();
                window.refresh();
                window.draw(cx).clear(cx);
                let mut counts = editor::page_counts::take();
                let counts = drawn_editors(&note, cx)
                    .iter()
                    .map(|editor| counts.remove(&editor.entity_id()).expect("drawn"))
                    .collect::<Vec<_>>();
                (counts, geometry(&note, cx))
            });
            assert_eq!(counts.len(), 4);
            for count in counts {
                assert_eq!(
                    (count.layouts, count.new_heights),
                    (1, 0),
                    "{look}, fresh={fresh}: {count:?}"
                );
            }
            assert_eq!(shown, expected);
            vault.cx.update(|_, cx| check_offsets(&note, cx));
            assert_eq!(
                super::slider_page::bounds(&mut vault, "mdlp-page-move"),
                diagram
            );
            frames(&mut vault);
            assert_eq!(vault.cx.update(|_, cx| geometry(&note, cx)), expected);
        }
    }
}

/// A quote gets half the spare room of a rounded row above it. The offset
/// required by a hold inside the body must include that space before drawing.
fn check_offsets(note: &Entity<Editor>, cx: &mut App) {
    for pair in drawn_editors(note, cx).windows(2) {
        let (top, predicted) = pair[0].update(cx, |parent, cx| {
            let addon = parent.addon::<LivePreviewAddon>().expect("a note");
            let id = addon.applied_blocks[0].block_id;
            let predicted = addon.heights.body_offset(id).expect("prepared body");
            let row = parent.row_for_block(id, cx).expect("container on the page");
            let top = parent
                .drawn_text()
                .expect("parent")
                .height_of_row(row)
                .start;
            (top, predicted)
        });
        let actual = pair[1].read(cx).drawn_text().expect("child").bounds().top() - top;
        assert!(
            (actual - predicted).abs() <= px(0.5),
            "{actual:?} vs {predicted:?}"
        );
    }
}

/// A request to jump can be far from the scroll anchor. Walk past a bad
/// estimate in each direction without relying on the distant-work queue.
#[gpui::test]
async fn a_jump_prepares_the_short_blocks_behind_a_tall_estimate(cx: &mut TestAppContext) {
    let mut text = "plain\n".repeat(300);
    text.push_str(&"\n---\n".repeat(8));
    let target = Point::new(text.lines().count() as u32, 0);
    text.push_str("Here\n");
    text.push_str(&"\n---\n".repeat(8));
    text.push_str(&"plain\n".repeat(300));
    let mut vault = read(cx, &[("Rules.md", &text)], "Rules.md").await;
    vault.cx.simulate_resize(size(px(860.), px(1000.)));
    frames(&mut vault);
    let note = vault.editor.clone();
    vault.cx.update(|window, cx| {
        let ids = note.update(cx, |editor, cx| {
            editor.change_selections(
                editor::SelectionEffects::no_scroll(),
                window,
                cx,
                |selections| {
                    selections.select_ranges([target..target]);
                },
            );
            let addon = editor.addon::<LivePreviewAddon>().expect("a note");
            let ids = addon
                .applied_blocks
                .iter()
                .map(|block| block.block_id)
                .collect::<Vec<_>>();
            assert_eq!(ids.len(), 16);
            editor.set_block_heights_ahead(ids.iter().map(|id| (*id, 100.)).collect(), cx);
            editor.request_autoscroll(editor::scroll::Autoscroll::center(), cx);
            ids
        });
        editor::page_counts::take();
        window.refresh();
        window.draw(cx).clear(cx);
        let counts = editor::page_counts::take()
            .remove(&note.entity_id())
            .expect("drawn");
        assert_eq!((counts.layouts, counts.new_heights), (1, 0));
        note.update(cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            assert!(editor.scroll_position(cx).y > 200.);
            for id in ids {
                let block = map
                    .block_for_id(editor::display_map::BlockId::Custom(id))
                    .expect("a rule");
                assert_eq!(block.height(), 1);
            }
        });
    });
}

/// A parse can move the text even when the set of blocks stays empty.
/// Disable the synchronous parse, then separate the frames by an executor turn.
#[gpui::test]
async fn a_parse_changes_a_text_line_once_without_a_widget(cx: &mut TestAppContext) {
    use super::reading_behaviour::put_cursor;
    use gpui::{Window, point};
    use multi_buffer::MultiBufferOffset;
    let before = "A line.\n".repeat(20);
    let note = format!("{before}\nTitle\n\nHeld line.\n{}", "Below.\n".repeat(50));
    let mut vault = read(cx, &[("Parse.md", &note)], "Parse.md").await;
    put_cursor(&mut vault, 23);
    let editor = vault.editor.clone();
    editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(point(0., 15.), window, cx);
    });
    frames(&mut vault);
    let observe = |window: &mut Window, cx: &mut App| {
        editor::page_counts::take();
        window.refresh();
        window.draw(cx).clear(cx);
        let counts = editor::page_counts::take()
            .remove(&editor.entity_id())
            .expect("note");
        assert_eq!((counts.layouts, counts.new_heights), (1, 0));
        editor.update(cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            let held = Point::new(23, 0).to_display_point(&map).row();
            let top = editor
                .drawn_text()
                .expect("note")
                .row_bounds(held)
                .expect("held text")
                .top();
            (map.visual_y_for_row(f64::from(held.0)), top)
        })
    };
    let original = vault.cx.update(observe);
    let waiting = vault.cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.hold_line(true, cx);
            let buffer = editor.buffer().read(cx).as_singleton().expect("one buffer");
            buffer.update(cx, |buffer, _| buffer.set_sync_parse_timeout(None));
            let start = MultiBufferOffset(note.find("Title").expect("title"));
            editor.edit([(start..start, "# ")], cx);
        });
        observe(window, cx)
    });
    vault.cx.run_until_parked();
    let parsed = vault.cx.update(observe);
    frames(&mut vault);
    let settled = vault.cx.update(observe);
    assert_eq!(original, waiting);
    assert!(parsed.0 > original.0);
    assert!((parsed.1 - original.1).abs() <= px(1.));
    assert_eq!(parsed, settled);
}
