//! The line with what is around it: columns, the chat, covered notes and notes that go.

use fs::RemoveOptions;
use markdown_live_preview::note_editors;

use super::*;

#[path = "views_tests.rs"]
mod views;

fn focused_is(note: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| note.focus_handle(cx).is_focused(window))
}

/// The views of the note at `path` that show all of it.
fn open_views(path: &str, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| {
        let notes = note_editors(cx).into_iter();
        let notes = notes.filter(|note| path_of(note, cx).as_deref() == Some(Path::new(path)));
        let notes = notes.collect::<Vec<_>>();
        let is_open = |note: &Entity<Editor>, cx: &mut App| {
            under_sheet(note, cx).is_none() && !is_partly_off_page(note.read(cx))
        };
        notes.iter().filter(|note| is_open(note, cx)).count()
    })
}

fn lay_sheet_at(note: &Entity<Editor>, words: &str, cx: &mut VisualTestContext) {
    note.update_in(cx, |note, window, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let start = snapshot.text().find(words).expect("the words");
        let start = snapshot.anchor_before(MultiBufferOffset(start));
        lay_sheet(note, start, window, cx);
    });
    wait(300, cx);
}

#[gpui::test]
async fn test_a_covered_note_gets_no_open_view(cx: &mut TestAppContext) {
    let mut faults = Vec::new();
    let (desk, cx) = Desk::new(cx).await;
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    for (typed, key) in [
        ("vessels", "enter"),
        ("vessels", "secondary-enter"),
        ("hoop", "secondary-enter"),
        ("side by side", "enter"),
    ] {
        for is_here in [true, false] {
            for is_off in [false, true] {
                let vessels = open_at(&desk, VESSELS, cx).await;
                if is_off {
                    vessels.update_in(cx, |note, window, cx| {
                        let snapshot = note.buffer().read(cx).snapshot(cx);
                        let from = snapshot.text().find("## Axial").expect("it");
                        let range = snapshot.anchor_before(MultiBufferOffset(from))
                            ..snapshot.anchor_after(snapshot.len());
                        lay_cover(
                            note,
                            CoverOf::Exam,
                            Cover::parts(vec![range], vec![]),
                            window,
                            cx,
                        );
                    });
                    wait(300, cx);
                } else {
                    lay_sheet_at(&vessels, "Twice", cx);
                }
                assert_eq!(open_views(VESSELS, cx), 0);
                if !is_here {
                    let kiln = desk.open_note(cx).await;
                    ask(&desk, "side by side", cx);
                    press("enter", cx);
                    wait(800, cx);
                    assert_ne!(active(&desk, cx), kiln);
                }
                ask(&desk, typed, cx);
                press(key, cx);
                wait(2000, cx);
                let open = open_views(VESSELS, cx);
                if open > 0 {
                    faults.push(format!("{typed} {key} here={is_here} off={is_off}: {open}"));
                }
                if desk.line(cx).is_some() {
                    close(cx);
                }
                vessels.update_in(cx, |note, window, cx| {
                    uncover_below(note, window, cx);
                    lay_cover(note, CoverOf::Exam, None, window, cx);
                });
                cx.dispatch_action(workspace::JoinAll);
                wait(500, cx);
                drop(vessels);
                cx.dispatch_action(workspace::CloseAllItemsAndPanes::default());
                wait(800, cx);
            }
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

#[gpui::test]
async fn test_back_with_every_note_closed(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let mut faults = Vec::new();
    for word in ["reopen", "back"] {
        desk.open_note(cx).await;
        cx.dispatch_action(CloseActiveItem::default());
        wait(500, cx);
        ask(&desk, word, cx);
        let foot = desk.foot(cx);
        press("enter", cx);
        wait(1500, cx);
        if desk
            .workspace
            .read_with(cx, |workspace, cx| workspace.active_item(cx).is_none())
        {
            faults.push(format!("{word}: {foot}"));
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

#[gpui::test]
async fn test_a_saved_note_of_that_name_comes_first(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    begin_note(&desk, "# Kiln drawings\n\nNot yet.\n", cx);
    let kiln = desk.open_note(cx).await;
    let found = ask(&desk, "kiln", cx);
    assert_eq!(found.first().map(String::as_str), Some("Kiln"), "{found:?}");
    assert!(found.contains(&"Kiln drawings".to_string()), "{found:?}");
    press("enter", cx);
    wait(1500, cx);
    assert_eq!(active(&desk, cx), kiln);
}

#[gpui::test]
async fn test_a_wish_waits_for_a_word_of_an_unsaved_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    begin_note(&desk, "# Nightingale\n\nIt sings.\n", cx);
    desk.open_note(cx).await;
    ask(&desk, "nigh", cx);
    let line = desk.line(cx).expect("the line");
    assert!(
        line.read_with(cx, |line, _| line.wish.is_none()),
        "{}",
        desk.foot(cx)
    );
}

#[gpui::test]
async fn test_a_note_named_like_a_list_is_found(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let mut faults = Vec::new();
    for name in [
        "Contents", "Recent", "Keys", "Help", "A look", "Chat", "Close",
    ] {
        let path = format!("{}/{name}.md", path!("/course"));
        add(&desk, &path, "# One\n\nText.\n", cx).await;
        desk.open_note(cx).await;
        let found = ask(&desk, name, cx);
        if !found.contains(&name.to_string()) {
            faults.push(format!("{name}: {found:?} {}", desk.foot(cx)));
        }
        close(cx);
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

#[gpui::test]
async fn test_an_unsaved_note_is_found_in_this_column(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    let left = begin_note(&desk, "# Loose thought\n\nText.\n", cx);
    ask(&desk, "side by side", cx);
    press("enter", cx);
    wait(800, cx);
    let right = active(&desk, cx);
    assert_ne!(left, right);
    ask(&desk, "loose thought", cx);
    press("enter", cx);
    wait(800, cx);
    assert_eq!(active(&desk, cx), right);
}

#[gpui::test]
async fn test_forward_goes_to_what_was_found_again(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    add(&desk, GAUGES, &long_note(), cx).await;
    let gauges = open_at(&desk, GAUGES, cx).await;
    put_cursor(&gauges, 4, cx);
    let kiln = desk.open_note(cx).await;
    put_cursor(&kiln, 20, cx);
    for place in ["marmalade", "gauges:40"] {
        ask(&desk, place, cx);
        press("enter", cx);
        wait(2000, cx);
        assert_eq!(active(&desk, cx), gauges);
        let there = cursor(&gauges, cx);
        assert!(there > 100);
        go_back(cx);
        assert_eq!(
            (active(&desk, cx), cursor(&kiln, cx)),
            (kiln.clone(), 20),
            "{place}"
        );
        cx.dispatch_action(workspace::GoForward);
        wait(1500, cx);
        assert_eq!(
            (active(&desk, cx), cursor(&gauges, cx)),
            (gauges.clone(), there),
            "{place}"
        );
        go_back(cx);
        assert_eq!(
            (active(&desk, cx), cursor(&kiln, cx)),
            (kiln.clone(), 20),
            "{place}"
        );
    }
    // Within one note, and a heading from the list of contents.
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    let vessels = open_at(&desk, VESSELS, cx).await;
    put_cursor(&vessels, 3, cx);
    ask(&desk, "contents", cx);
    press("down down enter", cx);
    wait(2000, cx);
    let there = cursor(&vessels, cx);
    assert!(there > 10);
    go_back(cx);
    assert_eq!(
        (active(&desk, cx), cursor(&vessels, cx)),
        (vessels.clone(), 3)
    );
    cx.dispatch_action(workspace::GoForward);
    wait(1500, cx);
    assert_eq!(
        (active(&desk, cx), cursor(&vessels, cx)),
        (vessels.clone(), there)
    );
}

#[gpui::test]
async fn test_escape_gives_the_keys_back_to_the_chat(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let note = desk.open_note(cx).await;
    let chat = add_chat(&desk, cx);
    wait(300, cx);
    cx.dispatch_action(assistant::FocusAgent);
    wait(400, cx);
    ask(&desk, "flux", cx);
    press("escape", cx);
    wait(700, cx);
    assert!(desk.line(cx).is_none());
    assert!(!focused_is(&note, cx));
    cx.update(|window, cx| assert!(chat.focus_handle(cx).contains_focused(window, cx)));
}

#[gpui::test]
async fn test_a_deleted_note_is_gone_from_the_lists(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    open_at(&desk, VESSELS, cx).await;
    let kiln = desk.open_note(cx).await;
    wait(1000, cx);
    // It goes while it is shown.
    assert_eq!(ask(&desk, "recent", cx), ["Vessels"]);
    desk.file_system
        .remove_file(Path::new(VESSELS), RemoveOptions::default())
        .await
        .expect("it is deleted");
    wait(1500, cx);
    assert_eq!(desk.found(cx), [""; 0]);
    assert_eq!(desk.foot(cx), "No other notes were open lately.");
    press("enter", cx);
    wait(500, cx);
    assert_eq!(active(&desk, cx), kiln);
    close(cx);
    assert!(!ask(&desk, "hoop", cx).contains(&"Vessels".to_string()));
}

#[gpui::test]
async fn test_enter_on_a_note_deleted_just_now_says_so(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let mut faults = Vec::new();
    for (typed, key) in [
        ("recent", "enter"),
        ("recent", "secondary-enter"),
        ("vessels", "enter"),
        ("quokka", "enter"),
        ("quokka", "secondary-enter"),
    ] {
        let text = format!("{THREE_HEADINGS}\nA quokka.\n");
        add(&desk, VESSELS, &text, cx).await;
        let vessels = open_at(&desk, VESSELS, cx).await;
        let kiln = desk.open_note(cx).await;
        // Closed, so that nothing of it is left but the file.
        desk.workspace.update_in(cx, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            let id = vessels.entity_id();
            let closed = pane.update(cx, |pane, cx| {
                pane.close_item_by_id(id, workspace::SaveIntent::Skip, window, cx)
            });
            closed.detach();
        });
        drop(vessels);
        wait(1000, cx);
        let found = ask(&desk, typed, cx);
        assert_eq!(
            found.first().map(String::as_str),
            Some("Vessels"),
            "{typed}"
        );
        desk.file_system
            .remove_file(Path::new(VESSELS), RemoveOptions::default())
            .await
            .expect("it is deleted");
        cx.simulate_keystrokes(key);
        let is_open = desk.line(cx).is_some();
        let foot = if is_open {
            desk.foot(cx)
        } else {
            String::new()
        };
        if foot != "This note is no longer there." {
            faults.push(format!("{typed} {key} says {foot:?}"));
        }
        wait(1500, cx);
        if active(&desk, cx) != kiln {
            faults.push(format!("{typed} {key} opens something"));
        }
        if desk.file_system.is_file(Path::new(VESSELS)).await {
            faults.push(format!("{typed} {key} makes the file"));
        }
        if desk.line(cx).is_some() {
            close(cx);
        }
        cx.dispatch_action(workspace::CloseAllItemsAndPanes::default());
        wait(800, cx);
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// A pane at the side has no notes, so nothing is said of them in it.
#[gpui::test]
async fn test_an_empty_pane_at_the_side_says_nothing(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    let pane = desk.workspace.update_in(cx, |workspace, window, cx| {
        let project = workspace.project().clone();
        let weak = workspace.weak_handle();
        cx.new(|cx| {
            let count = std::sync::Arc::default();
            workspace::Pane::new(
                weak,
                project,
                count,
                None,
                Box::new(NewFile),
                false,
                window,
                cx,
            )
        })
    });
    add_side(&desk, pane, cx);
    wait(500, cx);
    assert!(cx.debug_bounds("the-empty-pane-words").is_none());
}

#[gpui::test]
async fn test_recent_with_notes_opened_alone(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::with_opened(PATH, cx, |_| {}).await;
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    desk.workspace
        .update_in(cx, |workspace, window, cx| {
            let options = OpenOptions {
                visible: Some(workspace::OpenVisible::All),
                ..OpenOptions::default()
            };
            workspace.open_abs_path(PathBuf::from(VESSELS), options, window, cx)
        })
        .await
        .expect("it opens");
    wait(3000, cx);
    desk.open_note(cx).await;
    wait(1000, cx);
    let found = ask(&desk, "recent", cx);
    assert_eq!(found, ["Vessels"], "{}", desk.foot(cx));
}

#[gpui::test]
async fn test_a_word_that_would_do_nothing_says_why(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let kiln = desk.open_note(cx).await;
    for (word, why) in [
        ("other side", "There is only one column."),
        ("one column", "There is only one column."),
        ("back", "There is no note to go back to."),
        ("forward", "There is nothing to go forward to."),
        // No chat is there, and that has nothing to do with reading.
        ("chat", "Not here."),
    ] {
        ask(&desk, word, cx);
        assert!(desk.foot(cx).starts_with(why), "{word}: {}", desk.foot(cx));
        close(cx);
        ask(&desk, &format!("? {word}"), cx);
        assert_eq!(desk.foot(cx), why, "? {word}");
        close(cx);
    }
    // With another column they do what they say.
    ask(&desk, "side by side", cx);
    press("enter", cx);
    wait(800, cx);
    ask(&desk, "autre côté", cx);
    assert!(desk.foot(cx).contains("goes to the next column"));
    press("enter", cx);
    wait(800, cx);
    assert_eq!(active(&desk, cx), kiln);
}

/// Clicks in a note are places to go back to as well, but nobody sees a difference there.
#[gpui::test]
async fn test_back_goes_to_the_note_before(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let long = (0..60)
        .map(|row| format!("The row {row}.\n"))
        .collect::<String>();
    add(&desk, VESSELS, &long, cx).await;
    let kiln = desk.open_note(cx).await;
    let vessels = open_at(&desk, VESSELS, cx).await;
    let page = cx.update(|window, _| window.viewport_size());
    for down in [0.1, 0.8, 0.2, 0.7] {
        let at = gpui::point(page.width / 2., page.height * down);
        cx.simulate_click(at, gpui::Modifiers::default());
        wait(1000, cx);
    }
    assert_eq!(active(&desk, cx), vessels);
    ask(&desk, "back", cx);
    assert!(
        desk.foot(cx).contains("goes back to the note before"),
        "{}",
        desk.foot(cx)
    );
    press("enter", cx);
    wait(1000, cx);
    assert_eq!(active(&desk, cx), kiln);
    // From here there is no other one.
    ask(&desk, "back", cx);
    let foot = desk.foot(cx);
    assert!(
        foot.starts_with("There is no note to go back to."),
        "{foot}"
    );
    press("enter", cx);
    wait(1000, cx);
    assert_eq!(active(&desk, cx), kiln);
}

#[gpui::test]
async fn test_foot_of_recent_beside_a_covered_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    desk.open_note(cx).await;
    let vessels = open_at(&desk, VESSELS, cx).await;
    lay_sheet_at(&vessels, "Twice", cx);
    let found = ask(&desk, "recent", cx);
    assert_eq!(found, ["Kiln"]);
    assert!(!desk.foot(cx).contains("covered"), "{}", desk.foot(cx));
}

#[gpui::test]
async fn test_the_same_in_french(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    add_chat(&desk, cx);
    wait(300, cx);
    for (typed, does) in [
        ("discussion", "goes to the chat"),
        ("Fermer la discussion", "closes the chat"),
        ("fermer", "closes this note"),
        ("côte à côte", "side by side"),
        ("l'autre côté", "only one column"),
        ("une colonne", "only one column"),
        ("récents", "No other notes"),
    ] {
        ask(&desk, typed, cx);
        assert!(desk.foot(cx).contains(does), "{typed}: {}", desk.foot(cx));
        close(cx);
    }
    assert_eq!(ask(&desk, "Table des matières", cx), ["# Kiln"]);
}

#[gpui::test]
async fn test_very_many_recent_notes_are_gone_through_by_the_page(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let path = |number: usize| format!("{}/Leaf {number:02}.md", path!("/course"));
    for number in 0..40 {
        let file = desk
            .file_system
            .insert_file(path(number), b"A leaf.\n".to_vec());
        file.await;
    }
    wait(3000, cx);
    for number in 0..40 {
        open_at(&desk, &path(number), cx).await;
    }
    desk.open_note(cx).await;
    let found = ask(&desk, "recent", cx);
    assert_eq!(found.len(), 23, "{found:?}");
    assert_eq!(
        (found[0].as_str(), found[22].as_str()),
        ("Leaf 39", "Leaf 17")
    );
    for _ in 0..8 {
        press("pagedown", cx);
        wait(300, cx);
        let line = desk.line(cx).expect("the line");
        let chosen = line.read_with(cx, |line, _| line.chosen);
        let row = cx.debug_bounds(Box::leak(format!("{ROW}-{chosen}").into_boxed_str()));
        let window = cx.update(|window, _| window.viewport_size());
        assert!(
            row.is_some_and(|row| row.bottom() <= window.height),
            "{chosen}"
        );
    }
    press("enter", cx);
    wait(1500, cx);
    let last = active(&desk, cx);
    let shown = cx.update(|_, cx| path_of(&last, cx));
    assert_eq!(shown.as_deref(), Some(Path::new(&path(17))));
}

#[gpui::test]
async fn test_a_cover_in_one_column_counts_in_the_other(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    for is_saved in [true, false] {
        let left = if is_saved {
            add(&desk, VESSELS, THREE_HEADINGS, cx).await;
            open_at(&desk, VESSELS, cx).await
        } else {
            begin_note(&desk, THREE_HEADINGS, cx)
        };
        ask(&desk, "side by side", cx);
        press("enter", cx);
        wait(800, cx);
        assert_ne!(active(&desk, cx), left);
        left.update_in(cx, |note, window, cx| {
            let snapshot = note.buffer().read(cx).snapshot(cx);
            let from = snapshot.text().find("## Hoop").expect("the heading");
            let range = snapshot.anchor_before(MultiBufferOffset(from))
                ..snapshot.anchor_after(snapshot.len());
            lay_cover(
                note,
                CoverOf::Exam,
                Cover::parts(vec![range], vec![]),
                window,
                cx,
            );
        });
        wait(300, cx);
        assert_eq!(ask(&desk, "contents", cx), ["# Vessels"]);
        close(cx);
        for typed in ["hoop", "axial", "half"] {
            let found = ask(&desk, typed, cx);
            assert!(
                !found.contains(&"Vessels".to_string()),
                "{typed}: {found:?}"
            );
            close(cx);
        }
        cx.dispatch_action(workspace::JoinAll);
        wait(500, cx);
    }
}

#[gpui::test]
async fn test_back_goes_past_a_deleted_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    let kiln = desk.open_note(cx).await;
    open_at(&desk, VESSELS, cx).await;
    ask(&desk, "tanks", cx);
    press("enter", cx);
    wait(2000, cx);
    assert_ne!(active(&desk, cx), kiln);
    desk.workspace.update(cx, |workspace, cx| {
        let project = workspace.project().clone();
        let path = project
            .read(cx)
            .find_project_path(VESSELS, cx)
            .expect("a path");
        let deleted = project.update(cx, |project, cx| project.delete_file(path, cx));
        deleted.expect("it can be").detach();
    });
    wait(3000, cx);
    go_back(cx);
    assert_eq!(active(&desk, cx), kiln);
}

gpui::actions!(auto_sync, [SyncNow]);

/// The command is there only when it has been turned on for the folder.
#[gpui::test]
async fn test_sync_says_why_it_is_not_here(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    ask(&desk, "sync", cx);
    let foot = desk.foot(cx);
    assert!(
        foot.starts_with("Sync is not turned on for this folder."),
        "{foot}"
    );
}
