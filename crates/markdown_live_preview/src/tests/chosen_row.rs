//! One row of a page can be chosen, and a thin line at its left shows which.

use std::{cell::Cell, time::Duration};

use super::note_files::Vault;
use super::reading_behaviour::{active, frame, frames, press, read, switch};
use super::reading_page::assert_near;
use super::*;
use crate::{
    page::{bounds_of, thing_containing},
    page_layer::{LayerElements, LayerOwner, PageLayer, RowLine, set_page_layer},
    reading::{MeantBy, choose_row, chosen_row, row_meant, was_pressed_when_chosen},
};
use editor::TextOverlayContext;
use gpui::{
    Bounds, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ScrollDelta, ScrollEvent, point,
    px, size,
};

/// In the first formula, from the top.
const ROWS: [&str; 4] = ["a &= b + c", "&= d", "&= e", "&= f"];

fn note() -> String {
    let rows = ROWS.join(" \\\\\n");
    let above = format!(
        "The first line.\n\n$$\n\\begin{{aligned}}\n{rows}\n\\end{{aligned}}\n$$\n\n\
         So $x = 2$ here.\n\nPlain words.\n\n## Heading\n\n$$\np = q\n$$\n\n\
         > [!note] Box\n> Some words.\n>\n> $$\n> r = s\n> $$\n\n"
    );
    let long = (0..60).map(|index| format!("para{index:03} is plain\n\n"));
    format!(
        "{above}{}$$\nu = v\n$$\n\nThe end.\n",
        long.collect::<String>()
    )
}

async fn open(cx: &mut TestAppContext) -> Vault<'_> {
    let mut vault = read(cx, &[("Note.md", &note())], "Note.md").await;
    switch(&mut vault);
    vault
}

fn at(vault: &mut Vault, text: &str) -> Anchor {
    active(vault).read_with(vault.cx, |note, cx| {
        let offset = note.text(cx).find(text).expect("in the note");
        let snapshot = note.buffer().read(cx).snapshot(cx);
        snapshot.anchor_after(MultiBufferOffset(offset))
    })
}

fn thing(vault: &mut Vault, text: &str) -> crate::page::Thing {
    let at = at(vault, text);
    let note = active(vault);
    vault
        .cx
        .update(|_, cx| thing_containing(&note, at..at, cx))
        .expect("it is something")
}

/// The box of what `text` is in, if that is in sight.
fn seen(vault: &mut Vault, text: &str) -> Option<Bounds<Pixels>> {
    let thing = thing(vault, text);
    let note = active(vault);
    vault.cx.update(|_, cx| bounds_of(&note, &thing, cx))
}

#[track_caller]
fn row(vault: &mut Vault, text: &str) -> Bounds<Pixels> {
    seen(vault, text).expect("it is on the page")
}

fn middle(bounds: Bounds<Pixels>) -> gpui::Point<Pixels> {
    point(bounds.left() + px(12.), bounds.center().y)
}

fn click_at(vault: &mut Vault, position: gpui::Point<Pixels>) {
    vault.cx.simulate_click(position, Modifiers::none());
    frames(vault);
}

#[track_caller]
fn click(vault: &mut Vault, text: &str) {
    let position = middle(row(vault, text));
    click_at(vault, position);
}

/// What is written in the chosen row.
fn chosen(vault: &mut Vault) -> Option<String> {
    active(vault).read_with(vault.cx, |note, cx| {
        let row = chosen_row(note)?;
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let text = snapshot.text_for_range(row.range.clone());
        Some(text.collect::<String>())
    })
}

#[track_caller]
fn assert_chosen(vault: &mut Vault, text: Option<&str>) {
    let chosen = chosen(vault);
    match text {
        Some(text) => assert!(
            chosen.as_ref().is_some_and(|chosen| chosen.contains(text)),
            "{chosen:?} instead of {text}"
        ),
        None => assert_eq!(chosen, None),
    }
}

/// The lines of the last frame, with how much of the colour they have.
fn lines(vault: &mut Vault) -> Vec<(Bounds<Pixels>, f32)> {
    active(vault).read_with(vault.cx, |note, _| {
        let addon = note.addon::<LivePreviewAddon>().expect("it is a note");
        addon.reading.chosen_row.painted.clone()
    })
}

fn strength(vault: &mut Vault) -> f32 {
    lines(vault).first().map_or(0., |(_, strength)| *strength)
}

fn scrolled(vault: &mut Vault) -> f64 {
    active(vault).update(vault.cx, |note, cx| note.scroll_position(cx).y)
}

fn wheel(vault: &mut Vault, by: f32) {
    vault.cx.simulate_event(ScrollEvent {
        position: point(px(300.), px(300.)),
        delta: ScrollDelta::Lines(point(0., by)),
        ..Default::default()
    });
    frames(vault);
}

fn edit(vault: &mut Vault, from: &str, to: &str) {
    active(vault).update(vault.cx, |note, cx| {
        note.buffer().update(cx, |buffer, cx| {
            let start = buffer.snapshot(cx).text().find(from).expect("in the note");
            let range = MultiBufferOffset(start)..MultiBufferOffset(start + from.len());
            buffer.edit([(range, to)], None, cx);
        })
    });
    frames(vault);
}

#[gpui::test]
async fn test_a_click_chooses_a_row_and_moves_nothing(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let texts = [
        ROWS[0],
        ROWS[1],
        ROWS[3],
        "So $x",
        "p = q",
        "r = s",
        "The first line.",
        "Plain words.",
    ];
    let boxes = |vault: &mut Vault| texts.map(|text| row(vault, text));
    let before = boxes(&mut vault);
    assert_eq!(lines(&mut vault), []);
    for text in &texts[..6] {
        click(&mut vault, text);
        assert_chosen(&mut vault, Some(text));
        assert_eq!(boxes(&mut vault), before, "{text} moves nothing");
        assert_eq!(scrolled(&mut vault), 0.);

        let row = row(&mut vault, text);
        let lines = lines(&mut vault);
        let [(line, strength)] = lines.as_slice() else {
            panic!("{lines:?} beside {text}");
        };
        assert_eq!((line.top(), line.bottom()), (row.top(), row.bottom()));
        assert_eq!((line.size.width, *strength), (px(2.), 1.));
        let gap = row.left() - line.right();
        assert!(gap >= px(3.) && gap <= px(9.), "{gap} before {text}");
        // Also not on the reason of a formula.
        for (other, bounds) in texts.iter().zip(before) {
            assert!(!line.intersects(&bounds), "on {other}, beside {text}");
        }
    }
}

#[gpui::test]
async fn test_plain_text_a_heading_and_a_drag_choose_nothing(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    for text in ["The first line.", "Plain words.", "## Heading"] {
        click(&mut vault, ROWS[1]);
        assert_chosen(&mut vault, Some(ROWS[1]));
        click(&mut vault, text);
        assert_chosen(&mut vault, None);
        assert_eq!(lines(&mut vault), [], "after {text}");
    }

    let drag = |vault: &mut Vault, text: &str, by: f32| {
        let from = middle(row(vault, text));
        let to = from + point(px(by), px(0.));
        let none = Modifiers::none();
        vault.cx.simulate_mouse_down(from, MouseButton::Left, none);
        vault.cx.simulate_mouse_move(to, MouseButton::Left, none);
        vault.cx.simulate_mouse_up(to, MouseButton::Left, none);
        frames(vault);
    };
    drag(&mut vault, "So $x", 30.);
    assert_chosen(&mut vault, None);
    // A hand is not that still.
    drag(&mut vault, "So $x", 3.);
    assert_chosen(&mut vault, Some("So $x"));
    drag(&mut vault, "So $x", 30.);
    assert_chosen(&mut vault, None);

    click(&mut vault, ROWS[1]);
    let position = middle(row(&mut vault, "Plain words."));
    let right = Modifiers::none();
    vault
        .cx
        .simulate_mouse_down(position, MouseButton::Right, right);
    vault
        .cx
        .simulate_mouse_up(position, MouseButton::Right, right);
    press(&mut vault, "escape");
    assert_chosen(&mut vault, Some(ROWS[1]));
    // The second click of two leaves what the first has done.
    let position = middle(row(&mut vault, "So $x"));
    for click_count in [1, 2] {
        press_at(&mut vault, position, click_count);
        release_at(&mut vault, position, click_count);
        assert_chosen(&mut vault, Some("So $x"));
    }
}

fn press_at(vault: &mut Vault, position: gpui::Point<Pixels>, click_count: usize) {
    vault.cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count,
        first_mouse: false,
    });
}

fn release_at(vault: &mut Vault, position: gpui::Point<Pixels>, click_count: usize) {
    vault.cx.simulate_event(MouseUpEvent {
        position,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count,
    });
    frames(vault);
}

#[gpui::test]
async fn test_the_line_comes_softly_or_at_once_with_less_motion(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let position = middle(row(&mut vault, ROWS[1]));
    let beside = middle(row(&mut vault, "Plain words."));
    let click = |vault: &mut Vault, position| {
        vault.cx.simulate_click(position, Modifiers::none());
        vault.cx.run_until_parked();
    };
    let wait = |vault: &mut Vault| {
        vault
            .cx
            .executor()
            .advance_clock(Duration::from_millis(114));
        frame(vault);
    };
    click(&mut vault, position);
    frame(&mut vault);
    let begun = strength(&mut vault);
    assert!(begun > 0. && begun < 1., "{begun}");
    wait(&mut vault);
    assert_eq!(strength(&mut vault), 1.);
    click(&mut vault, beside);
    frame(&mut vault);
    let left = strength(&mut vault);
    assert!(left > 0. && left < 1., "{left}");
    wait(&mut vault);
    assert_eq!(lines(&mut vault), []);
    frames(&mut vault);
    active(&mut vault).read_with(vault.cx, |note, _| {
        assert!(!crate::page_layer::has_page_layer(note, LayerOwner::Row));
    });
    vault
        .cx
        .update(|window, cx| assert_eq!(window.simulate_next_frame(cx), 0, "nothing goes on"));

    vault.cx.update(|_, cx| cx.set_reduce_motion(true));
    click(&mut vault, position);
    assert_eq!(strength(&mut vault), 1.);
    click(&mut vault, beside);
    assert_eq!(lines(&mut vault), []);
}

/// Has something to put away once, and asks something of the line.
struct Other {
    is_open: Cell<bool>,
    line: Cell<RowLine>,
    has_own_line: Cell<bool>,
}

impl PageLayer for Other {
    fn draw(
        &self,
        _: &TextOverlayContext,
        _: &Entity<Editor>,
        _: &mut Window,
        _: &mut App,
    ) -> LayerElements {
        LayerElements::default()
    }

    fn row_line(&self, _: &App) -> RowLine {
        self.line.get()
    }

    fn has_line_beside(&self, _: &Range<Anchor>, _: &MultiBufferSnapshot, _: &App) -> bool {
        self.has_own_line.get()
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        self.is_open.take()
    }
}

fn hang_other(vault: &mut Vault, line: RowLine) -> Rc<Other> {
    let layer = Rc::new(Other {
        is_open: Cell::new(true),
        line: Cell::new(line),
        has_own_line: Cell::new(false),
    });
    let hung = layer.clone();
    active(vault).update(vault.cx, |note, cx| {
        set_page_layer(note, LayerOwner::Lines, Some(hung), cx);
    });
    frames(vault);
    layer
}

fn lay_below(vault: &mut Vault, text: &str) {
    let below = at(vault, text);
    active(vault).update_in(vault.cx, |note, window, cx| {
        crate::sheet::lay_sheet(note, below, window, cx);
    });
    frames(vault);
}

fn has_sheet(vault: &mut Vault) -> bool {
    active(vault).read_with(vault.cx, |note, _| crate::sheet::is_laid(note))
}

#[gpui::test]
async fn test_escape_lets_go_last(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    lay_below(&mut vault, "Plain words.");
    click(&mut vault, ROWS[1]);
    let other = hang_other(&mut vault, RowLine::Free);
    press(&mut vault, "escape");
    assert!(!other.is_open.get());
    assert_chosen(&mut vault, Some(ROWS[1]));
    press(&mut vault, "escape");
    assert_chosen(&mut vault, None);
    assert!(has_sheet(&mut vault), "nothing is uncovered");
    press(&mut vault, "escape");
    assert!(!has_sheet(&mut vault));
}

#[gpui::test]
async fn test_a_layer_holds_the_line_or_hides_it(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, ROWS[1]);
    let other = hang_other(&mut vault, RowLine::Held);
    for held in [RowLine::Held, RowLine::Hidden] {
        other.line.set(held);
        active(&mut vault).update(vault.cx, |_, cx| cx.notify());
        frames(&mut vault);
        click(&mut vault, "So $x");
        click(&mut vault, "Plain words.");
        assert_chosen(&mut vault, Some(ROWS[1]));
        let is_drawn = !lines(&mut vault).is_empty();
        assert_eq!(is_drawn, held == RowLine::Held);
    }
    other.line.set(RowLine::Free);
    active(&mut vault).update(vault.cx, |_, cx| cx.notify());
    frames(&mut vault);
    assert_eq!(strength(&mut vault), 1.);
    click(&mut vault, "So $x");
    assert_chosen(&mut vault, Some("So $x"));
}

#[gpui::test]
async fn test_a_line_of_a_layer_stands_for_that_of_the_row(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, ROWS[1]);
    let other = hang_other(&mut vault, RowLine::Free);
    assert_eq!(strength(&mut vault), 1.);
    other.has_own_line.set(true);
    active(&mut vault).update(vault.cx, |_, cx| cx.notify());
    frames(&mut vault);
    assert_eq!(lines(&mut vault), []);
    click(&mut vault, "So $x");
    assert_chosen(&mut vault, Some("So $x"));
    press(&mut vault, "up");
    assert_chosen(&mut vault, Some(ROWS[3]));
    assert_eq!(lines(&mut vault), []);
    other.has_own_line.set(false);
    active(&mut vault).update(vault.cx, |_, cx| cx.notify());
    frames(&mut vault);
    assert_eq!(strength(&mut vault), 1.);
}

#[gpui::test]
async fn test_the_row_stays_through_other_edits_and_goes_with_its_own(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, ROWS[2]);
    edit(&mut vault, "The first line.", "The very\n\nfirst line.");
    edit(&mut vault, ROWS[1], "&= d^2");
    assert_chosen(&mut vault, Some(ROWS[2]));
    let row = row(&mut vault, ROWS[2]);
    let line = lines(&mut vault)[0].0;
    assert_eq!((line.top(), line.bottom()), (row.top(), row.bottom()));
    edit(&mut vault, ROWS[2], "&= 2e");
    assert_chosen(&mut vault, None);
    edit(&mut vault, "&= 2e", ROWS[2]);
    assert_chosen(&mut vault, None);

    click(&mut vault, "So $x");
    edit(&mut vault, "$ here.", "$ here. ");
    assert_chosen(&mut vault, Some("So $x"));
    edit(&mut vault, "$ here.", "$ there.");
    assert_chosen(&mut vault, None);
}

#[gpui::test]
async fn test_a_row_goes_with_the_page_but_not_when_cut_by_the_edge(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, "So $x");
    let whole = row(&mut vault, "So $x");
    for _ in 0..200 {
        // Where the row stands can take a millionth of a pixel off its height.
        let is_cut = seen(&mut vault, "So $x")
            .is_none_or(|row| row.size.height < whole.size.height - px(1.));
        if is_cut {
            break;
        }
        wheel(&mut vault, -0.25);
    }
    let cut = seen(&mut vault, "So $x").expect("a part of it is in sight");
    assert!(cut.size.height < whole.size.height);
    assert_chosen(&mut vault, Some("So $x"));
    let line = lines(&mut vault)[0].0;
    assert_eq!((line.top(), line.bottom()), (cut.top(), cut.bottom()));

    wheel(&mut vault, -5.);
    assert_eq!(seen(&mut vault, "So $x"), None);
    assert_chosen(&mut vault, None);
    wheel(&mut vault, 100.);
    assert_eq!(row(&mut vault, "So $x"), whole);
    assert_chosen(&mut vault, None);

    click(&mut vault, ROWS[1]);
    press(&mut vault, "pagedown");
    assert_chosen(&mut vault, None);
    press(&mut vault, "pageup");
    assert_chosen(&mut vault, None);
    assert_eq!(lines(&mut vault), []);
}

/// A page that is turned begins with a row, and the sum of the heights above it is not exact.
#[gpui::test]
async fn the_arrows_leave_a_row_at_the_very_edge_where_it_is(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let note = active(&mut vault);
    let mut moved = Vec::new();
    for width in [500., 560., 620., 700., 760., 860.] {
        vault.cx.simulate_resize(size(px(width), px(600.)));
        for (from, to) in [("p = q", "So $x"), ("r = s", "p = q")] {
            let place = |vault: &mut Vault, rows: f64| {
                note.update_in(vault.cx, |note, window, cx| {
                    note.set_scroll_position(point(0., rows), window, cx);
                });
                frames(vault);
            };
            place(&mut vault, 0.);
            let above = row(&mut vault, to).top() - page_seen(&mut vault).top();
            let line_height = note.update_in(vault.cx, |note, window, cx| {
                let text = &note.style(cx).text;
                text.line_height_in_pixels(window.rem_size())
            });
            place(&mut vault, f64::from(above) / f64::from(line_height));
            click(&mut vault, from);
            let before = scrolled(&mut vault);
            press(&mut vault, "up");
            assert_chosen(&mut vault, Some(to));
            let by = scrolled(&mut vault) - before;
            if by != 0. {
                moved.push(format!("{to} at {width} px: {by} rows"));
            }
        }
    }
    assert!(moved.is_empty(), "{}", moved.join("\n"));
}

#[gpui::test]
async fn test_nothing_is_chosen_in_writing_view(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &note())], "Note.md").await;
    let is_open = |vault: &mut Vault| {
        active(vault).read_with(vault.cx, |note, _| {
            crate::open_row::open_now(note).is_some()
        })
    };
    assert!(!is_open(&mut vault));
    let range = thing(&mut vault, ROWS[1]).range;
    click(&mut vault, ROWS[1]);
    assert!(is_open(&mut vault), "a click opens the row");
    assert_chosen(&mut vault, None);
    let note = active(&mut vault);
    vault.cx.update(|window, cx| {
        assert!(!choose_row(&note, range.clone(), window, cx));
        assert!(row_meant(&note, window, cx).is_none());
    });

    switch(&mut vault);
    click(&mut vault, ROWS[1]);
    assert_chosen(&mut vault, Some(ROWS[1]));
    switch(&mut vault);
    assert_chosen(&mut vault, None);
    switch(&mut vault);
    assert_chosen(&mut vault, None);
    assert_eq!(lines(&mut vault), []);
}

#[gpui::test]
async fn test_nothing_is_chosen_where_text_is_kept_away(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let places = ROWS.map(|text| middle(row(&mut vault, text)));
    let ranges = ROWS.map(|text| thing(&mut vault, text).range);
    lay_below(&mut vault, ROWS[1]);
    let choose = |vault: &mut Vault, index: usize| {
        let note = active(vault);
        let range = ranges[index].clone();
        let is_chosen = vault
            .cx
            .update(|window, cx| choose_row(&note, range, window, cx));
        frames(vault);
        is_chosen
    };
    for index in 0..4 {
        let is_shown = index < 2;
        click_at(&mut vault, places[index]);
        assert_eq!(chosen(&mut vault).is_some(), is_shown, "row {index}");
        if is_shown {
            active(&mut vault).update(vault.cx, crate::reading::let_go_of_row);
        }
        assert_eq!(choose(&mut vault, index), is_shown);
        assert_eq!(chosen(&mut vault).is_some(), is_shown, "row {index}");
        if is_shown {
            active(&mut vault).update(vault.cx, crate::reading::let_go_of_row);
        }
        assert!(has_sheet(&mut vault));
    }
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        crate::sheet::lift_sheet(note, window, cx);
    });
    frames(&mut vault);

    click(&mut vault, ROWS[1]);
    let from = at(&mut vault, "Plain words.");
    let to = at(&mut vault, "p = q");
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        crate::page_layer::hide_on_page(note, vec![from..to], window, cx);
        assert!(chosen_row(note).is_none(), "at once");
    });
    frames(&mut vault);
    assert_eq!(lines(&mut vault), []);
    click(&mut vault, ROWS[1]);
    assert_chosen(&mut vault, None);
    assert!(!choose(&mut vault, 1));
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        crate::page_layer::hide_on_page(note, Vec::new(), window, cx);
    });
    frames(&mut vault);
    assert_chosen(&mut vault, None);
}

#[gpui::test]
async fn test_the_second_press_on_a_row_is_told_from_the_first(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    for (text, was_chosen) in [
        (ROWS[1], false),
        (ROWS[1], true),
        (ROWS[2], false),
        ("Plain words.", false),
        (ROWS[2], false),
        (ROWS[2], true),
    ] {
        let position = middle(row(&mut vault, text));
        press_at(&mut vault, position, 1);
        release_at(&mut vault, position, 1);
        let was_pressed =
            active(&mut vault).read_with(vault.cx, |note, _| was_pressed_when_chosen(note));
        assert_eq!(was_pressed, was_chosen, "{text}");
    }
}

#[gpui::test]
async fn test_a_row_that_is_chosen_comes_into_sight(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let note = active(&mut vault);
    for (text, holds) in [("u = v", true), (ROWS[2], true), ("para030", false)] {
        let at = at(&mut vault, text);
        let is_chosen = vault.cx.update(|window, cx| {
            let is_chosen = choose_row(&note, at..at, window, cx);
            assert!(chosen_row(note.read(cx)).is_some(), "at once");
            is_chosen
        });
        assert_eq!(is_chosen, holds, "{text}");
        frames(&mut vault);
        let expected = if holds { text } else { ROWS[2] };
        assert_chosen(&mut vault, Some(expected));
        let row = row(&mut vault, expected);
        let page = vault
            .cx
            .update(|_, cx| crate::page::page_in_sight(&note, cx))
            .expect("it is drawn");
        assert!(page.top() <= row.top() && row.bottom() <= page.bottom());
        assert_eq!(lines(&mut vault).len(), 1);
        // What asks for what the reader is at gets it.
        let attention = vault
            .cx
            .update(|_, cx| crate::page::thing_of_attention(&note, cx));
        let snapshot = note.read_with(vault.cx, |note, cx| note.buffer().read(cx).snapshot(cx));
        let is_same = note.read_with(vault.cx, |note, _| {
            chosen_row(note)
                .zip(attention.as_ref())
                .is_some_and(|(row, thing)| row.is_same(thing, &snapshot))
        });
        assert!(is_same);
    }
    // Wherever the pointer is, a key means the chosen row.
    let elsewhere = middle(row(&mut vault, "So $x"));
    vault
        .cx
        .simulate_mouse_move(elsewhere, None, Modifiers::none());
    vault.cx.update(|window, cx| {
        let meant = row_meant(&note, window, cx).expect("a row is chosen");
        assert_eq!(meant.by, MeantBy::Choice);
    });
    press(&mut vault, "escape");
    vault
        .cx
        .simulate_mouse_move(elsewhere + point(px(3.), px(0.)), None, Modifiers::none());
    vault.cx.update(|window, cx| {
        let meant = row_meant(&note, window, cx).expect("the pointer is on a row");
        assert_eq!(meant.by, MeantBy::Pointer);
    });
}

fn point_to(vault: &mut Vault, position: gpui::Point<Pixels>) {
    vault
        .cx
        .simulate_mouse_move(position, None, Modifiers::none());
    frames(vault);
}

/// The row that a key would mean, and why.
fn meant(vault: &mut Vault) -> Option<(String, MeantBy)> {
    let note = active(vault);
    vault.cx.update(|window, cx| {
        let meant = row_meant(&note, window, cx)?;
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let text = snapshot.text_for_range(meant.row.range).collect();
        Some((text, meant.by))
    })
}

#[track_caller]
fn assert_pointed_at(vault: &mut Vault, text: &str) {
    let (row, by) = meant(vault).expect("the pointer is on a row");
    assert!(row.contains(text), "{row} instead of {text}");
    assert_eq!(by, MeantBy::Pointer);
}

#[gpui::test]
async fn test_the_pointer_shows_the_row_a_key_would_mean(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let one_right = point(px(1.), px(0.));
    assert_eq!(meant(&mut vault), None);
    for text in [ROWS[1], ROWS[2], "So $x", "r = s"] {
        let row = row(&mut vault, text);
        point_to(&mut vault, middle(row));
        assert_pointed_at(&mut vault, text);
        let lines = lines(&mut vault);
        let [(line, strength)] = lines.as_slice() else {
            panic!("{lines:?} beside {text}");
        };
        assert_eq!((line.top(), line.bottom()), (row.top(), row.bottom()));
        assert_eq!(*strength, 0.35);
        assert_chosen(&mut vault, None);
    }

    // Any key takes it away, also one that does nothing.
    let at = middle(row(&mut vault, ROWS[1]));
    point_to(&mut vault, at);
    press(&mut vault, "left");
    assert_eq!((lines(&mut vault), meant(&mut vault)), (Vec::new(), None));
    point_to(&mut vault, at + one_right);
    assert_eq!(lines(&mut vault).len(), 1);
    assert_pointed_at(&mut vault, ROWS[1]);

    // The page moves away under it.
    vault.cx.simulate_event(ScrollEvent {
        position: at + one_right,
        delta: ScrollDelta::Lines(point(0., -1.)),
        ..Default::default()
    });
    frames(&mut vault);
    assert!(scrolled(&mut vault) > 0.);
    assert_eq!(lines(&mut vault), []);
    wheel(&mut vault, 100.);

    // At rest only the line goes.
    let at = middle(row(&mut vault, ROWS[1]));
    point_to(&mut vault, at);
    vault.cx.executor().advance_clock(Duration::from_secs(2));
    point_to(&mut vault, at + one_right);
    vault.cx.executor().advance_clock(Duration::from_secs(2));
    frames(&mut vault);
    assert_eq!(lines(&mut vault).len(), 1, "it has moved");
    vault.cx.executor().advance_clock(Duration::from_secs(2));
    frames(&mut vault);
    assert_eq!(lines(&mut vault), []);
    assert_pointed_at(&mut vault, ROWS[1]);

    let plain = middle(row(&mut vault, "Plain words."));
    point_to(&mut vault, plain);
    assert_eq!((lines(&mut vault), meant(&mut vault)), (Vec::new(), None));

    // Next to the line of a chosen row there is no other.
    click(&mut vault, ROWS[1]);
    let other = middle(row(&mut vault, "So $x"));
    point_to(&mut vault, other);
    assert_eq!(lines(&mut vault).len(), 1);
    let (text, by) = meant(&mut vault).expect("a row is chosen");
    assert!(text.contains(ROWS[1]));
    assert_eq!(by, MeantBy::Choice);
}

#[gpui::test]
async fn test_a_moving_pointer_looks_once_a_frame(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let looks = |vault: &mut Vault| {
        active(vault).read_with(vault.cx, |note, _| {
            let addon = note.addon::<LivePreviewAddon>().expect("it is a note");
            addon.reading.chosen_row.looks
        })
    };
    let rows = ROWS.map(|text| middle(row(&mut vault, text)));
    let before = looks(&mut vault);
    for step in 0..20 {
        let position = rows[step % rows.len()];
        vault
            .cx
            .simulate_mouse_move(position, None, Modifiers::none());
    }
    assert_eq!(looks(&mut vault), before, "nothing is looked for in a move");
    frame(&mut vault);
    assert_eq!(looks(&mut vault), before + 1);
    assert_pointed_at(&mut vault, ROWS[3]);
    // On the same row it is known already.
    for step in 0..5 {
        point_to(&mut vault, rows[3] + point(px(step as f32), px(0.)));
    }
    assert_eq!(looks(&mut vault), before + 1);
}

fn lines_scrolled(vault: &mut Vault) -> f64 {
    active(vault).update(vault.cx, |note, cx| {
        let row = note.scroll_position(cx).y;
        note.display_snapshot(cx).visual_y_for_row(row)
    })
}

#[gpui::test]
async fn test_the_arrows_move_only_a_chosen_row(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    for points in [false, true] {
        if points {
            let at = middle(row(&mut vault, ROWS[1]));
            point_to(&mut vault, at);
            assert_eq!(lines(&mut vault).len(), 1);
        }
        press(&mut vault, "down");
        let lines = lines_scrolled(&mut vault);
        assert!((lines - 3.).abs() < 0.05, "{lines}, pointing: {points}");
        assert_chosen(&mut vault, None);
        press(&mut vault, "up");
        assert_eq!(scrolled(&mut vault), 0.);
    }

    click(&mut vault, ROWS[1]);
    let down = [ROWS[2], ROWS[3], "So $x", "p = q", "r = s"];
    let up = [
        "p = q", "So $x", ROWS[3], ROWS[2], ROWS[1], ROWS[0], ROWS[0],
    ];
    let down = down.map(|text| ("down", text));
    for (key, text) in down.into_iter().chain(up.map(|text| ("up", text))) {
        press(&mut vault, key);
        assert_chosen(&mut vault, Some(text));
        assert_eq!(scrolled(&mut vault), 0.);
        assert_eq!(lines(&mut vault).len(), 1);
    }

    // Not while something else has the line, and it is not lost meanwhile.
    let other = hang_other(&mut vault, RowLine::Held);
    for (key, presses) in [("down", 6), ("up", 8)] {
        for _ in 0..presses {
            press(&mut vault, key);
        }
        let is_away = key == "down";
        assert_chosen(&mut vault, (!is_away).then_some(ROWS[0]));
        assert_eq!(scrolled(&mut vault) > 0., is_away);
    }
    other.line.set(RowLine::Free);
    press(&mut vault, "down");
    assert_chosen(&mut vault, Some(ROWS[1]));
}

#[gpui::test]
async fn test_the_arrows_cross_a_long_text_to_the_next_row(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, "r = s");
    for (key, from, to) in [("down", "r = s", "u = v"), ("up", "u = v", "r = s")] {
        let mut was_out_of_sight = false;
        for _ in 0..100 {
            press(&mut vault, key);
            match chosen(&mut vault) {
                Some(row) if row.contains(to) => break,
                Some(row) => assert!(row.contains(from), "{row}"),
                None => was_out_of_sight = true,
            }
        }
        assert_chosen(&mut vault, Some(to));
        assert!(was_out_of_sight);
    }

    // A row that is chosen on the way ends the way.
    vault.cx.simulate_keystrokes("down down down down down");
    let before = lines_scrolled(&mut vault);
    click(&mut vault, "r = s");
    let further = lines_scrolled(&mut vault) - before;
    assert!(further.abs() < 3., "{further} lines after the click");
    assert_chosen(&mut vault, Some("r = s"));

    // What is left behind and then passed over in another way is let go.
    for _ in 0..10 {
        press(&mut vault, "down");
    }
    assert_chosen(&mut vault, None);
    press(&mut vault, "pageup");
    press(&mut vault, "home");
    assert!(seen(&mut vault, "r = s").is_some());
    assert_chosen(&mut vault, None);
}

#[gpui::test]
async fn test_the_cut_row_at_the_foot_gives_way_to_the_pointer_and_the_choice(
    cx: &mut TestAppContext,
) {
    let formula = r"m = \frac{F}{g}";
    let note = format!(
        "{}$$\n{formula}\n$$\n\n{}",
        "A weight.\n".repeat(12),
        "Another.\n".repeat(30)
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    let whole = row(&mut vault, formula);
    let editor = active(&mut vault);
    let bottom = editor.read_with(vault.cx, |editor, _| {
        editor.last_bounds().expect("a page").bottom()
    });
    vault
        .cx
        .simulate_resize(gpui::size(px(800.), px(600.) - (bottom - whole.center().y)));
    frames(&mut vault);
    let cut = row(&mut vault, formula);
    assert!(
        cut.size.height < whole.size.height - px(3.),
        "{cut:?} of {whole:?}"
    );
    assert!(page_seen(&mut vault).bottom() <= cut.top() + px(1.));
    point_to(&mut vault, cut.center());
    assert_pointed_at(&mut vault, formula);
    assert_eq!(lines(&mut vault).len(), 1);
    assert!(page_seen(&mut vault).bottom() >= cut.bottom() - px(1.));
    point_to(&mut vault, point(px(150.), px(100.)));
    assert!(page_seen(&mut vault).bottom() <= cut.top() + px(1.));
    let start = at(&mut vault, formula);
    assert!(
        vault
            .cx
            .update(|window, cx| choose_row(&editor, start..start, window, cx))
    );
    frames(&mut vault);
    assert_chosen(&mut vault, Some(formula));
    let shown = row(&mut vault, formula);
    assert!(
        (shown.size.height - whole.size.height).abs() <= px(1.),
        "{shown:?} of {whole:?}"
    );
    assert_eq!(lines(&mut vault).len(), 1);
}

#[gpui::test]
async fn test_a_row_at_the_edge_comes_wholly_into_sight(cx: &mut TestAppContext) {
    let note = (0..24)
        .map(|index| format!("$$\na_{{{index}}} = \\frac{{b}}{{c}}\n$$\n\nplain\n\n"))
        .collect::<String>();
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    click(&mut vault, "a_{0}");
    let assert_whole = |vault: &mut Vault, index: usize| {
        let text = format!("a_{{{index}}} =");
        assert_chosen(vault, Some(&text));
        let row = row(vault, &text);
        let note = active(vault);
        let page = vault
            .cx
            .update(|_, cx| crate::page::page_in_sight(&note, cx))
            .expect("it is drawn");
        assert!(
            page.top() <= row.top() && row.bottom() <= page.bottom(),
            "{text}: {row:?} in {page:?}"
        );
        assert!(row.size.height > px(20.), "{text} is not cut: {row:?}");
    };
    let mut scrolls = 0;
    // The next formula can be out of sight still, and then the page moves first.
    let go = |vault: &mut Vault, key: &str, index: usize, scrolls: &mut usize| {
        let text = format!("a_{{{index}}} =");
        for _ in 0..3 {
            let before = scrolled(vault);
            press(vault, key);
            if !chosen(vault).is_some_and(|chosen| chosen.contains(&text)) {
                continue;
            }
            // A line more than it needs, but for the ends of the note.
            if scrolled(vault) != before && (1..23).contains(&index) {
                let note = active(vault);
                let page = vault
                    .cx
                    .update(|_, cx| crate::page::page_in_sight(&note, cx));
                let page = page.expect("it is drawn");
                let row = row(vault, &text);
                let room = (row.top() - page.top()).min(page.bottom() - row.bottom());
                assert!(room > px(18.) && room < px(32.), "{room} at {text}");
                *scrolls += 1;
            }
            break;
        }
        assert_whole(vault, index);
    };
    for index in 1..24 {
        go(&mut vault, "down", index, &mut scrolls);
    }
    for index in (0..23).rev() {
        go(&mut vault, "up", index, &mut scrolls);
    }
    assert!(scrolls > 4, "{scrolls}");
}

/// The first line under the sheet.
fn first_covered(vault: &mut Vault) -> Option<String> {
    active(vault).update(vault.cx, |note, cx| {
        let row = crate::sheet::covered_from(note, cx)?.row as usize;
        note.text(cx).lines().nth(row).map(str::to_string)
    })
}

#[track_caller]
fn assert_covered_from(vault: &mut Vault, text: &str) {
    let covered = first_covered(vault);
    assert!(
        covered.as_ref().is_some_and(|line| line.contains(text)),
        "{covered:?} instead of {text}"
    );
}

#[gpui::test]
async fn test_f7_covers_below_the_chosen_row(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, ROWS[1]);
    press(&mut vault, "f7");
    assert_covered_from(&mut vault, ROWS[2]);
    assert!(seen(&mut vault, ROWS[0]).is_some() && seen(&mut vault, ROWS[1]).is_some());
    assert_chosen(&mut vault, None);
    assert_eq!(lines(&mut vault), []);
    press(&mut vault, "down");
    assert_covered_from(&mut vault, ROWS[3]);
    // One that is chosen above the sheet stays while more is uncovered.
    click(&mut vault, ROWS[2]);
    press(&mut vault, "down");
    assert_chosen(&mut vault, Some(ROWS[2]));
    press(&mut vault, "f7");
    assert!(!has_sheet(&mut vault));
    assert_chosen(&mut vault, Some(ROWS[2]));

    // With nothing chosen it is the row under the pointer.
    press(&mut vault, "escape");
    let at = middle(row(&mut vault, ROWS[0]));
    point_to(&mut vault, at);
    press(&mut vault, "f7");
    assert_covered_from(&mut vault, ROWS[1]);
    press(&mut vault, "f7");

    // A box is covered as a whole or not at all.
    click(&mut vault, "r = s");
    press(&mut vault, "f7");
    assert_covered_from(&mut vault, "para000");
    press(&mut vault, "f7");
}

#[gpui::test]
async fn test_a_row_with_nothing_below_stays_chosen(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", "Words.\n\n$$\np = q\n$$\n")], "Note.md").await;
    switch(&mut vault);
    click(&mut vault, "p = q");
    press(&mut vault, "f7");
    assert!(!has_sheet(&mut vault));
    assert_chosen(&mut vault, Some("p = q"));
}

#[gpui::test]
async fn test_f7_without_a_row_is_as_before(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let heading = note()
        .lines()
        .position(|line| line == "Plain words.")
        .expect("in the note");
    super::reading_behaviour::put_cursor(&mut vault, heading as u32);
    let plain = middle(row(&mut vault, "Plain words."));
    for points in [false, true] {
        if points {
            point_to(&mut vault, plain);
        }
        press(&mut vault, "f7");
        assert_covered_from(&mut vault, "## Heading");
        press(&mut vault, "f7");
        assert!(!has_sheet(&mut vault));
    }

    // With the cursor off the page it is the first text in sight.
    for _ in 0..12 {
        wheel(&mut vault, -3.);
    }
    let first = super::reading_behaviour::first_visible(&mut vault);
    let next = note()
        .lines()
        .skip_while(|line| !line.starts_with(&first))
        .find(|line| !line.is_empty() && !line.starts_with(&first))
        .map(str::to_string)
        .expect("there is more");
    press(&mut vault, "f7");
    assert_covered_from(&mut vault, &next);
}

/// After a `<br>` a list item has a row of its own on the page, and is still one row to choose.
#[gpui::test]
async fn test_a_row_broken_by_br_is_chosen_whole(cx: &mut TestAppContext) {
    let note = "top\n\n- so $x = 1$ holds<br>and also here\n- next $y = 2$\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    switch(&mut vault);
    let item = row(&mut vault, "so $x");
    assert!(item.size.height > px(40.), "two rows: {item:?}");
    click_at(
        &mut vault,
        point(item.left() + px(30.), item.bottom() - px(10.)),
    );
    assert_chosen(&mut vault, Some("holds<br>and also here"));
    let lines = lines(&mut vault);
    assert_eq!(lines.len(), 1);
    assert_near(
        lines[0].0.top(),
        f32::from(item.top()),
        "the line begins with the row",
    );
    assert_near(
        lines[0].0.bottom(),
        f32::from(item.bottom()),
        "and ends with it",
    );
}

#[gpui::test]
async fn test_the_sheet_explains_itself_until_it_is_lifted(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, "So $x");
    press(&mut vault, "f7");
    assert!(has_sheet(&mut vault));
    let hint = vault
        .cx
        .debug_bounds("sheet-hint")
        .expect("the edge of the sheet");
    assert!(hint.top() >= row(&mut vault, "So $x").bottom());
    press(&mut vault, "up");
    assert!(vault.cx.debug_bounds("sheet-hint").is_some());
    assert!(has_sheet(&mut vault));
    press(&mut vault, "escape");
    assert!(!has_sheet(&mut vault));
}

#[gpui::test]
async fn test_down_uncovers_even_with_a_row_chosen(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    lay_below(&mut vault, "Plain words.");
    click(&mut vault, ROWS[0]);
    let covered = |vault: &mut Vault| {
        active(vault).update(vault.cx, |note, cx| crate::sheet::covered_from(note, cx))
    };
    let before = covered(&mut vault);
    assert!(before.is_some());
    press(&mut vault, "down");
    assert_ne!(covered(&mut vault), before);
    assert_chosen(&mut vault, Some(ROWS[0]));
}

#[gpui::test]
async fn test_tab_chooses_either_end_of_the_visible_rows(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    press(&mut vault, "tab");
    assert_chosen(&mut vault, Some(ROWS[0]));
    press(&mut vault, "down");
    assert_chosen(&mut vault, Some(ROWS[1]));
    press(&mut vault, "escape");
    press(&mut vault, "shift-tab");
    assert_chosen(&mut vault, Some("r = s"));
    press(&mut vault, "up");
    assert_chosen(&mut vault, Some("p = q"));
    press(&mut vault, "escape");
    press(&mut vault, "end");
    press(&mut vault, "tab");
    assert_chosen(&mut vault, Some("u = v"));
}

/// Rows to choose from the top of the page to its foot.
fn rows_to_the_foot() -> String {
    (0..40)
        .map(|index| format!("In line{index:03} it is $x_{{{index}}}$.\n\n"))
        .collect()
}

fn hint(vault: &mut Vault) -> Option<Bounds<Pixels>> {
    vault.cx.debug_bounds("sheet-hint")
}

fn page_seen(vault: &mut Vault) -> Bounds<Pixels> {
    let note = active(vault);
    vault
        .cx
        .read(|cx| crate::page::page_in_sight(&note, cx))
        .expect("the note is drawn")
}

#[gpui::test]
async fn test_the_words_of_the_sheet_are_in_sight_at_the_foot(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &rows_to_the_foot())], "Note.md").await;
    switch(&mut vault);
    for height in [600., 500.] {
        vault.cx.simulate_resize(gpui::size(px(800.), px(height)));
        frames(&mut vault);
        press(&mut vault, "shift-tab");
        for _ in 0..3 {
            let last = chosen(&mut vault).expect("a row at the foot");
            press(&mut vault, "f7");
            let (page, hint) = (page_seen(&mut vault), hint(&mut vault).expect("the words"));
            let row = row(&mut vault, &last);
            assert!(
                hint.top() >= row.bottom() && hint.bottom() <= page.bottom(),
                "{height}: {hint:?} below {row:?} in {page:?}"
            );
            press(&mut vault, "f7 shift-tab up");
        }
        press(&mut vault, "escape");
    }
}

#[gpui::test]
async fn test_the_words_of_the_sheet_work_in_both_views(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, "So $x");
    press(&mut vault, "f7");
    assert!(hint(&mut vault).is_some());
    vault.cx.dispatch_action(crate::reading::ToggleReadingMode);
    frames(&mut vault);
    assert!(has_sheet(&mut vault) && hint(&mut vault).is_some());
    let lift = vault.cx.debug_bounds("sheet-lift").expect("lift the sheet");
    click_at(&mut vault, lift.center());
    assert!(!has_sheet(&mut vault) && hint(&mut vault).is_none());
}

/// The sheet is there again with the note, and so is the riddle why the page ends.
#[gpui::test]
async fn test_the_words_of_the_sheet_come_back_with_the_note(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
    let mut vault = open(cx).await;
    click(&mut vault, "So $x");
    press(&mut vault, "f7 up");
    assert!(has_sheet(&mut vault) && hint(&mut vault).is_some());
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.close_active_item(&workspace::CloseActiveItem::default(), window, cx)
            })
        })
        .await
        .expect("it closes");
    let path = vault.folder.join("Note.md");
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })
        .await
        .expect("it opens");
    frames(&mut vault);
    assert!(has_sheet(&mut vault));
    let hint_there = hint(&mut vault).expect("the words");
    assert!(hint_there.bottom() <= page_seen(&mut vault).bottom());
    press(&mut vault, "up");
    assert!(hint(&mut vault).is_some());
}

/// After Esc a row can be asked about again until the page moves, or a sheet lies on it.
#[gpui::test]
async fn test_a_row_let_go_is_forgotten_when_the_page_moves(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let last = |vault: &mut Vault| {
        let note = active(vault);
        vault.cx.update(|window, cx| {
            crate::reading::row_for_study(&note, window, cx).map(|meant| meant.by)
        })
    };
    click(&mut vault, "p = q");
    press(&mut vault, "escape");
    assert!(last(&mut vault).is_some());
    wheel(&mut vault, -1.);
    assert!(
        seen(&mut vault, "p = q").is_some(),
        "it is still on the page"
    );
    assert!(last(&mut vault).is_none());

    click(&mut vault, "p = q");
    press(&mut vault, "escape");
    lay_below(&mut vault, "Plain words.");
    assert!(last(&mut vault).is_none(), "it is covered");
}

#[gpui::test]
async fn test_tab_where_there_is_little_to_choose(cx: &mut TestAppContext) {
    let plain = "Only words.\n\nAnd more of them.\n";
    let folded = "First words.\n\n> [!note]- Folded\n> Here $a = 1$ is.\n\nThen $b = 2$ is.\n";
    let files = [("Plain.md", plain), ("Folded.md", folded)];
    let mut vault = read(cx, &files, "Plain.md").await;
    switch(&mut vault);
    press(&mut vault, "tab");
    press(&mut vault, "shift-tab");
    assert_chosen(&mut vault, None);
    let text = active(&mut vault).read_with(vault.cx, |note, cx| note.text(cx));
    assert_eq!(text, plain);

    let path = vault.folder.join("Folded.md");
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })
        .await
        .expect("it opens");
    frames(&mut vault);
    press(&mut vault, "tab");
    assert_chosen(&mut vault, Some("b = 2"));
}

/// The chosen row lies above the sheet, and Down goes through a formula row by row.
#[gpui::test]
async fn test_down_goes_through_a_formula_with_a_row_chosen(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, ROWS[0]);
    press(&mut vault, "f7");
    let shown = |vault: &mut Vault| {
        active(vault).read_with(vault.cx, |note, _| {
            let sheet = note.addon::<LivePreviewAddon>()?.sheet.clone()?;
            sheet.shown_rows
        })
    };
    assert_eq!(shown(&mut vault), Some(1));
    click(&mut vault, ROWS[0]);
    for rows in 2..4 {
        press(&mut vault, "down");
        assert_eq!(shown(&mut vault), Some(rows));
        assert_chosen(&mut vault, Some(ROWS[0]));
    }
    press(&mut vault, "down");
    assert_eq!(shown(&mut vault), None);
    assert_covered_from(&mut vault, "So $x");
}

/// A Mac has a second key for it from another editor, which few would know.
#[gpui::test]
async fn test_the_words_of_the_sheet_name_the_plain_key(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    vault.cx.update(|_, cx| {
        let other = gpui::KeyBinding::new("ctrl-n", zed_actions::editor::MoveDown, Some("Editor"));
        cx.bind_keys([other]);
    });
    frames(&mut vault);
    let note = active(&mut vault);
    let words = vault.cx.update(|window, cx| {
        let down = ui::text_for_keystroke(&Default::default(), "down", cx);
        let words = crate::page_layer::sheet_words(note.read(cx), window, cx);
        (words[0].clone(), down)
    });
    assert!(
        words.0 == format!("{} or a click shows more.", words.1),
        "{words:?}"
    );
}

#[gpui::test]
async fn a_click_on_the_sheet_only_uncovers_one_piece(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, "So $x");
    press(&mut vault, "f7");
    let page = page_seen(&mut vault);
    let at = point(page.center().x, page.bottom() - px(50.));
    let shown =
        |vault: &mut Vault| active(vault).update(vault.cx, |note, cx| note.display_text(cx));
    assert!(!shown(&mut vault).contains("Plain words."));
    click(&mut vault, ROWS[1]);
    assert_chosen(&mut vault, Some(ROWS[1]));
    assert!(!shown(&mut vault).contains("Plain words."));
    click_at(&mut vault, at);
    assert!(shown(&mut vault).contains("Plain words.") && !shown(&mut vault).contains("Heading"));
    assert!(hint(&mut vault).is_some());
    click_at(&mut vault, at);
    assert!(shown(&mut vault).contains("Heading") && !shown(&mut vault).contains("p = q"));
    assert_eq!(
        active(&mut vault).read_with(vault.cx, |note, cx| note.text(cx)),
        note()
    );
}

/// The line uses cover_below for the chosen place, which need not be the cursor.
#[gpui::test]
async fn the_sheet_from_the_line_can_be_clicked_for_one_more_row(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    let below = at(&mut vault, ROWS[1]);
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        crate::sheet::cover_below(note, below, window, cx);
    });
    frames(&mut vault);
    assert_covered_from(&mut vault, ROWS[2]);
    let next = vault.cx.debug_bounds("sheet-next").expect("one more row");
    assert!(next.top() >= row(&mut vault, ROWS[1]).bottom() - px(1.));
    click_at(&mut vault, next.center());
    assert_covered_from(&mut vault, ROWS[3]);
}

/// Not at the left of the page, half of it away.
#[gpui::test]
async fn test_the_line_is_beside_the_reason_that_is_clicked(cx: &mut TestAppContext) {
    let note = "# A shelf\n\n**Step 1.** Take the moment $M$ about the wall.\n\n$$\nM = F L\n$$\n\n\
        **Step 2.** The outer fibre $c$ is half the height away:\n\n$$\nc = \\frac{h}{2}\n$$\n";
    let mut vault = read(cx, &[("Note.md", note)], "Note.md").await;
    vault.cx.simulate_resize(size(px(1200.), px(900.)));
    switch(&mut vault);
    super::book::set(&mut vault, true);
    let reason = row(&mut vault, "Step 2");
    let formula = row(&mut vault, "c = ");
    assert!(
        formula.right() < reason.left() && formula.top() < reason.bottom(),
        "{formula:?} is beside {reason:?}"
    );
    click_at(&mut vault, reason.center());
    assert_chosen(&mut vault, Some("Step 2"));
    let lines = lines(&mut vault);
    let [(line, _)] = lines.as_slice() else {
        panic!("one line: {lines:?}");
    };
    assert!(
        line.right() < reason.left() && reason.left() - line.right() < px(20.),
        "{line:?} beside {reason:?}"
    );
    assert!(line.left() > formula.right(), "{line:?} on {formula:?}");
    assert_eq!((line.top(), line.bottom()), (reason.top(), reason.bottom()));
}

#[gpui::test]
async fn the_menu_of_the_sheet_does_not_copy_the_covered_formula(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, ROWS[1]);
    press(&mut vault, "f7");
    assert_covered_from(&mut vault, ROWS[2]);
    let page = page_seen(&mut vault);
    for on_formula in [false, true] {
        if on_formula {
            click(&mut vault, ROWS[1]);
            press(&mut vault, "f7");
        }
        let at = if on_formula {
            middle(row(&mut vault, ROWS[1]))
        } else {
            point(page.center().x, page.bottom() - px(100.))
        };
        vault
            .cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        vault
            .cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        frames(&mut vault);
        for line in [
            "MENU_ITEM-Copy LaTeX",
            "MENU_ITEM-Copy",
            "MENU_ITEM-Cut",
            "MENU_ITEM-Paste",
            "MENU_ITEM-Ask Me About This Line…",
        ] {
            assert!(vault.cx.debug_bounds(line).is_none(), "{line}");
        }
        let lift = vault
            .cx
            .debug_bounds("MENU_ITEM-Uncover the Page")
            .expect("uncover here too");
        click_at(&mut vault, lift.center());
        assert!(!has_sheet(&mut vault));
    }
}

#[gpui::test]
async fn the_sheet_keeps_its_hint_after_a_click_and_a_key(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, ROWS[0]);
    press(&mut vault, "f7");
    let next = vault.cx.debug_bounds("sheet-next").expect("show more");
    click_at(&mut vault, next.center());
    assert_covered_from(&mut vault, ROWS[2]);
    assert!(hint(&mut vault).is_some());
    press(&mut vault, "down");
    assert_covered_from(&mut vault, ROWS[3]);
    let lift = vault.cx.debug_bounds("sheet-lift").expect("still there");
    assert!(lift.top() >= row(&mut vault, ROWS[2]).bottom() - px(1.));
    click_at(&mut vault, lift.center());
    assert!(!has_sheet(&mut vault) && hint(&mut vault).is_none());
}

#[gpui::test]
async fn the_sheet_has_its_edge_before_the_first_letter(cx: &mut TestAppContext) {
    let mut vault = open(cx).await;
    click(&mut vault, ROWS[0]);
    press(&mut vault, "f7");
    for next in [ROWS[2], ROWS[3]] {
        let page = page_seen(&mut vault);
        let hint = hint(&mut vault).expect("words on the sheet");
        let paper = vault
            .cx
            .update(|window, cx| {
                let colors = cx.theme().colors();
                let tone = colors
                    .editor_background
                    .blend(colors.editor_foreground.opacity(0.035));
                let edge = colors
                    .editor_background
                    .blend(colors.editor_foreground.opacity(0.14));
                // GPUI paints a solid border and the paper in separate rectangles.
                let quads = window.painted_quads();
                let paper = quads.iter().find(|q| {
                    q.background == gpui::Background::from(tone)
                        && q.bounds.size.width.0 > 100.
                        && q.bounds.size.height.0 > 50.
                })?;
                let has_edge = quads.iter().any(|q| {
                    q.background == gpui::Background::from(edge)
                        && q.bounds.left() == paper.bounds.left()
                        && (q.bounds.top().0 - paper.bounds.top().0).abs()
                            <= window.scale_factor() + 1.
                        && q.bounds.size.width == paper.bounds.size.width
                });
                has_edge.then(|| paper.bounds.map(|v| px(v.0 / window.scale_factor())))
            })
            .expect("paper with a top edge");
        assert!(
            paper.top() <= hint.top() && paper.bottom() >= page.bottom() - px(1.),
            "{paper:?} {hint:?}"
        );
        let x = if next == ROWS[2] {
            paper.left() + px(2.)
        } else {
            paper.right() - px(2.)
        };
        click_at(&mut vault, point(x, paper.bottom() - px(4.)));
        assert_covered_from(&mut vault, next);
    }
}
