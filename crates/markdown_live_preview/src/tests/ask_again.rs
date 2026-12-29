use super::note_files::Vault;
use super::*;
use crate::{
    ask_again::{LineMark, TestClock, WAIT_SECONDS, find_line, place_of},
    question_strip::Strip,
};
use editor::{SelectionEffects, actions::Cancel};
use gpui::VisualTestContext;
use workspace::{CloseActiveItem, Item as _};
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

fn asked(line: &str, before: &str, heading: &str, row: u32) -> LineMark {
    LineMark {
        line: line.into(),
        before: before.into(),
        heading: heading.into(),
        row,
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

    reopen_at(START + WAIT_SECONDS - DAY, &mut vault).await;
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

    reopen_at(due + WAIT_SECONDS - DAY, &mut vault).await;
    assert_eq!(question(&mut vault), None, "it waits another week");
    reopen_at(due + WAIT_SECONDS, &mut vault).await;
    assert!(question(&mut vault).is_some());
}

/// It says "It comes back on Sunday", so it is there on Sunday morning, whenever it was asked.
#[gpui::test]
async fn test_a_question_comes_back_with_the_day(cx: &mut TestAppContext) {
    use chrono::{Local, TimeZone as _};
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);
    let due = Local.timestamp_opt(START + WAIT_SECONDS, 0).single();
    let midnight = due.and_then(|due| due.date_naive().and_hms_opt(0, 0, 0));
    let midnight = midnight.and_then(|midnight| Local.from_local_datetime(&midnight).single());
    let midnight = midnight.expect("that day has a midnight").timestamp();
    reopen_at(midnight - 1, &mut vault).await;
    assert_eq!(question(&mut vault), None, "the evening before");
    reopen_at(midnight, &mut vault).await;
    assert_eq!(question(&mut vault).as_deref(), Some("why?"));
}

#[gpui::test]
async fn test_a_question_stays_when_its_line_is_edited(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);
    ask(STILL_ROW, "for how long?", &mut vault);
    let edit = |range: Range<Point>, text: &str, vault: &mut Vault<'_>| {
        vault.editor.update(vault.cx, |editor, cx| {
            editor.edit([(range, text)], cx);
        });
        draw(vault.cx);
    };
    // One line has another end, and the other one is gone.
    edit(Point::new(4, 20)..Point::new(4, 21), "zero", &mut vault);
    edit(Point::new(6, 0)..Point::new(8, 0), "", &mut vault);
    let text = vault.editor.read_with(vault.cx, |note, cx| note.text(cx));
    assert!(text.contains("goes to zero.\n\n$$"), "{text}");
    vault
        .editor
        .update_in(vault.cx, |editor, window, cx| {
            let project = editor.project().expect("the note has one").clone();
            editor.save(Default::default(), project, window, cx)
        })
        .await
        .expect("the note is saved");

    // The box still knows it.
    open_box(FLUX_ROW, &mut vault);
    press(menu::Confirm, &mut vault);
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    let mut asked = vec![question(&mut vault)];
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    asked.push(question(&mut vault));
    asked.sort();
    let gone = "for how long? (The text here has changed.)".to_string();
    assert_eq!(asked, [Some(gone), Some("why?".into())]);
}

#[test]
fn test_the_nearest_place_of_an_edited_line() {
    let place = |text: &str, asked: &LineMark| place_of(text, asked);
    let edited = asked("so x = 0", "first", "# One", 2);
    let text = "# One\nfirst\nso x = 1\nlast\n";
    assert_eq!(place(text, &edited), Some((2, true)));
    // It moved as well.
    let text = "# One\nfirst\nnew\n\nso x = 1\nlast\n";
    assert_eq!(place(text, &edited), Some((4, true)));
    // A row of a table is no other row because both have bars.
    let row = asked("| speed | 12 |", "| --- | --- |", "# One", 4);
    let text = "# One\n| a | b |\n| --- | --- |\n| time | 3 |\n| speed | 13 |\n";
    assert_eq!(place(text, &row), Some((4, true)));
    // All of it is new, or nothing is left.
    assert_eq!(place("# One\nfirst\nend\n", &edited), Some((2, true)));
    assert_eq!(place("# Two\nend\n", &edited), Some((1, true)));
    assert_eq!(place("\n\n", &edited), None);
    assert_eq!(place("# One\nso x = 0\n", &edited), Some((1, false)));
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
async fn test_a_question_asked_again_is_at_the_foot_of_the_page(cx: &mut TestAppContext) {
    let long = "why does it go to 0 and not to 1? ".repeat(20);
    let mut vault = open(NOTE, "", cx).await;
    for (time, note, row, question) in [
        (1, NOTE, 0, "why?"),
        (2, NOTE, 2, long.as_str()),
        (3, NOTE, 2, "why?"),
        // Nothing follows it, so there is no sheet either.
        (4, "One line.", 0, "why?"),
    ] {
        close(&mut vault).await;
        vault.write("Note.md", note).await;
        open_at(START + time * 2 * WAIT_SECONDS, &mut vault).await;
        ask(row, question, &mut vault);
        reopen_at(START + (time * 2 + 1) * WAIT_SECONDS, &mut vault).await;
        let before = vault.cx.debug_bounds(STRIP).expect("the question is asked");
        press(ToggleSheet, &mut vault);

        let strip = vault.cx.debug_bounds(STRIP).expect("it can still be read");
        let (cursor, page, half_a_line) = vault.editor.update_in(vault.cx, |editor, window, cx| {
            let style = editor.style(cx).text.clone();
            (
                workspace::Item::pixel_position_of_cursor(editor, cx).expect("the line is in view"),
                *editor.last_bounds().expect("drawn"),
                style.line_height_in_pixels(window.rem_size()) / 2.,
            )
        });
        assert!(
            strip.top() >= cursor.y + half_a_line - gpui::px(1.),
            "row {row}: the strip is at {strip:?}, the cursor at {cursor:?}"
        );
        // Before it is taken up it must not hide the title either.
        assert_eq!(strip, before);
        assert_eq!(strip.bottom(), page.bottom());

        // Out of the way of the next one.
        press(Cancel, &mut vault);
        assert_eq!(self::question(&mut vault), None);
        open_box(row, &mut vault);
        press(editor::actions::Backspace, &mut vault);
        press(menu::Confirm, &mut vault);
    }
}

#[gpui::test]
async fn test_one_press_uncovers_what_follows_a_wrapped_line(cx: &mut TestAppContext) {
    let long = "The plate cools in air. ".repeat(30);
    let note = format!("# Cooling\n\n{long}\n\nThen it is still.\n\nEnd.\n");
    let mut vault = open(&note, "", cx).await;
    ask(2, "why?", &mut vault);
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(800.), gpui::px(600.)));
    vault.editor.update(vault.cx, |editor, cx| {
        editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
    });
    draw(vault.cx);
    press(ToggleSheet, &mut vault);
    let rows = vault.editor.update(vault.cx, |editor, cx| {
        editor.display_snapshot(cx).max_point().row().0
    });
    assert!(rows > 3, "the line is on several rows: {rows}");
    assert!(!display_text(&mut vault).contains("Then it is still."));

    press(MoveDown, &mut vault);
    assert!(display_text(&mut vault).ends_with("Then it is still."));
    assert_eq!(question(&mut vault), None);
}

#[gpui::test]
async fn test_escape_is_first_for_what_is_being_edited(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);
    reopen_at(START + WAIT_SECONDS, &mut vault).await;

    let first = Point::new(2, 0)..Point::new(2, 0);
    let second = Point::new(STILL_ROW, 0)..Point::new(STILL_ROW, 0);
    let word = Point::new(2, 0)..Point::new(2, 3);
    for ranges in [vec![first, second], vec![word]] {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges(ranges);
            });
        });
        press(Cancel, &mut vault);
        vault.editor.update(vault.cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            assert_eq!(editor.selections.count(), 1);
            assert!(!editor.has_non_empty_selection(&snapshot));
        });
        assert!(question(&mut vault).is_some());
    }

    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let snippet = editor::actions::InsertSnippet {
            language: None,
            name: None,
            snippet: Some("x$1y$2".into()),
        };
        editor.insert_snippet_at_selections(&snippet, window, cx);
    });
    draw(vault.cx);
    press(Cancel, &mut vault);
    assert!(question(&mut vault).is_some(), "it left the snippet");
    press(Cancel, &mut vault);
    assert_eq!(question(&mut vault), None);
}

#[gpui::test]
async fn test_a_question_goes_with_its_line(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);
    let edit = |range: Range<Point>, text: &str, vault: &mut Vault<'_>| {
        vault.editor.update(vault.cx, |editor, cx| {
            editor.edit([(range, text)], cx);
        });
        draw(vault.cx);
    };

    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    edit(Point::new(2, 0)..Point::new(2, 0), "New.\n\n", &mut vault);
    edit(Point::new(6, 0)..Point::new(6, 0), "More.\n", &mut vault);
    assert!(question(&mut vault).is_some(), "its line only moved");
    edit(Point::new(7, 0)..Point::new(8, 0), "", &mut vault);
    assert_eq!(question(&mut vault), None);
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
    open_box(FLUX_ROW, &mut vault);
    press(menu::Cancel, &mut vault);
    assert!(can_ask(&mut vault));
    open_box(FLUX_ROW + 1, &mut vault);
    assert_eq!(vault.cx.debug_bounds(BOX), None);
    assert!(!can_ask(&mut vault), "the menu entry is grey");
}

/// Whether the menu offers it, wherever in the note the keyboard is.
fn can_ask(vault: &mut Vault<'_>) -> bool {
    draw(vault.cx);
    vault
        .cx
        .update(|window, cx| window.is_action_available(&AskMeLater, cx))
}

const TABLE_NOTE: &str = indoc::indoc! {r"
    ---
    title: Plates
    ---

    Three plates.

    | plate | flux |
    | --- | --- |
    | thin | 12 |
    | thick | 3 |

    End.
"};

#[gpui::test]
async fn test_a_row_of_a_table_can_be_asked_about(cx: &mut TestAppContext) {
    let mut vault = open(TABLE_NOTE, "", cx).await;
    open_box(4, &mut vault);
    press(menu::Cancel, &mut vault);

    let cell = vault
        .cx
        .debug_bounds("mdlp-cell-1-0")
        .expect("the table is drawn");
    vault
        .cx
        .simulate_click(cell.center(), gpui::Modifiers::none());
    draw(vault.cx);
    press(AskMeLater, &mut vault);
    let bounds = vault.cx.debug_bounds(BOX).expect("the box is open");
    assert!(
        bounds.bottom() <= cell.center().y && bounds.bottom() > cell.top() - cell.size.height,
        "the box is at {bounds:?}, the cell at {cell:?}"
    );
    vault.cx.simulate_input("why so little?");
    press(menu::Confirm, &mut vault);
    assert!(
        vault
            .editor
            .update_in(vault.cx, |editor, window, _| editor.is_focused(window))
    );

    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    assert_eq!(question(&mut vault).as_deref(), Some("why so little?"));
    press(ToggleSheet, &mut vault);
    let row = vault.editor.read_with(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let cursor = editor.selections.newest_anchor().head();
        cursor.to_point(&snapshot).row
    });
    assert_eq!(row, 9);
    assert!(has_sheet(&vault));
    assert!(!display_text(&mut vault).contains("End."));
    press(MoveDown, &mut vault);
    assert!(display_text(&mut vault).contains("End."));
    assert_eq!(question(&mut vault), None);
}

/// The text above the table takes fewer lines in a wider window. At the top of the page the box is
/// under the row.
#[gpui::test]
async fn the_box_stays_beside_its_row_of_a_table(cx: &mut TestAppContext) {
    let (_, table) = TABLE_NOTE
        .split_once("Three plates.\n\n")
        .expect("the table");
    let after = "After it.\n\n".repeat(40);
    // A header with six times its name takes several lines.
    for (sentences, is_at_top, names) in [
        (1, true, 1),
        (1, true, 6),
        (1, false, 6),
        (4, false, 1),
        (8, false, 1),
    ] {
        let above = "Three plates are here. ".repeat(sentences);
        let name = "which of the plates it is ".repeat(names);
        let table = table.replace("| plate |", &format!("| {name}|"));
        // A click in a box shows its source, so a table in one is asked about by the menu.
        let in_box = format!(
            "> [!note] Plates\n> {}",
            table.trim_end().replace('\n', "\n> ")
        );
        for (id, by_menu, table) in [
            ("mdlp-cell-h-0", false, &table),
            ("mdlp-cell-h-0", true, &table),
            ("mdlp-cell-h-0", true, &in_box),
            ("mdlp-cell-1-0", false, &table),
        ] {
            let note = format!("{}\n\n{table}\n\n{after}", above.trim_end());
            let mut cx = cx.new_app();
            let mut vault = open(&note, "", &mut cx).await;
            vault.editor.update(vault.cx, |editor, cx| {
                editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
            });
            vault
                .cx
                .simulate_resize(gpui::size(gpui::px(450.), gpui::px(720.)));
            draw(vault.cx);
            if is_at_top {
                vault.editor.update_in(vault.cx, |editor, window, cx| {
                    let map = editor.display_snapshot(cx);
                    let start = MultiBufferOffset(note.find("| which").expect("the table"));
                    let row = start.to_display_point(&map).row();
                    editor.set_scroll_position(gpui::point(0., row.0 as f64), window, cx);
                });
                draw(vault.cx);
            }
            let cell = vault.cx.debug_bounds(id).expect("the table");
            if by_menu {
                ask_by_menu(cell.center(), &mut vault);
            } else {
                vault
                    .cx
                    .simulate_click(cell.center(), gpui::Modifiers::none());
                draw(vault.cx);
                press(AskMeLater, &mut vault);
            }
            for shown in [BOX, KEPT] {
                for width in [450., 780., 450.] {
                    vault
                        .cx
                        .simulate_resize(gpui::size(gpui::px(width), gpui::px(720.)));
                    draw(vault.cx);
                    let cell = vault.cx.debug_bounds(id).expect("the table");
                    let field = vault.cx.debug_bounds(shown).expect("the box or its reply");
                    let gap = (cell.top() - field.bottom()).max(field.top() - cell.bottom());
                    assert!(
                        gap >= gpui::px(0.) && gap < gpui::px(10.),
                        "{shown} at {field:?} and {id} at {cell:?}, {width} wide, {sentences} above, at the top: {is_at_top}, {names} in the header, by the menu: {by_menu}"
                    );
                    if is_at_top && id == "mdlp-cell-h-0" && !by_menu && width == 450. {
                        assert_eq!(cell.size.height > gpui::px(60.), names > 1, "{cell:?}");
                        assert!(field.top() > cell.bottom(), "there is no room above it");
                    }
                }
                if shown == BOX {
                    vault.cx.simulate_input("why so little?");
                    press(menu::Confirm, &mut vault);
                }
            }
        }
    }
}

fn ask_by_menu(at: gpui::Point<gpui::Pixels>, vault: &mut Vault) {
    let right = gpui::MouseButton::Right;
    let none = gpui::Modifiers::none();
    vault.cx.simulate_mouse_down(at, right, none);
    vault.cx.simulate_mouse_up(at, right, none);
    draw(vault.cx);
    draw(vault.cx);
    let entry = vault
        .cx
        .debug_bounds("MENU_ITEM-Ask Me About This Line…")
        .expect("the row can be asked about");
    vault.cx.simulate_click(entry.center(), none);
    draw(vault.cx);
}

/// Right where it was clicked, and not at the first line of the table.
#[gpui::test]
async fn test_the_menu_asks_about_the_row_that_was_clicked(cx: &mut TestAppContext) {
    let mut vault = open(TABLE_NOTE, "", cx).await;
    let cell = vault
        .cx
        .debug_bounds("mdlp-cell-1-0")
        .expect("the table is drawn");
    ask_by_menu(cell.center(), &mut vault);
    let bounds = vault.cx.debug_bounds(BOX).expect("the box is open");
    assert!(
        bounds.bottom() <= cell.center().y && bounds.bottom() > cell.top() - cell.size.height,
        "the box is at {bounds:?}, the cell at {cell:?}"
    );
    vault.cx.simulate_input("why so little?");
    press(menu::Confirm, &mut vault);

    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    assert_eq!(question(&mut vault).as_deref(), Some("why so little?"));
    press(ToggleSheet, &mut vault);
    let row = vault.editor.read_with(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let cursor = editor.selections.newest_anchor().head();
        cursor.to_point(&snapshot).row
    });
    assert_eq!(row, 9);
}

#[gpui::test]
async fn test_a_property_cannot_be_asked_about(cx: &mut TestAppContext) {
    let mut vault = open(TABLE_NOTE, "", cx).await;
    open_box(4, &mut vault);
    press(menu::Cancel, &mut vault);
    assert!(can_ask(&mut vault));

    let editor = vault.editor.downgrade();
    let frontmatter = vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        let markers = addon.markers.as_ref().expect("a rendered note");
        markers
            .blocks
            .iter()
            .find(|block| matches!(block.kind, BlockRenderKind::Frontmatter))
            .map(|block| block.range.clone())
            .expect("the note has properties")
    });
    vault.cx.update(|window, cx| {
        start_property_edit(editor, frontmatter, Some("title".into()), window, cx);
    });
    assert!(!can_ask(&mut vault));
}

#[gpui::test]
async fn test_the_box_leaves_the_line_in_view(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    for row in [0, FLUX_ROW] {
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
        let gap = bounds.top() - cursor.y;
        assert!(
            gap > gpui::px(0.) && gap < line_height * 2.,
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

fn is_folded(vault: &mut Vault<'_>) -> Vec<bool> {
    let bodies = callout_body_editors(&vault.editor, vault.cx);
    let editors = [vault.editor.clone()].into_iter().chain(bodies);
    editors
        .flat_map(|editor| {
            editor.read_with(vault.cx, |editor, _| {
                let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
                let is_callout =
                    |block: &&AppliedBlock| matches!(block.kind, BlockRenderKind::Callout { .. });
                let callouts = addon.applied_blocks.iter().filter(is_callout);
                callouts.map(|block| block.collapsed).collect::<Vec<_>>()
            })
        })
        .collect()
}

/// Under a sheet the cursor opens nothing, so the line would stay out of sight.
#[gpui::test]
async fn test_answering_unfolds_what_holds_the_line(cx: &mut TestAppContext) {
    let mut vault = open("One line.", "", cx).await;
    for (time, note, row, folded, unfolded) in [
        (
            1,
            "Solve\n\n> [!tip]- Solution\n> x halves\n>\n> so x goes to 0\n\nEnd.\n",
            5,
            &[true][..],
            &[false][..],
        ),
        (
            2,
            "Solve\n\n> [!tip]- Solution\n> x halves\n>\n> > [!note]- Limit\n> > so x goes to 0\n\nEnd.\n",
            6,
            &[true],
            &[false, false],
        ),
        (
            3,
            "Solve\n\n> x halves\n>\n> > [!note]- Limit\n> > so x goes to 0\n\nEnd.\n",
            5,
            &[true],
            &[false],
        ),
        // What follows the line in its callout is the answer.
        (
            4,
            "Intro\n\n> [!question]- Why does it cool?\n> The answer is flux.\n\nEnd.\n",
            2,
            &[true],
            &[true],
        ),
        (
            5,
            "Solve\n\n> [!tip]- Solution\n> so x goes to 0\n>\n> The answer is flux.\n\nEnd.\n",
            3,
            &[true],
            &[true],
        ),
        (
            6,
            "Solve\n\n> x halves\n>\n> > [!note]- Limit\n> > so x goes to 0\n> > as asked\n\nEnd.\n",
            5,
            &[true],
            &[true],
        ),
        // Folded callouts that would show it stay as they are.
        (
            7,
            "Solve\n\n> [!tip]- Solution\n> > [!note]- Limit\n> > so x goes to 0\n>\n> The answer.\n\nEnd.\n",
            4,
            &[true],
            &[true],
        ),
    ] {
        close(&mut vault).await;
        vault.write("Note.md", note).await;
        open_at(START + time * 2 * WAIT_SECONDS, &mut vault).await;
        ask(row, "why?", &mut vault);
        reopen_at(START + (time * 2 + 1) * WAIT_SECONDS, &mut vault).await;
        // Away from the line, which is where the cursor was left.
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([Point::zero()..Point::zero()]);
            });
        });
        vault.cx.run_until_parked();
        assert_eq!(is_folded(&mut vault), folded, "{note}");
        press(ToggleSheet, &mut vault);
        for _ in 0..3 {
            vault.cx.update(|window, cx| window.simulate_next_frame(cx));
            draw(vault.cx);
        }
        assert!(has_sheet(&vault), "{note}");
        assert_eq!(is_folded(&mut vault), unfolded, "{note}");
        assert!(question(&mut vault).is_some());
        press(Cancel, &mut vault);
        // It would be asked in the next note as well, which has the same name.
        open_box(row, &mut vault);
        press(editor::actions::Backspace, &mut vault);
        press(menu::Confirm, &mut vault);
    }
}

#[gpui::test]
async fn test_answering_unfolds_the_section_of_the_line(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.fold_ranges(vec![Point::new(0, 9)..Point::new(6, 24)], false, window, cx);
    });
    draw(vault.cx);
    assert!(!display_text(&mut vault).contains("flux"));
    press(ToggleSheet, &mut vault);
    assert!(has_sheet(&vault));
    assert!(display_text(&mut vault).ends_with("So the flux goes to 0."));
}

#[gpui::test]
async fn test_a_question_being_answered_goes_with_the_preview(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    press(ToggleSheet, &mut vault);
    assert!(has_sheet(&vault));
    press(ToggleLivePreview, &mut vault);
    press(ToggleLivePreview, &mut vault);
    assert!(!has_sheet(&vault));
    assert_eq!(question(&mut vault), None, "the answer is uncovered");
}

/// The command is for the question first, a menu is for the line that was clicked.
#[gpui::test]
async fn test_the_menu_covers_below_the_line_that_was_clicked(cx: &mut TestAppContext) {
    let mut vault = open(NOTE, "", cx).await;
    ask(FLUX_ROW, "why?", &mut vault);
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    let line = super::note_menu::place_of("# Cooling", &vault.editor, vault.cx);
    vault
        .cx
        .simulate_mouse_down(line, gpui::MouseButton::Right, gpui::Modifiers::none());
    vault
        .cx
        .simulate_mouse_up(line, gpui::MouseButton::Right, gpui::Modifiers::none());
    draw(vault.cx);
    draw(vault.cx);
    let cover = vault
        .cx
        .debug_bounds("MENU_ITEM-Cover the Page Below")
        .expect("the page can be covered");
    vault
        .cx
        .simulate_click(cover.center(), gpui::Modifiers::none());
    draw(vault.cx);
    assert!(has_sheet(&vault));
    assert!(!display_text(&mut vault).contains("So the flux goes to 0."));
    assert_eq!(position(&mut vault).0.row, 0);
}

#[gpui::test]
async fn ask_me_later_stays_with_the_chosen_row(cx: &mut TestAppContext) {
    use super::reading_behaviour::{frames, press as keys, read, switch};
    cx.update(|cx| {
        cx.set_global(db::AppDatabase::test_new());
        cx.set_global(TestClock(START));
    });
    let text = NOTE.replace("End.", "$$\ny = 6\n$$\n\nEnd.");
    let mut vault = read(cx, &[("Note.md", &text)], "Note.md").await;
    switch(&mut vault);
    let note = vault.editor.clone();
    vault.cx.update(|window, cx| {
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let at = snapshot.anchor_after(Point::new(SECOND_STEP_ROW, 2));
        assert!(crate::reading::choose_row(&note, at..at, window, cx));
    });
    frames(&mut vault);
    let before = position(&mut vault).0;
    keys(&mut vault, "shift-f7");
    let field = vault.cx.debug_bounds(BOX).expect("a question");
    let formulas = vault.cx.read(|cx| crate::page::formulas_on_page(&note, cx));
    assert!(
        field.top() >= formulas[0].picture.bottom(),
        "{field:?} below {:?}",
        formulas[0].picture
    );
    assert!(
        formulas
            .iter()
            .all(|formula| !formula.picture.intersects(&field))
    );
    let row = note.read_with(vault.cx, |note, cx| {
        let line = crate::ask_again::line_to_ask_about(note, cx).expect("the chosen row");
        line.to_point(&note.buffer().read(cx).snapshot(cx)).row
    });
    assert_eq!(row, SECOND_STEP_ROW);
    vault.cx.simulate_input("What changed here?");
    keys(&mut vault, "enter");
    let kept = vault
        .cx
        .debug_bounds("mdlp-question-kept")
        .expect("the day is shown");
    assert!(field.intersects(&kept));
    let due = chrono::DateTime::from_timestamp(START + WAIT_SECONDS, 0)
        .expect("a day")
        .with_timezone(&chrono::Local);
    assert_eq!(
        note.read_with(vault.cx, |note, _| note
            .addon::<LivePreviewAddon>()
            .expect("a note")
            .ask_again
            .kept_words()
            .expect("a date"))
            .as_ref(),
        format!("Kept. It comes back on {}.", due.format("%A, %-d %B"))
    );
    assert_eq!(position(&mut vault).0, before);
    keys(&mut vault, "shift-f7");
    assert!(vault.cx.debug_bounds("mdlp-question-kept").is_none());
    assert!(vault.cx.debug_bounds(BOX).is_some());
    // Confirm without typing. An empty box would delete the question.
    keys(&mut vault, "enter");
    vault
        .cx
        .executor()
        .advance_clock(std::time::Duration::from_secs(5));
    frames(&mut vault);
    assert!(vault.cx.debug_bounds("mdlp-question-kept").is_none());
    assert!(note.read_with(vault.cx, |note, cx| note.opening(cx).is_none()));
    keys(&mut vault, "shift-f7 escape");
    assert!(vault.cx.debug_bounds(BOX).is_none());
    assert!(vault.cx.debug_bounds("mdlp-question-kept").is_none());
    assert!(note.read_with(vault.cx, |note, cx| note.opening(cx).is_none()));
    reopen_at(START + WAIT_SECONDS, &mut vault).await;
    assert_eq!(question(&mut vault).as_deref(), Some("What changed here?"));
}

const KEPT: &str = "mdlp-question-kept";

/// Where the line with `text` is drawn, in the note or in the text of a callout.
fn drawn_line(text: &str, vault: &mut Vault<'_>) -> std::ops::Range<gpui::Pixels> {
    let line = super::reading_behaviour::line_of(vault, text);
    px(line.start)..px(line.end)
}

/// Asks about the chosen row, and looks whether the box and what it says then lie on `others`.
#[track_caller]
fn asks_beside_no_text(others: &[&str], vault: &mut Vault<'_>) {
    use super::reading_behaviour::{frames, press as keys};
    keys(vault, "shift-f7");
    for selector in [BOX, KEPT] {
        let field = vault.cx.debug_bounds(selector).expect(selector);
        for text in others {
            let line = drawn_line(text, vault);
            assert!(
                field.bottom() <= line.start + px(1.) || line.end <= field.top() + px(1.),
                "{selector} at {field:?} lies on {text} at {line:?}"
            );
        }
        if selector == BOX {
            vault.cx.simulate_input("Why?");
            keys(vault, "enter");
        }
    }
    keys(vault, "up");
    frames(vault);
}

fn choose(text: &str, vault: &mut Vault<'_>) {
    let note = vault.editor.clone();
    vault.cx.update(|window, cx| {
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let offset = snapshot.text().find(text).expect("in the note");
        let at = snapshot.anchor_after(MultiBufferOffset(offset));
        assert!(
            crate::reading::choose_row(&note, at..at, window, cx),
            "{text}"
        );
    });
    super::reading_behaviour::frames(vault);
}

async fn open_reading<'a>(note: &str, cx: &'a mut TestAppContext) -> Vault<'a> {
    cx.update(|cx| {
        cx.set_global(db::AppDatabase::test_new());
        cx.set_global(TestClock(START));
    });
    let mut vault = super::reading_behaviour::read(cx, &[("Note.md", note)], "Note.md").await;
    super::reading_behaviour::switch(&mut vault);
    vault
}

#[gpui::test]
async fn test_the_box_covers_nothing_below_a_text_of_several_rows(cx: &mut TestAppContext) {
    let long = "and it is written in many words so that it takes several rows ".repeat(6);
    let note = format!("Above it.\n\nHere $x = 2$ holds {long} to the finish.\n\nBelow it.\n");
    let mut vault = open_reading(&note, cx).await;
    choose("x = 2", &mut vault);
    asks_beside_no_text(
        &["Above it", "x = 2", "to the finish", "Below it"],
        &mut vault,
    );
}

#[gpui::test]
async fn test_the_box_covers_nothing_below_a_row_in_a_callout(cx: &mut TestAppContext) {
    let note = "Above it.\n\n> [!note] Box\n> Here $x = 2$ holds.\n>\n> Then more words.\n>\n> And others.\n\nBelow it.\n";
    let mut vault = open_reading(note, cx).await;
    choose("x = 2", &mut vault);
    asks_beside_no_text(
        &["x = 2", "Then more", "And others", "Below it"],
        &mut vault,
    );
}

#[gpui::test]
async fn test_the_words_after_asking_cover_no_text_without_a_chosen_row(cx: &mut TestAppContext) {
    let note = "Above it.\n\nJust above.\nHere it is.\nJust below.\n\nBelow it.\n";
    let others = [
        "Above it",
        "Just above",
        "Here it is",
        "Just below",
        "Below it",
    ];
    let mut vault = open_reading(note, cx).await;
    asks_beside_no_text(&others, &mut vault);
    super::reading_behaviour::switch(&mut vault);
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(3, 2)..Point::new(3, 2)]);
        });
    });
    super::reading_behaviour::frames(&mut vault);
    asks_beside_no_text(&others, &mut vault);
}

/// Not after the row of it that the cursor is in.
#[gpui::test]
async fn test_the_box_stands_after_the_whole_paragraph(cx: &mut TestAppContext) {
    let long = "and it is written in many words so that it takes several rows ".repeat(4);
    let note = format!(
        "Above it.\n\n1. Here it begins {long} to the finish.\n   And one line more.\n2. Below it.\n"
    );
    let mut vault = open_reading(&note, cx).await;
    vault
        .editor
        .update(vault.cx, |editor, _| editor.set_soft_wrap());
    for _ in 0..2 {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([Point::new(2, 5)..Point::new(2, 5)]);
            });
        });
        super::reading_behaviour::frames(&mut vault);
        super::reading_behaviour::press(&mut vault, "shift-f7");
        let field = vault.cx.debug_bounds(BOX).expect("a box");
        let first = drawn_line("Here it begins", &mut vault);
        let end = drawn_line("to the finish", &mut vault);
        let last = drawn_line("And one line more", &mut vault);
        let next = drawn_line("Below it", &mut vault);
        assert!(
            last.end <= field.top() + px(1.) && field.bottom() <= next.start + px(1.),
            "{field:?} after {first:?}, {end:?}, {last:?}, before {next:?}"
        );
        assert!(field.top() - last.end < (last.end - last.start) * 2.);
        assert!(
            end.start - first.end > px(20.),
            "it takes several rows: {first:?} to {end:?}"
        );
        super::reading_behaviour::press(&mut vault, "escape");
        super::reading_behaviour::switch(&mut vault);
    }
}

#[gpui::test]
async fn test_escape_from_the_box_at_the_foot_leaves_the_page_where_it_was(
    cx: &mut TestAppContext,
) {
    use super::reading_behaviour::press as keys;
    let note = (0..40)
        .map(|index| format!("In line{index:03} it is $x_{{{index}}}$.\n\n"))
        .collect::<String>();
    let mut vault = open_reading(&note, cx).await;
    keys(&mut vault, "shift-tab");
    let before = position(&mut vault).1;
    keys(&mut vault, "shift-f7");
    assert!(position(&mut vault).1 > before, "the box needs the room");
    keys(&mut vault, "escape");
    assert_eq!(position(&mut vault).1, before);
}

#[test]
fn an_edited_line_stays_with_its_exercise_when_another_one_reads_as_it_did() {
    let question = asked("The pressure is zero.", "Given", "## First", 2);
    let text = "## First\nGiven\nThe pressure is low.\n\n## Second\nGiven\nThe pressure is zero.\n";
    assert_eq!(place_of(text, &question), Some((2, true)));
    // Something was written above it as well.
    let below = format!("A word before.\n\n{text}");
    assert_eq!(place_of(&below, &question), Some((4, true)));
}

/// What was typed is there again after a click beside the box, on its own line only. Escape and
/// Enter are done with it.
#[gpui::test]
async fn typed_words_outlast_a_click_beside_the_box(cx: &mut TestAppContext) {
    use super::reading_behaviour::{frames, press as keys};
    fn typed(vault: &mut Vault<'_>) -> String {
        vault.cx.update(|_, cx| {
            let workspace = vault.editor.read(cx).workspace().expect("a workspace");
            let question = workspace
                .read(cx)
                .active_modal::<crate::ask_again::QuestionBox>(cx);
            question.expect("the box").read(cx).input.read(cx).text(cx)
        })
    }
    fn click_beside(vault: &mut Vault<'_>) {
        let field = vault.cx.debug_bounds(BOX).expect("the box");
        let beside = field.bottom_right() + gpui::point(px(40.), px(40.));
        vault.cx.simulate_click(beside, gpui::Modifiers::default());
        frames(vault);
        assert_eq!(vault.cx.debug_bounds(BOX), None);
    }
    let mut vault = open_reading("Above it.\n\nHere $x = 2$ is.\n\nBelow $b = 3$ is.\n", cx).await;
    choose("x = 2", &mut vault);
    keys(&mut vault, "shift-f7");
    vault.cx.simulate_input("Why is it");
    click_beside(&mut vault);

    choose("b = 3", &mut vault);
    keys(&mut vault, "shift-f7");
    assert_eq!(typed(&mut vault), "", "another line");
    click_beside(&mut vault);

    choose("x = 2", &mut vault);
    keys(&mut vault, "shift-f7");
    assert_eq!(typed(&mut vault), "Why is it");
    vault.cx.simulate_input(" here?");
    assert_eq!(typed(&mut vault), "Why is it here?", "one goes on writing");
    keys(&mut vault, "escape");
    choose("x = 2", &mut vault);
    keys(&mut vault, "shift-f7");
    assert_eq!(typed(&mut vault), "", "Escape gives it up");

    vault.cx.simulate_input("Why?");
    keys(&mut vault, "enter");
    keys(&mut vault, "shift-f7");
    assert_eq!(typed(&mut vault), "Why?", "it was saved");
    vault.cx.simulate_input("How?");
    click_beside(&mut vault);
    choose("x = 2", &mut vault);
    keys(&mut vault, "shift-f7");
    assert_eq!(typed(&mut vault), "How?", "newer than what was saved");
}

/// A picture of a formula ends right where its lowest sign does.
#[gpui::test]
async fn the_box_keeps_away_from_the_foot_of_a_formula(cx: &mut TestAppContext) {
    let note = "Above it.\n\n$$y = \\frac{4}{5}$$\n\nBelow it.\n";
    let mut vault = open_reading(note, cx).await;
    choose("frac", &mut vault);
    super::reading_behaviour::press(&mut vault, "shift-f7");
    let field = vault.cx.debug_bounds(BOX).expect("a box");
    let editor = vault.editor.clone();
    let formula = vault
        .cx
        .update(|_, cx| crate::page::formulas_on_page(&editor, cx)[0].picture);
    assert!(
        field.top() >= formula.bottom() + px(6.),
        "{field:?} under {formula:?}"
    );
    let next = drawn_line("Below it", &mut vault);
    assert!(field.bottom() < next.start);
}
