//! How high a note is before it is drawn.

use super::note_files::Vault;
use super::reading_behaviour::{active, frames, read, switch};
use super::*;

/// A course with ten formulas in each chapter, of one to six rows, and formulas in its sentences.
/// With `boxes`, each chapter has a callout with a formula in it and a table as well.
pub(super) fn course(chapters: usize, boxes: bool) -> String {
    let mut note = String::from("# Bending of beams\n\nAn invented course.\n\n");
    for chapter in 0..chapters {
        note += &format!(
            "## Chapter {chapter}\n\nThe beam of this chapter has the length $L_{{{chapter}}}$.\n\n"
        );
        for step in 0..10 {
            note += &format!(
                "##### Step {step}\n\nThe moment $M_{{{chapter}{step}}}$ follows from the load on the \
                 part of the beam to the left of the cut, which is in balance on its own, and from \
                 $\\frac{{q L^2}}{{8}}$ where the beam is held.\n\n$$\n\\begin{{aligned}}\n"
            );
            let rows = (chapter + step) % 6 + 1;
            for row in 0..rows {
                let left = if row == 0 { "M" } else { "" };
                let right = match row % 3 {
                    0 => format!("\\frac{{q_{{{chapter}{step}}} L^2}}{{8}}"),
                    1 => format!("q_{{{chapter}{step}}} \\int_0^L x \\, dx"),
                    _ => format!("F_{{{chapter}{step}}} - {row} a"),
                };
                let end = if row + 1 < rows { " \\\\" } else { "" };
                note += &format!("{left} &= {right} && \\text{{by balance}}{end}\n");
            }
            note += "\\end{aligned}\n$$\n\n";
            if boxes && step == 3 {
                note += &format!(
                    "> [!note] Remember {chapter}\n> The cut may be laid anywhere, and the part to the \
                     left of it is in balance on its own whatever stands to the right of it.\n>\n> $$\n\
                     > V_{{{chapter}}} = \\frac{{dM}}{{dx}}\n> $$\n>\n> So the moment is greatest where the \
                     shear is zero.\n\n"
                );
            }
            if boxes && step == 6 {
                note += "| Beam | Moment |\n| --- | --- |\n| held at one end | $\\frac{q L^2}{2}$ |\n\
                         | held at both ends | $\\frac{q L^2}{12}$ |\n\n";
            }
        }
    }
    note
}

/// The headings and the end of the note, in lines from its top.
pub(super) fn places(vault: &mut Vault) -> Vec<f64> {
    active(vault).update(vault.cx, |editor, cx| {
        let map = editor.display_snapshot(cx);
        let text = map.buffer_snapshot().text();
        let mut rows = text
            .split('\n')
            .enumerate()
            .filter(|(_, line)| line.starts_with('#'))
            .map(|(row, _)| row as u32)
            .collect::<Vec<_>>();
        rows.push(map.buffer_snapshot().max_point().row);
        rows.into_iter()
            .map(|row| {
                let row = Point::new(row, 0).to_display_point(&map).row();
                map.visual_y_for_row(f64::from(row.0))
            })
            .collect()
    })
}

/// Draws the whole note once, from its top to its end.
pub(super) fn walk(vault: &mut Vault) {
    let mut from = 0.;
    loop {
        let (visible, length) = active(vault).update_in(vault.cx, |editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let row = map.row_for_visual_y(from);
            editor.set_scroll_position(gpui::point(0., row), window, cx);
            let end = f64::from(map.max_point().row().0) + 1.;
            let visible = editor.visible_line_count().expect("the note is drawn");
            (visible, map.visual_y_for_row(end))
        });
        for _ in 0..3 {
            vault.cx.update(|window, cx| window.simulate_next_frame(cx));
            vault.cx.run_until_parked();
        }
        from += visible - 2.;
        if from > length {
            break;
        }
    }
}

/// The furthest any of the places is off, in lines.
pub(super) fn furthest(left: &[f64], right: &[f64]) -> f64 {
    assert_eq!(left.len(), right.len());
    left.iter()
        .zip(right)
        .map(|(left, right)| (left - right).abs())
        .fold(0., f64::max)
}

/// How far the headings and the end of the note move when all of it is drawn, in lines.
fn moved_by_drawing(vault: &mut Vault) -> f64 {
    let before = places(vault);
    walk(vault);
    furthest(&before, &places(vault))
}

fn is_quiet(vault: &mut Vault) -> bool {
    vault
        .cx
        .update(|window, cx| window.simulate_next_frame(cx) == 0)
}

#[gpui::test]
async fn test_formulas_count_with_their_height_before_they_are_drawn(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Course.md", &course(8, false))], "Course.md").await;
    let writing = moved_by_drawing(&mut vault);
    assert!(writing < 0.01, "{writing} lines while writing");

    switch(&mut vault);
    let reading = moved_by_drawing(&mut vault);
    assert!(reading < 0.01, "{reading} lines on a page");
    assert!(is_quiet(&mut vault));

    // In a narrower window lines are wrapped elsewhere, and wide formulas are drawn smaller.
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(300.), gpui::px(600.)));
    frames(&mut vault);
    let narrow = moved_by_drawing(&mut vault);
    assert!(narrow < 0.01, "{narrow} lines in a narrow window");
    assert!(is_quiet(&mut vault));

    // A formula gets another row.
    active(&mut vault).update(vault.cx, |editor, cx| {
        let end = editor
            .text(cx)
            .rfind("\n\\end{aligned}")
            .expect("a formula");
        let row = " \\\\\n&= \\frac{\\frac{a}{b}}{\\frac{c}{d}}";
        let end = MultiBufferOffset(end);
        editor.edit([(end..end, row)], cx);
    });
    active(&mut vault).update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 0.), window, cx);
    });
    frames(&mut vault);
    let edited = moved_by_drawing(&mut vault);
    assert!(edited < 0.01, "{edited} lines after an edit");
}

#[gpui::test]
async fn test_callouts_and_tables_are_measured_before_they_are_drawn(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Course.md", &course(6, true))], "Course.md").await;
    switch(&mut vault);
    let moved = moved_by_drawing(&mut vault);
    assert!(moved < 0.01, "{moved} lines");
    assert!(is_quiet(&mut vault), "it ends when all is measured");
}

/// The reader goes to the middle of a note whose formulas are not typeset yet.
#[gpui::test]
async fn test_the_screen_stays_when_heights_above_become_known(cx: &mut TestAppContext) {
    let files = [("Other.md", "Words.\n"), ("Course.md", &course(20, false))];
    let mut vault = read(cx, &files, "Other.md").await;
    switch(&mut vault);
    let path = vault.folder.join("Course.md");
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })
        .detach();
    let executor = vault.cx.executor();
    let pending = |vault: &mut Vault| {
        vault.cx.update(|_, cx| {
            cx.try_global::<MathCache>().map_or(0, |cache| {
                let entries = cache.entries.values();
                entries
                    .filter(|entry| matches!(entry, MathEntry::Pending))
                    .count()
            })
        })
    };
    while pending(&mut vault) < 200 && executor.tick() {}
    assert!(pending(&mut vault) >= 200, "the formulas wait");
    let note = active(&mut vault);
    let chapter = note.update_in(vault.cx, |editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let offset = editor.text(cx).find("## Chapter 10").expect("a chapter");
        let snapshot = map.buffer_snapshot();
        let chapter = snapshot.anchor_after(MultiBufferOffset(offset));
        let row = chapter.to_display_point(&map).row();
        editor.set_scroll_position(gpui::point(0., f64::from(row.0) - 1.), window, cx);
        chapter
    });
    let mut seen: Option<gpui::Pixels> = None;
    let mut heights_known = 0;
    while executor.tick() {
        let (y, is_typeset) = note.update_in(vault.cx, |editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let y = editor.window_y_of_text(chapter, &map, window, cx);
            let snapshot = map.buffer_snapshot().clone();
            let cache = cx.global::<MathCache>();
            let mut near = crate::heights::distances(editor, &snapshot, cx)
                .filter(|(_, distance)| *distance < 30);
            let is_typeset = near
                .all(|(key, _)| matches!(cache.entries.get(key), Some(MathEntry::Ready { .. })));
            (y.map(|y| y.start), is_typeset)
        });
        if !is_typeset {
            continue;
        }
        if seen.is_none() {
            vault.cx.update(|window, cx| window.simulate_next_frame(cx));
        }
        let y = y.expect("the chapter is on the screen");
        let first = *seen.get_or_insert(y);
        assert!((y - first).abs() < gpui::px(1.), "{first} became {y}");
        heights_known = heights_known.max(pending(&mut vault));
    }
    assert!(
        heights_known > 100,
        "only {heights_known} formulas came after"
    );
    assert!(moved_by_drawing(&mut vault) < 0.01);
}

#[gpui::test]
async fn test_a_note_of_plain_text_has_no_heights_to_know(cx: &mut TestAppContext) {
    let note = super::reading_behaviour::long_note();
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    let is_untouched = active(&mut vault).read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("a note");
        addon.heights.is_untouched()
    });
    assert!(is_untouched);
    assert!(is_quiet(&mut vault));
}

/// A formula that has no room beside its number is drawn smaller, and counts so before.
#[gpui::test]
async fn test_a_numbered_formula_counts_with_the_room_of_its_number(cx: &mut TestAppContext) {
    let mut note = String::from("# Loads\n\n");
    for step in 0..40 {
        note += &format!(
            "## Step {step}\n\nWords.\n\n$$\n\\sigma_{{{step}}} = \\frac{{F_1 + F_2 + F_3}}{{A}} \
             + q_1 + q_2 \\tag{{{step}}}\n$$\n\n"
        );
    }
    let mut vault = read(cx, &[("Loads.md", &note)], "Loads.md").await;
    switch(&mut vault);
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(300.), gpui::px(600.)));
    frames(&mut vault);
    let moved = moved_by_drawing(&mut vault);
    assert!(moved < 0.01, "{moved} lines");
}
