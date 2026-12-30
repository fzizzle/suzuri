//! What a reader can do with a page, and what stays as it was.

use super::note_files::Vault;
use super::*;
use crate::reading::{is_reading, measures::Measures};
use gpui::{Modifiers, VisualTestContext};
use workspace::{Item as _, ToolbarItemEvent, ToolbarItemLocation, ToolbarItemView};

pub(super) async fn read<'a>(
    cx: &'a mut TestAppContext,
    files: &[(&str, &str)],
    note: &str,
) -> Vault<'a> {
    let mut vault = Vault::open(cx, files, note, "").await;
    vault.cx.update(|_, cx| {
        let bindings = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        )
        .expect("the default keymap");
        cx.bind_keys(bindings);
    });
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(800.), gpui::px(600.)));
    frames(&mut vault);
    vault
}

pub(super) fn switch(vault: &mut Vault) {
    press(
        vault,
        if cfg!(target_os = "macos") {
            "cmd-e"
        } else {
            "ctrl-e"
        },
    );
}

pub(super) fn press(vault: &mut Vault, keys: &str) {
    vault.cx.simulate_keystrokes(keys);
    frames(vault);
}

/// Long enough for everything that takes a few frames.
pub(super) fn frames(vault: &mut Vault) {
    for _ in 0..30 {
        frame(vault);
    }
}

pub(super) fn frame(vault: &mut Vault) {
    vault
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(16));
    vault.cx.run_until_parked();
    vault.cx.update(|window, cx| window.simulate_next_frame(cx));
    vault.cx.run_until_parked();
}

pub(super) fn active(vault: &mut Vault) -> Entity<Editor> {
    vault.workspace.read_with(vault.cx, |workspace, cx| {
        workspace
            .active_item_as::<Editor>(cx)
            .expect("a note is open")
    })
}

fn file(vault: &mut Vault) -> String {
    active(vault).read_with(vault.cx, |editor, cx| editor.title(cx).to_string())
}

fn text(vault: &mut Vault) -> String {
    active(vault).read_with(vault.cx, |editor, cx| editor.text(cx))
}

fn scroll(vault: &mut Vault) -> f64 {
    active(vault).update(vault.cx, |editor, cx| {
        let row = editor.scroll_position(cx).y;
        editor.display_snapshot(cx).visual_y_for_row(row)
    })
}

fn scroll_to(vault: &mut Vault, lines: f64) {
    active(vault).update_in(vault.cx, |editor, window, cx| {
        let row = editor.display_snapshot(cx).row_for_visual_y(lines);
        editor.set_scroll_position(gpui::point(0., row), window, cx);
    });
    frames(vault);
}

/// The note and the callouts in it that are drawn. One that is open as source is not.
fn editors(vault: &mut Vault) -> Vec<Entity<Editor>> {
    let note = active(vault);
    let mut editors = note.read_with(vault.cx, |note, _| {
        note.addon::<LivePreviewAddon>()
            .into_iter()
            .flat_map(|addon| {
                addon.callout_bodies.iter().filter(|body| {
                    let start = body.state.lock().parent.range.start;
                    let blocks = &addon.applied_blocks;
                    blocks
                        .iter()
                        .any(|block| !block.below && block.range.start == start)
                })
            })
            .filter_map(|body| body.state.lock().editor.clone())
            .collect::<Vec<_>>()
    });
    editors.push(note);
    editors
}

/// Where the line of `text` is on the screen, wherever it is drawn.
pub(super) fn y_of(vault: &mut Vault, text: &str) -> f32 {
    line_of(vault, text).start
}

/// From where to where that line goes.
pub(super) fn line_of(vault: &mut Vault, text: &str) -> Range<f32> {
    editors(vault)
        .into_iter()
        .find_map(|editor| {
            editor.update_in(vault.cx, |editor, window, cx| {
                let offset = editor.text(cx).find(text)?;
                let map = editor.display_snapshot(cx);
                let position = map
                    .buffer_snapshot()
                    .anchor_after(MultiBufferOffset(offset));
                let y = editor.window_y_of_text(position, &map, window, cx)?;
                Some(f32::from(y.start)..f32::from(y.end))
            })
        })
        .unwrap_or_else(|| panic!("{text} is drawn"))
}

fn click(vault: &mut Vault, x: f32, y: f32) {
    vault
        .cx
        .simulate_click(gpui::point(gpui::px(x), gpui::px(y)), Modifiers::none());
    frames(vault);
}

/// Where the text of a page starts.
fn left(vault: &mut Vault) -> f32 {
    active(vault).read_with(vault.cx, |editor, cx| {
        let bounds = editor.last_bounds().expect("the note is drawn");
        let column = f32::from(Measures::new(cx).column_width());
        f32::from(bounds.left()) + ((f32::from(bounds.size.width) - column) / 2.).max(24.)
    })
}

pub(super) fn put_cursor(vault: &mut Vault, row: u32) {
    active(vault).update_in(vault.cx, |editor, window, cx| {
        editor.change_selections(
            editor::SelectionEffects::no_scroll(),
            window,
            cx,
            |selections| selections.select_ranges([Point::new(row, 0)..Point::new(row, 0)]),
        );
    });
    frames(vault);
}

pub(super) fn cursor_row(vault: &mut Vault) -> u32 {
    active(vault).update(vault.cx, |editor, cx| {
        // Not through what is drawn: a cursor in a drawn formula would be at the end of it there.
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let head = editor.selections.newest_anchor().head();
        head.to_point(&snapshot).row
    })
}

/// Paragraphs with something to hide in each.
pub(super) fn long_note() -> String {
    (0..60)
        .map(|index| format!("para{index:03} with **bold** and `code`\n\n"))
        .collect()
}

#[gpui::test]
async fn test_nothing_on_a_page_can_be_changed(cx: &mut TestAppContext) {
    let note = "alpha\n\n| a | b |\n|---|---|\n| c | d |\n\nomega\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    vault
        .cx
        .write_to_clipboard(ClipboardItem::new_string("x".into()));
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    for keys in [
        "a",
        "enter",
        "tab",
        "space",
        "backspace",
        "delete",
        &format!("{modifier}-v"),
        &format!("{modifier}-x"),
        &format!("{modifier}-b"),
        &format!("{modifier}-z"),
    ] {
        press(&mut vault, keys);
        assert_eq!(text(&mut vault), note, "after {keys}");
    }
    switch(&mut vault);
    press(&mut vault, "a");
    assert_ne!(text(&mut vault), note, "writing goes on afterwards");
}

#[gpui::test]
async fn test_a_task_can_be_ticked_and_is_saved(cx: &mut TestAppContext) {
    let note = "words\n\n- [ ] one\n- [ ] two";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    let y = y_of(&mut vault, "- [ ] two") + 8.;
    let left = left(&mut vault);
    for step in 0..20 {
        click(&mut vault, left + step as f32 * 6., y);
        if text(&mut vault) != note {
            break;
        }
    }
    let ticked = "words\n\n- [ ] one\n- [x] two";
    assert_eq!(text(&mut vault), ticked);

    let editor = active(&mut vault);
    let project = vault
        .workspace
        .read_with(vault.cx, |workspace, _| workspace.project().clone());
    editor
        .update_in(vault.cx, |editor, window, cx| {
            assert!(editor.is_dirty(cx) && editor.can_save(cx));
            editor.save(Default::default(), project, window, cx)
        })
        .await
        .expect("the note is saved");
    assert!(!editor.read_with(vault.cx, |editor, cx| editor.is_dirty(cx)));
    // Without an end of its last line, behind which one would go on with a sentence.
    assert_eq!(text(&mut vault), ticked);
}

#[gpui::test]
async fn test_keys_scroll_the_page(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &long_note())], "Note.md").await;
    switch(&mut vault);
    let near = |left: f64, right: f64| (left - right).abs() < 0.05;

    vault.cx.simulate_keystrokes("down");
    let begun = scroll(&mut vault);
    assert!(begun > 0. && begun < 3., "{begun} lines at once");
    frame(&mut vault);
    let further = scroll(&mut vault);
    assert!(further > begun && further < 3., "{further} after {begun}");
    // Another press on the way adds to the first.
    press(&mut vault, "down");
    assert!(near(scroll(&mut vault), 6.));
    press(&mut vault, "up");
    assert!(near(scroll(&mut vault), 3.));

    let page = active(&mut vault).read_with(vault.cx, |editor, _| {
        editor.visible_line_count().expect("the note is drawn")
    });
    press(&mut vault, "space");
    let second = scroll(&mut vault);
    assert!(second > 3. + page / 2. && second <= 3. + page, "{second}");
    press(&mut vault, "pagedown");
    let third = scroll(&mut vault);
    assert!(
        third > second + page / 2. && third <= second + page,
        "{third}"
    );
    press(&mut vault, "shift-space");
    assert!(near(scroll(&mut vault), second));
    press(&mut vault, "pageup");
    assert!(near(scroll(&mut vault), 0.));

    press(&mut vault, "end");
    let bottom = scroll(&mut vault);
    let last = y_of(&mut vault, "para059");
    assert!(last > 500. && last < 600., "the last line is at {last}");
    press(&mut vault, "down");
    assert!(near(scroll(&mut vault), bottom));
    press(&mut vault, "home");
    assert_eq!(scroll(&mut vault), 0.);
    vault
        .cx
        .update(|window, cx| assert_eq!(window.simulate_next_frame(cx), 0, "nothing goes on"));
}

#[gpui::test]
async fn test_the_place_stays_when_switching(cx: &mut TestAppContext) {
    let mut note = long_note();
    note.push_str("> [!note] Long box\n");
    for index in 0..40 {
        note.push_str(&format!("> line{index:03} of the *box*\n>\n"));
    }
    note.push_str(&long_note().replace("para", "tail"));
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    put_cursor(&mut vault, 0);

    // In the plain text, where the callout starts, and in the middle of it.
    for (target, scrolled) in [("para030", 0.3), ("Long box", 0.), ("line020", 0.)] {
        for _ in 0..3 {
            // What is above is measured when it is first drawn.
            let row = note[..note.find(target).expect("in the note")]
                .matches('\n')
                .count() as u32;
            active(&mut vault).update_in(vault.cx, |editor, window, cx| {
                let map = editor.display_snapshot(cx);
                let point = editor::display_map::ToDisplayPoint::to_display_point(
                    &Point::new(row, 0),
                    &map,
                );
                let y = f64::from(point.row().0) + scrolled;
                editor.set_scroll_position(gpui::point(0., y), window, cx);
            });
            frames(&mut vault);
        }
        if target == "line020" {
            let line_height = 20.;
            let past = (y_of(&mut vault, target) - 60.) / line_height;
            let scrolled = scroll(&mut vault);
            scroll_to(&mut vault, scrolled + f64::from(past));
        }
        for _ in 0..2 {
            // The box of a callout stays where it is. Its title has more room in it on a page.
            let is_title = target == "Long box";
            let (first, allowed) = if is_title {
                (target.to_string(), 12.)
            } else {
                (first_visible(&mut vault), 1.5)
            };
            let y_of_first = |vault: &mut Vault| {
                if !is_title {
                    return y_of(vault, &first);
                }
                match vault.cx.debug_bounds("mdlp-callout-title-Long box") {
                    Some(title) => f32::from(title.top()),
                    // The cursor has opened its source.
                    None => y_of(vault, &first),
                }
            };
            let before = y_of_first(&mut vault);
            editor::page_counts::take();
            switch(&mut vault);
            // The bars that come back would be over a line at the very top.
            let top = active(&mut vault).read_with(vault.cx, |editor, _| {
                f32::from(editor.last_bounds().expect("the note is drawn").top())
            });
            let before = before.max(top);
            let after = y_of_first(&mut vault);
            let counts = editor::page_counts::take();
            let counts = counts[&active(&mut vault).entity_id()];
            assert_eq!(counts.late_moves, 0, "{target} {counts:?}");
            assert!(
                (before - after).abs() <= allowed,
                "{first} went from {before} to {after}"
            );
            if !active(&mut vault).read_with(vault.cx, |editor, _| is_reading(editor)) {
                assert_cursor_in_view(&mut vault);
            }
        }
    }
}

/// The first line of the note's own words on the screen.
pub(super) fn first_visible(vault: &mut Vault) -> String {
    let top = active(vault).read_with(vault.cx, |editor, _| {
        f32::from(editor.last_bounds().expect("the note is drawn").top())
    });
    let words = ["para", "line", "tail"];
    let mut candidates = Vec::new();
    for editor in editors(vault) {
        let text = editor.read_with(vault.cx, |editor, cx| editor.text(cx));
        for line in text.lines() {
            let line = line.trim_start_matches(['>', ' ']);
            if words.iter().any(|word| line.starts_with(word)) {
                let key = line[..7].to_string();
                let y = y_of(vault, &key);
                if y >= top - 1. && y < 600. {
                    candidates.push((y, key));
                }
            }
        }
    }
    candidates
        .into_iter()
        .min_by(|(left, _), (right, _)| left.total_cmp(right))
        .expect("words are on the screen")
        .1
}

#[gpui::test]
async fn test_the_cursor_waits_or_goes_where_the_reader_is(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &long_note())], "Note.md").await;
    put_cursor(&mut vault, 4);
    switch(&mut vault);
    press(&mut vault, "down");
    switch(&mut vault);
    assert_eq!(cursor_row(&mut vault), 4, "it is still on the screen");

    switch(&mut vault);
    press(&mut vault, "space");
    press(&mut vault, "space");
    let first = first_visible(&mut vault);
    switch(&mut vault);
    let row = cursor_row(&mut vault);
    let line = text(&mut vault)
        .lines()
        .nth(row as usize)
        .map(str::to_string)
        .expect("the cursor is in the note");
    assert!(line.starts_with(&first), "{line} instead of {first}");
}

#[track_caller]
pub(super) fn assert_cursor_in_view(vault: &mut Vault) {
    let (y, bounds) = active(vault).update_in(vault.cx, |editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let cursor = editor.selections.newest_anchor().head();
        let y = editor.window_y_of_text(cursor, &map, window, cx);
        y.zip(editor.last_bounds().copied())
            .expect("the note is drawn")
    });
    assert!(
        y.start >= bounds.top() - gpui::px(1.) && y.end <= bounds.bottom() + gpui::px(1.),
        "the cursor is at {y:?} in {bounds:?}"
    );
}

/// The cursor can be at the bottom of the page, which has more lines on it than the screen has
/// while the note is written.
#[gpui::test]
async fn test_the_cursor_is_in_view_when_the_reader_goes_on_writing(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &long_note())], "Note.md").await;
    for scrolled in [0., 30.] {
        switch(&mut vault);
        scroll_to(&mut vault, scrolled);
        let first = first_visible(&mut vault);
        let y = y_of(&mut vault, &first);
        let last = (0..60)
            .filter(|index| y_of(&mut vault, &format!("para{index:03}")) + 24. <= 600.)
            .last()
            .expect("the page is not empty");
        put_cursor(&mut vault, last * 2);

        switch(&mut vault);
        assert_eq!(cursor_row(&mut vault), last * 2, "that is where it was");
        assert_cursor_in_view(&mut vault);
        // The text has made room for it, and no more than that.
        assert!(y_of(&mut vault, &first) < y);
        assert!(y_of(&mut vault, &format!("para{last:03}")) > 540.);
    }
}

/// A cursor in a formula or a callout opens its source, and what is below moves.
#[gpui::test]
async fn test_no_source_opens_when_the_reader_goes_on_writing(cx: &mut TestAppContext) {
    let widgets = "$$\nx = 1\n$$\n\n> [!note] Box\n> inside\n\n";
    let note = format!(
        "{}{widgets}{}",
        long_note(),
        long_note().replace("para", "tail")
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    for _ in 0..3 {
        let row = active(&mut vault).update(vault.cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            editor::display_map::ToDisplayPoint::to_display_point(&Point::new(120, 0), &map).row()
        });
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            editor.set_scroll_position(gpui::point(0., f64::from(row.0)), window, cx);
        });
        frames(&mut vault);
    }
    let below = y_of(&mut vault, "tail000");
    assert!(below > 0. && below < 300., "{below}");
    switch(&mut vault);
    let row = cursor_row(&mut vault) as usize;
    let line = note.lines().nth(row).expect("the cursor is in the note");
    assert!(line.starts_with("tail000"), "{line}");
}

/// No paragraph is in view. The next letter must not turn a fence
/// into text and expose the Markdown inside the example, or land in the header of a table.
#[gpui::test]
async fn writing_again_beside_something_taller_than_the_page(cx: &mut TestAppContext) {
    let rows = |row: fn(usize) -> String| (0..75).map(row).collect::<String>();
    let code = rows(|row| format!("example {row}\n"));
    let cells = rows(|row| format!("| cell {row} | {row} |\n"));
    let steps = rows(|row| format!("x_{{{row}}} &= {row} \\\\\n"));
    let code = format!("````\n{code}");
    let table = format!("| Name | Value |\n| --- | --- |\n{cells}");
    let formula = format!("$$\n\\begin{{aligned}}\n{steps}\\end{{aligned}}\n$$\n");
    // Without a line beside it the letter comes before all of it, and not into one of its rows.
    for (above, body) in [
        ("Title\n\n", &*code),
        ("Title\n\n", &*table),
        ("Title\n\n", &*formula),
        ("", table.trim_end()),
        ("", formula.trim_end()),
    ] {
        writing_again_beside(above, body, &mut cx.new_app()).await;
    }
}

async fn writing_again_beside(above: &str, body: &str, cx: &mut TestAppContext) {
    let source = format!("{above}{body}");
    let mut vault = read(cx, &[("Note.md", &source)], "Note.md").await;
    put_cursor(&mut vault, above.lines().count().saturating_sub(1) as u32);
    switch(&mut vault);
    scroll_to(&mut vault, 15.);
    let line = |vault: &mut Vault, row| {
        active(vault).update_in(vault.cx, |editor, window, cx| {
            let buffer = editor.buffer().read(cx).snapshot(cx);
            let at = buffer.anchor_after(Point::new(row, 0));
            crate::reading::screen_y(editor, at, window, cx)
                .unwrap()
                .start
        })
    };
    let first = (3..78)
        .find(|row| line(&mut vault, *row) >= px(28.))
        .unwrap();
    let before = line(&mut vault, first);
    assert!(
        (px(28.)..px(60.)).contains(&before),
        "{first} at {before:?}"
    );
    switch(&mut vault);
    let after = line(&mut vault, first);
    assert!(
        (after - before).abs() <= px(1.5),
        "{first} at {before:?} to {after:?} in {source:.20}"
    );
    assert_eq!(text(&mut vault), source, "only a letter changes the note");
    press(&mut vault, "g");
    if !above.is_empty() {
        assert_cursor_in_view(&mut vault);
    }
    let written = text(&mut vault);
    let before = written.strip_suffix(body).expect("the body is whole");
    assert_eq!(before.trim_end(), format!("{above}g").replace("\n\n", "\n"));
}

/// Only somebody who was writing in a formula finds its source open again.
#[gpui::test]
async fn test_a_click_on_the_page_opens_no_source(cx: &mut TestAppContext) {
    let note = "one\n\n$$\nx = 1\n$$\n\n> [!note] Box\n> inside\n\ntwo\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    for (clicked, beside) in [(3, 5), (7, 8)] {
        put_cursor(&mut vault, clicked);
        switch(&mut vault);
        assert_eq!(cursor_row(&mut vault), beside);

        put_cursor(&mut vault, clicked);
        switch(&mut vault);
        switch(&mut vault);
        assert_eq!(cursor_row(&mut vault), clicked, "it was written in");
        put_cursor(&mut vault, 0);
        switch(&mut vault);
    }
}

/// A pinned question lies on the first lines of the page.
#[gpui::test]
async fn test_nothing_is_missed_under_a_pinned_question(cx: &mut TestAppContext) {
    let question = "one word of a long question after the other ".repeat(6);
    let note = format!("> [!question] What\n> {question}\n\n{}", long_note());
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .markdown_live_preview
                    .get_or_insert_default()
                    .pinned_question = Some(true);
            });
        });
    });
    switch(&mut vault);
    let top = |vault: &mut Vault| {
        let top = active(vault).read_with(vault.cx, |editor, _| {
            editor.last_bounds().expect("the note is drawn").top()
        });
        let strip = vault.cx.debug_bounds("mdlp-question-strip");
        f32::from(strip.map_or(top, |strip| strip.bottom()))
    };
    let seen = |vault: &mut Vault| {
        let top = top(vault);
        (0..60)
            .filter(|index| {
                let y = y_of(vault, &format!("para{index:03}"));
                y >= top - 1. && y + 24. <= 601.
            })
            .collect::<Vec<_>>()
    };
    let mut pages = vec![seen(&mut vault)];
    for key in ["space", "space", "shift-space", "shift-space"] {
        press(&mut vault, key);
        pages.push(seen(&mut vault));
    }
    for (index, pair) in pages.windows(2).enumerate() {
        let (above, below) = if index < 2 {
            (&pair[0], &pair[1])
        } else {
            (&pair[1], &pair[0])
        };
        // One that is cut on both pages would be missing here.
        let next = above.last().map(|last| last + 1);
        assert!(next.as_ref() >= below.first(), "{above:?}, then {below:?}");
        assert!(above.first() < below.first(), "{above:?}, then {below:?}");
    }

    // Nor is the cursor put there.
    press(&mut vault, "space");
    assert!(vault.cx.debug_bounds("mdlp-question-strip").is_some());
    let first = seen(&mut vault)[0];
    switch(&mut vault);
    let row = cursor_row(&mut vault) as usize;
    let line = note.lines().nth(row).expect("the cursor is in the note");
    assert!(line.starts_with(&format!("para{first:03}")), "{line}");
}

/// Something in the toolbar of a pane.
struct Bar(&'static str, ToolbarItemLocation);

impl gpui::EventEmitter<ToolbarItemEvent> for Bar {}

impl gpui::Render for Bar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let name = self.0;
        div().size_5().debug_selector(move || name.into())
    }
}

impl ToolbarItemView for Bar {
    fn set_active_pane_item(
        &mut self,
        _: Option<&dyn workspace::ItemHandle>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> ToolbarItemLocation {
        self.1
    }
}

#[gpui::test]
async fn test_only_the_note_is_seen_and_everything_is_back_afterwards(cx: &mut TestAppContext) {
    let files = [("Note.md", "words\n"), ("code.rs", "fn main() {}\n")];
    let mut vault = read(cx, &files, "Note.md").await;
    let frame_of = |vault: &mut Vault| {
        let editor = active(vault);
        editor.read_with(vault.cx, |editor, _| {
            (
                *editor.last_bounds().expect("the note is drawn"),
                editor.is_page(),
            )
        })
    };
    let has_bars = |vault: &mut Vault| {
        vault
            .workspace
            .read_with(vault.cx, |workspace, cx| workspace.status_bar_visible(cx))
    };
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            let toolbar = workspace.active_pane().read(cx).toolbar().clone();
            toolbar.update(cx, |toolbar, cx| {
                for bar in [
                    Bar("path-bar", ToolbarItemLocation::PrimaryLeft),
                    Bar("search-bar", ToolbarItemLocation::Secondary),
                ] {
                    let bar = cx.new(|_| bar);
                    toolbar.add_item(bar, window, cx);
                }
            });
        });
    vault
        .workspace
        .update(vault.cx, |workspace, _| workspace.centered_layout = true);
    frames(&mut vault);
    let is_drawn = |vault: &mut Vault, bar: &'static str| vault.cx.debug_bounds(bar).is_some();
    assert!(is_drawn(&mut vault, "path-bar"));
    let writing = frame_of(&mut vault);
    assert!(has_bars(&mut vault));
    switch(&mut vault);
    let reading = frame_of(&mut vault);
    assert!(reading.1);
    assert!(!has_bars(&mut vault));
    assert!(reading.0.top() < writing.0.top(), "the path is gone");
    assert!(is_drawn(&mut vault, "TAB-0"), "the open files stay");
    assert!(reading.0.bottom() >= writing.0.bottom());
    assert_eq!(reading.0.size.width, gpui::px(800.), "the padding is gone");
    assert!(!is_drawn(&mut vault, "path-bar"));
    assert!(is_drawn(&mut vault, "search-bar"), "the reader opened it");

    // A file of another kind keeps what belongs to it.
    let path = vault.folder.join("code.rs");
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })
        .await
        .expect("the file opens");
    frames(&mut vault);
    assert!(has_bars(&mut vault));
    assert!(!frame_of(&mut vault).1);

    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            pane.update(cx, |pane, cx| pane.activate_item(0, true, true, window, cx));
        });
    frames(&mut vault);
    switch(&mut vault);
    assert!(has_bars(&mut vault));
    assert_eq!(frame_of(&mut vault), writing);
}

#[gpui::test]
async fn test_the_place_stays_when_the_bar_with_the_open_files_comes_or_goes(
    cx: &mut TestAppContext,
) {
    let note = long_note();
    let files = [("Note.md", note.as_str()), ("Other.md", "words\n")];
    let mut vault = read(cx, &files, "Note.md").await;
    vault
        .cx
        .update_global(|store: &mut settings::SettingsStore, cx| {
            store.update_user_settings(cx, |settings| {
                settings.tab_bar.get_or_insert_default().show =
                    Some(settings::TabBarVisibility::WhenSeveral);
            });
        });
    frames(&mut vault);
    let note = active(&mut vault);
    let place = |vault: &mut Vault| {
        let top = note.read_with(vault.cx, |editor, _| {
            editor.last_bounds().expect("the note is drawn").top()
        });
        let line = first_visible(vault);
        let y = y_of(vault, &line) - f32::from(top);
        (top, line, y)
    };
    for is_read in [false, true] {
        if is_read {
            switch(&mut vault);
        }
        for lines in [30., 90.] {
            scroll_to(&mut vault, lines);
            let alone = place(&mut vault);
            let path = vault.folder.join("Other.md");
            let other = vault
                .workspace
                .update_in(vault.cx, |workspace, window, cx| {
                    workspace.open_abs_path(path, Default::default(), window, cx)
                })
                .await
                .expect("the file opens");
            frames(&mut vault);
            let pane = vault
                .workspace
                .read_with(vault.cx, |workspace, _| workspace.active_pane().clone());
            pane.update_in(vault.cx, |pane, window, cx| {
                pane.activate_item(0, true, true, window, cx);
            });
            frames(&mut vault);
            let with_another = place(&mut vault);
            assert!(with_another.0 > alone.0, "the bar is there");
            assert_eq!(with_another.1, alone.1);
            assert!((with_another.2 - alone.2).abs() <= 1.);

            pane.update_in(vault.cx, |pane, window, cx| {
                pane.remove_item(other.item_id(), false, true, window, cx);
            });
            frames(&mut vault);
            let alone_again = place(&mut vault);
            assert_eq!(alone_again.0, alone.0);
            assert_eq!(alone_again.1, alone.1);
            assert!((alone_again.2 - alone.2).abs() <= 1.);
        }
    }
}

#[gpui::test]
async fn test_a_click_follows_a_link_and_a_key_leads_back(cx: &mut TestAppContext) {
    let mut note = long_note();
    note.push_str("[**strong** words](Other.md)\n\nsee [[Other#Deep]]\n\n[[Nowhere]]\n\n");
    note.push_str("a claim[^1]\n\n");
    note.push_str(&long_note().replace("para", "tail"));
    note.push_str("[^1]: the source\n");
    let other = format!("# Other\n\n{}## Deep\n\nend\n", long_note());
    let mut vault = read(cx, &[("Note.md", &note), ("Other.md", &other)], "Note.md").await;
    switch(&mut vault);
    let row = note[..note.find("[**strong").expect("the link")]
        .matches('\n')
        .count() as f64;
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., row - 5.), window, cx);
    });
    frames(&mut vault);
    let place = y_of(&mut vault, "[**strong");
    let x = left(&mut vault) + 40.;

    // Text with its own marks, which the editor draws.
    click(&mut vault, x, place + 8.);
    assert_eq!(file(&mut vault), "Other.md");
    let other = active(&mut vault);
    assert!(other.read_with(vault.cx, |editor, _| is_reading(editor)));
    press(&mut vault, "alt-left");
    assert_eq!(file(&mut vault), "Note.md");
    assert!((y_of(&mut vault, "[**strong") - place).abs() < 1.5);

    // A heading of another page, and one step back from it.
    let y = y_of(&mut vault, "see [[Other") + 8.;
    let mut x = x;
    while file(&mut vault) == "Note.md" && x < 200. {
        click(&mut vault, x, y);
        x += 10.;
    }
    assert_eq!(file(&mut vault), "Other.md");
    let deep = y_of(&mut vault, "## Deep");
    assert!((0. ..600.).contains(&deep), "the heading is at {deep}");
    press(&mut vault, "alt-left");
    assert_eq!(file(&mut vault), "Note.md");
    assert!((y_of(&mut vault, "[**strong") - place).abs() < 1.5);

    // Nothing is made of a link that leads nowhere, and that is said.
    let y = y_of(&mut vault, "[[Nowhere]]") + 8.;
    let start = left(&mut vault);
    click(&mut vault, start + 30., y);
    assert_eq!(file(&mut vault), "Note.md");
    let toast =
        workspace::notifications::NotificationId::Named("markdown-live-preview-wikilink".into());
    assert!(
        vault
            .workspace
            .read_with(vault.cx, |workspace, _| workspace.has_notification(&toast))
    );

    // The footnote's mark stands behind the words.
    let y = y_of(&mut vault, "a claim") + 8.;
    let at = scroll(&mut vault);
    let mut x = start + 30.;
    while scroll(&mut vault) == at && x < 200. {
        click(&mut vault, x, y);
        x += 3.;
    }
    let source = y_of(&mut vault, "[^1]: the source");
    assert!((0. ..600.).contains(&source), "the source is at {source}");
    press(&mut vault, "alt-left");
    assert!((scroll(&mut vault) - at).abs() < 0.1);
}

fn drag(vault: &mut Vault, from: (f32, f32), to: (f32, f32)) {
    let point = |(x, y): (f32, f32)| gpui::point(gpui::px(x), gpui::px(y));
    let cx: &mut VisualTestContext = vault.cx;
    cx.simulate_mouse_down(point(from), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(point(to), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(point(to), MouseButton::Left, Modifiers::none());
    frames(vault);
}

fn copied(vault: &mut Vault) -> Option<String> {
    let copy = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    vault
        .cx
        .write_to_clipboard(ClipboardItem::new_string("nothing".into()));
    press(vault, copy);
    vault.cx.read_from_clipboard().and_then(|item| item.text())
}

#[gpui::test]
async fn test_what_is_selected_is_copied_as_markdown(cx: &mut TestAppContext) {
    let note = "a **bold** word\n\n> [!note] Box\n> with *leaning* text\n\n| a |\n|---|\n| **c** d |\n\nend\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    assert_eq!(copied(&mut vault).as_deref(), Some("nothing"));

    let left = left(&mut vault);
    let y = y_of(&mut vault, "a **bold**") + 8.;
    drag(&mut vault, (left + 1., y), (left + 600., y));
    assert_eq!(copied(&mut vault).as_deref(), Some("a **bold** word"));

    let y = y_of(&mut vault, "with *leaning*") + 8.;
    let body = editors(&mut vault).remove(0);
    let body_left = body.read_with(vault.cx, |body, _| {
        f32::from(body.last_bounds().expect("the callout is drawn").left())
    });
    drag(&mut vault, (body_left + 1., y), (left + 600., y));
    assert_eq!(copied(&mut vault).as_deref(), Some("with *leaning* text"));
    let cell = vault
        .cx
        .debug_bounds("mdlp-cell-0-0")
        .expect("the table is drawn");
    let y = f32::from(cell.center().y);
    let edge = f32::from(cell.left());
    drag(&mut vault, (edge + 9., y), (edge + 400., y));
    assert_eq!(copied(&mut vault).as_deref(), Some("**c** d"));
    assert_eq!(text(&mut vault), note);
    switch(&mut vault);
    switch(&mut vault);
    // The keys still belong to the page, and only one thing is selected.
    let note = active(&mut vault);
    assert!(note.update_in(vault.cx, |note, window, _| note.is_focused(window)));
    let y = y_of(&mut vault, "a **bold**") + 8.;
    drag(&mut vault, (left + 1., y), (left + 600., y));
    assert_eq!(copied(&mut vault).as_deref(), Some("a **bold** word"));
    switch(&mut vault);
}

/// The marks are not seen on a page, so nobody can begin a selection before them. A copy has both
/// of a pair or none.
#[gpui::test]
async fn test_a_copy_has_no_mark_without_its_other_one(cx: &mut TestAppContext) {
    let step = "**Step one, cut it.** Then *turn* the ==part== with `care`";
    let note = format!("{step}\n\n> [!note] Box\n> **Hold *it*** well.\n\nend\n");
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    let left = left(&mut vault);
    let y = y_of(&mut vault, "**Step one") + 8.;
    drag(&mut vault, (left + 1., y), (left + 700., y));
    assert_eq!(copied(&mut vault).as_deref(), Some(step));

    let select = |vault: &mut Vault, words: &str| {
        let start = note.find(words).expect("in the note");
        active(vault).update_in(vault.cx, |editor, window, cx| {
            let effects = editor::SelectionEffects::no_scroll();
            editor.change_selections(effects, window, cx, |selections| {
                let range = MultiBufferOffset(start)..MultiBufferOffset(start + words.len());
                selections.select_ranges([range])
            });
        });
        copied(vault)
    };
    for (selected, copy) in [
        ("cut it.** Then *tu", "**cut it.** Then *tu*"),
        ("** Then *", " Then "),
        ("one, cut", "one, cut"),
        ("the ==part== with", "the ==part== with"),
        ("part== with `ca", "==part== with `ca`"),
    ] {
        assert_eq!(select(&mut vault, selected).as_deref(), Some(copy));
    }

    // The words of a box are a text of their own.
    let end = select(&mut vault, "end");
    assert_eq!(end.as_deref(), Some("end"));
    let y = y_of(&mut vault, "**Hold") + 8.;
    let body = editors(&mut vault).remove(0);
    let body_left = body.read_with(vault.cx, |body, _| {
        f32::from(body.last_bounds().expect("the callout is drawn").left())
    });
    drag(&mut vault, (body_left + 1., y), (left + 700., y));
    assert_eq!(copied(&mut vault).as_deref(), Some("**Hold *it*** well."));
}

/// The line ends where the formula begins, which stands for all of its source.
#[gpui::test]
async fn test_a_line_above_a_formula_is_copied_without_it(cx: &mut TestAppContext) {
    let note = "top\n\n> [!note] Box\n> The sum is\n> $$F = ma$$\n\nend\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    let (x, y) = place(&mut vault, "The sum is");
    let position = gpui::point(gpui::px(x), gpui::px(y));
    for click_count in 1..=3 {
        vault.cx.simulate_event(gpui::MouseDownEvent {
            position,
            click_count,
            ..Default::default()
        });
        vault.cx.simulate_event(gpui::MouseUpEvent {
            position,
            click_count,
            ..Default::default()
        });
    }
    frames(&mut vault);
    let copied = copied(&mut vault).expect("the line is selected");
    assert_eq!(copied.trim_end(), "The sum is");
}

/// Whether what shows a selection lies under all of a drawn formula.
fn is_marked(formula: gpui::Bounds<Pixels>, vault: &mut Vault) -> bool {
    let (paths, scale) = vault
        .cx
        .update(|window, _| (window.painted_path_bounds(), window.scale_factor()));
    let (start, end) = (
        formula.origin.scale(scale),
        formula.bottom_right().scale(scale),
    );
    paths
        .iter()
        .any(|path| path.contains(&start) && path.contains(&end))
}

/// A formula has no text on the screen that could be marked. While writing its source is shown.
#[gpui::test]
async fn test_a_selected_formula_looks_selected(cx: &mut TestAppContext) {
    let formula = "$$\nF = ma\n$$";
    let note = format!("top\n\nfirst\n\n{formula}\n\nlast\n");
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    let drawn = vault.cx.debug_bounds("mdlp-math").expect("a formula");
    assert!(!is_marked(drawn, &mut vault));
    let left = left(&mut vault);
    let above = (left + 1., y_of(&mut vault, "first") + 8.);
    let below = (left + 200., y_of(&mut vault, "last") + 8.);
    drag(&mut vault, above, below);
    assert!(is_marked(drawn, &mut vault));
    let expected = format!("first\n\n{formula}\n\nlast");
    assert_eq!(copied(&mut vault).as_deref(), Some(expected.as_str()));

    // From there only as far as into it, and from it to what is below.
    let inside = (f32::from(drawn.center().x), f32::from(drawn.center().y));
    for (from, to) in [(above, inside), (below, inside)] {
        drag(&mut vault, from, to);
        let copied = copied(&mut vault).expect("something is selected");
        assert!(copied.contains(formula), "{copied}");
        assert!(is_marked(drawn, &mut vault), "{copied}");
    }
    // The line above it ends where it begins.
    drag(&mut vault, above, (left + 600., above.1));
    assert!(!is_marked(drawn, &mut vault));
}

/// A cursor can stand before a block at the start of a note or of a callout.
#[gpui::test]
async fn test_a_block_with_the_cursor_alone_does_not_look_selected(cx: &mut TestAppContext) {
    let table = "| a | b |\n| - | - |\n| 1 | 2 |";
    let boxed = format!("> [!note] Box\n> {}\n", table.replace('\n', "\n> "));
    let notes = [
        "---\ntitle: Beam\n---\n# Beam\n\nend\n".to_string(),
        format!("# Beam\n\n{boxed}\nend\n"),
        "# Beam\n\n> [!note] Box\n> $$F = ma$$\n\nend\n".to_string(),
    ];
    for note in notes {
        let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
        for _ in 0..2 {
            frames(&mut vault);
            let (paths, scale) = vault
                .cx
                .update(|window, _| (window.painted_path_bounds(), window.scale_factor()));
            let wide = gpui::px(100.).scale(scale);
            assert!(
                paths.iter().all(|path| path.size.width < wide),
                "{note}: {paths:?}"
            );
            switch(&mut vault);
        }
    }
}

fn row_in(note: &str, text: &str) -> u32 {
    let before = &note[..note.find(text).expect("in the note")];
    before.matches('\n').count() as u32
}

/// A place in the line of `text`, wherever it is drawn.
fn place(vault: &mut Vault, text: &str) -> (f32, f32) {
    let y = y_of(vault, text) + 8.;
    let left = editors(vault)
        .iter()
        .find_map(|editor| {
            editor.read_with(vault.cx, |editor, cx| {
                let is_there = editor.text(cx).contains(text);
                is_there.then(|| f32::from(editor.last_bounds().expect("drawn").left()))
            })
        })
        .expect("it is drawn");
    (left + 40., y)
}

/// The press that opens a callout takes away what was pressed, which never hears of the release.
#[gpui::test]
async fn test_a_click_after_one_that_opened_a_callout(cx: &mut TestAppContext) {
    let note = "alpha beta\n\n> [!note] Box\n> gamma delta\n\n> epsilon zeta\n\nomega\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    // A press in the gutter selects the line.
    active(&mut vault).update(vault.cx, |editor, cx| editor.set_show_gutter(false, cx));
    let row_of = |text: &str| row_in(note, text);
    // As slow as a hand: what a press changes is drawn before the button comes up.
    let slow_click = |vault: &mut Vault, (x, y): (f32, f32)| {
        let at = gpui::point(gpui::px(x), gpui::px(y));
        vault
            .cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        frames(vault);
        vault
            .cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        frames(vault);
    };
    for text in ["gamma delta", "epsilon zeta"] {
        for leaves_by_key in [false, true] {
            put_cursor(&mut vault, 0);
            assert_eq!(editors(&mut vault).len(), 3, "both are drawn");
            let at = place(&mut vault, text);
            slow_click(&mut vault, at);
            assert_eq!(cursor_row(&mut vault), row_of(text));
            assert_eq!(editors(&mut vault).len(), 2, "{text} is open");
            if leaves_by_key {
                put_cursor(&mut vault, 0);
            }
            let y = y_of(&mut vault, "omega") + 8.;
            let left = place(&mut vault, "alpha").0;
            slow_click(&mut vault, (left, y));
            assert_eq!(cursor_row(&mut vault), row_of("omega"), "after {text}");
            assert_eq!(editors(&mut vault).len(), 3);
        }

        let at = place(&mut vault, text);
        slow_click(&mut vault, at);
        let (_, y) = place(&mut vault, "alpha");
        let left = place(&mut vault, "alpha").0 - 40.;
        let point = |x: f32| gpui::point(gpui::px(x), gpui::px(y));
        vault
            .cx
            .simulate_mouse_down(point(left + 1.), MouseButton::Left, Modifiers::none());
        frames(&mut vault);
        for x in [left + 200., left + 700.] {
            vault
                .cx
                .simulate_mouse_move(point(x), MouseButton::Left, Modifiers::none());
            frames(&mut vault);
        }
        vault
            .cx
            .simulate_mouse_up(point(left + 700.), MouseButton::Left, Modifiers::none());
        frames(&mut vault);
        assert_eq!(copied(&mut vault).as_deref(), Some("alpha beta"));
    }
    press(&mut vault, "x");
    assert_eq!(text(&mut vault), note.replace("alpha beta", "x"));
}

/// Fails where an editor would go on selecting for ever.
fn stop_endless_selecting(vault: &mut Vault) -> Vec<Subscription> {
    let editors = editors(vault);
    vault.cx.update(|_, cx| {
        editors
            .iter()
            .map(|editor| {
                let mut changes = 0;
                cx.subscribe(editor, move |_, event: &EditorEvent, _| {
                    if matches!(event, EditorEvent::SelectionsChanged { .. }) {
                        changes += 1;
                        assert!(changes < 100, "the selection changes without end");
                    }
                })
            })
            .collect()
    })
}

/// A press that selects columns is not over when its selection is.
#[gpui::test]
async fn test_every_press_that_opens_a_callout_ends(cx: &mut TestAppContext) {
    let note = "alpha beta\n\n> [!note] Box\n> gamma delta\n\n> epsilon zeta\n\nomega\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    active(&mut vault).update(vault.cx, |editor, cx| editor.set_show_gutter(false, cx));
    let shift = |modifiers: Modifiers| Modifiers {
        shift: true,
        ..modifiers
    };
    let secondary = vault.cx.update(|_, cx| Modifiers::secondary_key(cx));
    for (button, modifiers) in [
        (MouseButton::Left, Modifiers::none()),
        (MouseButton::Middle, Modifiers::none()),
        (MouseButton::Left, shift(Modifiers::none())),
        (MouseButton::Left, shift(Modifiers::alt())),
        (MouseButton::Left, shift(secondary)),
    ] {
        for text in ["gamma delta", "epsilon zeta"] {
            let case = format!("{button:?} {modifiers:?} on {text}");
            put_cursor(&mut vault, 0);
            assert_eq!(editors(&mut vault).len(), 3, "both are drawn: {case}");
            let bodies = editors(&mut vault);
            let subscriptions = stop_endless_selecting(&mut vault);
            let (x, y) = place(&mut vault, text);
            let at = gpui::point(gpui::px(x), gpui::px(y));
            vault.cx.simulate_mouse_down(at, button, modifiers);
            frames(&mut vault);
            assert_eq!(cursor_row(&mut vault), row_in(note, text), "{case}");
            assert_eq!(editors(&mut vault).len(), 2, "it is open: {case}");
            let note_editor = active(&mut vault);
            for body in bodies.iter().filter(|body| **body != note_editor) {
                let is_pressed = body.read_with(vault.cx, |body, _| {
                    body.has_pending_selection() || body.selections.is_extending()
                });
                assert!(!is_pressed, "{case}");
            }
            // The button coming up would paste what was selected last.
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            vault
                .cx
                .update(|_, cx| cx.write_to_primary(ClipboardItem::new_string(String::new())));
            vault.cx.simulate_mouse_up(at, button, modifiers);
            frames(&mut vault);

            // Once it is drawn again, dragging elsewhere has nothing to do with it.
            put_cursor(&mut vault, 0);
            let (x, y) = place(&mut vault, "alpha");
            drag(&mut vault, (x - 39., y), (x + 700., y));
            assert_eq!(cursor_row(&mut vault), 0, "{case}");
            assert_eq!(editors(&mut vault).len(), 3, "both are drawn: {case}");
            assert_eq!(copied(&mut vault).as_deref(), Some("alpha beta"), "{case}");
            drop(subscriptions);
        }
    }
    assert_eq!(text(&mut vault), note);
}

/// A cursor in a callout that is drawn stands for all of it, but nothing was selected.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[gpui::test]
async fn test_a_click_on_a_callout_leaves_what_was_selected_before(cx: &mut TestAppContext) {
    let note = "alpha\n\n> [!note] Box\n> gamma delta\n\nomega\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    vault
        .cx
        .update(|_, cx| cx.write_to_primary(ClipboardItem::new_string("pasted ".into())));
    let (x, y) = place(&mut vault, "gamma delta");
    let at = gpui::point(gpui::px(x), gpui::px(y));
    vault
        .cx
        .simulate_mouse_down(at, MouseButton::Middle, Modifiers::none());
    vault.cx.run_until_parked();
    let selected = vault.cx.update(|_, cx| cx.read_from_primary());
    assert_eq!(
        selected.and_then(|item| item.text()).as_deref(),
        Some("pasted ")
    );
}

#[gpui::test]
async fn test_the_search_marks_what_is_drawn(cx: &mut TestAppContext) {
    let note = format!(
        "a value $v + w$ here\n\n{}> [!note]- Box\n> the velocity $v^2$ of\n\n```rust\nlet v = 1;\n```\n",
        long_note()
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    let editor = active(&mut vault);
    let search = |vault: &mut Vault, at: Option<usize>, words: &[&str]| {
        editor.update_in(vault.cx, |editor, window, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let matches = words
                .iter()
                .map(|word| {
                    let start = note.find(word).expect("in the note");
                    snapshot.anchor_before(MultiBufferOffset(start))
                        ..snapshot.anchor_after(MultiBufferOffset(start + 1))
                })
                .collect::<Vec<_>>();
            editor.update_matches(&matches, at, Default::default(), window, cx);
            if let Some(at) = at {
                editor.activate_match(at, &matches, Default::default(), window, cx);
            }
        });
        frames(vault);
    };
    // What is marked in place of a source, or in a callout as text.
    let marks = |vault: &mut Vault, editor: &Entity<Editor>, key: HighlightKey| {
        editor.read_with(vault.cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .background_highlight(key)
                .into_iter()
                .flat_map(|(_, ranges)| ranges.iter())
                .map(|range| snapshot.text_for_range(range.clone()).collect::<String>())
                .collect::<Vec<_>>()
        })
    };
    let widgets = HighlightKey::MarkdownLivePreview(198);
    let found = HighlightKey::BufferSearchHighlights;
    let words = ["v + w", "velocity", "v^2", "v = 1"];
    search(&mut vault, Some(0), &words);
    let marked = marks(&mut vault, &editor, widgets);
    assert!(marked.contains(&"$v + w$".to_string()), "{marked:?}");

    // It opens the callout the next one is in, and comes to it.
    search(&mut vault, Some(2), &words);
    let body = callout_body_editors(&editor, vault.cx);
    assert_eq!(body.len(), 1, "the callout is open");
    assert_eq!(marks(&mut vault, &body[0], widgets), ["$v^2$"]);
    assert_eq!(marks(&mut vault, &body[0], found), ["v", "v"]);
    let y = y_of(&mut vault, "the velocity");
    assert!((0. ..600.).contains(&y), "it is at {y}");
    let in_code = editor.read_with(vault.cx, |editor, cx| {
        editor
            .addon::<LivePreviewAddon>()
            .expect("live preview is attached")
            .markdown_blocks
            .values()
            .map(|(_, markdown, _)| markdown.read(cx).search_highlights().to_vec())
            .collect::<Vec<_>>()
    });
    assert_eq!(in_code, [vec![12..13]]);
    assert!(vault.cx.debug_bounds("mdlp-found").is_none());
    search(&mut vault, Some(0), &["Box"]);
    let title = vault.cx.debug_bounds("mdlp-callout-title-Box");
    let title = title.expect("the callout is drawn");
    let mark = vault.cx.debug_bounds("mdlp-found");
    assert!(title.contains(&mark.expect("the title is marked").center()));

    editor.update_in(vault.cx, |editor, window, cx| {
        editor.clear_matches(window, cx)
    });
    frames(&mut vault);
    let none: [&str; 0] = [];
    assert_eq!(marks(&mut vault, &editor, widgets), none);
    assert_eq!(marks(&mut vault, &body[0], widgets), none);
    assert_eq!(marks(&mut vault, &body[0], found), none);
}

/// Finds `words` in `note` and opens it there, as Enter in the results of a folder search does.
pub(super) async fn open_result(vault: &mut Vault<'_>, note: &str, words: &str) {
    let path = vault.folder.join(note);
    let project = vault
        .workspace
        .read_with(vault.cx, |workspace, _| workspace.project().clone());
    let buffer = project
        .update(vault.cx, |project, cx| project.open_local_buffer(path, cx))
        .await
        .expect("the note is there");
    let results = vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            let excerpts = cx.new(|cx| {
                let snapshot = buffer.read(cx).snapshot();
                let start = snapshot.text().find(words).expect("in the note");
                let found = language::ToPoint::to_point(&start, &snapshot)
                    ..language::ToPoint::to_point(&(start + words.len()), &snapshot);
                let mut excerpts = MultiBuffer::new(language::Capability::ReadWrite);
                let key = multi_buffer::PathKey::for_buffer(&buffer, cx);
                excerpts.set_excerpts_for_path(key, buffer.clone(), [found], 2, cx);
                excerpts
            });
            let results = cx.new(|cx| {
                let mut results = Editor::for_multibuffer(excerpts, Some(project), window, cx);
                results.set_is_results_list();
                results
            });
            workspace.add_item_to_active_pane(Box::new(results.clone()), None, true, window, cx);
            results
        });
    frames(vault);
    results.update_in(vault.cx, |results, window, cx| {
        let start = results.text(cx).find(words).expect("it is listed");
        let found = MultiBufferOffset(start)..MultiBufferOffset(start + words.len());
        results.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([found])
        });
    });
    press(vault, "alt-enter");
    assert_eq!(file(vault), note);
}

/// The texts behind which `editor` draws a mark of the kind `key`.
fn marked(vault: &mut Vault, editor: &Entity<Editor>, key: HighlightKey) -> Vec<String> {
    editor.read_with(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        editor
            .background_highlight(key)
            .into_iter()
            .flat_map(|(_, ranges)| ranges.iter())
            .map(|range| snapshot.text_for_range(range.clone()).collect())
            .collect()
    })
}

const RESULT: HighlightKey = HighlightKey::MarkdownLivePreview(199);

#[gpui::test]
async fn test_a_result_is_marked_until_the_next_key_or_click(cx: &mut TestAppContext) {
    let note = format!("{}the **velocity** of it\n\n{}", long_note(), long_note());
    let files = [("Other.md", "words\n"), ("Note.md", &note)];
    let mut vault = read(cx, &files, "Other.md").await;
    switch(&mut vault);

    // First a note that was not open yet, then the same one again.
    for ends_with_key in [true, false] {
        open_result(&mut vault, "Note.md", "velocity").await;
        let editor = active(&mut vault);
        assert!(editor.read_with(vault.cx, |editor, _| is_reading(editor)));
        assert_eq!(marked(&mut vault, &editor, RESULT), ["velocity"]);
        let y = y_of(&mut vault, "the **velocity**");
        assert!((0. ..600.).contains(&y), "it is at {y}");
        for _ in 0..10 {
            frame(&mut vault);
        }
        assert_eq!(marked(&mut vault, &editor, RESULT), ["velocity"]);

        // A talk that starts with Shift is about what was found.
        vault.cx.simulate_modifiers_change(Modifiers::shift());
        vault.cx.simulate_modifiers_change(Modifiers::none());
        assert_eq!(marked(&mut vault, &editor, RESULT), ["velocity"]);
        let thing = vault
            .cx
            .update(|_, cx| crate::page::thing_of_attention(&editor, cx))
            .expect("the result is on the screen");
        let found = editor.read_with(vault.cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            snapshot.text_for_range(thing.range).collect::<String>()
        });
        assert_eq!(found, "the **velocity** of it");

        if ends_with_key {
            press(&mut vault, "down");
        } else {
            let from = gpui::point(gpui::px(400.), gpui::px(300.));
            vault
                .cx
                .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            let to = from + gpui::point(gpui::px(3.), gpui::px(3.));
            vault
                .cx
                .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            frames(&mut vault);
            assert_eq!(marked(&mut vault, &editor, RESULT), ["velocity"]);
            click(&mut vault, 400., 300.);
        }
        assert!(marked(&mut vault, &editor, RESULT).is_empty());
    }
    assert_eq!(text(&mut vault), note);

    // Whoever writes sees the cursor there.
    switch(&mut vault);
    open_result(&mut vault, "Note.md", "velocity").await;
    let editor = active(&mut vault);
    assert!(marked(&mut vault, &editor, RESULT).is_empty());
    assert_eq!(cursor_row(&mut vault), 120);
}

#[gpui::test]
async fn test_a_result_in_a_callout_is_brought_into_view(cx: &mut TestAppContext) {
    let mut note = format!(
        "{}> [!note]- Folded\n> the velocity $v^2$ of\n\n",
        long_note()
    );
    note.push_str("> [!note] Tall\n");
    for index in 0..80 {
        note.push_str(&format!("> line{index:03} of the *box*\n>\n"));
    }
    note.push_str(&format!("\n{}", long_note().replace("para", "tail")));
    let files = [
        ("Other.md", "words\n"),
        ("Folded.md", &note),
        ("Tall.md", &note),
        ("Formula.md", &note),
    ];
    let mut vault = read(cx, &files, "Other.md").await;
    switch(&mut vault);

    for (file, words, line) in [
        ("Tall.md", "line060", "line060"),
        ("Folded.md", "velocity", "the velocity"),
        // Both again in a note that is open already, and stands somewhere else.
        ("Tall.md", "velocity", "the velocity"),
        ("Folded.md", "line060", "line060"),
    ] {
        open_result(&mut vault, file, words).await;
        let y = y_of(&mut vault, line);
        assert!((0. ..590.).contains(&y), "{words} of {file} is at {y}");
        let marks = editors(&mut vault)
            .iter()
            .flat_map(|editor| marked(&mut vault, editor, HighlightKey::BufferSearchHighlights))
            .collect::<Vec<_>>();
        assert_eq!(marks, [words], "in {file}");
        press(&mut vault, "down");
        let marks = editors(&mut vault)
            .iter()
            .flat_map(|editor| marked(&mut vault, editor, HighlightKey::BufferSearchHighlights))
            .collect::<Vec<_>>();
        assert!(marks.is_empty(), "{marks:?} in {file}");
    }

    // What is drawn in place of its source gets the mark as well.
    open_result(&mut vault, "Formula.md", "v^2").await;
    let widgets = HighlightKey::MarkdownLivePreview(198);
    let note = active(&mut vault);
    let marks = editors(&mut vault)
        .iter()
        .filter(|editor| **editor != note)
        .flat_map(|editor| marked(&mut vault, editor, widgets))
        .collect::<Vec<_>>();
    assert_eq!(marks, ["$v^2$"]);
}

#[gpui::test]
async fn test_the_page_folds_and_covers(cx: &mut TestAppContext) {
    let note = "first\n\n> [!note]+ Box\n> inside\n\nsecond\n\nthird\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    let title = |vault: &mut Vault| {
        vault
            .cx
            .debug_bounds("mdlp-callout-title-Box")
            .expect("the title is drawn")
            .center()
    };
    let is_folded = |vault: &mut Vault| {
        active(vault).read_with(vault.cx, |editor, _| {
            editor
                .addon::<LivePreviewAddon>()
                .expect("live preview is attached")
                .applied_blocks
                .iter()
                .any(|block| block.collapsed)
        })
    };
    assert!(!is_folded(&mut vault));
    for folded in [true, false] {
        let title = title(&mut vault);
        click(&mut vault, title.x.into(), title.y.into());
        assert_eq!(is_folded(&mut vault), folded);
    }
    let shown =
        |vault: &mut Vault| active(vault).update(vault.cx, |editor, cx| editor.display_text(cx));
    press(&mut vault, "f7");
    assert!(!shown(&mut vault).contains("second"));
    press(&mut vault, "down");
    press(&mut vault, "down");
    assert!(shown(&mut vault).contains("second"));
    assert!(!shown(&mut vault).contains("third"));
    press(&mut vault, "f7");
    assert!(shown(&mut vault).contains("third"));
}

#[gpui::test]
async fn test_a_file_changed_on_disk_is_shown_at_the_same_place(cx: &mut TestAppContext) {
    let note = long_note();
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    scroll_to(&mut vault, 60.);
    let first = first_visible(&mut vault);
    let place = y_of(&mut vault, &first);
    let changed = format!("# New\n\n{}\nlast\n", note.replace("para001", "other"));
    vault.write("Note.md", &changed).await;
    frames(&mut vault);
    assert_eq!(text(&mut vault), changed);
    assert!((y_of(&mut vault, &first) - place).abs() < 1.5);
    let shown = active(&mut vault).update(vault.cx, |editor, cx| editor.display_text(cx));
    assert!(!shown.contains('#') && shown.contains("other"));
}

/// What a note whose file cannot be written has: its page, and nothing to change.
#[gpui::test]
async fn test_a_note_that_cannot_be_written_is_drawn_and_read(cx: &mut TestAppContext) {
    let note = "---\nkey: value\n---\n\n- [ ] task\n\n| a |\n|---|\n| b |\n\nend\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    super::column::show_gutter(&mut vault, false);
    put_cursor(&mut vault, 10);
    vault.editor.update(vault.cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().expect("one file");
        buffer.update(cx, |buffer, cx| buffer.set_capability(Capability::Read, cx));
    });
    frames(&mut vault);
    vault
        .editor
        .update(vault.cx, |editor, cx| recompute(editor, cx));
    frames(&mut vault);
    vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("a note");
        assert!(addon.markers.is_some(), "the note is drawn");
        assert_eq!(
            addon.applied_blocks.len(),
            2,
            "the properties and the table"
        );
    });

    // The menu has nothing to write.
    let end = y_of(&mut vault, "end") + 8.;
    let at = gpui::point(gpui::px(left(&mut vault) + 4.), gpui::px(end));
    vault
        .cx
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vault
        .cx
        .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    for _ in 0..3 {
        vault.cx.run_until_parked();
        vault.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    vault.cx.run_until_parked();
    assert!(vault.cx.debug_bounds("MENU_ITEM-Copy").is_some());
    assert!(vault.cx.debug_bounds("MENU_ITEM-Cut").is_none());
    assert!(vault.cx.debug_bounds("MENU_ITEM-Paste").is_none());
    press(&mut vault, "escape");

    let cell = vault
        .cx
        .debug_bounds("mdlp-cell-0-0")
        .expect("the table is drawn");
    click(&mut vault, cell.center().x.into(), cell.center().y.into());
    let task = y_of(&mut vault, "- [ ] task") + 8.;
    let start = left(&mut vault);
    for x in [4., 8., 12.] {
        click(&mut vault, start + x, task);
    }
    let mut y = 8.;
    while y < task - 8. {
        for x in [20., 200.] {
            click(&mut vault, start + x, y);
        }
        y += 12.;
    }
    vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("a note");
        assert!(addon.open.is_none(), "no field is edited");
    });
    assert_eq!(text(&mut vault), note);

    vault.editor.update_in(vault.cx, |editor, window, cx| {
        window.focus(&editor.focus_handle(cx), cx);
    });
    switch(&mut vault);
    assert!(vault.editor.read_with(vault.cx, |note, _| is_reading(note)));
    assert_eq!(text(&mut vault), note);
}

/// Whether the first of the editors on the page, which is the text of a quote, has a selection.
fn has_selected(vault: &mut Vault) -> bool {
    let mut editors = editors(vault);
    assert_eq!(editors.len(), 2, "the quote is drawn");
    editors.remove(0).update(vault.cx, |body, cx| {
        let map = body.display_snapshot(cx);
        !body.selections.newest::<Point>(&map).is_empty()
    })
}

#[gpui::test]
async fn test_what_was_selected_in_a_quote_is_not_selected_when_the_page_ends(
    cx: &mut TestAppContext,
) {
    let note = "top\n\n> with words in it\n\nend\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    let y = y_of(&mut vault, "with words") + 8.;
    drag(&mut vault, (200., y), (400., y));
    assert!(has_selected(&mut vault));

    // The quote is open as source while the cursor is in it, and drawn again once it leaves.
    switch(&mut vault);
    put_cursor(&mut vault, 4);
    assert!(!has_selected(&mut vault));
    assert_eq!(text(&mut vault), note);
}

/// A press in the margin of a callout or a quote, left or right of its text, puts the cursor at
/// the start or at the end of the line that is drawn at that height.
async fn assert_margins_aim_at_the_line(cx: &mut TestAppContext, opening: &str) {
    let note = format!("top\n\n{opening}> first\n>\n> second\n>\n> third\n\nend\n");
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    super::column::show_gutter(&mut vault, false);
    frames(&mut vault);
    let row = row_in(&note, "third");
    for (x, column) in [(20., 2), (780., 7)] {
        put_cursor(&mut vault, 0);
        let y = y_of(&mut vault, "third") + 8.;
        click(&mut vault, x, y);
        let head = active(&mut vault).update(vault.cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            editor.selections.newest::<Point>(&map).head()
        });
        assert_eq!(head, Point::new(row, column), "pressed at {x}");
    }
    assert_eq!(text(&mut vault), note);
}

#[gpui::test]
async fn test_a_press_beside_a_callout_goes_to_the_line_there(cx: &mut TestAppContext) {
    assert_margins_aim_at_the_line(cx, "> [!note] Box\n").await;
}

#[gpui::test]
async fn test_a_press_beside_a_quote_goes_to_the_line_there(cx: &mut TestAppContext) {
    assert_margins_aim_at_the_line(cx, "> zero\n>\n").await;
}

/// The numbers of the lines are beside a callout too.
#[gpui::test]
async fn test_a_click_in_the_gutter_beside_a_quote_selects_its_lines(cx: &mut TestAppContext) {
    let note = "top\n\n> first\n>\n> second\n\nend\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    super::column::show_gutter(&mut vault, true);
    frames(&mut vault);
    let y = y_of(&mut vault, "second") + 8.;
    click(&mut vault, 4., y);
    let selected = active(&mut vault).update(vault.cx, |editor, cx| {
        let map = editor.display_snapshot(cx);
        editor.selections.newest::<Point>(&map).range()
    });
    assert_eq!(selected.start, Point::new(2, 0));
    assert!(selected.end.row > 2, "{selected:?}");
}

#[gpui::test]
async fn test_what_is_dropped_on_a_note_that_cannot_be_written_opens(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", "words\n")], "Note.md").await;
    let picture = gpui::ExternalPaths([vault.folder.join("beam.png")].into_iter().collect());
    let pane = vault
        .workspace
        .read_with(vault.cx, |workspace, _| workspace.active_pane().clone());
    let takes_picture = |vault: &mut Vault| {
        let editor = vault.editor.clone();
        pane.update_in(vault.cx, |pane, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.handle_drop(pane, &picture, window, cx)
            })
        })
    };
    vault.editor.update(vault.cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().expect("one file");
        buffer.update(cx, |buffer, cx| buffer.set_capability(Capability::Read, cx));
    });
    assert!(!takes_picture(&mut vault));
    assert_eq!(text(&mut vault), "words\n");
    vault.editor.update(vault.cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().expect("one file");
        buffer.update(cx, |buffer, cx| {
            buffer.set_capability(Capability::ReadWrite, cx)
        });
    });
    assert!(takes_picture(&mut vault));
    assert!(text(&mut vault).contains("![](beam.png)"));
}

/// Two footnotes side by side are read by the grammar as one link with a name. Both have their
/// mark, the kept answers and the others, and a click reaches each.
#[gpui::test]
async fn test_footnotes_beside_each_other_both_have_their_mark(cx: &mut TestAppContext) {
    let note = "One claim:[^1][^2] here.\n\nThe face:[^sz-ask-1][^sz-ask-2]\n\n\
                [^1]: the first\n[^2]: the second\n[^sz-ask-1]: the third\n\
                [^sz-ask-2]: the fourth\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    let display =
        |vault: &mut Vault| active(vault).update(vault.cx, |editor, cx| editor.display_text(cx));
    let written = display(&mut vault);
    assert!(written.contains("claim:⋯⋯ here"), "writing: {written}");
    assert!(written.contains("face:⋯⋯"), "writing: {written}");

    switch(&mut vault);
    frames(&mut vault);
    let shown = display(&mut vault);
    assert!(shown.contains("claim:⋯⋯ here"), "reading: {shown}");
    assert!(shown.contains("face:⋯⋯"), "reading: {shown}");

    for (words, labels) in [
        ("One claim", ["1", "2"]),
        ("The face", ["sz-ask-1", "sz-ask-2"]),
    ] {
        let y = y_of(&mut vault, words) + 8.;
        let mut reached = Vec::new();
        for x in (0..400).step_by(3) {
            active(&mut vault).update_in(vault.cx, |editor, window, cx| {
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(0)])
                })
            });
            frames(&mut vault);
            click(&mut vault, x as f32, y);
            let at = active(&mut vault).update(vault.cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                editor
                    .selections
                    .newest::<MultiBufferOffset>(&snapshot)
                    .head()
                    .0
            });
            if at > 0
                && let Some(label) = labels
                    .iter()
                    .find(|label| note[at..].starts_with(&format!("[^{label}]:")))
                && !reached.contains(label)
            {
                reached.push(label);
            }
        }
        assert_eq!(reached, labels.to_vec(), "{words}");
    }
}

/// With a sheet laid the page ends at the sheet, and the screens above end further up than the
/// page may stand.
#[gpui::test]
async fn test_a_key_that_goes_on_never_turns_back(cx: &mut TestAppContext) {
    let note = (0..40)
        .map(|index| {
            format!("Paragraph {index} leads to the next formula.\n\n$$\na_{{{index}}} = b\n$$\n\n")
        })
        .collect::<String>();
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    frames(&mut vault);
    let row = note[..note.find("a_{20}").expect("it is there")]
        .matches('\n')
        .count();
    for lines_above in [0., 1., 2.5, 4.] {
        let formula = active(&mut vault).update(vault.cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            let point = editor::display_map::ToDisplayPoint::to_display_point(
                &Point::new(row as u32 - 1, 0),
                &map,
            );
            map.visual_y_for_row(f64::from(point.row().0))
        });
        scroll_to(&mut vault, formula - lines_above);
        press(&mut vault, "f7");
        for key in ["space", "pagedown", "space"] {
            let before = scroll(&mut vault);
            press(&mut vault, key);
            let after = scroll(&mut vault);
            assert!(
                after >= before - 0.01,
                "{key} with {lines_above} lines above: {before} to {after}"
            );
        }
        press(&mut vault, "f7");
    }
}

const COVERED_FORMULA: &str = "Before\n\n$$\n\\begin{aligned}\na &= b \\\\\n&= secret_1 \\\\\n&= secret_2\n\\end{aligned}\n$$\n\nAfter\n";

#[gpui::test]
async fn test_copy_stops_at_the_first_covered_row(cx: &mut TestAppContext) {
    let source = COVERED_FORMULA;
    for reading in [true, false] {
        let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
        if reading {
            switch(&mut vault);
        }
        press(&mut vault, "f7 down");
        let covered = |vault: &mut Vault| {
            active(vault).update(vault.cx, |editor, cx| {
                crate::sheet::covered_from(editor, cx)
            })
        };
        assert_eq!(covered(&mut vault), Some(Point::new(5, 0)));
        vault.cx.dispatch_action(editor::actions::SelectAll);
        frames(&mut vault);
        assert_eq!(covered(&mut vault), Some(Point::new(5, 0)));
        let copy = copied(&mut vault).expect("a copy");
        assert!(
            copy.contains("a &= b") && !copy.contains("secret") && !copy.contains("After"),
            "reading {reading}: {copy:?}"
        );
        assert_eq!(covered(&mut vault), Some(Point::new(5, 0)));
    }
}

#[gpui::test]
async fn test_a_drag_into_a_half_covered_formula(cx: &mut TestAppContext) {
    let source = COVERED_FORMULA;
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    press(&mut vault, "f7 down");
    let drawn = vault.cx.debug_bounds("mdlp-math").expect("formula");
    let from = gpui::point(
        px(left(&mut vault) + 1.),
        px(y_of(&mut vault, "Before") + 8.),
    );
    vault
        .cx
        .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vault
        .cx
        .simulate_mouse_move(drawn.center(), MouseButton::Left, Modifiers::none());
    frames(&mut vault);
    for held in [true, false] {
        if !held {
            vault
                .cx
                .simulate_mouse_up(drawn.center(), MouseButton::Left, Modifiers::none());
            frames(&mut vault);
        }
        let copy = copied(&mut vault).expect("a copy");
        assert!(
            copy.contains("a &= b") && !copy.contains("secret") && !copy.contains("After"),
            "held {held}: {copy:?}"
        );
        assert_eq!(
            active(&mut vault).update(vault.cx, |editor, cx| crate::sheet::covered_from(
                editor, cx
            )),
            Some(Point::new(5, 0))
        );
    }
}

#[gpui::test]
async fn test_copying_lines_stops_at_the_first_covered_row(cx: &mut TestAppContext) {
    let source = COVERED_FORMULA;
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    press(&mut vault, "f7 down");
    active(&mut vault).update(vault.cx, |editor, _| editor.selections.set_line_mode(true));
    vault.cx.dispatch_action(editor::actions::SelectAll);
    frames(&mut vault);
    let copy = copied(&mut vault).expect("a copy");
    assert!(
        copy.contains("a &= b") && !copy.contains("secret") && !copy.contains("After"),
        "{copy:?}"
    );
}

#[gpui::test]
async fn test_a_drag_past_the_sheet_copies_only_what_shows(cx: &mut TestAppContext) {
    let source = "First line\n\nA hidden answer\n\nMore words\n";
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    press(&mut vault, "f7");
    let from = gpui::point(
        px(left(&mut vault) + 1.),
        px(y_of(&mut vault, "First") + 8.),
    );
    let to = gpui::point(from.x + px(300.), from.y + px(120.));
    vault
        .cx
        .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vault
        .cx
        .simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    frames(&mut vault);
    assert!(active(&mut vault).read_with(vault.cx, |e, _| e.selections.pending_anchor().is_some()));
    assert_eq!(
        copied(&mut vault).as_deref().map(str::trim),
        Some("First line")
    );
    vault
        .cx
        .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    frames(&mut vault);
    assert_eq!(
        copied(&mut vault).as_deref().map(str::trim),
        Some("First line")
    );
}

#[gpui::test]
async fn test_a_cursor_does_not_add_its_line_to_a_copy(cx: &mut TestAppContext) {
    let source = "top\n\nfirst line\n\n$$\nF = ma\n$$\n\nlast\n";
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([
                Point::new(2, 5)..Point::new(2, 0),
                Point::new(5, 1)..Point::new(5, 1),
            ]);
        });
    });
    frames(&mut vault);
    let drawn = vault.cx.debug_bounds("mdlp-math").expect("formula");
    assert!(!is_marked(drawn, &mut vault));
    assert_eq!(copied(&mut vault).as_deref(), Some("first"));
}

#[gpui::test]
async fn test_a_cursor_in_code_still_copies_its_line(cx: &mut TestAppContext) {
    let source = "fn square(x: i32) -> i32 {\n    x * x\n}\n";
    let mut vault = read(cx, &[("sample.rs", source)], "sample.rs").await;
    put_cursor(&mut vault, 1);
    assert!(!active(&mut vault).read_with(vault.cx, |e, _| e.is_page() || is_reading(e)));
    assert_eq!(copied(&mut vault).as_deref(), Some("    x * x\n"));
}

#[gpui::test]
async fn test_line_mode_copies_the_painted_line(cx: &mut TestAppContext) {
    let source = "top\n\nFirst **bold** line.\n\n$$\nF = ma\n$$\n\nlast\n";
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        note.selections.set_line_mode(true);
        note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([Point::new(2, 0)..Point::new(2, 11)]);
        });
    });
    frames(&mut vault);
    assert_eq!(
        copied(&mut vault).as_deref(),
        Some("First **bold** line.\n")
    );
}

#[gpui::test]
async fn test_line_mode_paints_and_copies_a_single_line(cx: &mut TestAppContext) {
    let source = "top\n\nFirst line.\n\nlast\n";
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    put_cursor(&mut vault, 2);
    active(&mut vault).update(vault.cx, |note, cx| {
        note.selections.set_line_mode(true);
        cx.notify();
    });
    frames(&mut vault);
    assert!(!super::book::painted_areas(&mut vault).is_empty());
    assert_eq!(copied(&mut vault).as_deref(), Some("First line.\n"));
}

#[gpui::test]
async fn test_a_drag_still_held_over_a_formula(cx: &mut TestAppContext) {
    let formula = "$$\nF = ma\n$$";
    let source = format!("top\n\nfirst\n\n{formula}\n\nlast\n");
    let mut vault = read(cx, &[("Note.md", &source)], "Note.md").await;
    switch(&mut vault);
    let drawn = vault.cx.debug_bounds("mdlp-math").expect("formula");
    let x = left(&mut vault);
    for (from, expected) in [
        (
            gpui::point(gpui::px(x + 1.), gpui::px(y_of(&mut vault, "first") + 8.)),
            format!("first\n\n{formula}"),
        ),
        (
            gpui::point(gpui::px(x + 200.), gpui::px(y_of(&mut vault, "last") + 8.)),
            format!("{formula}\n\nlast"),
        ),
    ] {
        vault
            .cx
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        vault
            .cx
            .simulate_mouse_move(drawn.center(), MouseButton::Left, Modifiers::none());
        frames(&mut vault);
        assert!(
            active(&mut vault).read_with(vault.cx, |e, _| e.selections.pending_anchor().is_some())
        );
        assert!(is_marked(drawn, &mut vault), "{expected}");
        let copy = copied(&mut vault);
        assert_eq!(copy.as_deref().map(str::trim), Some(expected.as_str()));
        vault
            .cx
            .simulate_mouse_up(drawn.center(), MouseButton::Left, Modifiers::none());
        frames(&mut vault);
        assert_eq!(copied(&mut vault), copy);
    }
}

#[gpui::test]
async fn test_two_parts_of_one_drawing_make_one_copy(cx: &mut TestAppContext) {
    let source = "first\n\n$$\nM = F L\n$$\n\nlast";
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([
                Point::new(0, 0)..Point::new(3, 1),
                Point::new(3, 4)..Point::new(6, 4),
            ]);
        });
    });
    frames(&mut vault);
    let drawn = vault.cx.debug_bounds("mdlp-math").expect("formula");
    assert!(is_marked(drawn, &mut vault));
    assert_eq!(copied(&mut vault).as_deref(), Some(source));
}

#[gpui::test]
async fn test_a_partial_block_is_copied_as_painted(cx: &mut TestAppContext) {
    for block in [
        "$$\nM = F L\n$$",
        "| a | b |\n| - | - |\n| 1 | 2 |",
        "> [!note] Box\n> The scale is long.",
    ] {
        let source = format!("top\n\nfirst\n\n{block}\n\nlast\n");
        let mut vault = read(cx, &[("Note.md", &source)], "Note.md").await;
        switch(&mut vault);
        active(&mut vault).update_in(vault.cx, |note, window, cx| {
            note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
                s.select_ranges([Point::new(5, 2)..Point::new(2, 0)]);
            });
        });
        frames(&mut vault);
        if let Some(drawn) = vault.cx.debug_bounds("mdlp-math") {
            assert!(is_marked(drawn, &mut vault));
        }
        assert_eq!(copied(&mut vault), Some(format!("first\n\n{block}")));
        let last = source.find("last").expect("the last line");
        let inside = source.find(block).expect("the block") + 2;
        active(&mut vault).update_in(vault.cx, |note, window, cx| {
            note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
                s.select_ranges([MultiBufferOffset(inside)..MultiBufferOffset(last + 4)]);
            });
        });
        frames(&mut vault);
        assert_eq!(copied(&mut vault), Some(format!("{block}\n\nlast")));
    }
}

#[gpui::test]
async fn test_two_selections_meet_at_a_formula(cx: &mut TestAppContext) {
    let source = "top\n\nfirst line\n\n$$\nF = ma\n$$\n\nlast line\n";
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([
                Point::new(2, 0)..Point::new(4, 0),
                Point::new(5, 2)..Point::new(8, 4),
            ]);
        });
    });
    frames(&mut vault);
    let drawn = vault.cx.debug_bounds("mdlp-math").expect("formula");
    assert!(
        is_marked(drawn, &mut vault),
        "the second selection starts in the formula"
    );
    let copy = copied(&mut vault).expect("two selections");
    assert!(
        copy.starts_with("first line\n\n")
            && copy.contains("$$\nF = ma\n$$")
            && copy.ends_with("last"),
        "{copy:?}"
    );
}

#[gpui::test]
async fn test_a_selection_starting_after_a_drawing_leaves_it_alone(cx: &mut TestAppContext) {
    let source = "first\n\n$$\nM = F L\n$$\n\nlast";
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    let drawn = vault.cx.debug_bounds("mdlp-math").expect("formula");
    for reversed in [false, true] {
        let start = Point::new(4, 2);
        let end = Point::new(6, 4);
        active(&mut vault).update_in(vault.cx, |note, window, cx| {
            note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
                s.select_ranges([if reversed { end..start } else { start..end }]);
            });
        });
        frames(&mut vault);
        assert_eq!(copied(&mut vault).as_deref(), Some("\n\nlast"));
        assert!(!is_marked(drawn, &mut vault));
    }
}

#[gpui::test]
async fn test_a_line_within_a_drawing_copies_the_painted_block(cx: &mut TestAppContext) {
    let source = "top\n\n$$\nM = F L\n$$\n\nlast";
    let mut vault = read(cx, &[("Note.md", source)], "Note.md").await;
    switch(&mut vault);
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        note.selections.set_line_mode(true);
        note.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([Point::new(3, 0)..Point::new(3, 1)]);
        });
    });
    frames(&mut vault);
    let drawn = vault.cx.debug_bounds("mdlp-math").expect("formula");
    assert!(is_marked(drawn, &mut vault));
    assert_eq!(copied(&mut vault).as_deref(), Some("$$\nM = F L\n$$\n"));
}

#[gpui::test]
async fn a_box_moves_with_its_pane(cx: &mut TestAppContext) {
    use workspace::SplitDirection::Down;
    let note = format!(
        "Top.\n\n> [!note] Long box\n{}\nEnd.\n",
        "> a short line\n>\n".repeat(90)
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            workspace.split_pane(pane, Down, window, cx);
            workspace.activate_item(&vault.editor, true, true, window, cx);
        });
    frames(&mut vault);
    scroll_to(&mut vault, 34.);
    let top = |vault: &mut Vault| {
        vault.editor.read_with(vault.cx, |editor, _| {
            assert!(
                editor.remembers_body_line(),
                "the page starts inside the box"
            );
            editor.last_bounds().unwrap().top()
        })
    };
    let before = top(&mut vault);
    let at = scroll(&mut vault);
    vault.workspace.update(vault.cx, |workspace, cx| {
        workspace.swap_pane_in_direction(Down, cx)
    });
    frames(&mut vault);
    assert!(top(&mut vault) > before + gpui::px(200.));
    let moved = scroll(&mut vault);
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(720.), gpui::px(600.)));
    frames(&mut vault);
    let resized = scroll(&mut vault);
    assert!(
        (moved - at).abs() < 0.01 && (resized - at).abs() < 0.01,
        "scroll before {at}, after swap {moved}, after resize {resized}"
    );
}
