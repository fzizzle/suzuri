//! Wherever the app takes me, I arrive with a cursor and nothing marked. The first letter that I
//! type is added, where I see it, and takes nothing away.

use std::path::Path;

use gpui::Modifiers;
use language::Point;
use markdown_live_preview::reading::is_reading;
use multi_buffer::MultiBufferRow;
use outline_panel::OutlinePanel;
use workspace::GoBack;

use super::asked_later::{now_due, questions};
use super::*;

const FOLDED: &str = "a folded part";

/// What stands first under the heading. The word is nowhere else in the note.
const KINDS: &[(&str, &str)] = &[
    ("words", "Yttrium is a metal. ^place"),
    (
        "a folded box",
        "> [!info]- Given values\n> ### Metals\n> Yttrium is a metal. ^place",
    ),
    (
        "an open box",
        "> [!info] Given values\n> ### Metals\n> Yttrium is a metal. ^place",
    ),
    ("a quote", "> Yttrium is a metal.\n> So is tin. ^place"),
    (
        "a table",
        "| Metal | Mass |\n| --- | --- |\n| Yttrium | 89 |\n\n^place",
    ),
    ("a picture", "![Yttrium](rose.svg)\n\n^place"),
    ("a formula", "$$\nYttrium = 89 + x\n$$\n\n^place"),
    ("an embedded note", "![[other|Yttrium]]\n\n^place"),
    (FOLDED, "Yttrium is a metal. ^place"),
];

/// The line finds the words that a page has as text.
const NOT_SEARCHED: &[&str] = &["a picture", "a formula", "an embedded note"];

const WAYS: &[&str] = &[
    "the line, a word",
    "the line, a heading",
    "a link to the heading",
    "a link to the block",
    "the outline",
    "a kept question",
    "going back",
    "an undo",
    "an exam ended",
    "the stand put away",
];

const LETTER: &str = "ž";
const WORD: &str = "Yttrium";
const DRAWING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="90"></svg>"#;

fn note_with(block: &str) -> String {
    let lines = "A line of the note.\n\n".repeat(40);
    format!(
        "# Barrel\n\nTo [[#Step 2]] here.\n\nTo [[#^place|the wanted block]] here.\n\n{lines}## Step 2\n\n{block}\n\n\
         ## Step 3\n\n{lines}The end.\n"
    )
}

impl Desk {
    fn follows_link(&mut self, line: &str) {
        self.select(&[0..0]);
        self.settle(300);
        let at = on_words(line, self);
        let modifiers = self.cx.update(|_, cx| Modifiers::secondary_key(cx));
        self.cx.simulate_click(at, modifiers);
    }

    /// Folds what is under the heading, as a passage that I have marked.
    fn folds_the_step(&mut self, note: &str) {
        let row = |words: &str| note[..note.find(words).unwrap()].matches('\n').count() as u32;
        let (from, to) = (row("## Step 2"), row("## Step 3") - 2);
        let end = note.lines().nth(to as usize).unwrap().len() as u32;
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            let part = Point::new(from, "## Step 2".len() as u32)..Point::new(to, end);
            editor.fold_ranges(vec![part], false, window, cx);
        });
        self.settle(300);
    }

    fn paints(&mut self, words: &str) -> bool {
        let page = self
            .editor
            .read_with(&self.cx, |editor, _| editor.last_bounds().copied());
        let page = page.unwrap();
        let painted = self.cx.update(|window, _| window.painted_text());
        painted
            .iter()
            .any(|(bounds, text, _)| text.contains(words) && page.contains(&bounds.center()))
    }
}

async fn arrive(way: &str, desk: &mut Desk, note: &str, is_folded: bool, cx: &mut TestAppContext) {
    let place = note.find(WORD).unwrap();
    let end = note.len();
    let fold = |desk: &mut Desk| {
        if is_folded {
            desk.folds_the_step(note);
        }
    };
    match way {
        "a kept question" => {
            desk.ask_at(place);
            desk.types("Why?");
            desk.presses("enter");
            now_due(&questions(desk), None).await;
            // It is asked when the note is opened again.
            let again = Desk::reopen(desk.fs.clone(), path!("/notes"), "note.md", cx).await;
            std::mem::replace(desk, again).closes();
            desk.settle(3000);
        }
        "going back" | "an undo" => {
            desk.select(&[place..place]);
            desk.settle(300);
            if way == "an undo" {
                desk.cx.simulate_input("x");
                desk.settle(300);
            }
            desk.select(&[end..end]);
        }
        "an exam ended" | "the stand put away" => {
            desk.select(&[place..place]);
            desk.settle(300);
        }
        _ => {}
    }
    fold(desk);
    match way {
        "the line, a word" | "the line, a heading" => {
            desk.one_key("ctrl-p");
            desk.pause(700);
            let typed = if way == "the line, a word" {
                WORD
            } else {
                "step 2"
            };
            desk.cx.simulate_input(typed);
            desk.pause(700);
            desk.one_key("enter");
        }
        "a link to the heading" => desk.follows_link("To [[#Step 2]]"),
        "a link to the block" => desk.follows_link("To [[#^place"),
        "the outline" => {
            let window = desk.cx.update(|window, cx| window.to_async(cx));
            let panel = OutlinePanel::load(desk.workspace.downgrade(), window).await;
            desk.workspace
                .update_in(&mut desk.cx, |workspace, window, cx| {
                    workspace.add_panel(panel.unwrap(), window, cx);
                    workspace.toggle_panel_focus::<OutlinePanel>(window, cx);
                });
            desk.pause(2000);
            // A heading inside of the box has an entry of its own.
            let wanted = if note.contains("### Metals") {
                "Metals"
            } else {
                "Step 2"
            };
            let page = desk
                .editor
                .read_with(&desk.cx, |editor, _| *editor.last_bounds().unwrap());
            let painted = desk.cx.update(|window, _| window.painted_text());
            let entry = painted.iter().find(|(bounds, text, _)| {
                text.contains(wanted) && !page.contains(&bounds.center())
            });
            let at = entry.expect("the entry of the outline").0.center();
            desk.cx.simulate_click(at, Default::default());
            desk.pause(300);
            let note = desk.editor.clone();
            desk.cx
                .update(|window, cx| window.focus(&note.focus_handle(cx), cx));
        }
        "a kept question" => {
            desk.settle(500);
            desk.press_field("mdlp-question-strip");
        }
        "going back" => desk.cx.dispatch_action(GoBack),
        "an undo" => desk.one_key("ctrl-z"),
        "an exam ended" | "the stand put away" => {
            desk.does(ToggleReadingMode);
            if way == "an exam ended" {
                desk.does(suzuri_clock::AnExam);
                desk.one_key("enter");
            } else {
                desk.one_key("f9");
            }
            desk.pause(1000);
            for _ in 0..3 {
                desk.one_key("escape");
                desk.pause(500);
            }
            if desk
                .editor
                .read_with(&desk.cx, |editor, _| is_reading(editor))
            {
                desk.does(ToggleReadingMode);
            }
        }
        _ => unreachable!(),
    }
    desk.pause(2000);
}

#[gpui::test]
async fn one_letter_after_an_arrival_takes_nothing_away(cx: &mut TestAppContext) {
    init(false, cx);
    cx.update(outline_panel::init);
    let mut wrong = Vec::new();
    for (kind, block) in KINDS {
        let is_folded = *kind == FOLDED;
        let note = note_with(block);
        let step = note.find("## Step 2").unwrap()..note.find("## Step 3").unwrap();
        // In a folded part the other ways to write take no more away than a letter does.
        let entries: &[_] = if is_folded {
            &["", "ctrl-v", "enter", "backspace"]
        } else {
            &[""]
        };
        for (way, key) in WAYS
            .iter()
            .flat_map(|way| entries.iter().map(move |key| (way, key)))
        {
            if *way == "the line, a word" && NOT_SEARCHED.contains(kind) {
                continue;
            }
            let mut desk = open_note(&note, cx, Desk::settle).await;
            for (name, text) in [("rose.svg", DRAWING), ("other.md", "What is said of it.\n")] {
                let path = Path::new(path!("/notes")).join(name);
                desk.fs.insert_file(path, text.into()).await;
            }
            desk.settle(3000);
            arrive(way, &mut desk, &note, is_folded, cx).await;
            let (text, marked) = text_and_selections(&desk.editor.clone(), &mut desk.cx);
            desk.comes_to_the_front();
            if key.is_empty() {
                desk.cx.simulate_input(LETTER);
            } else {
                desk.cx
                    .write_to_clipboard(ClipboardItem::new_string(LETTER.into()));
                desk.one_key(key);
            }
            desk.settle(500);
            let (written, _) = text_and_selections(&desk.editor.clone(), &mut desk.cx);
            // A letter beside a table gets a line of its own.
            let words = |text: &str| {
                text.replace(LETTER, "")
                    .split_whitespace()
                    .collect::<String>()
            };
            let count = |text: &str| text.chars().count();
            // A cursor at the heading has no reason to open what is under it.
            let is_in_step = marked[0].start >= note.find(WORD).unwrap();
            let here = if is_in_step { "metal" } else { "Step 2" };
            let (is_whole, is_done, seen) = match *key {
                "enter" => (
                    words(&written) == words(&note),
                    written.lines().count() > note.lines().count(),
                    here,
                ),
                "backspace" => (true, count(&written) + 1 == count(&note), here),
                _ => (
                    words(&written) == words(&note),
                    written.contains(LETTER),
                    LETTER,
                ),
            };
            let checks = [
                (
                    "nothing is marked",
                    marked.len() == 1 && marked[0].is_empty(),
                ),
                ("I am at the step", step.contains(&marked[0].start)),
                ("the note is as it was", text == note),
                ("all its words are there", is_whole),
                ("the key has written", is_done),
                ("I see it", desk.paints(seen)),
            ];
            let not = checks
                .iter()
                .filter(|(_, holds)| !holds)
                .map(|(rule, _)| *rule);
            let not = not.collect::<Vec<_>>();
            if !not.is_empty() {
                let marked = marked.iter().map(|range| &text[range.clone()]);
                let marked = marked.collect::<Vec<_>>();
                wrong.push(format!(
                    "{kind}, {way}, {key:?}: not {not:?}; marked {marked:?}"
                ));
            }
            desk.closes();
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A folded part is moved and copied as the one line that it is, also when the cursor is in it, and
/// what changes at another place leaves it closed. Nothing is marked after any of this, or the next
/// letter would take it away.
#[gpui::test]
async fn a_folded_part_is_moved_as_one_line(cx: &mut TestAppContext) {
    init(false, cx);
    let note = note_with("Yttrium is a metal.");
    let part = "## Step 2\n\nYttrium is a metal.\n";
    let mut wrong = Vec::new();
    for (is_inside, words) in [(false, "Step 2\n"), (true, WORD)] {
        for (what, copies) in [
            ("alt-up", 1),
            ("alt-down", 1),
            ("ctrl-alt-shift-up", 2),
            ("ctrl-alt-shift-down", 2),
            ("another program", 1),
            ("ctrl-z", 1),
        ] {
            let mut desk = open_note(&note, cx, Desk::settle).await;
            desk.select(&[2..2]);
            desk.cx.simulate_input("x");
            desk.settle(300);
            let place = note.find(words).unwrap() + 1;
            desk.select(&[place..place]);
            desk.comes_to_the_front();
            if what == "another program" {
                desk.one_key("ctrl-s");
                desk.settle(500);
            }
            let text = page(&desk.editor, &desk.cx);
            desk.folds_the_step(&text);
            if what == "another program" {
                let changed = text.replace("The end.", "The very end.");
                desk.comes_in(&changed).await;
                wait(SETTLED, &desk.cx);
            } else {
                desk.one_key(what);
            }
            desk.settle(500);
            let (written, marked) = text_and_selections(&desk.editor.clone(), &mut desk.cx);
            // The copy of a part is open, as anywhere in the editor.
            let is_closed = desk.editor.update(&mut desk.cx, |editor, cx| {
                let map = editor.display_snapshot(cx);
                let mut rows = written.lines().zip(0..);
                rows.any(|(line, row)| {
                    line.contains(WORD) && map.is_line_folded(MultiBufferRow(row))
                })
            });
            let checks = [
                ("it has changed the note", written != text),
                ("it is whole", written.matches(part).count() == copies),
                ("it is closed", is_closed),
                (
                    "nothing is marked",
                    marked.iter().all(|range| range.is_empty()),
                ),
            ];
            let not = checks.iter().filter(|(_, holds)| !holds);
            let not = not.map(|(rule, _)| *rule).collect::<Vec<_>>();
            if !not.is_empty() {
                wrong.push(format!("{what}, inside {is_inside}: not {not:?}"));
            }
            desk.closes();
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Keys that delete from a cursor. A Mac has one for each of them.
const DELETING: &[&str] = &[
    "editor::Backspace",
    "editor::Delete",
    "editor::DeleteToPreviousWordStart",
    "editor::DeleteToPreviousSubwordStart",
    "editor::DeleteToNextWordEnd",
    "editor::DeleteToNextSubwordEnd",
    "editor::DeleteToBeginningOfLine",
    "editor::DeleteToEndOfLine",
    "editor::CutToEndOfLine",
    "editor::KillRingCut",
];

/// What I closed I do not see go. From a cursor on its line a key deletes what it does in the open
/// note, and only a part that I have marked goes whole.
#[gpui::test]
async fn a_key_deletes_no_closed_part(cx: &mut TestAppContext) {
    init(false, cx);
    let mut wrong = Vec::new();
    for (part, is_a_list) in [
        ("- Step 2\n  - Yttrium is a metal.\n  - So is tin.", true),
        ("The Step 2\n\nYttrium is a metal.\n\nSo is tin.", false),
    ] {
        let lines = "A line of the note.\n\n".repeat(3);
        let note = format!("# Barrel\n\n{lines}{part}\n\n{lines}The end.\n");
        let title = note.find("Step 2").unwrap();
        let dots = title + "Step 2".len();
        let end = note.find("So is tin.").unwrap() + "So is tin.".len();
        let mut desk = open_note(&note, cx, Desk::settle).await;
        desk.comes_to_the_front();
        for command in DELETING {
            for place in [title..title, dots..dots, end..end, title..end] {
                let left = [false, true].map(|is_closed| {
                    desk.does(editor::actions::UnfoldAll);
                    desk.start_again(&note, &[dots..end]);
                    if is_closed && is_a_list {
                        desk.select(&[title..title]);
                        desk.does(editor::actions::Fold);
                    } else if is_closed {
                        desk.does(editor::actions::FoldSelectedRanges);
                    }
                    let is_folded = desk.editor.update(&mut desk.cx, |editor, cx| {
                        let row = note[..end].matches('\n').count() as u32;
                        let map = editor.display_snapshot(cx);
                        map.is_line_folded(MultiBufferRow(row))
                    });
                    if is_folded != is_closed {
                        wrong.push(format!("{part:?} is closed: {is_folded}"));
                    }
                    desk.select(std::slice::from_ref(&place));
                    desk.cx.update(|window, cx| {
                        let command = cx.build_action(command, None).unwrap();
                        window.dispatch_action(command, cx)
                    });
                    desk.pause(200);
                    page(&desk.editor, &desk.cx)
                });
                if left[0] == note {
                    wrong.push(format!("{command} at {place:?} does nothing"));
                }
                if left[0] != left[1] {
                    let gone = left.map(|text| note.len() - text.len());
                    wrong.push(format!(
                        "{command} at {place:?}, end {end}: {gone:?} gone, open and closed"
                    ));
                }
            }
        }
        // The key and the click that end a line leave the cursor behind the dots.
        for way in ["the key", "a click"] {
            desk.does(editor::actions::UnfoldAll);
            desk.start_again(&note, &[title..title]);
            if is_a_list {
                desk.does(editor::actions::Fold);
            } else {
                desk.select(&[dots..end]);
                desk.does(editor::actions::FoldSelectedRanges);
                desk.select(&[title..title]);
            }
            if way == "the key" {
                desk.one_key("end");
            } else {
                let at = on_words("Step 2", &mut desk) + gpui::point(px(500.), px(0.));
                desk.cx.simulate_click(at, Default::default());
            }
            desk.pause(200);
            let (_, marked) = text_and_selections(&desk.editor.clone(), &mut desk.cx);
            if marked != [end..end] {
                wrong.push(format!(
                    "{way} arrives at {marked:?}, dots {dots}, end {end}"
                ));
            }
        }
        desk.closes();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
