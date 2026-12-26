//! A table that cannot fit on the page even with its cells wrapped.
use super::column::{bounds, draw, open, toggle_reading};
use super::note_files::Vault;
use super::*;
use gpui::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point, px, size};

const NOTE: &str = "Observations\n\n\
| Northbound | Southbound | Westbound | Eastbound | Clockwise | Anticlockwise |\n\
| --- | --- | --- | --- | --- | --- |\n\
| one | two | three | four | five | six |\n\nEnd\n";

fn narrow(vault: &mut Vault) {
    vault.cx.simulate_resize(size(px(460.), px(900.)));
    draw(vault);
}

fn unchanged(vault: &mut Vault, note: &str) {
    let text = vault
        .editor
        .read_with(vault.cx, |editor, cx| editor.text(cx));
    assert_eq!(text, note);
    assert_eq!(
        std::fs::read_to_string(vault.folder.join("Note.md")).expect("file"),
        note
    );
}

fn scroll(vault: &mut Vault, delta: ScrollDelta, shift: bool) {
    let at = bounds(vault, "mdlp-table-scroll").center();
    let modifiers = Modifiers {
        shift,
        ..Modifiers::none()
    };
    vault.cx.simulate_mouse_move(at, None, modifiers);
    vault.cx.simulate_event(ScrollEvent {
        position: at,
        delta,
        modifiers,
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    draw(vault);
}

#[gpui::test]
async fn shift_wheel_reaches_the_last_cell_and_a_click_copies_its_text(cx: &mut TestAppContext) {
    let mut vault = super::reading_behaviour::read(cx, &[("Note.md", NOTE)], "Note.md").await;
    super::column::show_gutter(&mut vault, false);
    narrow(&mut vault);
    let copy = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    for reading in [true, false] {
        toggle_reading(&mut vault);
        let view = bounds(&mut vault, "mdlp-table-scroll");
        assert!(bounds(&mut vault, "mdlp-cell-0-5").right() > view.right());
        scroll(&mut vault, ScrollDelta::Lines(point(0., -100.)), true);
        let last = bounds(&mut vault, "mdlp-cell-0-5");
        assert!(
            (last.right() - view.right()).abs() <= px(1.),
            "{reading} {last:?} {view:?}"
        );
        if reading {
            let padding = vault.cx.update(|_, cx| Measures::new(cx).cell_padding().0);
            let from = point(last.left() + padding + px(1.), last.center().y);
            vault.cx.simulate_mouse_move(from, None, Modifiers::none());
            let to = point(last.right() - px(2.), last.center().y);
            vault
                .cx
                .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            vault
                .cx
                .simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
            vault
                .cx
                .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            draw(&mut vault);
            super::reading_behaviour::press(&mut vault, copy);
            let text = vault.cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(text.as_deref(), Some("six"));
            vault
                .cx
                .write_to_clipboard(ClipboardItem::new_string("cleared".into()));
            scroll(
                &mut vault,
                ScrollDelta::Pixels(point(px(3000.), px(0.))),
                false,
            );
            assert!((bounds(&mut vault, "mdlp-cell-0-0").left() - view.left()).abs() <= px(1.));
        } else {
            vault.cx.simulate_click(last.center(), Modifiers::none());
            draw(&mut vault);
            vault.cx.dispatch_action(editor::actions::SelectAll);
            super::reading_behaviour::press(&mut vault, copy);
            let text = vault.cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(text.as_deref(), Some("six"));
        }
        unchanged(&mut vault, NOTE);
    }
}

#[gpui::test]
async fn tab_brings_the_cell_being_written_into_sight(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    narrow(&mut vault);
    let view = bounds(&mut vault, "mdlp-table-scroll");
    let start = bounds(&mut vault, "mdlp-cell-h-0").center();
    vault.cx.simulate_click(start, Modifiers::none());
    draw(&mut vault);
    for next in ["h-1", "h-2", "h-3", "h-4", "h-5", "0-0"] {
        vault.cx.dispatch_action(editor::actions::Tab);
        draw(&mut vault);
        let cell = bounds(&mut vault, format!("mdlp-cell-{next}").leak());
        assert!(
            cell.left() >= view.left() - px(1.) && cell.right() <= view.right() + px(1.),
            "{next}: {cell:?} in {view:?}"
        );
    }
    unchanged(&mut vault, NOTE);
}

#[gpui::test]
async fn only_the_edge_with_more_columns_fades(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    narrow(&mut vault);
    let edges = |vault: &mut Vault| {
        ["mdlp-more-left", "mdlp-more-right"].map(|edge| vault.cx.debug_bounds(edge).is_some())
    };
    for _ in 0..2 {
        assert_eq!(edges(&mut vault), [false, true]);
        scroll(
            &mut vault,
            ScrollDelta::Pixels(point(px(-40.), px(1.))),
            false,
        );
        assert_eq!(edges(&mut vault), [true, true]);
        scroll(&mut vault, ScrollDelta::Lines(point(-100., 0.)), false);
        assert_eq!(edges(&mut vault), [true, false]);
        vault.cx.simulate_resize(size(px(1300.), px(900.)));
        draw(&mut vault);
        scroll(&mut vault, ScrollDelta::Lines(point(100., 0.)), false);
        toggle_reading(&mut vault);
        narrow(&mut vault);
    }
    unchanged(&mut vault, NOTE);
}

#[gpui::test]
async fn the_source_of_a_short_formula_does_not_push_other_columns_off_the_page(
    cx: &mut TestAppContext,
) {
    let term = r"$\frac{\mathrm{a}}{\mathrm{b}}$";
    let note = format!(
        "Ratios\n\n| A | B | C | D |\n| --- | --- | --- | --- |\n| {term} | {term} | {term} | {term} |\n"
    );
    let mut vault = open(cx, &note).await;
    narrow(&mut vault);
    for _ in 0..2 {
        let view = bounds(&mut vault, "mdlp-table-scroll");
        let last = bounds(&mut vault, "mdlp-cell-0-3");
        assert!(last.right() <= view.right() + px(1.), "{last:?} {view:?}");
        toggle_reading(&mut vault);
    }
    // Only the cell being written shows its source. Give that cell room
    // for the backslashes and braces, then shrink it again on Tab.
    vault.cx.simulate_resize(size(px(900.), px(900.)));
    draw(&mut vault);
    let first = bounds(&mut vault, "mdlp-cell-0-0");
    vault.cx.simulate_click(first.center(), Modifiers::none());
    draw(&mut vault);
    let editing = bounds(&mut vault, "mdlp-cell-0-0");
    assert!(
        editing.size.width > first.size.width,
        "{editing:?} vs {first:?}"
    );
    assert!(
        editing.size.height <= first.size.height + px(1.),
        "{editing:?} vs {first:?}"
    );
    vault.cx.dispatch_action(editor::actions::Tab);
    draw(&mut vault);
    assert_eq!(
        bounds(&mut vault, "mdlp-cell-0-0").size.width,
        first.size.width
    );
    unchanged(&mut vault, &note);
}

#[gpui::test]
async fn even_a_formula_wider_than_the_page_stays_inside_its_column(cx: &mut TestAppContext) {
    let term = "p+".repeat(45) + "q";
    let note = format!("Sum\n\n| Total | Unit |\n| --- | --- |\n| ${term}$ | kg |\n");
    let mut vault = open(cx, &note).await;
    narrow(&mut vault);
    for _ in 0..2 {
        let cell = bounds(&mut vault, "mdlp-cell-0-0");
        let ink = bounds(&mut vault, "mdlp-cell-0-0-piece-0");
        assert!(
            ink.left() >= cell.left() && ink.right() <= cell.right(),
            "{ink:?} in {cell:?}"
        );
        scroll(
            &mut vault,
            ScrollDelta::Pixels(point(px(-5000.), px(0.))),
            false,
        );
        let last = bounds(&mut vault, "mdlp-cell-0-1");
        let view = bounds(&mut vault, "mdlp-table-scroll");
        assert!(
            (last.right() - view.right()).abs() <= px(1.),
            "{last:?} {view:?}"
        );
        toggle_reading(&mut vault);
    }
    unchanged(&mut vault, &note);
}

#[gpui::test]
async fn the_last_cells_padding_does_not_suggest_another_column(cx: &mut TestAppContext) {
    let note = "Weather\n\n| Northeast | Northwest | Southeast | Southwest |\n| --- | --- | --- | --- |\n| 1 | 2 | 3 | 4 |\n";
    let mut vault = open(cx, note).await;
    for _ in 0..2 {
        let first = bounds(&mut vault, "mdlp-cell-h-0");
        let last = bounds(&mut vault, "mdlp-cell-h-3");
        let width = f32::from(last.right() - first.left());
        // The text takes 84% of the window at this width.
        super::column::resize(&mut vault, (width - 4.) / 0.84);
        let frame = bounds(&mut vault, "mdlp-cell-h-3").right();
        let edge = bounds(&mut vault, "mdlp-table-scroll").right();
        assert!(
            frame <= edge && vault.cx.debug_bounds("mdlp-more-right").is_none(),
            "frame {frame:?}, visible to {edge:?}"
        );
        super::column::resize(&mut vault, 900.);
        toggle_reading(&mut vault);
    }
}

#[gpui::test]
async fn short_signs_and_units_stay_together_beside_a_wrapping_paragraph(cx: &mut TestAppContext) {
    let words = "until the gauge is steady ".repeat(5);
    let note = format!(
        "Flow\n\n| $v$ (m/s) | $D$ (10$^3$ mm) | Readings | Procedure |\n| ---: | ---: | --- | --- |\n| 8 | 6 | $p$, $q$, $r$, $s_0$ | {words} |\n"
    );
    let mut vault = open(cx, &note).await;
    for (first, last) in [
        ("mdlp-cell-h-0-piece-0", "mdlp-cell-h-0-piece-1"),
        ("mdlp-cell-h-1-piece-0", "mdlp-cell-h-1-piece-3"),
        ("mdlp-cell-0-2-piece-0", "mdlp-cell-0-2-piece-6"),
    ] {
        let start = bounds(&mut vault, first);
        let end = bounds(&mut vault, last);
        assert!(
            start.bottom() > end.top() && start.top() < end.bottom(),
            "{first} {start:?}, {last} {end:?}"
        );
    }
    assert!(vault.cx.debug_bounds("mdlp-more-right").is_none());
}
