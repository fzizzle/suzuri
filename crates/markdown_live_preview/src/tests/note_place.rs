//! A note opens where it was left, also in the middle of a callout.

use super::note_files::Vault;
use super::reading_behaviour::{
    active, cursor_row, first_visible, frames, long_note, open_result, press, put_cursor, read,
    switch, y_of,
};
use super::*;
use workspace::CloseActiveItem;

async fn open<'a>(cx: &'a mut TestAppContext, files: &[(&str, &str)]) -> Vault<'a> {
    cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
    read(cx, files, files[0].0).await
}

/// Closes the note and has its pane forget it, as when Suzuri is started again.
async fn close(vault: &mut Vault<'_>) {
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.close_active_item(&CloseActiveItem::default(), window, cx)
            })
        })
        .await
        .expect("the note closes");
    vault.workspace.update(vault.cx, |workspace, cx| {
        workspace.active_pane().update(cx, |pane, _| {
            pane.project_item_restoration_data.clear();
        });
    });
    frames(vault);
}

async fn open_file(vault: &mut Vault<'_>, path: &str) {
    let path = vault.folder.join(path);
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })
        .await
        .expect("the note opens");
    // What it held on to is closed, and would still follow its window.
    vault.editor = active(vault);
    settle(vault);
}

/// Until nothing in a note that was just opened moves any more.
fn settle(vault: &mut Vault) {
    for _ in 0..3 {
        frames(vault);
    }
}

/// Scrolls until the line of `text` is `y` below the top of the window.
fn show(vault: &mut Vault, text: &str, y: f32) {
    let note = active(vault);
    let row = note.read_with(vault.cx, |note, cx| {
        let source = note.text(cx);
        source[..source.find(text).expect("in the note")]
            .matches('\n')
            .count() as u32
    });
    for _ in 0..4 {
        note.update_in(vault.cx, |note, window, cx| {
            let map = note.display_snapshot(cx);
            let point =
                editor::display_map::ToDisplayPoint::to_display_point(&Point::new(row, 0), &map);
            note.set_scroll_position(gpui::point(0., f64::from(point.row().0)), window, cx);
        });
        frames(vault);
    }
    for _ in 0..3 {
        let distance = f64::from((y_of(vault, text) - y) / 20.);
        note.update_in(vault.cx, |note, window, cx| {
            let position = note.scroll_position(cx).y;
            let map = note.display_snapshot(cx);
            let position = map.row_for_visual_y(map.visual_y_for_row(position) + distance);
            note.set_scroll_position(gpui::point(0., position), window, cx);
        });
        frames(vault);
    }
}

fn callout(title: &str, lines: std::ops::Range<usize>) -> String {
    let lines = lines
        .map(|index| format!("> line{index:03} of the *box*\n>\n"))
        .collect::<String>();
    format!("> [!note] {title}\n{lines}")
}

fn top(vault: &mut Vault) -> f32 {
    active(vault).read_with(vault.cx, |note, _| {
        f32::from(note.last_bounds().expect("the note is drawn").top())
    })
}

#[track_caller]
fn assert_at(vault: &mut Vault, text: &str, y: f32) {
    let now = y_of(vault, text);
    assert!((now - y).abs() <= 1.5, "{text} is at {now} and was at {y}");
}

#[gpui::test]
async fn test_a_note_opens_in_the_middle_of_a_callout(cx: &mut TestAppContext) {
    let tail = long_note().replace("para", "tail");
    let boxed = callout("Long box", 0..60);
    let note = format!("{}{boxed}\n{tail}", long_note());
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    put_cursor(&mut vault, 0);
    show(&mut vault, "line030", 90.);
    let first = first_visible(&mut vault);
    assert!(first.starts_with("line"), "{first} is in the box");
    let y = y_of(&mut vault, &first);

    for _ in 0..3 {
        close(&mut vault).await;
        open_file(&mut vault, "Note.md").await;
        assert_eq!(first_visible(&mut vault), first);
        assert_at(&mut vault, &first, y);
    }

    // More was written above, before the box and in it.
    close(&mut vault).await;
    let changed = note.replace("para010 ", "New words.\n\npara010 ").replace(
        "> line003 ",
        "> New words.\n>\n> More of them.\n>\n> line003 ",
    );
    vault.write("Note.md", &changed).await;
    settle(&mut vault);
    editor::page_counts::take();
    open_file(&mut vault, "Note.md").await;
    assert_eq!(first_visible(&mut vault), first);
    assert_at(&mut vault, &first, y);
    let counts = editor::page_counts::take()[&vault.editor.entity_id()];
    assert_eq!(counts.late_moves, 0, "{counts:?}");

    // The page is the student's again.
    let note = active(&mut vault);
    note.update_in(vault.cx, |note, window, cx| {
        note.set_scroll_position(gpui::point(0., 3.), window, cx);
    });
    settle(&mut vault);
    let position = note.update(vault.cx, |note, cx| note.scroll_position(cx).y);
    assert_eq!(position, 3.);
}

/// A click in the middle of a callout opens its source there without scrolling.
#[gpui::test]
async fn test_a_note_opens_in_the_source_of_a_callout(cx: &mut TestAppContext) {
    let tail = long_note().replace("para", "tail");
    let boxed = callout("Long box", 0..60);
    let note = format!("{}{boxed}\n{tail}", long_note());
    let row_of = |text: &str| {
        let before = &note[..note.find(text).expect("in the note")];
        before.matches('\n').count() as u32
    };
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    put_cursor(&mut vault, 0);
    show(&mut vault, "line030", 90.);
    put_cursor(&mut vault, row_of("line035"));
    settle(&mut vault);
    let first = first_visible(&mut vault);
    let y = y_of(&mut vault, &first);
    assert!((0. ..600.).contains(&y_of(&mut vault, "line035")));

    for _ in 0..2 {
        close(&mut vault).await;
        open_file(&mut vault, "Note.md").await;
        assert_eq!(first_visible(&mut vault), first);
        assert_at(&mut vault, &first, y);
        assert_eq!(cursor_row(&mut vault), row_of("line035"));
    }
}

#[gpui::test]
async fn test_a_note_opens_in_a_callout_at_its_end(cx: &mut TestAppContext) {
    let note = format!("Words.\n\n{}", callout("Solution", 0..120));
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    put_cursor(&mut vault, 0);
    show(&mut vault, "line100", 90.);
    let first = first_visible(&mut vault);
    let y = y_of(&mut vault, &first);
    for _ in 0..2 {
        close(&mut vault).await;
        open_file(&mut vault, "Note.md").await;
        assert_eq!(first_visible(&mut vault), first);
        assert_at(&mut vault, &first, y);
    }
}

#[gpui::test]
async fn test_a_note_behind_another_is_in_place_when_it_is_shown(cx: &mut TestAppContext) {
    let tail = long_note().replace("para", "tail");
    let note = format!("{}{}\n{tail}", long_note(), callout("Long box", 0..60));
    let mut vault = open(cx, &[("Note.md", &note), ("Other.md", "Words.\n")]).await;
    put_cursor(&mut vault, 0);
    show(&mut vault, "line030", 90.);
    let first = first_visible(&mut vault);
    let y = y_of(&mut vault, &first);
    let path = vault.workspace.read_with(vault.cx, |workspace, cx| {
        let item = workspace.active_item(cx).expect("the note is open");
        item.project_path(cx).expect("it is a file")
    });
    close(&mut vault).await;
    open_file(&mut vault, "Other.md").await;

    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_path_preview(path, None, false, false, false, window, cx)
        })
        .await
        .expect("the note opens");
    // Longer than a note is looked after once it is drawn.
    settle(&mut vault);
    settle(&mut vault);
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.activate_item(1, true, true, window, cx);
            });
        });
    settle(&mut vault);
    assert_at(&mut vault, &first, y);
}

#[gpui::test]
async fn test_a_link_to_a_heading_goes_to_the_heading(cx: &mut TestAppContext) {
    let boxed = callout("Long box", 0..60);
    let tail = long_note().replace("para", "tail");
    let note = format!("{}{boxed}\n{tail}\n## Goal\n\nThe end.\n", long_note());
    let mut vault = open(
        cx,
        &[("Note.md", &note), ("Other.md", "[[Note]] [[Note#Goal]]\n")],
    )
    .await;
    put_cursor(&mut vault, 0);
    show(&mut vault, "line030", 90.);
    let first = first_visible(&mut vault);
    let y = y_of(&mut vault, &first);
    close(&mut vault).await;
    open_file(&mut vault, "Other.md").await;

    for is_reading in [false, true] {
        for (target, expected) in [("Note", first.as_str()), ("Note#Goal", "## Goal")] {
            if is_reading {
                switch(&mut vault);
            }
            let link = active(&mut vault).downgrade();
            vault
                .cx
                .update(|window, cx| open_wikilink(&link, target, window, cx));
            settle(&mut vault);
            let now = y_of(&mut vault, expected);
            assert!(
                (0. ..600.).contains(&now),
                "{target} shows {expected}: {now}"
            );
            if target == "Note" && !is_reading {
                assert_at(&mut vault, expected, y);
            }
            // The heading is not where the student stopped the next time.
            show_again(&mut vault, &first, y, is_reading).await;
        }
    }
}

#[gpui::test]
async fn test_a_result_goes_to_what_was_found(cx: &mut TestAppContext) {
    let boxed = callout("Long box", 0..60);
    let tail = long_note().replace("para", "tail");
    let note = format!("{}{boxed}\n{tail}\nthe velocity of it\n", long_note());
    let mut vault = open(cx, &[("Note.md", &note), ("Other.md", "Words.\n")]).await;
    put_cursor(&mut vault, 0);
    show(&mut vault, "line030", 90.);
    let first = first_visible(&mut vault);
    let y = y_of(&mut vault, &first);
    close(&mut vault).await;

    for is_reading in [false, true] {
        open_file(&mut vault, "Other.md").await;
        if is_reading {
            switch(&mut vault);
        }
        // The second time the note is held at the place it was opened at.
        for is_open in [false, true] {
            if is_open {
                show_again(&mut vault, &first, y, is_reading).await;
                if is_reading {
                    switch(&mut vault);
                }
                open_file(&mut vault, "Note.md").await;
            }
            open_result(&mut vault, "Note.md", "velocity").await;
            settle(&mut vault);
            settle(&mut vault);
            let now = y_of(&mut vault, "the velocity");
            assert!((0. ..600.).contains(&now), "it is at {now}");
        }
        show_again(&mut vault, &first, y, is_reading).await;
    }
}

/// Leaves the note at the first place again and goes back to the other one.
async fn show_again(vault: &mut Vault<'_>, first: &str, y: f32, is_reading: bool) {
    if is_reading {
        switch(vault);
    }
    put_cursor(vault, 0);
    show(vault, first, y);
    close(vault).await;
}

#[gpui::test]
async fn test_a_note_left_while_reading_opens_there(cx: &mut TestAppContext) {
    let boxed = callout("Long box", 0..60);
    let tail = long_note().replace("para", "tail");
    let note = format!("{}{boxed}\n{tail}", long_note());
    let mut vault = open(cx, &[("Note.md", &note), ("Other.md", "Words.\n")]).await;
    put_cursor(&mut vault, 0);
    for target in ["para030", "line030"] {
        switch(&mut vault);
        show(&mut vault, target, 90.);
        let first = first_visible(&mut vault);
        let y = y_of(&mut vault, &first);
        let page_top = top(&mut vault);
        close(&mut vault).await;
        open_file(&mut vault, "Note.md").await;
        assert_at(&mut vault, &first, y);
        close(&mut vault).await;
        open_file(&mut vault, "Other.md").await;
        switch(&mut vault);
        close(&mut vault).await;

        // Now to write in it. The bars above the note are back, and its lines have another height.
        open_file(&mut vault, "Note.md").await;
        let below_top = y_of(&mut vault, &first) - top(&mut vault);
        assert!(
            (below_top - (y - page_top)).abs() < 5.,
            "{first} is {below_top} below the top and was at {y}"
        );
        // An arrow key does not lead back to where the cursor was last seen. It only makes room for
        // the lines that are kept above the cursor.
        assert!(cursor_row(&mut vault) > 40, "at {target}");
        if target == "para030" {
            let y = y_of(&mut vault, &first);
            press(&mut vault, "down");
            let moved = y_of(&mut vault, &first) - y;
            assert!((0. ..75.).contains(&moved), "{first} moved by {moved}");
        }
    }
}

/// The bar with the open files comes in the frame in which the note is shown again.
#[gpui::test]
async fn test_a_note_opens_in_its_place_below_a_bar_that_comes(cx: &mut TestAppContext) {
    let tail = long_note().replace("para", "tail");
    let note = format!("{}{}\n{tail}", long_note(), callout("Long box", 0..60));
    let mut vault = open(cx, &[("Note.md", &note), ("Other.md", "Words.\n")]).await;
    vault
        .cx
        .update_global(|store: &mut settings::SettingsStore, cx| {
            store.update_user_settings(cx, |settings| {
                settings.tab_bar.get_or_insert_default().show =
                    Some(settings::TabBarVisibility::WhenSeveral);
            });
        });
    super::column::show_gutter(&mut vault, false);
    put_cursor(&mut vault, 0);
    for is_read in [false, true] {
        if is_read {
            switch(&mut vault);
        }
        for target in ["para030", "line030"] {
            show(&mut vault, target, 90.);
            let top_alone = top(&mut vault);
            let below_top = y_of(&mut vault, target) - top_alone;
            close(&mut vault).await;
            open_file(&mut vault, "Other.md").await;
            open_file(&mut vault, "Note.md").await;
            let top_below_bar = top(&mut vault);
            assert!(top_below_bar > top_alone, "the bar is there");
            assert_at(&mut vault, target, top_below_bar + below_top);

            // And without it again.
            show(&mut vault, target, 120.);
            let below_top = y_of(&mut vault, target) - top_below_bar;
            close(&mut vault).await;
            close(&mut vault).await;
            open_file(&mut vault, "Note.md").await;
            assert_eq!(top(&mut vault), top_alone);
            assert_at(&mut vault, target, top_alone + below_top);
        }
    }
}

/// A click on a title takes over from whatever brought the reader there.
/// The line below the hint must be free to leave the page when it opens.
#[gpui::test]
async fn the_hint_i_open_takes_over_from_the_line_below_it(cx: &mut TestAppContext) {
    use super::reading_hits::go_to;
    let hint = format!("> [!note]- Hint\n{}\n", "> A paragraph.\n>\n".repeat(12));
    let note = long_note().replace("para040 ", &format!("{hint}para040 "));
    // The title should also be in view with the section near the top.
    let linked = note.replace("para040 ", "## Goal\n\npara040 ");
    let inner = "> > [!note]- Hint\n> > one\n> >\n> > two\n> >\n> > three\n>\n";
    let boxed = callout("Long box", 0..80).replace("> line056 ", &format!("{inner}> line056 "));
    let nested = format!("{}{boxed}\n{}", long_note(), long_note());

    for (row, source) in [
        ("find", &note),
        ("result", &linked),
        ("link", &linked),
        ("writing", &note),
        ("nested", &nested),
    ] {
        let mut cx = cx.clone();
        let other = ("Other.md", "[[Note#Goal]]\n");
        let mut vault = open(&mut cx, &[("Note.md", source), other]).await;
        match row {
            "writing" => {
                let at = note[..note.find("para044").unwrap()].matches('\n').count();
                show(&mut vault, "para036", 60.);
                put_cursor(&mut vault, at as u32);
                switch(&mut vault);
                switch(&mut vault);
            }
            "result" | "link" => {
                close(&mut vault).await;
                open_file(&mut vault, "Other.md").await;
                switch(&mut vault);
                if row == "link" {
                    let from = active(&mut vault).downgrade();
                    vault
                        .cx
                        .update(|window, cx| open_wikilink(&from, "Note#Goal", window, cx));
                } else {
                    open_result(&mut vault, "Note.md", "para042").await;
                }
            }
            _ => {
                switch(&mut vault);
                go_to(
                    &mut vault,
                    if row == "nested" {
                        "line057"
                    } else {
                        "para040"
                    },
                );
            }
        }
        settle(&mut vault);
        let title = "mdlp-callout-title-Hint";
        let box_height = |vault: &mut Vault| {
            vault
                .cx
                .debug_bounds("mdlp-callout-Hint")
                .expect(row)
                .size
                .height
        };
        let folded = box_height(&mut vault);
        let before = vault.cx.debug_bounds(title).expect(row).center().y;
        for action in ["open", "close"] {
            let at = vault.cx.debug_bounds(title).expect(row);
            let click = gpui::point(at.left() + px(40.), at.center().y);
            vault.cx.simulate_click(click, gpui::Modifiers::none());
            frames(&mut vault);
            assert_eq!(
                box_height(&mut vault) > folded,
                action == "open",
                "{row} {action}"
            );
            let after = vault.cx.debug_bounds(title).expect(row).center().y;
            assert!(
                (before - after).abs() <= px(1.),
                "{row} {action}: {before:?} to {after:?}"
            );
        }
    }
}

#[gpui::test]
async fn the_words_in_a_box_after_a_page_turn_survive_a_change_of_width(cx: &mut TestAppContext) {
    let words = "and more words that require another row only in the narrower window";
    let boxed = callout("Long box", 0..60).replace("of the *box*", words);
    let note = format!(
        "{}{boxed}\n{}",
        long_note(),
        long_note().replace("para", "tail")
    );
    for reading in [false, true] {
        let mut cx = cx.clone();
        let mut vault = open(&mut cx, &[("Note.md", &note)]).await;
        if reading {
            switch(&mut vault);
        }
        show(&mut vault, "line030", 90.);
        vault
            .cx
            .dispatch_action(editor::actions::MovePageDown::default());
        settle(&mut vault);
        let first = first_visible(&mut vault);
        assert!(
            first.starts_with("line") && first.as_str() > "line030",
            "{first}"
        );
        let y = y_of(&mut vault, &first);
        for width in [520., 800.] {
            vault.cx.simulate_resize(gpui::size(px(width), px(600.)));
            settle(&mut vault);
            assert_at(&mut vault, &first, y);
        }
    }
}

#[gpui::test]
async fn writing_again_in_a_wrapped_box_keeps_the_line_being_read(cx: &mut TestAppContext) {
    let words = "and more words that make it a line that needs two rows or three of them";
    let line = format!("line029 {words}");
    let boxed = callout("Long box", 0..60)
        .replace("of the *box*", words)
        .replace(&line, &line.replace("them", "ours"));
    let paragraphs = long_note().replace("with **bold**", words);
    let note = format!(
        "{paragraphs}{boxed}\n{}",
        paragraphs.replace("para", "tail")
    );
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    put_cursor(&mut vault, 0);
    switch(&mut vault);
    show(&mut vault, "line030", 90.);
    // The first complete row is the continuation of line029. The gap
    // before line030 changes with the look. Watch the words being read.
    let before = y_of(&mut vault, "ours");
    let edge = top(&mut vault);
    assert!(y_of(&mut vault, "line029") < edge && before >= edge);
    switch(&mut vault);
    assert_at(&mut vault, "ours", before);
    super::reading_behaviour::assert_cursor_in_view(&mut vault);
}

#[gpui::test]
async fn the_match_in_a_box_stays_on_the_way_back_to_a_wide_page(cx: &mut TestAppContext) {
    let words = "and more words that make it a line that needs two rows or three of them";
    let boxed = callout("Long box", 0..60).replace("of the *box*", words);
    let note = format!(
        "{}{boxed}\n{}",
        long_note(),
        long_note().replace("para", "tail")
    );
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    switch(&mut vault);
    super::reading_hits::go_to(&mut vault, "line030");
    settle(&mut vault);
    let y = y_of(&mut vault, "line030");
    for width in [520., 460., 800.] {
        vault.cx.simulate_resize(gpui::size(px(width), px(600.)));
        settle(&mut vault);
        assert_at(&mut vault, "line030", y);
    }
}

#[gpui::test]
async fn a_heading_leaves_room_to_read_its_section(cx: &mut TestAppContext) {
    let note = long_note().replace("para041 ", "## Goal\n\npara041 ");
    for reading in [false, true] {
        let mut cx = cx.clone();
        let mut vault = open(&mut cx, &[("Note.md", &note)]).await;
        if reading {
            switch(&mut vault);
        }
        for start in [None, Some(69.)] {
            if let Some(y) = start {
                show(&mut vault, "## Goal", y);
            }
            let y = start.map(|_| y_of(&mut vault, "## Goal"));
            active(&mut vault).update_in(vault.cx, |editor, window, cx| {
                crate::links::jump_to_heading(editor, "Goal", true, window, cx);
            });
            settle(&mut vault);
            let now = y_of(&mut vault, "## Goal");
            assert!(
                (29. ..150.).contains(&now),
                "reading {reading}, heading at {now}"
            );
            assert!(y_of(&mut vault, "para042") < 600.);
            if let Some(y) = y {
                assert_at(&mut vault, "## Goal", y);
            }
        }
    }
}

#[gpui::test]
async fn zooming_a_diagram_takes_over_from_a_match_below_it(cx: &mut TestAppContext) {
    let note = long_note().replace(
        "para040 ",
        "```mermaid\nflowchart LR\n  Load --> Stress\n```\n\npara040 ",
    );
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    switch(&mut vault);
    super::reading_hits::go_to(&mut vault, "para042");
    let diagram = |vault: &mut Vault| super::book::place_of(vault, "Load --> Stress");
    let before = diagram(&mut vault);
    zoom_mermaid(vault.cx, before.center());
    settle(&mut vault);
    let after = diagram(&mut vault);
    assert!(after.size.height > before.size.height);
    assert_eq!(after.top(), before.top());
}

/// Leave the screen in the middle of a box. What comes in above the visible text
/// changes its position inside the box. Even on reopening it must stand still.
#[gpui::test]
async fn test_what_grows_late_does_not_move_the_text(cx: &mut TestAppContext) {
    let boxed = callout("Long box", 0..60);
    let tail = long_note().replace("para", "tail");
    let note = format!("{}{boxed}\n{tail}", long_note());
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    put_cursor(&mut vault, 0);
    show(&mut vault, "line030", 90.);
    let first = first_visible(&mut vault);
    assert!(
        first.starts_with("line02"),
        "scrolled to the middle, got {first}"
    );
    let y = y_of(&mut vault, &first);
    for reopened in [false, true] {
        if reopened {
            close(&mut vault).await;
            open_file(&mut vault, "Note.md").await;
        }
        let editor = active(&mut vault);
        let (body, at) = vault.cx.update(|_, cx| {
            let buffer = editor.read(cx).buffer().read(cx).snapshot(cx);
            let line = buffer.anchor_after(MultiBufferOffset(note.find("line010").unwrap()));
            crate::page::drawn_in(&editor, line, cx)
        });
        assert_ne!(body, editor);
        vault
            .cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(8));
        for room in [Some((at, px(120.))), None] {
            editor::page_counts::take();
            body.update(vault.cx, |body, cx| body.set_opening(room, cx));
            frames(&mut vault);
            assert_at(&mut vault, &first, y);
            let count = editor::page_counts::take()[&editor.entity_id()];
            assert_eq!(count.late_moves, 0, "reopened {reopened}, {count:?}");
        }
    }
}

/// The formulas are typeset after the note is on the screen, and only then its steps are set.
#[gpui::test]
async fn test_a_note_opens_where_its_steps_were(cx: &mut TestAppContext) {
    let note = format!("{}\n{}", super::book::EXERCISE, long_note());
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    let check_heights = |vault: &Vault| {
        let counts = editor::page_counts::take()[&vault.editor.entity_id()];
        assert_eq!(
            counts.new_heights, 0,
            "a step was resized while drawing {counts:?}"
        );
    };
    editor::page_counts::take();
    switch(&mut vault);
    check_heights(&vault);
    for text in [
        "The outer fibre",
        "Insert all three",
        "Start from the",
        "Compare it",
    ] {
        show(&mut vault, text, 90.);
        let y = y_of(&mut vault, text);
        assert!((y - 90.).abs() < 20., "{text} is at {y}");
        close(&mut vault).await;
        vault.cx.update(|_, cx| cx.set_global(MathCache::default()));
        editor::page_counts::take();
        open_file(&mut vault, "Note.md").await;
        check_heights(&vault);
        assert_at(&mut vault, text, y);
    }
}

/// For the editor a cursor in a formula that is drawn is a selection of all of the formula. It was
/// remembered as one, and the formula was painted as selected when the note was opened again.
#[gpui::test]
async fn test_a_formula_that_was_clicked_is_not_selected_the_next_day(cx: &mut TestAppContext) {
    let note = format!("{}\n{}", super::book::EXERCISE, long_note());
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    vault.cx.simulate_resize(gpui::size(px(1400.), px(900.)));
    switch(&mut vault);
    for is_book in [true, false] {
        super::book::set(&mut vault, is_book);
        let formula = super::book::place_of(&mut vault, "M = F L");
        vault
            .cx
            .simulate_click(formula.center(), gpui::Modifiers::none());
        frames(&mut vault);
        let is_cursor = |vault: &mut Vault| {
            active(vault).read_with(vault.cx, |note, cx| {
                let text = note.buffer().read(cx).snapshot(cx);
                let set = note.selections.newest_anchor();
                let (head, tail) = (set.head().to_point(&text), set.tail().to_point(&text));
                assert!(head.row > 8, "the cursor went to the formula: {head:?}");
                head == tail
            })
        };
        assert!(is_cursor(&mut vault));
        assert_eq!(super::book::painted_areas(&mut vault), []);

        close(&mut vault).await;
        open_file(&mut vault, "Note.md").await;
        assert_eq!(super::book::painted_areas(&mut vault), []);
        assert!(is_cursor(&mut vault), "nothing was selected");
    }
}

/// What was selected with the mouse still is.
#[gpui::test]
async fn test_what_was_selected_is_selected_when_the_note_opens(cx: &mut TestAppContext) {
    let mut vault = open(cx, &[("Note.md", super::book::EXERCISE)]).await;
    vault.cx.simulate_resize(gpui::size(px(1400.), px(900.)));
    switch(&mut vault);
    let selected = |vault: &mut Vault| {
        active(vault).read_with(vault.cx, |note, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let set = note.selections.newest_anchor();
            text.text_for_range(set.range()).collect::<String>()
        })
    };
    let words = "wall.\n\n$$\nM = F L\n$$\n\n**Step 2, find";
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        let start = note.text(cx).find(words).expect("in the note");
        let range = MultiBufferOffset(start)..MultiBufferOffset(start + words.len());
        let effects = editor::SelectionEffects::no_scroll();
        note.change_selections(effects, window, cx, |selections| {
            selections.select_ranges([range])
        });
    });
    frames(&mut vault);
    close(&mut vault).await;
    open_file(&mut vault, "Note.md").await;
    assert_eq!(selected(&mut vault), words);
    assert!(!super::book::painted_areas(&mut vault).is_empty());
}

/// Another program empties a note and writes it again a moment later.
#[gpui::test]
async fn test_a_note_emptied_for_a_moment_stays_at_its_place(cx: &mut TestAppContext) {
    let note = long_note();
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    for reading in [false, true] {
        if reading {
            switch(&mut vault);
        }
        show(&mut vault, "para030", 90.);
        // On a line with nothing to tell it by, and the next one down.
        put_cursor(&mut vault, 64);
        let cursor = cursor_row(&mut vault);
        let top = first_visible(&mut vault);
        assert!(*top > *"para020", "{top}");

        for (again, lines_more) in [
            (note.clone(), 0),
            (note.replace("para010", "one more\n\npara010"), 2),
        ] {
            vault.write("Note.md", "").await;
            frames(&mut vault);
            vault.write("Note.md", &again).await;
            settle(&mut vault);
            assert_eq!(first_visible(&mut vault), top, "reading: {reading}");
            if !reading {
                assert_eq!(cursor_row(&mut vault), cursor + lines_more);
            }
            vault.write("Note.md", &note).await;
            settle(&mut vault);
        }
    }

    // And the place that is kept is not that of the empty note.
    let top = first_visible(&mut vault);
    vault.write("Note.md", "").await;
    frames(&mut vault);
    close(&mut vault).await;
    vault.write("Note.md", &note).await;
    open_file(&mut vault, "Note.md").await;
    assert_eq!(first_visible(&mut vault), top);
}

/// Another program changes the file, and `check` looks at every frame from then on.
async fn written(vault: &mut Vault<'_>, text: &str, check: fn(&mut Vault<'_>)) {
    vault.write("Note.md", text).await;
    vault.cx.run_until_parked();
    check(vault);
    for _ in 0..60 {
        super::reading_behaviour::frame(vault);
        check(vault);
    }
}

/// Lays the sheet after the piece or the row that `text` is in.
fn lay_after(vault: &mut Vault, text: &str) {
    active(vault).update_in(vault.cx, |note, window, cx| {
        let source = note.text(cx);
        let at = source.find(text).expect("in the note");
        let below = note.buffer().read(cx).snapshot(cx);
        let below = below.anchor_after(MultiBufferOffset(at));
        crate::sheet::lay_sheet(note, below, window, cx);
    });
    frames(vault);
}

fn put_cursor_at(vault: &mut Vault, text: &str) {
    let row = active(vault).read_with(vault.cx, |note, cx| {
        let source = note.text(cx);
        let before = &source[..source.find(text).expect("in the note")];
        before.matches('\n').count() as u32
    });
    put_cursor(vault, row);
}

/// The first line under the sheet.
fn first_covered(vault: &mut Vault) -> Option<String> {
    active(vault).update(vault.cx, |note, cx| {
        let row = crate::sheet::covered_from(note, cx)?.row as usize;
        note.text(cx).lines().nth(row).map(str::to_string)
    })
}

#[track_caller]
fn assert_no_secret(vault: &mut Vault<'_>) {
    let page = active(vault).update(vault.cx, |note, cx| note.display_text(cx));
    assert!(!page.contains("secret"), "{page}");
}

fn note_with_secrets() -> String {
    let (shown, covered) = long_note()
        .split_once("para031")
        .map(|(shown, covered)| (shown.to_string(), format!("para031{covered}")))
        .expect("it is long enough");
    shown + &covered.replace("para", "secret")
}

#[gpui::test]
async fn test_a_sheet_stays_when_the_note_is_emptied_and_written_again(cx: &mut TestAppContext) {
    let note = note_with_secrets();
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    for reading in [false, true] {
        if reading {
            switch(&mut vault);
        }
        show(&mut vault, "para025", 90.);
        put_cursor_at(&mut vault, "para028");
        lay_after(&mut vault, "para030");
        let covered = first_covered(&mut vault);
        assert!(
            covered
                .as_ref()
                .is_some_and(|line| line.starts_with("secret031"))
        );
        for again in [note.clone(), note.replace("para010", "one more\n\npara010")] {
            written(&mut vault, "", assert_no_secret).await;
            written(&mut vault, &again, assert_no_secret).await;
            assert_eq!(first_covered(&mut vault), covered, "reading: {reading}");
        }
        close(&mut vault).await;
        open_file(&mut vault, "Note.md").await;
        assert_eq!(first_covered(&mut vault), covered, "it is remembered");
        assert_no_secret(&mut vault);
        active(&mut vault).update_in(vault.cx, |note, window, cx| {
            assert!(crate::sheet::lift_sheet(note, window, cx));
        });
        written(&mut vault, &note, |_| {}).await;
    }
}

const ROWS: &str = "\\begin{aligned}\na &= b \\\\\n&= secret_1 \\\\\n&= secret_2\n\\end{aligned}";

/// Neither as they are written nor drawn.
#[track_caller]
fn assert_one_row(vault: &mut Vault<'_>) {
    assert_no_secret(vault);
    active(vault).read_with(vault.cx, |note, _| {
        let addon = note.addon::<LivePreviewAddon>().expect("it is a note");
        for block in &addon.applied_blocks {
            let is_whole = |key: &MathKey| key.source.trim() == ROWS;
            assert!(!block.math_keys.iter().any(is_whole), "all rows are drawn");
        }
    });
}

#[gpui::test]
async fn test_covered_rows_stay_covered_when_the_note_is_written_again(cx: &mut TestAppContext) {
    let note = format!("Words.\n\nBefore\n\n$$\n{ROWS}\n$$\n\nThe secret end.\n");
    let mut vault = open(cx, &[("Note.md", &note)]).await;
    for reading in [false, true] {
        if reading {
            switch(&mut vault);
        }
        put_cursor_at(&mut vault, "Before");
        lay_after(&mut vault, "a &= b");
        assert_one_row(&mut vault);
        assert_eq!(
            first_covered(&mut vault).as_deref(),
            Some("&= secret_1 \\\\")
        );
        for again in [note.clone(), format!("One more.\n\n{note}")] {
            written(&mut vault, "", assert_one_row).await;
            written(&mut vault, &again, assert_one_row).await;
            assert_eq!(
                first_covered(&mut vault).as_deref(),
                Some("&= secret_1 \\\\")
            );
        }
        active(&mut vault).update_in(vault.cx, |note, window, cx| {
            assert!(crate::sheet::lift_sheet(note, window, cx));
        });
        written(&mut vault, &note, |_| {}).await;
    }
}

fn follow(vault: &mut Vault, target: &str) {
    let note = active(vault).downgrade();
    vault
        .cx
        .update(|window, cx| open_wikilink(&note, target, window, cx));
    settle(vault);
}

#[derive(Clone, Copy, Debug)]
enum Jump {
    /// As search, the outline and a definition make one.
    Selection,
    ToTheVeryEnd,
    LinkToAHeading,
    Back,
    AfterARewrite,
    LinkIntoAClosedNote,
    ToARowStillToCome,
}

#[gpui::test]
async fn a_jump_under_the_sheet_stops_at_its_edge(cx: &mut TestAppContext) {
    let long = format!("{}\n## Goal\n\nThe secret goal.\n", note_with_secrets());
    let rows = format!("Words.\n\nBefore\n\n$$\n{ROWS}\n$$\n\nThe secret end.\n");
    let files = [
        ("Note.md", long.as_str()),
        ("Other.md", "Words.\n"),
        ("Rows.md", rows.as_str()),
    ];
    let jumps = [
        Jump::Selection,
        Jump::ToTheVeryEnd,
        Jump::LinkToAHeading,
        Jump::Back,
        Jump::AfterARewrite,
        Jump::LinkIntoAClosedNote,
        Jump::ToARowStillToCome,
    ];
    // One window for all, as each one that is opened sets up live preview once more.
    let mut vault = open(cx, &files).await;
    let mut failed = Vec::new();
    for reading in [false, true] {
        for jump in jumps {
            // What is read, where the sheet is laid, and what is jumped to.
            let (read, below, target) = match jump {
                Jump::ToARowStillToCome => ("Words", "a &= b", "secret_2"),
                _ => ("para028", "para030", "secret040"),
            };
            let file = match jump {
                Jump::ToARowStillToCome => "Rows.md",
                _ => "Note.md",
            };
            open_file(&mut vault, file).await;
            if active(&mut vault).read_with(vault.cx, |note, _| crate::reading::is_reading(note))
                != reading
            {
                switch(&mut vault);
            }
            // Where "back" goes.
            put_cursor_at(&mut vault, target);
            put_cursor_at(&mut vault, read);
            lay_after(&mut vault, below);
            let covered = first_covered(&mut vault);
            match jump {
                Jump::Selection | Jump::ToARowStillToCome => put_cursor_at(&mut vault, target),
                Jump::ToTheVeryEnd => {
                    active(&mut vault).update_in(vault.cx, |note, window, cx| {
                        let end = note.buffer().read(cx).snapshot(cx).len();
                        note.change_selections(Default::default(), window, cx, |selections| {
                            selections.select_ranges([end..end])
                        });
                    });
                }
                Jump::LinkToAHeading => follow(&mut vault, "Note#Goal"),
                Jump::Back => {
                    vault
                        .workspace
                        .update_in(vault.cx, |workspace, window, cx| {
                            let pane = workspace.active_pane().downgrade();
                            workspace.go_back(pane, window, cx).detach_and_log_err(cx);
                        });
                }
                Jump::AfterARewrite => {
                    written(&mut vault, "", assert_no_secret).await;
                    written(&mut vault, &long, assert_no_secret).await;
                    put_cursor_at(&mut vault, target);
                }
                Jump::LinkIntoAClosedNote => {
                    close(&mut vault).await;
                    open_file(&mut vault, "Other.md").await;
                    follow(&mut vault, "Note#Goal");
                }
            }
            settle(&mut vault);
            let window = vault.cx.update(|window, _| window.viewport_size());
            let said = vault.cx.debug_bounds("sheet-stopped");
            let is_said =
                said.is_some_and(|words| words.top() >= px(0.) && words.bottom() <= window.height);
            let now = first_covered(&mut vault);
            let page = active(&mut vault).update(vault.cx, |note, cx| note.display_text(cx));
            let row = cursor_row(&mut vault);
            let edge = active(&mut vault).update(vault.cx, |note, cx| {
                crate::sheet::covered_from(note, cx).map(|point| point.row)
            });
            if now != covered
                || page.contains("secret")
                || edge.is_none_or(|edge| row >= edge)
                // The end of the note is where End and a click go too, so nothing is said.
                || is_said == matches!(jump, Jump::ToTheVeryEnd)
            {
                failed.push((reading, jump, now, row, edge, is_said));
            }
            // The words are about that jump, and not about a place in sight.
            put_cursor_at(&mut vault, read);
            if vault.cx.debug_bounds("sheet-stopped").is_some() {
                failed.push((reading, jump, first_covered(&mut vault), row, edge, true));
            }
            active(&mut vault).update_in(vault.cx, |note, window, cx| {
                crate::sheet::lift_sheet(note, window, cx);
            });
            close(&mut vault).await;
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[gpui::test]
async fn test_changed_words_are_not_selected_for_overwriting(cx: &mut TestAppContext) {
    let before = "An exercise.\n\nThe scale was 2 metres.\n\nRead the result.\n";
    let after = "An exercise.\n\nThe length is 9 metres.\n\nRead the result.\n";
    let mut vault = open(cx, &[("Note.md", before)]).await;
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([Point::new(2, 14)..Point::new(2, 4)]);
        });
    });
    frames(&mut vault);
    close(&mut vault).await;
    vault.write("Note.md", after).await;
    frames(&mut vault);
    open_file(&mut vault, "Note.md").await;
    assert_eq!(
        active(&mut vault).read_with(vault.cx, |note, cx| note.text(cx)),
        after
    );
    vault.cx.simulate_input("!");
    let written = active(&mut vault).read_with(vault.cx, |note, cx| note.text(cx));
    assert_eq!(written, after.replacen("length", "!length", 1));
}

#[gpui::test]
async fn test_a_backward_selection_moves_with_the_note(cx: &mut TestAppContext) {
    let before = "A load.\n\nThe scale was 2 metres.\n\nRead the result.\n";
    let mut vault = open(cx, &[("Note.md", before)]).await;
    switch(&mut vault);
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([Point::new(2, 15)..Point::new(2, 4)]);
        });
    });
    frames(&mut vault);
    close(&mut vault).await;
    vault
        .write("Note.md", &format!("Another day.\n\n{before}"))
        .await;
    frames(&mut vault);
    open_file(&mut vault, "Note.md").await;
    active(&mut vault).read_with(vault.cx, |note, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let set = note.selections.newest_anchor();
        assert_eq!(set.head().to_point(&text), Point::new(4, 4));
        assert_eq!(set.tail().to_point(&text), Point::new(4, 15));
    });
}

#[gpui::test]
async fn a_tick_forgets_my_sheet_on_reopening(cx: &mut TestAppContext) {
    let note = "Top.\n\n- [ ] do it\n\nBelow.\n\nEnd.\n";
    let mut vault = open(cx, &[("Note.md", note)]).await;
    lay_after(&mut vault, "Below.");
    assert!(first_covered(&mut vault).is_some());
    let at = vault.cx.debug_bounds("mdlp-task-open").unwrap().center();
    vault.cx.simulate_click(at, Modifiers::none());
    settle(&mut vault);
    assert!(active(&mut vault).read_with(vault.cx, |note, cx| note.text(cx).contains("[x]")));
    assert_eq!(first_covered(&mut vault), None);
    vault
        .cx
        .dispatch_action(workspace::Save { save_intent: None });
    settle(&mut vault);
    close(&mut vault).await;
    open_file(&mut vault, "Note.md").await;
    assert_eq!(first_covered(&mut vault), None);
}
