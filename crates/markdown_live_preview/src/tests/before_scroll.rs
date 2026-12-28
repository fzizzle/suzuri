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
                        let addon = editor.addon_mut::<LivePreviewAddon>().expect("preview");
                        addon.heights.forget();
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
            assert_eq!(
                super::slider_page::bounds(&mut vault, "mdlp-page-move"),
                diagram
            );
            frames(&mut vault);
            assert_eq!(vault.cx.update(|_, cx| geometry(&note, cx)), expected);
        }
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
            let addon = editor.addon_mut::<LivePreviewAddon>().expect("a note");
            addon.heights.forget();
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

/// A second page can already use the shape of the first one before its own
/// bitmap is wanted. Coming up to it from below must not move the next line.
async fn pages_of_one_size(cx: &mut TestAppContext, first: &str, second: &str, file: (&str, &str)) {
    use editor::display_map::BlockId;
    let padding = "A line\n".repeat(150);
    let note = format!("Intro\n\n{first}\n\n{padding}\n{second}\nBelow\n{padding}");
    let line = note.lines().position(|line| line == "Below").unwrap() as u32;
    let mut vault = read(cx, &[("Pages.md", &note), file], "Pages.md").await;
    let mut previous = u32::MAX;
    for width in [800., 500., 400.] {
        vault.cx.simulate_resize(size(px(width), px(750.)));
        frames(&mut vault);
        let rows = vault.editor.update(vault.cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            let addon = editor.addon::<LivePreviewAddon>().expect("a note");
            addon
                .applied_blocks
                .iter()
                .map(|block| {
                    map.block_for_id(BlockId::Custom(block.block_id))
                        .unwrap()
                        .height()
                })
                .collect::<Vec<_>>()
        });
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], rows[1], "the two pages at {width} pixels");
        assert!(
            rows[0] < previous,
            "the page did not fit the narrower width"
        );
        previous = rows[0];
    }
    let page = vault.editor.clone();
    vault.cx.update(|window, cx| {
        page.update(cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            let at = Point::new(line, 0).to_display_point(&map).row().0;
            editor.set_scroll_position(gpui::point(0., f64::from(at) - 3.), window, cx);
        });
        editor::page_counts::take();
        window.refresh();
        window.draw(cx).clear(cx);
        let counts = editor::page_counts::take()
            .remove(&page.entity_id())
            .expect("note");
        assert_eq!((counts.layouts, counts.new_heights), (1, 0));
        page.update(cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            let at = Point::new(line, 0).to_display_point(&map).row().0;
            assert_eq!(f64::from(at) - editor.scroll_position(cx).y, 3.);
        });
    });
}

#[gpui::test]
async fn an_unseen_page_uses_the_aspect_of_its_pdf(cx: &mut TestAppContext) {
    let pdf = super::pdf_page::sheet(&[(300, 100); 2]);
    pages_of_one_size(
        cx,
        "![[slides.pdf#page=1]]",
        "![[slides.pdf#page=2]]",
        ("slides.pdf", &pdf),
    )
    .await;
}

#[gpui::test]
async fn an_unseen_diagram_fits_the_current_width(cx: &mut TestAppContext) {
    let svg = super::frames_page::svg("").replace("0 0 200 100", "0 0 1400 900");
    let page = super::frames_page::page(
        serde_json::json!({"label": "a", "values": [0, 1], "svgs": [svg, svg]}),
    );
    pages_of_one_size(cx, "![[plot.html]]", "![[plot.html]]", ("plot.html", &page)).await;
}

/// A table far beyond the viewport is still needed for the size of its enclosing box.
#[gpui::test]
async fn the_last_table_counts_towards_a_tall_box(cx: &mut TestAppContext) {
    let source = format!(
        "Start\n\n> [!note] Values\n{}>\n> | Name | Load |\n> | --- | --- |\n> | A | 15 |\n> | B | 20 |\n>\n> End.\n\nBelow.",
        "> One line.\n".repeat(150),
    );
    let vault = read(cx, &[("Tall.md", &source)], "Tall.md").await;
    let note = vault.editor.clone();
    vault.cx.update(|window, cx| {
        let total = |editor: &mut Editor, cx: &mut Context<Editor>| {
            let map = editor.display_snapshot(cx);
            map.visual_y_for_row(f64::from(map.max_point().row().0))
        };
        let expected = note.update(cx, total);
        assert!(expected > 150.);
        note.update(cx, |editor, cx| {
            let addon = editor.addon::<LivePreviewAddon>().expect("a note");
            let id = addon.applied_blocks[0].block_id;
            addon.callout_bodies[0].state.lock().editor = None;
            crate::heights::invalidate(editor, |_| true);
            editor.set_block_heights_ahead([(id, 1.)].into_iter().collect(), cx);
        });
        editor::page_counts::take();
        window.refresh();
        window.draw(cx).clear(cx);
        let counts = editor::page_counts::take()
            .remove(&note.entity_id())
            .expect("note");
        assert_eq!((counts.layouts, counts.new_heights), (1, 0));
        assert_eq!(note.update(cx, total), expected);
    });
}

/// A lock removes the "Add property" row without changing the note, the
/// width, the active field or the identity of the card.
#[gpui::test]
async fn the_last_property_row_follows_the_lock(cx: &mut TestAppContext) {
    let source = "---\ntitle: Lab\nload: 10\n---\n\nBelow.\n";
    let vault = read(cx, &[("Lab.md", source)], "Lab.md").await;
    let note = vault.editor.clone();
    let mut draw = |locked| {
        vault.cx.update(|window, cx| {
            note.update(cx, |editor, _| editor.set_read_only(locked));
            editor::page_counts::take();
            window.refresh();
            window.draw(cx).clear(cx);
            let counts = editor::page_counts::take()
                .remove(&note.entity_id())
                .expect("note");
            assert_eq!(
                (counts.layouts, counts.new_heights),
                (1, 0),
                "locked={locked}"
            );
            note.update(cx, |editor, cx| {
                let map = editor.display_snapshot(cx);
                Point::new(5, 0).to_display_point(&map).row()
            })
        })
    };
    let writing = draw(false);
    let locked = draw(true);
    assert!(locked < writing);
    assert_eq!(draw(true), locked);
    assert_eq!(draw(false), writing);
}

/// A hidden delimiter still has a display column for cursor movement. Its
/// rendered width is already known when the concealment is installed.
#[gpui::test]
async fn hiding_bold_and_code_does_not_restart_the_layout(cx: &mut TestAppContext) {
    use std::any::TypeId;
    let text = "Start\n\nNear **a word** and `code`.\n";
    let vault = read(cx, &[("Marks.md", text)], "Marks.md").await;
    let note = vault.editor.clone();
    vault.cx.update(|window, cx| {
        note.update(cx, |editor, cx| {
            let addon = editor.addon::<LivePreviewAddon>().expect("a note");
            let marks = addon.concealments.clone();
            assert!(marks.len() >= 4);
            let owner = TypeId::of::<crate::LivePreviewFoldTag>();
            editor.set_concealments(owner, Vec::new(), cx);
            editor.set_concealments(owner, marks, cx);
        });
        editor::page_counts::take();
        window.refresh();
        window.draw(cx).clear(cx);
        let counts = editor::page_counts::take()
            .remove(&note.entity_id())
            .expect("note");
        assert_eq!((counts.layouts, counts.new_heights), (1, 0));
    });
}

/// A box above or below the screen, in a long note.
async fn away<'a>(cx: &'a mut TestAppContext, body: &str) -> super::note_files::Vault<'a> {
    let body = body.lines().map(|line| format!("> {line}\n"));
    let source = format!(
        "{}\n> [!note] Forces\n{}\n{}",
        "Above.\n".repeat(220),
        body.collect::<String>(),
        "Below.\n".repeat(300)
    );
    let svg = super::frames_page::svg(r#"<circle r="30" cx="70" cy="50"/>"#);
    read(cx, &[("Test.md", &source), ("force.svg", &svg)], "Test.md").await
}

fn scroll(vault: &mut super::note_files::Vault, row: f64) {
    let note = vault.editor.clone();
    note.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., row), window, cx);
    });
    frames(vault);
}

/// The editor of the box, right after a frame in which the box is off the screen.
fn body_after_a_frame(vault: &mut super::note_files::Vault) -> Option<gpui::EntityId> {
    vault.cx.run_until_parked();
    let note = vault.editor.clone();
    vault.cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let addon = note.read(cx).addon::<LivePreviewAddon>().expect("a note");
        let body = addon.callout_bodies[0].state.lock().editor.clone()?;
        assert!(
            !crate::page::is_drawn(addon, &body),
            "the box is off screen"
        );
        Some(body.entity_id())
    })
}

/// A table picture can change size without changing its Markdown. A box
/// just outside the window must not be built and parsed again every frame.
#[gpui::test]
async fn a_box_measured_nearby_is_reused_until_it_is_far_away(cx: &mut TestAppContext) {
    let picture = "| Load | Sketch |\n| --- | --- |\n| 15 | ![](force.svg) |";
    let mut vault = away(cx, picture).await;
    // Start beyond the largest initial window. Jump near the box without
    // drawing it, so it is never in the reserve of recently drawn bodies.
    scroll(&mut vault, 180.);
    let first = body_after_a_frame(&mut vault).expect("a nearby body");
    for _ in 0..3 {
        assert_eq!(body_after_a_frame(&mut vault), Some(first));
    }
    scroll(&mut vault, 450.);
    assert_eq!(body_after_a_frame(&mut vault), None);
}

/// On a busy computer the text of a box is read after the frame that asks for it, and what is in the
/// box later still. Once all is there the height stands, and the box is not made again.
#[gpui::test]
async fn a_box_that_is_read_late_comes_to_rest(cx: &mut TestAppContext) {
    cx.update(crate::frame_wait::have_boxes_come_late);
    let words = "Some words of a box that is read late.\n\n".repeat(12);
    let table = format!("{words}| Name | Load |\n| --- | --- |\n| Tube | $20$ |\n");
    let inner = table.lines().map(|line| format!("> {line}\n"));
    let nested = format!("> [!note] Inner\n{}", inner.collect::<String>());
    for (kind, body) in [("text", words), ("a table", table), ("a box", nested)] {
        let mut cx = cx.clone();
        let mut vault = away(&mut cx, &body).await;
        scroll(&mut vault, 180.);
        let made = (0..10).filter_map(|_| body_after_a_frame(&mut vault));
        assert_eq!(made.collect::<Vec<_>>(), [], "a box with {kind}");
    }
}

/// Long lines are wrapped after the frame that asks for it. A box that is out of sight then still
/// has to tell the boxes around it and the page.
#[gpui::test]
async fn a_long_box_out_of_sight_follows_the_width(cx: &mut TestAppContext) {
    let long = "The load on the bar is known, and so is the stress in it. ".repeat(3);
    let long = format!("{long}\n\n").repeat(60);
    let inner = long.lines().map(|line| format!("> {line}\n"));
    let nested = format!("> [!note] Inner\n{}", inner.collect::<String>());
    for (kind, body) in [("a box", long), ("a box in a box", nested)] {
        let mut cx = cx.clone();
        let mut vault = away(&mut cx, &body).await;
        vault.cx.executor().set_block_on_ticks(0..=0);
        let note = vault.editor.clone();
        let mut total = |vault: &mut super::note_files::Vault, row| {
            scroll(vault, row);
            vault.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                note.update(cx, |editor, cx| {
                    let map = editor.display_snapshot(cx);
                    map.visual_y_for_row(f64::from(map.max_point().row().0))
                })
            })
        };
        let mut last = 0.;
        for width in [500., 1000., 600.] {
            vault.cx.simulate_resize(size(px(width), px(600.)));
            let away = total(&mut vault, 0.);
            let seen = total(&mut vault, 222.);
            assert_eq!(away, seen, "{kind} at {width} px");
            assert_ne!(seen, last, "{kind} at {width} px");
            last = seen;
            total(&mut vault, 0.);
        }
    }
}
