//! What a student with only the keyboard ran into.

use editor::SelectionEffects;
use gpui::{Entity, TestAppContext, VisualTestContext};
use markdown_live_preview::lay_sheet;
use multi_buffer::MultiBufferOffset;
use workspace::{CloseActiveItem, GoBack, NewFile};

use super::*;

#[path = "side_tests.rs"]
mod side;

const GAUGES: &str = path!("/course/Gauges.md");

const VESSELS: &str = path!("/course/Vessels.md");

const THREE_HEADINGS: &str = "# Vessels\n\nA thin wall.\n\n## Hoop\n\nTwice the other.\n\n\
    ## Axial\n\nHalf of the hoop.\n";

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

fn begin_note(desk: &Desk, text: &str, cx: &mut VisualTestContext) -> Entity<Editor> {
    cx.dispatch_action(NewFile);
    wait(500, cx);
    let note = active(desk, cx);
    note.update_in(cx, |note, window, cx| note.set_text(text, window, cx));
    wait(500, cx);
    note
}

#[gpui::test]
async fn test_a_note_that_is_not_saved_yet_is_found(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    let loose = begin_note(&desk, "# Loose thought\n\nIt was never written down.\n", cx);
    desk.open_note(cx).await;

    ask(&desk, "loose thought", cx);
    let line = desk.line(cx).expect("the line is open");
    line.read_with(cx, |line, _| {
        let first = line.rows.first().expect("it is found");
        assert_eq!(first.whence.place, ["not saved yet"]);
    });
    press("enter", cx);
    wait(1500, cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(active(&desk, cx), loose);

    // Under a sheet its first words are not told.
    loose.update_in(cx, |note, window, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        lay_sheet(
            note,
            snapshot.anchor_before(MultiBufferOffset(0)),
            window,
            cx,
        )
    });
    desk.open_note(cx).await;
    ask(&desk, "loose thought", cx);
    assert_eq!(desk.found(cx), ["new: loose thought"]);
}

#[gpui::test]
async fn test_a_look_on_a_chosen_row_lasts_while_enter_is_held(cx: &mut TestAppContext) {
    use markdown_live_preview::{LayerOwner, has_page_layer};

    let (desk, cx) = Desk::with(cx, suzuri_study::init).await;
    add(&desk, VESSELS, DERIVATION, cx).await;
    let note = open_at(&desk, VESSELS, cx).await;
    cx.dispatch_action(ToggleReadingMode);
    wait(500, cx);
    choose_text(&note, "b &= 2", cx);

    let looking = |cx: &mut VisualTestContext| {
        note.read_with(cx, |note, _| has_page_layer(note, LayerOwner::Study))
    };
    assert!(!looking(cx));
    ask(&desk, "a look", cx);
    press("enter", cx);
    wait(400, cx);
    assert!(desk.line(cx).is_none());
    assert!(looking(cx));
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("a key"),
    });
    wait(500, cx);
    assert!(!looking(cx));
    assert!(chosen_text(&note, cx).is_some_and(|text| text.contains("b &= 2")));
}

#[gpui::test]
async fn test_each_word_of_the_help_comes_first_when_typed(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    // A note that has the words, as the one a student begins with does.
    add(
        &desk,
        path!("/course/Start here.md"),
        "# Start here\n\nHold Space for a look. Then ask what is this.\n",
        cx,
    )
    .await;
    let kiln = desk.open_note(cx).await;
    cx.dispatch_action(ToggleReadingMode);
    wait(600, cx);
    ask(&desk, "?", cx);
    let line = desk.line(cx).expect("the line is open");
    let words = line.read_with(cx, |line, _| {
        let items = line.rows.iter().filter_map(|row| match &row.target {
            Target::Help(item) => Some(item.clone()),
            _ => None,
        });
        items.collect::<Vec<_>>()
    });
    close(cx);
    assert!(words.len() > 15, "{}", words.len());

    assert!(words.iter().any(|item| item.word == "a look"));
    for item in words {
        // These two show a list, which is tried elsewhere.
        if item.word == "contents" || item.word == "recent" {
            continue;
        }
        ask(&desk, item.word, cx);
        let line = desk.line(cx).expect("the line is open");
        let foot = desk.foot(cx);
        match item.entry {
            help::Entry::Wish(wish) => line.read_with(cx, |line, _| {
                let shown = line.wish.as_ref();
                let shown = shown.unwrap_or_else(|| panic!("{}: no wish, {foot:?}", item.word));
                assert!(std::ptr::eq(shown.wish, wish), "{}: {foot:?}", item.word);
                if item.why_not.is_some() {
                    assert_eq!(shown.nothing, item.why_not, "{}", item.word);
                }
            }),
            help::Entry::Hint(_) => {
                assert!(foot.contains("chosen row"), "{}: {foot:?}", item.word);
                press("enter", cx);
                wait(1000, cx);
                assert_eq!(active(&desk, cx), kiln, "{}", item.word);
                assert!(desk.line(cx).is_none());
                continue;
            }
        }
        close(cx);
    }
}

#[gpui::test]
async fn test_page_keys_move_by_a_screen_in_the_help(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    ask(&desk, "?", cx);
    let line = desk.line(cx).expect("the line is open");
    let chosen = |cx: &mut VisualTestContext| line.read_with(cx, |line, _| line.chosen);
    let start = chosen(cx);
    press("pagedown", cx);
    wait(500, cx);
    let after = chosen(cx);
    assert!(after > start + 3, "{start} {after}");
    press("pageup", cx);
    wait(500, cx);
    assert!(chosen(cx) <= start, "{}", chosen(cx));
}

#[gpui::test]
async fn test_the_question_about_a_new_note_speaks_of_a_note(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    begin_note(&desk, "Loose thought\n", cx);
    cx.dispatch_action(CloseActiveItem::default());
    wait(500, cx);
    let (asked, _) = cx.pending_prompt().expect("it asks");
    assert!(asked.starts_with("This note "), "{asked}");
}

#[gpui::test]
async fn test_the_line_shows_the_contents_itself(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    let vessels = open_at(&desk, VESSELS, cx).await;

    ask(&desk, "contents", cx);
    let line = desk.line(cx).expect("the line is open");
    assert_eq!(line.read_with(cx, |line, _| line.rows.len()), 3);
    press("down down enter", cx);
    wait(2000, cx);
    assert!(desk.line(cx).is_none());
    assert!(from_cursor(&vessels, cx).starts_with("## Axial"));

    // And from the list of what the line can do.
    ask(&desk, "? contents", cx);
    press("enter", cx);
    wait(1500, cx);
    let line = desk.line(cx).expect("it stays");
    assert_eq!(line.read_with(cx, |line, _| line.rows.len()), 3);
}

#[gpui::test]
async fn test_contents_uses_live_headings_and_leaves_out_covered_ones(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    let note = begin_note(&desk, THREE_HEADINGS, cx);
    ask(&desk, "contents", cx);
    press("down secondary-enter", cx);
    wait(1000, cx);
    let beside = active(&desk, cx);
    assert_ne!(beside, note);
    assert!(from_cursor(&beside, cx).starts_with("## Hoop"));

    note.update_in(cx, |note, window, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let start = THREE_HEADINGS.find("## Hoop").expect("the second heading");
        lay_sheet(
            note,
            snapshot.anchor_before(MultiBufferOffset(start)),
            window,
            cx,
        );
    });
    // The sheet starts below Hoop. Only Axial is hidden, in both views.
    assert_eq!(ask(&desk, "contents", cx), ["# Vessels", "## Hoop"]);
}

#[gpui::test]
async fn test_the_line_shows_the_recent_notes_itself(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    add(&desk, VESSELS, THREE_HEADINGS, cx).await;
    let vessels = open_at(&desk, VESSELS, cx).await;
    wait(3000, cx);
    desk.open_note(cx).await;
    wait(3000, cx);

    ask(&desk, "recent", cx);
    press("enter", cx);
    wait(2000, cx);
    assert!(desk.line(cx).is_none());
    assert_eq!(active(&desk, cx), vessels);
}

#[gpui::test]
async fn test_with_every_note_closed_the_key_of_the_line_is_told(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.open_note(cx).await;
    assert!(cx.debug_bounds("the-empty-pane-words").is_none());
    cx.dispatch_action(CloseActiveItem::default());
    wait(500, cx);
    let words = cx.debug_bounds("the-empty-pane-words").expect("a line");
    let window = cx.update(|window, _| window.viewport_size());
    assert!(
        (words.center().x - window.width / 2.).abs() < px(20.),
        "{words:?}"
    );
    assert!(
        (words.center().y - window.height / 2.).abs() < px(40.),
        "{words:?}"
    );
    open_line(cx);
    assert!(cx.debug_bounds("the-empty-pane-words").is_none());
    close(cx);
    assert!(cx.debug_bounds("the-empty-pane-words").is_some());
}
