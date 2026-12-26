//! What a student with only the keyboard ran into.

use editor::SelectionEffects;
use gpui::{Entity, TestAppContext, VisualTestContext};
use multi_buffer::MultiBufferOffset;
use workspace::GoBack;

use super::*;

const GAUGES: &str = path!("/course/Gauges.md");

/// A note long enough that what is found at its end is far from its top.
fn long_note() -> String {
    let mut text = "# Gauges\n\n".to_string();
    for row in 0..60 {
        text.push_str(&format!("Reading {row} is steady.\n\n"));
    }
    text.push_str("The marmalade gauge drifts.\n");
    text
}

async fn add(desk: &Desk, path: &str, text: &str, cx: &mut VisualTestContext) {
    desk.file_system
        .insert_file(path, text.as_bytes().to_vec())
        .await;
    wait(3000, cx);
}

fn active(desk: &Desk, cx: &mut VisualTestContext) -> Entity<Editor> {
    desk.workspace.read_with(cx, |workspace, cx| {
        workspace.active_item_as::<Editor>(cx).expect("a note")
    })
}

fn cursor(note: &Entity<Editor>, cx: &mut VisualTestContext) -> usize {
    note.read_with(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        note.selections
            .newest_anchor()
            .head()
            .to_offset(&snapshot)
            .0
    })
}

fn put_cursor(note: &Entity<Editor>, offset: usize, cx: &mut VisualTestContext) {
    note.update_in(cx, |note, window, cx| {
        note.change_selections(SelectionEffects::no_scroll(), window, cx, |all| {
            all.select_ranges([MultiBufferOffset(offset)..MultiBufferOffset(offset)]);
        });
    });
    wait(100, cx);
}

fn go_back(cx: &mut VisualTestContext) {
    cx.dispatch_action(GoBack);
    wait(1500, cx);
}

#[gpui::test]
async fn test_one_back_returns_from_what_was_found(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    add(&desk, GAUGES, &long_note(), cx).await;
    let kiln = desk.open_note(cx).await;
    put_cursor(&kiln, 20, cx);
    let find = |desk: &Desk, cx: &mut VisualTestContext| {
        ask(desk, "marmalade", cx);
        press("enter", cx);
        wait(2000, cx);
        let found = active(desk, cx);
        assert!(found != kiln && from_cursor(&found, cx).contains("marmalade"));
        found
    };

    // In a note that was not open.
    let gauges = find(&desk, cx);
    go_back(cx);
    assert_eq!(active(&desk, cx), kiln);
    assert_eq!(cursor(&kiln, cx), 20);

    // In a note that was open, and left at its top.
    open_at(&desk, GAUGES, cx).await;
    put_cursor(&gauges, 0, cx);
    open_at(&desk, PATH, cx).await;
    put_cursor(&kiln, 30, cx);
    find(&desk, cx);
    go_back(cx);
    assert_eq!(active(&desk, cx), kiln);
    assert_eq!(cursor(&kiln, cx), 30);

    // In the note one is in.
    open_at(&desk, GAUGES, cx).await;
    put_cursor(&gauges, 4, cx);
    ask(&desk, "marmalade", cx);
    press("enter", cx);
    wait(2000, cx);
    assert!(from_cursor(&gauges, cx).contains("marmalade") && cursor(&gauges, cx) > 100);
    go_back(cx);
    assert_eq!(active(&desk, cx), gauges);
    assert_eq!(cursor(&gauges, cx), 4);
}
