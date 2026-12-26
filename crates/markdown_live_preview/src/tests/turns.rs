//! Check the part of the window left after both page edges and the strip have been drawn.
use super::reading_behaviour::{active, frames, line_of, press, read, switch};
use super::writing_pages::{drawing, items, pin_question, scrolled};
use super::*;
use gpui::{px, size};

fn workbook() -> String {
    let mut note = String::from(
        "# Exercise 1\n\nFind the mean load and the length of the spring at the end of each run.\n\n## Work\n\n",
    );
    for i in 0..4 {
        note += &format!(
            "## Trial {i}\n\n{}\n\n",
            "There is a light weight on the spring. ".repeat(6 + i * 3)
        );
        note += &drawing([258, 466, 900, 295][i]);
        note += &format!(
            "*Plot {i}. {}*\n\n### Step {i}\n\nRead the load here.\n\n$$\nF = k x\n$$\n\n",
            "Look for the crossing on the right. ".repeat(4)
        );
    }
    note += "| Run | Load |\n|---|---|\n";
    for i in 0..31 {
        note += &format!("| {i} | A measurement taken after the load was changed. |\n");
    }
    note += "\nHere is the last reading.\n\n> [!note] Log\n";
    for i in 0..34 {
        note += &format!("> Record {i} of the log.\n>\n");
    }
    note += &format!(
        "\n{}\n\nEnd of the log.\n",
        "Still more data to read. ".repeat(90)
    );
    note
}

async fn walk(cx: &mut TestAppContext, height: f32, pin: bool) {
    let note = workbook();
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    if pin {
        pin_question(&mut vault);
    }
    vault.cx.simulate_resize(size(px(810.), px(height)));
    frames(&mut vault);
    switch(&mut vault);
    let editor = active(&mut vault);
    for key in ["pagedown", "pageup"] {
        let mut pages = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut tables = [false; 32];
        let mut plots = std::collections::HashMap::new();
        let mut records = [false; 34];
        loop {
            let page = vault
                .cx
                .read(|cx| crate::page::page_in_sight(&editor, cx))
                .expect("a page");
            let (top, foot) = (f32::from(page.top()), f32::from(page.bottom()));
            let y = scrolled(&mut vault);
            let all = items(&mut vault);
            let id = editor.entity_id();
            editor.read_with(vault.cx, |editor, _| {
                let addon = editor.addon::<LivePreviewAddon>().expect("a note");
                for block in &addon.applied_blocks {
                    if matches!(block.kind, BlockRenderKind::Svg)
                        && let Some(bounds) = crate::page::drawn_ink(id, addon, block.block_id)
                    {
                        let height = f32::from(bounds.size.height);
                        let start = (top - f32::from(bounds.top())).max(0.);
                        let end = (foot - f32::from(bounds.top())).min(height);
                        if end > start {
                            let part = if key == "pagedown" {
                                start..end
                            } else {
                                height - end..height - start
                            };
                            let plot = plots.entry(block.block_id).or_insert((0_f32, height));
                            assert!(
                                part.start <= plot.0 + 1.5,
                                "gap in plot on {key} {pin}: {plot:?} to {part:?}"
                            );
                            plot.0 = plot.0.max(part.end);
                        }
                    }
                    if matches!(block.kind, BlockRenderKind::Table(_)) {
                        for (i, whole) in tables.iter_mut().enumerate() {
                            if let Some(line) =
                                crate::page::drawn_table_row(id, addon, block.block_id, i)
                            {
                                *whole |= f32::from(line.start) >= top - 1.5
                                    && f32::from(line.end) <= foot + 1.5;
                            }
                        }
                    }
                }
            });
            let mut here = Vec::new();
            for item in all
                .iter()
                .filter(|item| item.top >= top - 1.5 && item.bottom <= foot + 1.5)
            {
                here.push(item.place);
                seen.insert(item.place);
            }
            for (i, record) in records.iter_mut().enumerate() {
                let line = line_of(&mut vault, &format!("Record {i} of"));
                *record |= line.start >= top - 1.5 && line.end <= foot + 1.5;
            }
            pages.push((y, top, foot, here.first().copied(), here.last().copied()));
            assert!(pages.len() < 60, "{pages:?}");
            press(&mut vault, key);
            let next = scrolled(&mut vault);
            if (next - y).abs() < 0.05 {
                break;
            }
        }
        assert!(
            plots.len() == 4 && plots.values().all(|(end, height)| *end >= height - 1.5),
            "{key} {plots:?}"
        );
        let missed = items(&mut vault)
            .into_iter()
            .filter(|item| {
                (!item.is_widget || item.bottom - item.top < height - 100.)
                    && !seen.contains(&item.place)
            })
            .collect::<Vec<_>>();
        assert!(
            missed.is_empty(),
            "{height} {pin} {key} {missed:?} {pages:?}"
        );
        assert!(
            tables.iter().all(|seen| *seen),
            "{key} {tables:?} {pages:?}"
        );
        assert!(
            records.iter().all(|seen| *seen),
            "{key} {records:?} {pages:?}"
        );
        for pair in pages.windows(2) {
            assert!((pair[1].0 - pair[0].0).abs() > 3., "barely moved {pair:?}");
        }
    }
}

#[gpui::test]
async fn the_pages_without_a_strip(cx: &mut TestAppContext) {
    for h in [610., 450., 860.] {
        walk(&mut cx.clone(), h, false).await;
    }
}

#[gpui::test]
async fn the_pages_with_a_strip(cx: &mut TestAppContext) {
    for h in [610., 450., 860.] {
        walk(&mut cx.clone(), h, true).await;
    }
}

#[gpui::test]
async fn a_box_fills_the_foot_of_the_page(cx: &mut TestAppContext) {
    let note = format!(
        "{}\n> [!note] Run\n{}\n{}",
        "One more line.\n".repeat(12),
        "> A second line.\n".repeat(53),
        "Next.\n".repeat(10)
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    let note = active(&mut vault);
    for _ in 0..5 {
        let y = scrolled(&mut vault);
        let page = vault
            .cx
            .read(|cx| crate::page::page_in_sight(&note, cx))
            .expect("a page");
        press(&mut vault, "pagedown");
        let advance = scrolled(&mut vault) - y;
        if advance.abs() < 0.05 {
            break;
        }
        assert!(advance > 14., "only {advance} rows at {y} in {page:?}");
        assert!(f32::from(page.bottom()) > 433., "{page:?}");
    }
}

#[gpui::test]
async fn the_foot_ends_between_lines_of_a_box(cx: &mut TestAppContext) {
    let note = format!(
        "Before.\n\n> [!note] Log\n{}\nEnd.",
        " > A reading of the spring.\n>\n".repeat(50)
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    let note = active(&mut vault);
    for _ in 0..5 {
        let y = scrolled(&mut vault);
        vault.cx.read(|cx| {
            let page = crate::page::page_in_sight(&note, cx).expect("a page");
            let cut = crate::page::line_cut_at(&note, page.bottom(), cx);
            assert!(
                cut.is_none(),
                "at {y} the last {cut:?} of the page cut a line"
            );
        });
        press(&mut vault, "pagedown");
        if (scrolled(&mut vault) - y).abs() < 0.05 {
            break;
        }
    }
}

#[gpui::test]
async fn one_line_away_is_still_the_same_page(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", &"A new line.\n".repeat(110))], "Note.md").await;
    switch(&mut vault);
    let note = active(&mut vault);
    press(&mut vault, "pagedown");
    let y = scrolled(&mut vault);
    for (key, shift) in [("pagedown", -1.2), ("pageup", 1.2)] {
        note.update_in(vault.cx, |editor, window, cx| {
            let row = editor.display_snapshot(cx).row_for_visual_y(y + shift);
            editor.set_scroll_position(gpui::point(0., row), window, cx);
        });
        frames(&mut vault);
        press(&mut vault, key);
        assert!(
            (scrolled(&mut vault) - y).abs() > 4.,
            "{key} brought back the same page"
        );
    }
}
