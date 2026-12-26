//! Page Down and Page Up while a note is written.

use super::heights::course;
use super::note_files::Vault;
use super::reading_behaviour::{
    active, cursor_row, frame, frames, line_of, press, put_cursor, read, switch,
};
use super::*;
use editor::display_map::DisplayRow;
use gpui::{Bounds, Pixels, px};

const STRIP: &str = "mdlp-question-strip";

/// Something that has to be seen as a whole on some page.
#[derive(Clone, Debug)]
pub(super) struct Item {
    /// The line of the note it begins in, and how many rows of that are above it.
    pub(super) place: (u32, u32),
    pub(super) is_widget: bool,
    pub(super) top: f32,
    pub(super) bottom: f32,
}

/// All lines and widgets, from the top of the window.
pub(super) fn items(vault: &mut Vault) -> Vec<Item> {
    active(vault).update_in(vault.cx, |editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let bounds = *editor.last_bounds().expect("the note is drawn");
        let line_height = editor
            .style(cx)
            .text
            .line_height_in_pixels(window.rem_size());
        let scrolled = map.visual_y_for_row(editor.scroll_position(cx).y);
        let y = |y: f64| f32::from(bounds.top()) + f32::from(line_height) * (y - scrolled) as f32;
        let end = map.max_point().row().0 + 1;
        let widgets = map
            .blocks_in_range(DisplayRow(0)..DisplayRow(end))
            .filter(|(_, block)| block.height() > 0)
            .map(|(row, block)| row.0..row.0 + block.height())
            .collect::<Vec<_>>();
        let point = |row: u32| editor::DisplayPoint::new(DisplayRow(row), 0).to_point(&map);
        let mut items = Vec::new();
        for widget in &widgets {
            items.push(Item {
                place: (point(widget.start).row, 0),
                is_widget: true,
                top: y(map.visual_y_for_row(f64::from(widget.start))),
                bottom: y(map.visual_y_for_row(f64::from(widget.end))),
            });
        }
        let mut before = None;
        for row in (0..end).filter(|row| !widgets.iter().any(|widget| widget.contains(row))) {
            let text = map
                .text_chunks(DisplayRow(row))
                .flat_map(str::chars)
                .take_while(|character| *character != '\n')
                .collect::<String>();
            if text.trim().is_empty() {
                continue;
            }
            let line = point(row).row;
            let rows_above = match before {
                Some((before, rows)) if before == line => rows + 1,
                _ => 0,
            };
            before = Some((line, rows_above));
            let space = map.row_space(DisplayRow(row));
            let top = map.visual_y_for_row(f64::from(row)) + f64::from(space.above);
            let bottom = map.visual_y_for_row(f64::from(row + 1)) - f64::from(space.below);
            items.push(Item {
                place: (line, rows_above),
                is_widget: false,
                top: y(top),
                bottom: y(bottom),
            });
        }
        items.sort_by(|left, right| left.top.total_cmp(&right.top));
        items
    })
}

/// What is seen of the note, without what lies under a pinned question.
fn page(vault: &mut Vault) -> Bounds<Pixels> {
    let mut page = active(vault).read_with(vault.cx, |editor, _| {
        *editor.last_bounds().expect("the note is drawn")
    });
    if let Some(strip) = vault.cx.debug_bounds(STRIP) {
        let bottom = page.bottom();
        page.origin.y = strip.bottom();
        page.size.height = bottom - strip.bottom();
    }
    page
}

/// What of `items` is seen as a whole. Panics when the top of the page cuts something that is not
/// higher than the page.
#[track_caller]
fn seen(vault: &mut Vault) -> Vec<Item> {
    let page = page(vault);
    let (top, bottom) = (f32::from(page.top()), f32::from(page.bottom()));
    let items = items(vault);
    for item in &items {
        assert!(
            item.top >= top - 1.5
                || item.bottom <= top + 1.5
                || item.bottom - item.top > bottom - top,
            "{item:?} is cut at the top of {top}..{bottom}"
        );
    }
    items
        .into_iter()
        .filter(|item| item.top >= top - 1.5 && item.bottom <= bottom + 1.5)
        .collect()
}

pub(super) fn scrolled(vault: &mut Vault) -> f64 {
    active(vault).update(vault.cx, |editor, cx| {
        let row = editor.scroll_position(cx).y;
        editor.display_snapshot(cx).visual_y_for_row(row)
    })
}

/// Turns the pages of a note to its end and back, and returns what was a widget and never seen as
/// a whole.
#[track_caller]
fn turn_all_pages(vault: &mut Vault) -> Vec<Item> {
    let mut places = vec![scrolled(vault)];
    let mut cursors = vec![cursor_row(vault)];
    let mut pages = vec![seen(vault)];
    let last_line = active(vault).read_with(vault.cx, |editor, cx| {
        editor.buffer().read(cx).snapshot(cx).max_point().row
    });
    while cursor_row(vault) != last_line {
        assert!(places.len() < 100, "it does not come to an end");
        press(vault, "pagedown");
        if cursor_row(vault) == last_line && scrolled(vault) <= places[places.len() - 1] + 0.05 {
            break;
        }
        places.push(scrolled(vault));
        cursors.push(cursor_row(vault));
        pages.push(seen(vault));
    }
    assert!(places.len() > 3, "{places:?}");
    for index in (0..places.len() - 1).rev() {
        press(vault, "pageup");
        let back = scrolled(vault);
        assert!(
            (back - places[index]).abs() < 0.1,
            "{back} for page {index} of {places:?}"
        );
        assert_eq!(cursor_row(vault), cursors[index], "page {index}");
    }
    let is_seen = |item: &Item| pages.iter().flatten().any(|seen| seen.place == item.place);
    let mut missed = items(vault);
    missed.retain(|item| !is_seen(item));
    if let Some(line) = missed.iter().find(|item| !item.is_widget) {
        panic!("{line:?} was seen on no page");
    }
    missed
}

pub(super) fn pin_question(vault: &mut Vault) {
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
}

/// A beam with its load, `height` pixels high.
pub(super) fn drawing(height: u32) -> String {
    format!(
        "<svg width=\"300\" height=\"{height}\">\
         <rect x=\"5\" y=\"5\" width=\"280\" height=\"{}\" fill=\"#335577\"/></svg>\n\n",
        height - 10
    )
}

/// Where a click has put the cursor can be seen already. A page that made room around it would have
/// another line under the mouse at the next click.
#[gpui::test]
async fn test_a_click_near_the_foot_leaves_the_page_in_place(cx: &mut TestAppContext) {
    let rows = (0..40)
        .map(|row| format!("> Row {row}, with some words.\n>\n"))
        .collect::<String>();
    let note = format!(
        "Above.\n\n> [!note] Box\n{rows}\n{}",
        "After it.\n\n".repeat(30)
    );
    let words = "Row 20, with";
    let row = note[..note.find(words).expect("a line")]
        .matches('\n')
        .count();
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    let page = page(&mut vault);
    let (top, foot) = (f32::from(page.top()), f32::from(page.bottom()));
    for y in [foot - 36., foot - 12., top + 36., top + 12.] {
        // The box is drawn, and its source is not there.
        put_cursor(&mut vault, 0);
        for _ in 0..3 {
            let line = line_of(&mut vault, words);
            active(&mut vault).update_in(vault.cx, |editor, window, cx| {
                let mut position = editor.scroll_position(cx);
                let away = (line.start + line.end) / 2. - y;
                position.y += f64::from(away / (line.end - line.start));
                editor.set_scroll_position(position, window, cx);
            });
            frames(&mut vault);
        }
        let line = line_of(&mut vault, words);
        assert!((line.start..line.end).contains(&y), "{line:?}");
        let before = scrolled(&mut vault);
        let at = gpui::point(page.center().x, px(y));
        vault.cx.simulate_click(at, gpui::Modifiers::none());
        frames(&mut vault);
        assert_eq!(cursor_row(&mut vault) as usize, row);
        let after = scrolled(&mut vault);
        assert!((after - before).abs() < 0.05, "{before} to {after} at {y}");
        assert!((line_of(&mut vault, words).start - line.start).abs() < 2.);
    }
}

#[gpui::test]
async fn test_a_page_begins_with_what_was_cut(cx: &mut TestAppContext) {
    let note = course(2, true);
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    let missed = turn_all_pages(&mut vault);
    assert!(missed.is_empty(), "{missed:?}");
}

#[gpui::test]
async fn test_a_page_begins_under_a_pinned_question(cx: &mut TestAppContext) {
    let question = "Find the force that holds the beam at its left end. ".repeat(5);
    let note = format!(
        "## Exercise 1\n\n{question}\n\n### Solution\n\n{}",
        course(1, true)
            .replace("# Bending of beams\n\n", "")
            .replace("## Chapter", "#### Chapter")
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    pin_question(&mut vault);
    press(&mut vault, "pagedown");
    assert!(vault.cx.debug_bounds(STRIP).is_some());
    press(&mut vault, "pageup");
    let missed = turn_all_pages(&mut vault);
    assert!(missed.is_empty(), "{missed:?}");
}

/// Moving the cursor to a last line already in sight must not push the
/// first line of the page out of sight to make room below the cursor.
#[gpui::test]
async fn test_page_down_keeps_the_last_page_in_place(cx: &mut TestAppContext) {
    let note = format!("{}End of the run.", "One more line.\n".repeat(21));
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    assert_eq!(seen(&mut vault).len(), 22);
    let before = scrolled(&mut vault);
    press(&mut vault, "pagedown");
    assert_eq!(cursor_row(&mut vault), 21);
    assert_eq!(scrolled(&mut vault), before);
}

/// Where the reader had scrolled to between two pages, nothing is skipped on the way back either.
#[gpui::test]
async fn test_a_page_back_ends_with_what_was_not_seen(cx: &mut TestAppContext) {
    let note = course(2, true);
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    for lines in [31., 57.4, 83.8] {
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            let row = editor.display_snapshot(cx).row_for_visual_y(lines);
            editor.set_scroll_position(gpui::point(0., row), window, cx);
        });
        frames(&mut vault);
        let (top, items) = (page(&mut vault).top(), items(&mut vault));
        // The last one that begins above the page.
        let cut = items
            .iter()
            .rfind(|item| item.top < f32::from(top) - 1.5)
            .expect("something is above");
        press(&mut vault, "pageup");
        let seen = seen(&mut vault);
        assert!(
            seen.iter().any(|item| item.place == cut.place),
            "{cut:?} at {lines}: {seen:?}"
        );
    }
}

/// Nothing opens that the reader has not asked for, and the text stays as it is.
#[gpui::test]
async fn test_the_cursor_goes_along_and_opens_nothing(cx: &mut TestAppContext) {
    let note = course(2, true);
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    put_cursor(&mut vault, 4);
    let widgets = |vault: &mut Vault| {
        let items = items(vault);
        items.iter().filter(|item| item.is_widget).count()
    };
    let known = widgets(&mut vault);
    for _ in 0..6 {
        press(&mut vault, "pagedown");
        assert_eq!(widgets(&mut vault), known);
        let row = cursor_row(&mut vault);
        let seen = seen(&mut vault);
        assert!(seen.iter().any(|item| item.place.0 == row), "{row}");
    }
}

fn drawings() -> String {
    let mut note = String::from("# Beams\n\n");
    for index in 0..8 {
        for line in 0..index {
            note += &format!("Line {line} above drawing {index}.\n\n");
        }
        note += &drawing(180 + 45 * index);
        note += "It is held at both ends.\n\n";
    }
    note
}

#[gpui::test]
async fn test_a_drawing_that_fits_is_seen_whole(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &drawings())], "Note.md").await;
    let missed = turn_all_pages(&mut vault);
    assert!(missed.is_empty(), "{missed:?}");
    let height = f32::from(page(&mut vault).size.height);
    let highest = items(&mut vault)
        .iter()
        .map(|item| item.bottom - item.top)
        .fold(0., f32::max);
    assert!(
        highest > height * 0.85 && highest < height,
        "{highest} of {height}"
    );
}

/// What is higher than the page goes on by nearly a page, and each of its lines is seen.
#[gpui::test]
async fn test_a_widget_higher_than_the_page_is_turned_too(cx: &mut TestAppContext) {
    let lines = (0..60)
        .map(|line| format!("> Paragraph {line} of the box.\n>\n"))
        .collect::<String>();
    let words = "More words.\n\n".repeat(30);
    for high in [format!("> [!note] Box\n{lines}\n"), drawing(1900)] {
        let note = format!("# Long\n\nWords before it.\n\n{high}\n{words}");
        let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
        let height = page(&mut vault).size.height;
        let widget = |vault: &mut Vault| {
            let items = items(vault);
            let widget = items.into_iter().find(|item| item.is_widget);
            widget.expect("it is drawn")
        };
        // How much of it has been seen, from its top.
        let mut reached = 0.;
        for _ in 0..12 {
            let page = page(&mut vault);
            let drawn = widget(&mut vault);
            let from = (f32::from(page.top()) - drawn.top).min(drawn.bottom - drawn.top);
            assert!(from <= reached + 1.5, "{from} after {reached}");
            reached = (f32::from(page.bottom()) - drawn.top).min(drawn.bottom - drawn.top);
            press(&mut vault, "pagedown");
        }
        let drawn = widget(&mut vault);
        assert!(drawn.bottom - drawn.top > f32::from(height) * 2.);
        assert!(
            reached >= drawn.bottom - drawn.top - 1.5,
            "{reached}: {drawn:?}"
        );
        assert!(drawn.bottom <= f32::from(px(0.)), "it is behind the reader");
    }
}

/// The same on a page to read, which goes by whole screens.
#[gpui::test]
async fn test_a_drawing_that_fits_is_read_whole(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &drawings())], "Note.md").await;
    switch(&mut vault);
    let mut whole = std::collections::BTreeSet::new();
    let mut highest = 0_f32;
    let mut before = -1.;
    while scrolled(&mut vault) > before {
        before = scrolled(&mut vault);
        let page = page(&mut vault);
        for item in items(&mut vault) {
            let is_seen = item.top >= f32::from(page.top()) - 1.5
                && item.bottom <= f32::from(page.bottom()) + 1.5;
            if item.is_widget && is_seen {
                whole.insert(item.place);
                highest = highest.max(item.bottom - item.top);
            }
        }
        press(&mut vault, "pagedown");
    }
    let mut missed = items(&mut vault);
    missed.retain(|item| item.is_widget && !whole.contains(&item.place));
    assert!(
        missed.is_empty(),
        "{missed:?} beside {highest}, page {:?}",
        page(&mut vault)
    );
}

/// The page is not taken back to where the key led while it settles there.
#[gpui::test]
async fn test_the_wheel_wins_over_the_key(cx: &mut TestAppContext) {
    let note = course(2, true);
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    vault.cx.simulate_keystrokes("pagedown");
    frame(&mut vault);
    let turned = scrolled(&mut vault);
    assert!(turned > 5.);
    let wheel = gpui::ScrollDelta::Lines(gpui::point(0., -3.));
    super::edge::scroll(&mut vault, wheel, gpui::TouchPhase::Moved);
    frames(&mut vault);
    let moved = scrolled(&mut vault);
    assert!(moved > turned + 1., "{turned}, then {moved}");
}

#[gpui::test]
async fn test_page_down_stops_at_the_end_of_a_tall_table(cx: &mut TestAppContext) {
    let table = (1..=60)
        .map(|row| format!("| {row} | {row} |\n"))
        .collect::<String>();
    // No line after the table to put the cursor on.
    let note = format!(
        "# A beam\n\n| Beam | Load |\n| --- | --- |\n{}",
        table.trim_end()
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    let mut places = vec![scrolled(&mut vault)];
    loop {
        let table = items(&mut vault)
            .into_iter()
            .find(|item| item.is_widget)
            .expect("a table");
        if table.bottom <= f32::from(page(&mut vault).bottom()) + 1.5 {
            break;
        }
        press(&mut vault, "pagedown");
        let now = scrolled(&mut vault);
        assert!(
            now > places[places.len() - 1] + 0.1,
            "{now} after {places:?}"
        );
        places.push(now);
    }
    assert!(places.len() > 2);
    press(&mut vault, "pagedown");
    assert!((scrolled(&mut vault) - places[places.len() - 1]).abs() < 0.1);
    for before in places.iter().rev().skip(1) {
        press(&mut vault, "pageup");
        assert!((scrolled(&mut vault) - before).abs() < 0.1);
    }
}
