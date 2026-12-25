//! One row of a page can be chosen, and a thin line at its left shows which.

use std::{cell::Cell, time::Duration};

use super::note_files::Vault;
use super::reading_behaviour::{active, frame, frames, press, read, switch};
use super::*;
use crate::{
    LayerElements, LayerOwner, MeantBy, PageLayer, RowLine, bounds_of, choose_row, chosen_row,
    row_meant, set_page_layer, thing_containing, was_pressed_when_chosen,
};
use editor::TextOverlayContext;
use gpui::{
    Bounds, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ScrollDelta, ScrollEvent, point,
    px,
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

fn thing(vault: &mut Vault, text: &str) -> crate::Thing {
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
        assert!(!crate::has_page_layer(note, LayerOwner::Row));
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

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        self.is_open.take()
    }
}

fn hang_other(vault: &mut Vault, line: RowLine) -> Rc<Other> {
    let layer = Rc::new(Other {
        is_open: Cell::new(true),
        line: Cell::new(line),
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
        crate::lay_sheet(note, below, window, cx);
    });
    frames(vault);
}

fn has_sheet(vault: &mut Vault) -> bool {
    active(vault).read_with(vault.cx, |note, _| crate::sheet_is_laid(note))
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
        let is_cut =
            seen(&mut vault, "So $x").is_none_or(|row| row.size.height < whole.size.height);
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

#[gpui::test]
async fn test_nothing_is_chosen_in_writing_view(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &note())], "Note.md").await;
    let source = |vault: &mut Vault| {
        active(vault).update(vault.cx, |note, cx| {
            note.display_text(cx).contains("\\begin{aligned}")
        })
    };
    assert!(!source(&mut vault));
    let range = thing(&mut vault, ROWS[1]).range;
    click(&mut vault, ROWS[1]);
    assert!(source(&mut vault), "a click opens the source");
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
        // With nothing chosen it would lift the sheet.
        if is_shown {
            press(&mut vault, "escape");
        }
        assert_eq!(choose(&mut vault, index), is_shown);
        assert_eq!(chosen(&mut vault).is_some(), is_shown, "row {index}");
        if is_shown {
            press(&mut vault, "escape");
        }
        assert!(has_sheet(&mut vault));
    }
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        crate::lift_sheet(note, window, cx);
    });
    frames(&mut vault);

    click(&mut vault, ROWS[1]);
    let from = at(&mut vault, "Plain words.");
    let to = at(&mut vault, "p = q");
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        crate::hide_on_page(note, vec![from..to], window, cx);
        assert!(chosen_row(note).is_none(), "at once");
    });
    frames(&mut vault);
    assert_eq!(lines(&mut vault), []);
    click(&mut vault, ROWS[1]);
    assert_chosen(&mut vault, None);
    assert!(!choose(&mut vault, 1));
    active(&mut vault).update_in(vault.cx, |note, window, cx| {
        crate::hide_on_page(note, Vec::new(), window, cx);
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
            .update(|_, cx| crate::page_in_sight(&note, cx))
            .expect("it is drawn");
        assert!(page.top() <= row.top() && row.bottom() <= page.bottom());
        assert_eq!(lines(&mut vault).len(), 1);
        // What asks for what the reader is at gets it.
        let attention = vault
            .cx
            .update(|_, cx| crate::thing_of_attention(&note, cx));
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
