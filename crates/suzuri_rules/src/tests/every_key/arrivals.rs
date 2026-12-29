//! Wherever the app takes me, I arrive with a cursor and nothing marked. The first letter that I
//! type is added, where I see it, and takes nothing away.

use std::{ops::Range, path::Path};

use gpui::Modifiers;
use language::Point;
use markdown_live_preview::{LayerOwner, has_page_layer, reading::is_reading};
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

/// The ways that end an exam or put the stand away.
const ENDS: &[&str] = &[
    "an exam ended",
    "the stand put away",
    "the stand, the cursor moved",
    "a click, an exam ended",
];

const WAYS: &[&str] = &[
    "a click, an exam ended",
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
    "the stand, the cursor moved",
];

const LETTER: &str = "ž";
const WORD: &str = "Yttrium";
const DRAWING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="90"></svg>"#;

fn note_with(block: &str) -> String {
    // The question is what the exam asks: without one no exam begins, and the table checks nothing.
    let lines = "A line of the note.\n\n".repeat(40);
    format!(
        "# Barrel\n\nTo [[#Step 2]] here.\n\nTo [[#^place|the wanted block]] here.\n\n{lines}## Step 2\n\n{block}\n\n\
         ## Step 3\n\n{lines}The end.\n\n## Question 1\n\nHow fast does the level fall?\n\n1. Find the speed.\n2. Find the level.\n\n**Answer.** It is low.\n"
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

/// What the reader had of the note while the way was done.
#[derive(Default)]
struct Arrival {
    /// Marked before the exam or the stand.
    before: Vec<Range<usize>>,
    /// Marked right after the last Escape, while the note is read.
    read: Option<Vec<Range<usize>>>,
    /// Marked right after going back to writing, before any pause.
    writing: Option<Vec<Range<usize>>>,
    /// What did not happen.
    missed: Vec<&'static str>,
    /// How many Escapes it took to end the exam or to put the stand away.
    presses: usize,
}

async fn arrive(
    way: &str,
    desk: &mut Desk,
    note: &str,
    is_folded: bool,
    cx: &mut TestAppContext,
) -> Arrival {
    let place = note.find(WORD).unwrap();
    let mut arrival = Arrival::default();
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
        "a click, an exam ended" => {
            // The cursor brings the block into sight, as a student's would.
            desk.select(&[place..place]);
            desk.settle(300);
            desk.does(ToggleReadingMode);
            desk.settle(300);
            let at = if note.contains("$$") {
                let editor = desk.editor.clone();
                desk.cx
                    .update(|_, cx| markdown_live_preview::formulas_on_page(&editor, cx))
                    .first()
                    .expect("the formula is on the page")
                    .picture
                    .center()
            } else {
                let painted = desk.cx.update(|window, _| window.painted_text());
                let bounds = painted
                    .iter()
                    .find(|(_, text, _)| text.contains(WORD))
                    .expect("the word is on the page")
                    .0;
                gpui::point(bounds.left() + gpui::px(12.), bounds.center().y)
            };
            desk.cx.simulate_click(at, Modifiers::default());
            desk.settle(300);
            arrival.before = text_and_selections(&desk.editor.clone(), &mut desk.cx).1;
        }
        "an exam ended" | "the stand put away" | "the stand, the cursor moved" => {
            desk.select(&[place..place]);
            desk.settle(300);
            arrival.before = text_and_selections(&desk.editor.clone(), &mut desk.cx).1;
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
        "a click, an exam ended"
        | "an exam ended"
        | "the stand put away"
        | "the stand, the cursor moved" => {
            if !way.starts_with("a click") {
                desk.does(ToggleReadingMode);
            }
            if way.ends_with("an exam ended") {
                desk.does(suzuri_clock::AnExam);
                desk.one_key("enter");
            } else {
                desk.one_key("f9");
            }
            desk.pause(1000);
            let is_under_way = |desk: &mut Desk| {
                desk.editor
                    .read_with(&desk.cx, |editor, _| suzuri_clock::is_under_way(editor))
            };
            let is_stand_open = |desk: &mut Desk| {
                desk.editor.read_with(&desk.cx, |editor, _| {
                    has_page_layer(editor, LayerOwner::Stand)
                })
            };
            if way.ends_with("an exam ended") && !is_under_way(desk) {
                arrival.missed.push("the exam did not begin");
            }
            if way.starts_with("the stand") && !is_stand_open(desk) {
                arrival.missed.push("the stand did not open");
            }
            if way == "the stand, the cursor moved" {
                // alt-left takes the cursor from where it was, under the stand, to the top.
                let (_, kept) = text_and_selections(&desk.editor.clone(), &mut desk.cx);
                desk.one_key("alt-left");
                desk.pause(300);
                let (_, moved) = text_and_selections(&desk.editor.clone(), &mut desk.cx);
                if moved == kept {
                    arrival.missed.push("the cursor did not move");
                }
            }
            let is_going = |desk: &mut Desk| {
                if way.ends_with("an exam ended") {
                    is_under_way(desk)
                } else {
                    is_stand_open(desk)
                }
            };
            let mut is_still = is_going(desk);
            while is_still && arrival.presses < 5 {
                desk.one_key("escape");
                arrival.presses += 1;
                // The stand fades for a moment before it is taken off, so it is asked after that.
                desk.pause(500);
                is_still = is_going(desk);
            }
            if is_still {
                arrival.missed.push(if way.ends_with("an exam ended") {
                    "the exam did not end"
                } else {
                    "the stand was not put away"
                });
            }
            arrival.read = Some(text_and_selections(&desk.editor.clone(), &mut desk.cx).1);
            if desk
                .editor
                .read_with(&desk.cx, |editor, _| is_reading(editor))
            {
                desk.does(ToggleReadingMode);
            }
            arrival.writing = Some(text_and_selections(&desk.editor.clone(), &mut desk.cx).1);
        }
        _ => unreachable!(),
    }
    desk.pause(2000);
    arrival
}

/// The words of a text, without the letter that was typed.
fn words_of(text: &str) -> String {
    text.replace(LETTER, "").split_whitespace().collect()
}

/// The first words of the note that the text has not got.
fn missing(note: &str, written: &str) -> String {
    let (note, written) = (words_of(note), words_of(written));
    let at = note
        .chars()
        .zip(written.chars())
        .take_while(|(a, b)| a == b)
        .count();
    note.chars().skip(at).take(30).collect()
}

/// The text under each range.
fn shown(text: &str, ranges: &[Range<usize>]) -> Vec<String> {
    ranges
        .iter()
        .map(|range| text.get(range.clone()).unwrap_or("?").to_string())
        .collect()
}

#[gpui::test]
async fn one_letter_after_an_arrival_takes_nothing_away(cx: &mut TestAppContext) {
    init(false, cx);
    cx.update(outline_panel::init);
    let mut wrong = Vec::new();
    let mut report = Vec::new();
    for (kind, block) in KINDS {
        let is_folded = *kind == FOLDED;
        let note = note_with(block);
        let step = note.find("## Step 2").unwrap()..note.find("## Step 3").unwrap();
        // In a folded part the other ways to write take no more away than a letter does.
        let entries: &[&str] = if is_folded {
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
            if way.starts_with("a click") && !["a formula", "an open box"].contains(kind) {
                continue;
            }
            let mut desk = open_note(&note, cx, Desk::settle).await;
            for (name, text) in [("rose.svg", DRAWING), ("other.md", "What is said of it.\n")] {
                let path = Path::new(path!("/notes")).join(name);
                desk.fs.insert_file(path, text.into()).await;
            }
            desk.settle(3000);
            let arrival = arrive(way, &mut desk, &note, is_folded, cx).await;
            for problem in &arrival.missed {
                wrong.push(format!("{kind}, {way}: {problem}"));
            }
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
            if *way == "the stand, the cursor moved" && key.is_empty() {
                let at = note.find(WORD).unwrap();
                if marked != vec![at..at] {
                    wrong.push(format!(
                        "{kind}, {way}: the cursor is not back: {marked:?}, expected [{at}..{at}]"
                    ));
                }
                if !written.contains(&format!("{LETTER}{WORD}")) {
                    wrong.push(format!("{kind}, {way}: the letter is not before the word"));
                }
            }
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
            let mut checks = vec![
                (
                    "nothing is marked",
                    marked.len() == 1 && marked[0].is_empty(),
                ),
                ("I am at the step", step.contains(&marked[0].start)),
                ("the note is as it was", text == note),
                ("all its words are there", is_whole),
                ("the key has written", is_done),
            ];
            // In a folded part Enter moves the line below it, which is not seen where it is drawn.
            if !(is_folded && *key == "enter") {
                checks.push(("I see it", desk.paints(seen)));
            }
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
            if ENDS.contains(way) {
                let before = shown(&note, &arrival.before);
                let read = arrival
                    .read
                    .as_ref()
                    .map_or_else(Vec::new, |ranges| shown(&note, ranges));
                let writing = arrival
                    .writing
                    .as_ref()
                    .map_or_else(Vec::new, |ranges| shown(&text, ranges));
                if read.iter().any(|mark| !mark.is_empty()) {
                    wrong.push(format!("{kind}, {way}: marked while I read: {read:?}"));
                }
                let label = if words(&written) == words(&note) {
                    "nothing gone".to_string()
                } else if *key == "backspace" {
                    "one character gone with the key".to_string()
                } else {
                    format!("words go: {:?}", missing(&note, &written))
                };
                report.push(format!(
                    "{kind}, {way}, {key:?}, {} Escapes: before {before:?}; read {read:?}; \
                     writing {writing:?}; {label}",
                    arrival.presses
                ));
                // Ctrl+Z after the letter gives the folded part back.
                if is_folded && key.is_empty() {
                    desk.one_key("ctrl-z");
                    desk.settle(500);
                    let (undone, _) = text_and_selections(&desk.editor.clone(), &mut desk.cx);
                    if undone != note {
                        wrong.push(format!("{kind}, {way}: ctrl-z does not give the note back"));
                    }
                }
            }
            desk.closes();
        }
    }
    assert!(
        wrong.is_empty(),
        "{}\n{}",
        wrong.join("\n"),
        report.join("\n")
    );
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
