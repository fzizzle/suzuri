//! Turning a page by whole screens, and the edge of the page.

use super::heights::course;
use super::note_files::Vault;
use super::reading_behaviour::{active, frame, frames, line_of, press, read, switch, y_of};
use super::*;
use crate::page_layer::{LayerElements, LayerOwner, PageLayer, set_page_layer};
use crate::reading::{TestScreen, test_screens};
use editor::display_map::DisplayRow;
use gpui::{Modifiers, ScrollDelta, ScrollEvent, TouchPhase, point, px, size};

const EDGE: &str = "mdlp-page-edge";

async fn open<'a>(cx: &'a mut TestAppContext, note: &str) -> Vault<'a> {
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    vault
}

/// Until the edge is gone again.
fn rest(vault: &mut Vault) {
    for _ in 0..5 {
        frames(vault);
    }
}

fn scrolled(vault: &mut Vault) -> f64 {
    active(vault).update(vault.cx, |editor, cx| {
        let row = editor.scroll_position(cx).y;
        editor.display_snapshot(cx).visual_y_for_row(row)
    })
}

fn screens(vault: &mut Vault) -> Vec<TestScreen> {
    active(vault).update_in(vault.cx, |editor, window, cx| {
        test_screens(editor, window, cx)
    })
}

fn visible(vault: &mut Vault) -> f64 {
    active(vault).read_with(vault.cx, |editor, _| {
        editor.visible_line_count().expect("the note is drawn")
    })
}

/// Each screen is whole in the window, and the next one goes on where it ends.
#[track_caller]
fn assert_whole(screens: &[TestScreen], visible: f64) {
    for (index, screen) in screens.iter().enumerate() {
        assert!(
            screen.scroll <= screen.top + 0.05 && screen.bottom <= screen.scroll + visible + 0.05,
            "screen {index} is cut: {screen:?} in {visible}"
        );
    }
    for pair in screens.windows(2) {
        assert!(pair[1].top > pair[0].top, "{pair:?}");
        assert_eq!(pair[0].next, Some(pair[1].top), "{pair:?}");
    }
}

/// From its top to its bottom, for each widget on the page.
fn widgets(vault: &mut Vault) -> Vec<(f64, f64)> {
    active(vault).update(vault.cx, |editor, cx| {
        let map = editor.display_snapshot(cx);
        map.blocks_in_range(DisplayRow(0)..DisplayRow(map.max_point().row().0 + 1))
            .filter(|(_, block)| block.height() > 0)
            .map(|(row, block)| {
                let end = f64::from(row.0 + block.height());
                (
                    map.visual_y_for_row(f64::from(row.0)),
                    map.visual_y_for_row(end),
                )
            })
            .collect()
    })
}

#[gpui::test]
async fn test_the_same_screens_forward_and_back(cx: &mut TestAppContext) {
    let mut vault = open(cx, &course(3, true)).await;
    let known = screens(&mut vault);
    let visible = visible(&mut vault);
    assert_whole(&known, visible);
    assert!(known.len() > 10, "{}", known.len());

    let mut there = vec![scrolled(&mut vault)];
    for _ in 1..known.len() {
        press(&mut vault, "space");
        there.push(scrolled(&mut vault));
    }
    for (screen, scrolled) in known.iter().zip(&there) {
        assert!(
            (screen.scroll - scrolled).abs() < 0.05,
            "{screen:?} at {scrolled}"
        );
    }
    press(&mut vault, "space");
    assert_eq!(
        Some(&scrolled(&mut vault)),
        there.last(),
        "that was the last"
    );
    for before in there.iter().rev().skip(1) {
        press(&mut vault, "shift-space");
        assert!((scrolled(&mut vault) - before).abs() < 0.05);
    }

    // From between two of them it is the next one, and not one that has been seen.
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let row = map.row_for_visual_y((there[2] + there[3]) / 2.);
        editor.set_scroll_position(point(0., row), window, cx);
    });
    frames(&mut vault);
    press(&mut vault, "pagedown");
    assert!((scrolled(&mut vault) - there[3]).abs() < 0.05);
}

#[gpui::test]
async fn test_a_screen_ends_where_the_text_does(cx: &mut TestAppContext) {
    let mut note = String::from("# Springs\n\n");
    for chapter in 0..6 {
        note += &format!("## Spring {chapter}\n\n");
        for step in 0..5 {
            note += &format!(
                "A spring is pulled by the weight that hangs from it, and it gets longer until its \
                 own force is as large as that of the weight. {}\n\nFor spring {chapter}{step} that \
                 gives\n\n$$\nF = \\frac{{c_{{{chapter}{step}}}}}{{s}}\n$$\n\nwhere the letter below \
                 is its length.\n\n",
                "It is at rest then. ".repeat(step)
            );
        }
    }
    let mut vault = open(cx, &note).await;
    let known = screens(&mut vault);
    let visible = visible(&mut vault);
    assert_whole(&known, visible);
    for (top, bottom) in widgets(&mut vault) {
        for screen in &known {
            assert!(
                screen.top <= top + 0.05 || screen.top >= bottom - 0.05,
                "a formula from {top} to {bottom} is cut at {}",
                screen.top
            );
        }
    }
    let y = |vault: &mut Vault, text: &str| {
        active(vault).update(vault.cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            let offset = editor.text(cx).find(text).expect("in the note");
            let position = map
                .buffer_snapshot()
                .anchor_after(MultiBufferOffset(offset));
            map.visual_y_for_row(f64::from(position.to_display_point(&map).row().0))
        })
    };
    let screen_of = |y: f64| known.iter().rposition(|screen| screen.top <= y + 0.5);
    let mut first_on_screen = 0;
    for chapter in 0..6 {
        let heading = y(&mut vault, &format!("## Spring {chapter}"));
        let screen = screen_of(heading).expect("on a screen");
        first_on_screen += usize::from((known[screen].top - heading).abs() < 2.);
        for step in 0..5 {
            let sentence = y(&mut vault, &format!("For spring {chapter}{step} that"));
            let formula = y(
                &mut vault,
                &format!("F = \\frac{{c_{{{chapter}{step}}}}}{{s}}"),
            );
            assert_eq!(screen_of(sentence), screen_of(formula), "{chapter}{step}");
        }
    }
    assert!(
        first_on_screen >= 3,
        "{first_on_screen} chapters begin a screen"
    );
}

#[gpui::test]
async fn test_a_widget_higher_than_the_window_goes_on_by_parts(cx: &mut TestAppContext) {
    let rows = (0..70)
        .map(|row| format!("a_{{{row}}} &= {row} \\\\\n"))
        .collect::<String>();
    let note = format!(
        "# Long\n\nWords before it.\n\n$$\n\\begin{{aligned}}\n{rows}b &= 1\n\\end{{aligned}}\n$$\n\n\
         Words after it.\n\n{}",
        "More words.\n\n".repeat(30)
    );
    let mut vault = open(cx, &note).await;
    let known = screens(&mut vault);
    let visible = visible(&mut vault);
    let (top, bottom) = widgets(&mut vault)
        .into_iter()
        .max_by(|left, right| (left.1 - left.0).total_cmp(&(right.1 - right.0)))
        .expect("the formula is drawn");
    assert!(
        bottom - top > visible * 2.,
        "{top} to {bottom} in {visible}"
    );
    let mut seen = top;
    for screen in &known {
        assert!(
            screen.bottom <= screen.scroll + visible + 0.05,
            "{screen:?}"
        );
        if screen.top < bottom && screen.bottom > top {
            // A row that is cut at the foot of one part is whole on the next.
            assert!(screen.top <= seen, "{seen} was not reached: {screen:?}");
            seen = seen.max(screen.bottom);
        }
    }
    assert!(seen >= bottom - 0.3, "{seen} of {bottom}");
    for index in 1..known.len() {
        press(&mut vault, "space");
        // A part begins with a whole row once the page has come to it.
        let screen = screens(&mut vault)[index];
        assert!((screen.scroll - known[index].scroll).abs() < 3.);
        assert!((scrolled(&mut vault) - screen.scroll).abs() < 0.05);
    }
}

/// Each line of a box that goes on over several screens is whole on one of them, and none of them
/// begins in the middle of a line, there and back.
#[gpui::test]
async fn test_a_part_of_a_box_begins_with_a_whole_line(cx: &mut TestAppContext) {
    let formula = "> $$\n> F = \\frac{q L^2}{8}\n> $$\n>\n";
    let lines = (0..60)
        .map(|line| {
            let formula = if line % 7 == 3 { formula } else { "" };
            format!("> Paragraph {line} of the box.\n>\n{formula}")
        })
        .collect::<String>();
    let words = "More words.\n\n".repeat(30);
    let note = format!("# Long\n\nWords before it.\n\n> [!note] Box\n{lines}\n\n{words}");
    let mut vault = open(cx, &note).await;
    let mut whole = [false; 60];
    let mut parts = Vec::new();
    let page = |whole: &mut [bool; 60], vault: &mut Vault| {
        let note = active(vault);
        let seen = vault
            .cx
            .read(|cx| crate::page::page_in_sight(&note, cx))
            .expect("the note is drawn");
        let (top, bottom) = (f32::from(seen.top()), f32::from(seen.bottom()));
        for (index, whole) in whole.iter_mut().enumerate() {
            let line = line_of(vault, &format!("Paragraph {index} of"));
            assert!(
                line.start > top - 1.5 || line.end < top + 1.5,
                "line {index} at {line:?} is cut at the top of {top}..{bottom}"
            );
            *whole |= line.start > top - 1.5 && line.end < bottom + 1.5;
        }
        scrolled(vault)
    };
    while !whole[59] {
        parts.push(page(&mut whole, &mut vault));
        assert!(parts.len() < 20, "{whole:?}");
        press(&mut vault, "space");
    }
    assert!(whole.iter().all(|whole| *whole), "{whole:?}");
    assert!(parts.len() > 3, "{parts:?}");
    for before in parts.iter().rev() {
        press(&mut vault, "shift-space");
        let back = page(&mut whole, &mut vault);
        assert!((back - before).abs() < 0.05, "{back} in {parts:?}");
    }
}

#[gpui::test]
async fn test_screens_after_an_edit_and_in_another_width(cx: &mut TestAppContext) {
    let mut vault = open(cx, &course(3, false)).await;
    for _ in 0..4 {
        press(&mut vault, "space");
    }
    active(&mut vault).update(vault.cx, |editor, cx| {
        let more = "This was added to the beginning of the note. ".repeat(20);
        let at = editor.text(cx).find("## Chapter 0").expect("a chapter");
        let at = MultiBufferOffset(at);
        editor.edit([(at..at, format!("{more}\n\n"))], cx);
    });
    frames(&mut vault);
    let known = screens(&mut vault);
    let height = visible(&mut vault);
    assert_whole(&known, height);
    press(&mut vault, "space");
    let y = scrolled(&mut vault);
    let index = known
        .iter()
        .position(|screen| (screen.scroll - y).abs() < 0.05)
        .expect("a whole screen");

    // The line at its top is on the screen that the page stands on afterwards.
    let line = known[index].line;
    vault.cx.simulate_resize(size(px(460.), px(500.)));
    rest(&mut vault);
    let known = screens(&mut vault);
    let height = visible(&mut vault);
    assert_whole(&known, height);
    let y = scrolled(&mut vault);
    let index = known
        .iter()
        .position(|screen| (screen.scroll - y).abs() < 0.05)
        .expect("a whole screen in the other width");
    let next = known.get(index + 1).map(|screen| screen.line);
    assert!(known[index].line <= line && next.is_none_or(|next| line < next));
}

/// The row of such a chapter begins with what is hidden.
#[gpui::test]
async fn test_a_chapter_below_a_hidden_line_begins_a_screen(cx: &mut TestAppContext) {
    let words = "words of the chapter\n\n".repeat(10);
    let chapter = |index: usize| format!("%% hidden %%\n## Chapter {index}\n\n{words}");
    let note = (0..5).map(chapter).collect::<String>();
    let mut vault = open(cx, &note).await;
    let known = screens(&mut vault);
    let visible = visible(&mut vault);
    assert_whole(&known, visible);
    let chapters = note
        .lines()
        .enumerate()
        .filter(|(_, line)| line.starts_with('#'))
        .map(|(row, _)| row as u32);
    for row in chapters {
        assert!(
            known.iter().any(|screen| screen.line == Point::new(row, 0)),
            "{row} in {known:?}"
        );
    }
}

pub(super) fn scroll(vault: &mut Vault, delta: ScrollDelta, touch_phase: TouchPhase) {
    vault.cx.simulate_event(ScrollEvent {
        position: point(px(300.), px(300.)),
        delta,
        touch_phase,
        ..Default::default()
    });
    frame(vault);
}

fn fingers(vault: &mut Vault, by: f32, steps: usize) {
    for _ in 0..steps {
        let delta = point(px(0.), px(by));
        scroll(vault, ScrollDelta::Pixels(delta), TouchPhase::Moved);
    }
    scroll(
        vault,
        ScrollDelta::Pixels(point(px(0.), px(0.))),
        TouchPhase::Ended,
    );
}

#[gpui::test]
async fn test_the_edge_is_there_while_the_page_moves(cx: &mut TestAppContext) {
    let mut vault = open(cx, &course(3, false)).await;
    rest(&mut vault);
    assert_eq!(vault.cx.debug_bounds(EDGE), None);
    let is_quiet = |vault: &mut Vault| {
        vault
            .cx
            .update(|window, cx| window.simulate_next_frame(cx) == 0)
    };
    assert!(is_quiet(&mut vault));

    for _ in 0..3 {
        let delta = point(0., -3.);
        scroll(&mut vault, ScrollDelta::Lines(delta), TouchPhase::Moved);
    }
    assert!(vault.cx.debug_bounds(EDGE).is_some());
    let moved = scrolled(&mut vault);
    assert!(moved > 5.);
    rest(&mut vault);
    assert_eq!(scrolled(&mut vault), moved, "a wheel is let go nowhere");
    assert_eq!(vault.cx.debug_bounds(EDGE), None);
    assert!(is_quiet(&mut vault), "nothing goes on");

    // A page that is turned by a key needs no edge.
    vault.cx.simulate_keystrokes("space");
    for _ in 0..10 {
        frame(&mut vault);
        assert_eq!(vault.cx.debug_bounds(EDGE), None);
    }
}

#[gpui::test]
async fn test_a_note_that_is_seen_as_a_whole_has_no_edge(cx: &mut TestAppContext) {
    let mut vault = open(cx, "# Short\n\n## One\n\nwords\n\n## Two\n\nwords\n").await;
    scroll(
        &mut vault,
        ScrollDelta::Lines(point(0., -1.)),
        TouchPhase::Moved,
    );
    assert_eq!(vault.cx.debug_bounds(EDGE), None);
}

fn wheel(vault: &mut Vault, lines: f32, times: usize) {
    for _ in 0..times {
        scroll(
            vault,
            ScrollDelta::Lines(point(0., -lines)),
            TouchPhase::Moved,
        );
    }
    rest(vault);
}

/// Where the last line of the page ends, as a part of the height of the page.
#[track_caller]
fn assert_ends_at_the_middle(vault: &mut Vault, last: &str) {
    let line = line_of(vault, last);
    let page = active(vault).read_with(vault.cx, |editor, _| {
        *editor.last_bounds().expect("the note is drawn")
    });
    let middle = f32::from(page.center().y);
    assert!(
        line.start < middle && line.end > middle - 45. && line.end < middle + 45.,
        "{line:?} on {page:?}"
    );
}

#[gpui::test]
async fn test_the_wheel_stops_when_the_last_line_is_at_the_middle(cx: &mut TestAppContext) {
    let note = course(2, false) + "The end of the course.";
    // As it is written, then as it is read.
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    for _ in 0..2 {
        wheel(&mut vault, 20., 60);
        assert_ends_at_the_middle(&mut vault, "The end of the course.");
        let end = scrolled(&mut vault);
        wheel(&mut vault, 3., 5);
        assert_eq!(scrolled(&mut vault), end);
        fingers(&mut vault, -200., 5);
        rest(&mut vault);
        assert!(scrolled(&mut vault) <= end + 0.05);

        // It turns back at once.
        wheel(&mut vault, -3., 1);
        assert!(scrolled(&mut vault) < end - 1.);

        // What led further than that is not taken back by the wheel.
        active(&mut vault).update_in(vault.cx, |editor, window, cx| {
            let row = editor.display_snapshot(cx).max_point().row();
            let place = point(0., f64::from(row.0));
            editor.set_scroll_position(place, window, cx);
        });
        rest(&mut vault);
        let further = scrolled(&mut vault);
        assert!(further > end + 2., "{further} after {end}");
        wheel(&mut vault, 3., 1);
        assert_eq!(scrolled(&mut vault), further);
        wheel(&mut vault, -3., 1);
        assert!(scrolled(&mut vault) < further - 1.);

        wheel(&mut vault, -20., 5);
        switch(&mut vault);
    }
}

#[gpui::test]
async fn test_the_wheel_leaves_a_short_note_where_it_is(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", "# Short\n\nwords\n")], "Note.md").await;
    wheel(&mut vault, 3., 5);
    assert_eq!(scrolled(&mut vault), 0.);
}

#[gpui::test]
async fn test_a_page_that_is_let_go_settles(cx: &mut TestAppContext) {
    let mut vault = open(cx, &course(3, false)).await;
    let known = screens(&mut vault);
    let line_height = 600. / visible(&mut vault);
    let target = known[3].scroll;

    // Down to a little before a whole screen.
    let from = target - 200. / line_height;
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        let row = editor.display_snapshot(cx).row_for_visual_y(from);
        editor.set_scroll_position(point(0., row), window, cx);
    });
    frames(&mut vault);
    fingers(&mut vault, -18., 9);
    rest(&mut vault);
    assert!((scrolled(&mut vault) - target).abs() < 0.05);
    assert_eq!(vault.cx.debug_bounds(EDGE), None);

    // A few lines further, it is not pulled back.
    fingers(&mut vault, -10., 5);
    rest(&mut vault);
    let further = scrolled(&mut vault);
    assert!(further > target + 1.5, "{further} after {target}");
}

#[gpui::test]
async fn test_the_page_is_thumbed_through_at_its_edge(cx: &mut TestAppContext) {
    let mut vault = open(cx, &course(6, false)).await;
    press(&mut vault, "space");
    let home = scrolled(&mut vault);
    let at = |y: f32| point(px(775.), px(y));
    // An edge that is not there yet is only brought by a click.
    vault.cx.simulate_click(at(300.), Modifiers::none());
    frames(&mut vault);
    assert!(vault.cx.debug_bounds(EDGE).is_some());
    assert_eq!(scrolled(&mut vault), home);

    let button = gpui::MouseButton::Left;
    vault
        .cx
        .simulate_mouse_down(at(300.), button, Modifiers::none());
    frames(&mut vault);
    let middle = scrolled(&mut vault);
    vault
        .cx
        .simulate_mouse_move(at(500.), button, Modifiers::none());
    frames(&mut vault);
    let further = scrolled(&mut vault);
    assert!(
        home < middle && middle < further,
        "{home}, {middle}, {further}"
    );
    press(&mut vault, "escape");
    assert!((scrolled(&mut vault) - home).abs() < 0.05, "back again");
    vault
        .cx
        .simulate_mouse_up(at(500.), button, Modifiers::none());
    rest(&mut vault);
    assert!((scrolled(&mut vault) - home).abs() < 0.05, "and it stays");
    assert_eq!(vault.cx.debug_bounds(EDGE), None);

    // Let go at its end, it stands on the last screen.
    for y in [100., 200.] {
        vault.cx.simulate_mouse_move(at(y), None, Modifiers::none());
        frames(&mut vault);
    }
    vault
        .cx
        .simulate_mouse_down(at(200.), button, Modifiers::none());
    vault
        .cx
        .simulate_mouse_move(at(599.), button, Modifiers::none());
    vault
        .cx
        .simulate_mouse_up(at(599.), button, Modifiers::none());
    rest(&mut vault);
    let last = screens(&mut vault).last().expect("a screen").scroll;
    assert!((scrolled(&mut vault) - last).abs() < 0.05);
}

/// The names at the edge, each clicked in turn, bring their headings to the same height near the
/// top, wherever the screens begin. What the window has room for below is seen: a key goes on to
/// what it leaves out, but after a click nothing explains a blank foot.
#[gpui::test]
async fn test_a_name_leads_to_the_top_and_leaves_no_blank_foot(cx: &mut TestAppContext) {
    let drawing = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 500 420\" width=\"500\" \
                   height=\"420\"><path d=\"M10 10h480v400h-480z\"/></svg>";
    let words = "A kiln keeps its heat for a long time after the fire has gone out. ".repeat(6);
    let long = format!("{words}\n\n{words}\n\n{drawing}\n\n{words}\n\n{words}\n\n");
    let short = "It is swept once in a year.\n\n";
    let note = format!(
        "# Kilns\n\n## Walls\n\n{long}## Doors\n\n{long}## Flues\n\n{short}## Roofs\n\n{short}\
         ## Fires\n\n{long}"
    );
    let mut vault = open(cx, &note).await;
    vault.cx.simulate_resize(size(px(1300.), px(700.)));
    rest(&mut vault);
    let foot = |vault: &mut Vault| {
        active(vault).read_with(vault.cx, |editor, _| {
            crate::reading::covered(editor.addon::<LivePreviewAddon>().expect("a note"))[1]
        })
    };
    let known = screens(&mut vault);
    let mut blank = foot(&mut vault);
    for _ in 1..known.len() {
        press(&mut vault, "space");
        blank = blank.max(foot(&mut vault));
    }
    assert!(blank > px(200.), "a key leaves out a drawing: {blank:?}");
    press(&mut vault, "home");
    rest(&mut vault);

    let line_height = 700. / visible(&mut vault);
    let mut tops = Vec::new();
    // Where a name stands, once the edge has been brought.
    let brought = |vault: &mut Vault, name: &str| {
        for x in [600., 1275.] {
            let at = point(px(x), px(350.));
            vault.cx.simulate_mouse_move(at, None, Modifiers::none());
            frames(vault);
        }
        frames(vault);
        let names =
            active(vault).read_with(vault.cx, |editor, _| crate::reading::test_names(editor));
        let (_, place) = names
            .into_iter()
            .find(|(title, _)| title.contains(name))
            .expect("the chapter has a name");
        vault.cx.simulate_mouse_move(place, None, Modifiers::none());
        frames(vault);
        place
    };
    for name in ["Doors", "Flues", "Roofs", "Fires", "Doors"] {
        let place = brought(&mut vault, name);
        let (left, none) = (gpui::MouseButton::Left, Modifiers::none());
        let before = scrolled(&mut vault);
        vault.cx.simulate_mouse_down(place, left, none);
        let to = place + point(px(3.), px(3.));
        vault.cx.simulate_mouse_up(to, left, none);
        rest(&mut vault);
        assert_eq!(scrolled(&mut vault), before, "a drag leads to no {name}");
        let place = brought(&mut vault, name);
        vault.cx.simulate_click(place, none);
        rest(&mut vault);
        assert!(
            foot(&mut vault) < px(line_height as f32 * 2.),
            "{name} has a blank foot: {:?}",
            foot(&mut vault)
        );
        tops.push((name, f64::from(y_of(&mut vault, name))));
    }
    for (name, top) in &tops {
        assert!(
            (top - tops[0].1).abs() < 1. && *top < line_height * 4.,
            "{name} stands elsewhere: {tops:?}"
        );
    }

    // The key goes on to the next screen, which shows what comes after this one.
    let place = scrolled(&mut vault);
    let next = screens(&mut vault)
        .into_iter()
        .find(|screen| screen.scroll > place + 3.)
        .expect("a screen after it");
    press(&mut vault, "space");
    assert!((scrolled(&mut vault) - next.scroll).abs() < 0.05);
}

/// In a narrow window the name of the chapter stands on the foot of the text. It is never there
/// while the text can be seen through its ground.
#[test]
fn test_the_name_at_the_foot_is_not_read_through_the_text() {
    let mut before = [0., 0.];
    for step in 0..=20 {
        let [ground, name] = crate::reading::name_line_shares(step as f32 / 20.);
        assert!(name == 0. || ground == 1., "{ground} and {name} at {step}");
        assert!(ground >= before[0] && name >= before[1]);
        before = [ground, name];
    }
    assert_eq!(before, [1., 1.], "both are there when the edge is");
}

/// A search puts the cursor into a line that is on the window, but belongs to the next screen.
#[gpui::test]
async fn test_a_line_that_is_jumped_to_is_not_covered(cx: &mut TestAppContext) {
    let mut vault = open(cx, &course(3, false)).await;
    press(&mut vault, "space");
    let y = y_of(&mut vault, "##### Step 1");
    assert!(y > 0.);
    let is_covered = |vault: &mut Vault| {
        active(vault).read_with(vault.cx, |editor, _| crate::reading::covers_lines(editor))
    };
    assert!(is_covered(&mut vault));
    let known = screens(&mut vault);
    let next = known[2].line;
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let next = map.buffer_snapshot().anchor_after(next);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_anchor_ranges([next..next]);
        });
    });
    frames(&mut vault);
    assert!(!is_covered(&mut vault));
}

/// As whoever reads a note aloud or points at a formula does it.
#[gpui::test]
async fn test_text_that_is_shown_without_the_cursor_is_uncovered(cx: &mut TestAppContext) {
    let mut vault = open(cx, &course(3, false)).await;
    press(&mut vault, "space");
    let known = screens(&mut vault);
    let uncover = |vault: &mut Vault, from: Point, to: Point| {
        active(vault).update(vault.cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let range = snapshot.anchor_before(from)..snapshot.anchor_after(to);
            crate::reading::uncover(editor, range, cx);
            crate::reading::covers_lines(editor)
        })
    };
    let (here, next) = (known[1].line, known[2].line);
    let before = scrolled(&mut vault);
    assert!(uncover(&mut vault, here, here), "all of it is seen");
    assert!(!uncover(&mut vault, here, next));
    frames(&mut vault);
    assert_eq!(scrolled(&mut vault), before);

    press(&mut vault, "space");
    press(&mut vault, "shift-space");
    assert!(uncover(&mut vault, here, here));
    let above = known[0].line;
    assert!(!uncover(&mut vault, above, above));
}

/// Something that lies on the foot of the page, like a question in a narrow window.
struct Foot;

impl PageLayer for Foot {
    fn draw(
        &self,
        _: &editor::TextOverlayContext,
        _: &Entity<Editor>,
        _: &mut Window,
        _: &mut App,
    ) -> LayerElements {
        LayerElements {
            over_page: None,
            foot: Some(div().w_full().h(FOOT).into_any_element()),
        }
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        false
    }
}

const FOOT: gpui::Pixels = px(220.);

fn hang(vault: &mut Vault, layer: Option<std::rc::Rc<dyn PageLayer>>) {
    active(vault).update(vault.cx, |editor, cx| {
        set_page_layer(editor, LayerOwner::Asked, layer, cx)
    });
    rest(vault);
}

#[gpui::test]
async fn test_a_question_at_the_foot_of_a_turned_page_moves_nothing(cx: &mut TestAppContext) {
    let filler = "Words that only fill the page, and then some more of them.\n\n".repeat(8);
    let note = format!(
        "# Beam\n\n{filler}## Stress\n\nWe put (1) into the stress:\n\n\
         $$\n\\sigma = \\frac{{qL^2}}{{8W}}\n$$\n\n{filler}{filler}{filler}"
    );
    let mut vault = open(cx, &note).await;
    vault.cx.simulate_resize(size(px(900.), px(800.)));
    rest(&mut vault);
    press(&mut vault, "space");
    rest(&mut vault);

    // Where the page is, and how much of its top and foot belongs to other screens.
    let seen = |vault: &mut Vault| {
        let at = scrolled(vault);
        let covered = active(vault).read_with(vault.cx, |editor, _| {
            editor
                .addon::<LivePreviewAddon>()
                .map_or([px(0.); 2], crate::reading::covered)
        });
        (at, covered)
    };
    let before = seen(&mut vault);
    assert!(before.0 > 1. && before.1[1] > px(0.), "{before:?}");

    hang(&mut vault, Some(std::rc::Rc::new(Foot)));
    let during = seen(&mut vault);
    assert_eq!(during.0, before.0, "the page stays");
    assert_eq!(during.1[0], before.1[0], "{before:?} {during:?}");
    assert_eq!(
        during.1[1],
        (before.1[1] - FOOT).max(px(0.)),
        "no more is covered above the question"
    );

    hang(&mut vault, None);
    assert_eq!(seen(&mut vault), before);
}
