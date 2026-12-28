use super::super::*;

const NOTE: &str = "Before.\n  Alpha Fish 42\n    beta Pond\nAfter.\n\n| x | y |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n\nEnd.\n";

#[gpui::test]
async fn a_citation_lands_where_a_letter_does(cx: &mut TestAppContext) {
    init(false, cx);
    cx.update(citations::init);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/notes"),
        json!({
            "pond.md": NOTE,
            "refs": {"refs.bib": "@book{rod, title = {Rods}, date = {2024}}\n"},
        }),
    )
    .await;
    let mut desk = Desk::undrawn(fs, path!("/notes"), "pond.md", cx).await;
    desk.cx.update(|window, _| window.activate_window());
    desk.settle(400);

    let mut faults = Vec::new();
    for cells in [false, true] {
        desk.reset_field_note(NOTE);
        let at = NOTE.find("End.").unwrap();
        desk.select(&[at..at]);
        select_table(&mut desk, cells);
        choose_citation(&mut desk);
        let seen = desk.see();
        if cells {
            if seen.field.as_ref().map(|field| field.0.as_str()) != Some("[@rod]") {
                faults.push(format!("cells: {seen:?}"));
            }
            desk.one_key("enter");
            let text = desk.see().text;
            if text != NOTE.replace("| 3 | 4 |", "| [@rod] |  |") {
                faults.push(format!("citation outside the selected cells: {text:?}"));
            }
        } else if seen.text != NOTE {
            faults.push(format!("row: {seen:?}"));
        }
    }

    desk.reset_field_note(NOTE);
    let at = NOTE.find("End.").unwrap();
    desk.select(&[at..at]);
    choose_citation(&mut desk);
    assert_eq!(desk.see().text, NOTE.replace("End.", "[@rod]End."));
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

fn choose_citation(desk: &mut Desk) {
    desk.cx.dispatch_action(citations::InsertCitation);
    desk.settle(250);
    assert!(desk.seen().contexts.contains("CitationPicker"));
    desk.one_key("enter");
    desk.settle(400);
    assert!(!desk.seen().contexts.contains("CitationPicker"));
}

#[gpui::test]
async fn study_shortcuts_land_at_the_selected_table(cx: &mut TestAppContext) {
    init(false, cx);
    let mut desk = open_in(NOTE, "pond.md", cx, Desk::settle).await;
    let mut faults = Vec::new();
    let note_cursor = NOTE.find("After.").unwrap();
    let table_cursor = NOTE.find("| x |").unwrap();
    let covered_row = NOTE.lines().position(|line| line == "End.").unwrap() as u32;

    for cells in [false, true] {
        desk.reset_field_note(NOTE);
        desk.select(&[note_cursor..note_cursor]);
        select_table(&mut desk, cells);
        desk.one_key("f7");
        let seen = desk.see();
        if seen.covered != Some(covered_row) || seen.text != NOTE {
            faults.push(format!("F7, cells={cells}: {seen:?}"));
        }
        desk.one_key("f7");
        assert!(desk.see().covered.is_none());

        desk.select(&[note_cursor..note_cursor]);
        select_table(&mut desk, cells);
        desk.one_key("shift-f7");
        desk.settle(300);
        assert!(desk.cx.debug_bounds("mdlp-question-box").is_some());
        desk.cx.simulate_input("Why these numbers?");
        desk.one_key("enter");
        desk.settle(600);
        desk.select(&[table_cursor..table_cursor]);
        desk.one_key("shift-f7");
        let seen = desk.see();
        if seen.field.as_ref().map(|field| field.0.as_str()) != Some("Why these numbers?") {
            faults.push(format!("Shift+F7, cells={cells}: {seen:?}"));
        }
        desk.one_key("escape");
        desk.settle(300);
        // Clear the question before exercising the next way of selecting the table.
        desk.one_key("shift-f7");
        desk.settle(300);
        desk.one_key("ctrl-a");
        desk.one_key("backspace");
        desk.one_key("enter");
        desk.settle(400);
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
