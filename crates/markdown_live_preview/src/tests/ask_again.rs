use super::note_files::Vault;
use super::*;
use crate::{
    ask_again::{AskedLine, TestClock, WAIT_SECONDS, find_line},
    question_strip::Strip,
};
use editor::actions::Cancel;
use gpui::VisualTestContext;
use workspace::CloseActiveItem;
use zed_actions::editor::MoveDown;

const STRIP: &str = "mdlp-question-strip";
const BOX: &str = "mdlp-question-box";
const START: i64 = 1_000_000;
const DAY: i64 = 24 * 60 * 60;

const NOTE: &str = indoc::indoc! {r"
    # Cooling

    The plate cools in air.

    So the flux goes to 0.

    Then the plate is still.

    $$
    \begin{aligned}
    q &= h A \\
      &= 12 \\
      &= 13
    \end{aligned}
    $$

    End.
"};
const FLUX_ROW: u32 = 4;
const STILL_ROW: u32 = 6;
const SECOND_STEP_ROW: u32 = 11;

fn asked(line: &str, before: &str, heading: &str, row: u32) -> AskedLine {
    AskedLine {
        id: 1,
        question: "why?".into(),
        line: line.into(),
        before: before.into(),
        heading: heading.into(),
        row,
        due_at: 0,
    }
}

#[test]
fn test_a_moved_line_is_found() {
    let asked = asked("so x = 0", "first", "# One", 2);
    assert_eq!(find_line("first\n\nso x = 0\n", &asked), Some(2));
    assert_eq!(
        find_line("# Two\nnew\n\nother\n   so x = 0  \nend", &asked),
        Some(4)
    );
}

#[test]
fn test_a_repeated_line_is_told_apart_by_the_one_before() {
    let text = "a\n\nso\nb\nso\nc\nso\n";
    assert_eq!(find_line(text, &asked("so", "a", "", 6)), Some(2));
    assert_eq!(find_line(text, &asked("so", "b", "", 6)), Some(4));
}

#[test]
fn test_a_repeated_line_is_told_apart_by_its_heading() {
    let text = "# One\na\nso\n#tag\n# Two\na\nso\n# Three\nb\nso\n";
    assert_eq!(find_line(text, &asked("so", "a", "# One", 9)), Some(2));
    assert_eq!(find_line(text, &asked("so", "a", "# Two", 0)), Some(6));
    assert_eq!(
        find_line(text, &asked("so", "gone", "# Three", 0)),
        Some(9),
        "the heading still counts when the line before has changed"
    );
    assert_eq!(
        find_line(text, &asked("so", "b", "# One", 0)),
        Some(9),
        "the line before counts for more than the heading"
    );
}

#[test]
fn test_a_repeated_line_is_told_apart_by_its_row() {
    let text = "a\nso\na\nso\na\nso\n";
    assert_eq!(find_line(text, &asked("so", "a", "", 4)), None, "a tie");
    assert_eq!(find_line(text, &asked("so", "a", "", 5)), Some(5));
    assert_eq!(find_line(text, &asked("so", "a", "", 90)), Some(5));
}

#[test]
fn test_an_edited_or_blank_line_is_not_found() {
    assert_eq!(find_line("so x = 1\n", &asked("so x = 0", "", "", 0)), None);
    assert_eq!(find_line("a\n\nb\n", &asked("", "a", "", 1)), None);
}

async fn open<'a>(note: &str, opened: &str, cx: &'a mut TestAppContext) -> Vault<'a> {
    cx.update(|cx| {
        cx.set_global(db::AppDatabase::test_new());
        cx.set_global(TestClock(START));
    });
    Vault::open(cx, &[("Note.md", note)], "Note.md", opened).await
}

async fn close(vault: &mut Vault<'_>) {
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.close_active_item(&CloseActiveItem::default(), window, cx)
            })
        })
        .await
        .expect("failed to close the note");
}

async fn reopen_at(time: i64, vault: &mut Vault<'_>) {
    close(vault).await;
    open_at(time, vault).await;
}

async fn open_at(time: i64, vault: &mut Vault<'_>) {
    vault.cx.update(|_, cx| cx.set_global(TestClock(time)));
    let path = vault.folder.join("Note.md");
    let closed = vault.editor.entity_id();
    vault.editor = vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })
        .await
        .expect("failed to open the note")
        .downcast::<Editor>()
        .expect("a note opens in an editor");
    assert_ne!(vault.editor.entity_id(), closed);
    draw(vault.cx);
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

fn press(action: impl gpui::Action, vault: &mut Vault<'_>) {
    vault.cx.dispatch_action(action);
    draw(vault.cx);
}

fn open_box(row: u32, vault: &mut Vault<'_>) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let position = Point::new(row, snapshot.line_len(MultiBufferRow(row)).min(2));
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([position..position]);
        });
    });
    draw(vault.cx);
    press(AskMeLater, vault);
}

fn ask(row: u32, question: &str, vault: &mut Vault<'_>) {
    open_box(row, vault);
    vault.cx.simulate_input(question);
    press(menu::Confirm, vault);
    assert_eq!(vault.cx.debug_bounds(BOX), None);
}

/// The question in the strip, which has to be on screen if there is one.
fn question(vault: &mut Vault<'_>) -> Option<String> {
    let question = vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        match &addon.question_strip.asked_again {
            Some(Strip::AskedAgain { question, .. }) => Some(question.to_string()),
            _ => None,
        }
    });
    let is_drawn = vault.cx.debug_bounds(STRIP).is_some();
    assert_eq!(is_drawn, question.is_some());
    question
}

fn has_sheet(vault: &Vault<'_>) -> bool {
    vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon.sheet.is_some()
    })
}

fn display_text(vault: &mut Vault<'_>) -> String {
    vault
        .editor
        .update(vault.cx, |editor, cx| editor.display_text(cx))
        .replace('\u{200b}', "")
}

/// The cursor, and how far the page is scrolled.
fn position(vault: &mut Vault<'_>) -> (Point, f64) {
    vault.editor.update(vault.cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        (
            editor.selections.newest::<Point>(&snapshot).head(),
            editor.scroll_position(cx).y,
        )
    })
}

#[gpui::test]
async fn test_a_question_waits_seven_days(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why does it go to 0?", &mut vault);
    assert_eq!(question(&mut vault), None);

    reopen_at(START + WAIT_SECONDS - 1, &mut vault).await;
    assert_eq!(question(&mut vault), None);
    let without_question = (display_text(&mut vault), position(&mut vault));

    let due = START + WAIT_SECONDS;
    reopen_at(due, &mut vault).await;
    assert_eq!(
        question(&mut vault).as_deref(),
        Some("why does it go to 0?")
    );
    assert_eq!(
        (display_text(&mut vault), position(&mut vault)),
        without_question,
        "the note opens as it does without a question"
    );
    assert!(!has_sheet(&vault));

    reopen_at(due + WAIT_SECONDS - 1, &mut vault).await;
    assert_eq!(question(&mut vault), None, "it waits another week");
    reopen_at(due + WAIT_SECONDS, &mut vault).await;
    assert!(question(&mut vault).is_some());
}

#[gpui::test]
async fn test_only_one_question_per_opening(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(STILL_ROW, "older?", &mut vault);
    reopen_at(START + DAY, &mut vault).await;
    ask(FLUX_ROW, "newer?", &mut vault);

    let both_due = START + WAIT_SECONDS + 2 * DAY;
    reopen_at(both_due, &mut vault).await;
    assert_eq!(question(&mut vault).as_deref(), Some("older?"));
    press(Cancel, &mut vault);
    vault
        .editor
        .update(vault.cx, |editor, cx| recompute(editor, cx));
    draw(vault.cx);
    assert_eq!(question(&mut vault), None);

    reopen_at(both_due, &mut vault).await;
    assert_eq!(question(&mut vault).as_deref(), Some("newer?"));
    reopen_at(both_due, &mut vault).await;
    assert_eq!(question(&mut vault), None);
}

#[gpui::test]
async fn test_answering_lays_the_sheet_below_the_line(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);

    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    press(ToggleSheet, &mut vault);
    let down_to_line = "Cooling\n\nThe plate cools in air.\n\nSo the flux goes to 0.";
    assert_eq!(display_text(&mut vault), down_to_line);
    assert_eq!(position(&mut vault).0, Point::new(FLUX_ROW, 0));
    assert!(
        question(&mut vault).is_some(),
        "it can still be read while thinking"
    );
    press(MoveDown, &mut vault);
    assert!(display_text(&mut vault).ends_with("Then the plate is still."));
    assert!(has_sheet(&vault));
    assert_eq!(question(&mut vault), None);

    reopen_at(START + 2 * WAIT_SECONDS, &mut vault).await;
    let strip = vault.cx.debug_bounds(STRIP).expect("the question is asked");
    vault
        .cx
        .simulate_click(strip.center(), gpui::Modifiers::none());
    draw(vault.cx);
    assert_eq!(display_text(&mut vault), down_to_line);
    assert_eq!(position(&mut vault).0, Point::new(FLUX_ROW, 0));

    // The sheet's own command uncovers the note, answer and all.
    press(ToggleSheet, &mut vault);
    assert!(!has_sheet(&vault));
    assert_eq!(question(&mut vault), None);
}

#[gpui::test]
async fn test_answering_about_a_step_covers_the_steps_after_it(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(SECOND_STEP_ROW, "where from?", &mut vault);
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    press(ToggleSheet, &mut vault);
    let shown_rows = vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon.sheet.as_ref().and_then(|sheet| sheet.shown_rows)
    });
    assert_eq!(shown_rows, Some(2));
    assert!(question(&mut vault).is_some());
    press(MoveDown, &mut vault);
    assert_eq!(question(&mut vault), None);
}

#[gpui::test]
async fn test_escape_puts_the_question_away(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);

    let due = START + WAIT_SECONDS;
    reopen_at(due, &mut vault).await;
    let before = (display_text(&mut vault), position(&mut vault));
    press(Cancel, &mut vault);
    assert_eq!(question(&mut vault), None);
    assert_eq!((display_text(&mut vault), position(&mut vault)), before);

    // With the sheet down for it, one press clears both.
    reopen_at(due + WAIT_SECONDS, &mut vault).await;
    press(ToggleSheet, &mut vault);
    assert!(has_sheet(&vault));
    press(Cancel, &mut vault);
    assert_eq!(question(&mut vault), None);
    assert!(!has_sheet(&vault));

    // The sheet is the note's own again.
    press(ToggleSheet, &mut vault);
    assert!(has_sheet(&vault));
    assert_eq!(position(&mut vault).0, Point::new(FLUX_ROW, 0));
}

#[gpui::test]
async fn test_a_question_is_not_asked_over_the_source(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    assert!(vault.cx.debug_bounds(STRIP).is_some());
    press(ToggleLivePreview, &mut vault);
    assert_eq!(vault.cx.debug_bounds(STRIP), None);
    press(ToggleLivePreview, &mut vault);
    assert!(vault.cx.debug_bounds(STRIP).is_some());
}

#[gpui::test]
async fn test_clearing_the_text_deletes_the_question(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);

    // The saved text is selected, so typing replaces it.
    ask(FLUX_ROW, "how fast?", &mut vault);
    let due = START + WAIT_SECONDS;
    reopen_at(due, &mut vault).await;
    assert_eq!(question(&mut vault).as_deref(), Some("how fast?"));

    open_box(FLUX_ROW, &mut vault);
    press(editor::actions::Backspace, &mut vault);
    press(menu::Confirm, &mut vault);
    assert_eq!(question(&mut vault), None, "the strip follows");
    reopen_at(due + 2 * WAIT_SECONDS, &mut vault).await;
    assert_eq!(question(&mut vault), None);
}

#[gpui::test]
async fn test_escape_closes_the_box_and_saves_nothing(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    open_box(FLUX_ROW, &mut vault);
    assert!(vault.cx.debug_bounds(BOX).is_some());
    vault.cx.simulate_input("why?");
    press(menu::Cancel, &mut vault);
    assert_eq!(vault.cx.debug_bounds(BOX), None);
    assert!(
        vault
            .editor
            .update_in(vault.cx, |editor, window, _| editor.is_focused(window))
    );
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    assert_eq!(question(&mut vault), None);
}

#[gpui::test]
async fn test_a_blank_line_cannot_be_asked_about(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    open_box(FLUX_ROW + 1, &mut vault);
    assert_eq!(vault.cx.debug_bounds(BOX), None);
}

#[gpui::test]
async fn test_the_box_leaves_the_line_in_view(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    for (row, is_above) in [(0, false), (FLUX_ROW, true)] {
        open_box(row, &mut vault);
        let cursor = vault
            .editor
            .read_with(vault.cx, |editor, cx| {
                workspace::Item::pixel_position_of_cursor(editor, cx)
            })
            .expect("the cursor is in view");
        let bounds = vault.cx.debug_bounds(BOX).expect("the box is open");
        let line_height = vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor
                .style(cx)
                .text
                .line_height_in_pixels(window.rem_size())
        });
        let gap = if is_above {
            cursor.y - bounds.bottom()
        } else {
            bounds.top() - cursor.y
        };
        assert!(
            gap > gpui::px(0.) && gap < line_height,
            "row {row}: the box is at {bounds:?}, the cursor at {cursor:?}"
        );
        press(menu::Cancel, &mut vault);
    }
}

#[gpui::test]
async fn test_asking_never_changes_the_note(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    let assert_untouched = |vault: &mut Vault<'_>| {
        vault.editor.read_with(vault.cx, |editor, cx| {
            assert_eq!(editor.text(cx), NOTE);
            assert!(!workspace::Item::is_dirty(editor, cx));
        });
    };
    open_box(FLUX_ROW, &mut vault);
    vault.cx.simulate_input("why?");
    press(editor::actions::Tab, &mut vault);
    press(editor::actions::NewlineBelow, &mut vault);
    assert_untouched(&mut vault);
    press(menu::Confirm, &mut vault);
    assert_untouched(&mut vault);

    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    assert!(question(&mut vault).is_some());
    press(ToggleSheet, &mut vault);
    press(MoveDown, &mut vault);
    press(Cancel, &mut vault);
    assert_untouched(&mut vault);
    let on_disk = std::fs::read_to_string(vault.folder.join("Note.md")).expect("the note");
    assert_eq!(on_disk, NOTE);
}

#[gpui::test]
async fn test_a_question_survives_closing_the_note(cx: &mut TestAppContext) {
    // The window is opened on the note alone, with no folder.
    let mut vault = open(NOTE, "Note.md", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);
    ask(STILL_ROW, "how long?", &mut vault);

    close(&mut vault).await;
    let edited = NOTE.replacen("The plate", "New.\n\nA line.\n\nThe plate", 1);
    vault.write("Note.md", &edited).await;
    open_at(START + WAIT_SECONDS, &mut vault).await;
    assert_eq!(question(&mut vault).as_deref(), Some("why?"));
    press(ToggleSheet, &mut vault);
    assert_eq!(position(&mut vault).0, Point::new(FLUX_ROW + 4, 0));

    // The first line is gone, so the second one's question comes up.
    close(&mut vault).await;
    let edited = edited.replacen("flux", "heat flux", 1);
    vault.write("Note.md", &edited).await;
    open_at(START + 2 * WAIT_SECONDS, &mut vault).await;
    assert_eq!(question(&mut vault).as_deref(), Some("how long?"));
}

#[gpui::test]
async fn test_a_note_opens_without_a_database(cx: &mut TestAppContext) {
    let mut vault = Vault::open(cx, &[("Note.md", NOTE)], "Note.md", "").await;
    open_box(FLUX_ROW, &mut vault);
    assert_eq!(vault.cx.debug_bounds(BOX), None);
    press(ToggleSheet, &mut vault);
    assert!(has_sheet(&vault));
}
