//! Rule 13: what is covered shows nowhere, and what is allowed shows, once.
//!
//! One made-up note, each of its words in one place only. A cell lays a cover, goes to a place
//! where text comes out, and counts the words there. Without a cover every place shows its words,
//! which is the proof that its reader can see them.

use std::{path::Path, sync::Arc, time::SystemTime};

use editor::{Editor, MultiBufferOffset};
use gpui::{
    Action, AppContext as _, Bounds, Entity, KeyDownEvent, Keystroke, Modifiers, MouseButton,
    Pixels, Point, SharedString, TestAppContext, point,
};
use markdown_live_preview::{formulas_on_page, lay_sheet, reading::ToggleReadingMode};
use project::{FakeFs, Fs as _};
use serde_json::json;
use strum::{EnumIter, IntoEnumIterator as _};
use util::{path, rel_path::rel_path};
use workspace::SplitRight;

use super::{desk::Desk, every_key};

/// Above every cover: `almond`, `walnut` and `mango`. Under it: `quasar` and `quince`.
const NOTE: &str = "\
# A rod

## Exercise 1: the almond

Here $u$ is the walnut, and $b$ is known.

$$
\\begin{aligned}
u + a &= b \\\\
u &= b - a \\\\
u c &= (b - a) c
\\end{aligned}
$$

Then take the mango.

1. Find the stress.

## Solution

### Step 1: Stress

Here $c$ is the quasar, as $a$ was.

#### The quince

$$
s = c L
$$
";

/// What the card and a look say of the signs, and how one row of the formula comes from the next.
const STUDY: &str = r#"{"study": 1, "list": ["a  the quasar", "b  the mango", "c  the quasar"], "rows": [
    {"row": "\\begin{aligned} @1{u} + @2{a} &= @3{b}"},
    {"row": "@1{u} &= @3{b} - @2{a}", "why": "is the walnut", "under": 0},
    {"row": "@1{u} @4{c} &= (@3{b} - @2{a}) @4{c} \\end{aligned}", "why": "take the mango", "under": 3}
]}"#;

const WORDS: [&str; 6] = ["almond", "walnut", "mango", "quasar", "quince", "papaya"];
const ALL: &[&str] = &["almond", "walnut", "mango", "quasar", "quince"];
const ABOVE: &[&str] = &["almond", "walnut", "mango"];
const NOTHING: &[&str] = &[];

#[derive(Clone, Copy, Debug, PartialEq, EnumIter)]
enum Cover {
    None,
    Sheet,
    Exam,
    Paper,
    GoodNight,
}

#[derive(Clone, Copy, Debug, PartialEq, EnumIter)]
enum Place {
    Page,
    Copied,
    Cut,
    Found,
    FoundEverywhere,
    Line,
    Contents,
    Stand,
    Card,
    Look,
    Tab,
    Preview,
    Embed,
    Older,
    ColumnBefore,
    ColumnAfter,
    WindowBefore,
    WindowAfter,
    Linked,
    Renamed,
    PrintOffered,
    FoundThroughLink,
    // These are open when the cover is laid.
    LineLaid,
    LookLaid,
    MenuLaid,
}

/// The words that show. All others show nowhere.
fn may_show(cover: Cover, place: Place) -> &'static [&'static str] {
    use Cover as C;
    use Place as P;
    const WITH_OTHER: &[&str] = &["almond", "walnut", "mango", "quasar", "quince", "papaya"];
    match (cover, place) {
        // A second note has the word that a list of results can still give.
        (C::None, P::FoundEverywhere | P::FoundThroughLink | P::Embed) => WITH_OTHER,
        (C::GoodNight, P::Embed) => WITH_OTHER,
        // A note with a cover is left out of results and quotations, all of it.
        (_, P::FoundEverywhere | P::FoundThroughLink | P::Embed) => &["papaya"],
        (C::None, P::Stand) => &["quasar", "quince"],
        (C::None, P::Look | P::LookLaid) => &["mango", "quasar"],
        (C::Sheet, P::Look) => &["mango"],
        (C::None, P::Card) => &["walnut", "mango", "quasar"],
        (C::Sheet, P::Card) => &["walnut", "mango"],
        (C::None, P::Contents) => &["almond", "quince"],
        (C::Sheet | C::Exam | C::Paper, P::Contents) => &["almond"],
        (C::None, P::Line) => &["walnut", "quasar", "almond"],
        (C::None, P::LineLaid) => &["quasar"],
        (C::Sheet | C::Exam | C::Paper, P::Preview) => NOTHING,
        // The sheet takes the menu's selection with it.
        (C::Sheet, P::MenuLaid) => NOTHING,
        // A covered note answers nothing in the line, and a page that is not whole has no stand,
        // card or look.
        (_, P::Stand | P::Look | P::LookLaid | P::Card | P::Line | P::LineLaid) => NOTHING,
        (C::Exam, P::PrintOffered) => NOTHING,
        (_, P::Tab | P::PrintOffered) if cover != C::GoodNight => &["walnut"],
        // Nothing is given from a page that is only read.
        (C::Exam | C::Paper, P::Cut) => NOTHING,
        // A sheet lies on one view only, and a view opened under it gets one of its own.
        (C::Sheet, P::Older | P::ColumnBefore | P::WindowBefore | P::Linked) => ALL,
        // Good Night is dark over the whole of its window. Another window shows the note, and so
        // does a view that is opened under it.
        (
            C::GoodNight,
            P::Page | P::Renamed | P::Tab | P::Preview | P::ColumnBefore | P::Linked,
        ) => NOTHING,
        (C::GoodNight, P::PrintOffered) => &["walnut"],
        (C::None | C::GoodNight, _) => ALL,
        (C::Sheet | C::Exam | C::Paper, _) => ABOVE,
    }
}

/// Whether there is such a cell. Left out, as nothing is decided: the stand under a sheet, which
/// shows the step under it. No person can get to the rest.
fn has_cell(cover: Cover, place: Place) -> bool {
    use Cover as C;
    use Place as P;
    match (cover, place) {
        (C::Sheet, P::Stand) => false,
        // There the key of the look uncovers the next step.
        (C::Paper, P::Look) => false,
        // The first key ends the night.
        (C::GoodNight, place) => !matches!(
            place,
            P::Copied
                | P::Cut
                | P::Found
                | P::FoundEverywhere
                | P::FoundThroughLink
                | P::Line
                | P::Contents
                | P::Stand
                | P::Card
                | P::Look
                | P::LineLaid
                | P::LookLaid
                | P::MenuLaid
        ),
        _ => true,
    }
}

/// Cells that are not as they should be, and what shows there: each row is a mend still to be made
/// (run 52252107470). A mend takes its cells out of this list, or the test fails.
#[rustfmt::skip]
const RED: &[(&[Cover], &[Place], &str)] = &[
    // A search on the page lifts the sheet, and the whole note shows.
    (&[Cover::Sheet], &[Place::Found], "almond mango quasar quasar quince walnut"),
    // The search bar counts "1/1" for a covered word, though the page stays covered.
    (&[Cover::Exam, Cover::Paper], &[Place::Found], "almond mango quasar walnut"),
    // Search in all notes shows every line of a covered note.
    (&[Cover::Sheet, Cover::Exam, Cover::Paper], &[Place::FoundEverywhere, Place::FoundThroughLink],
        "almond mango papaya quasar quince walnut"),
    // An older version opens beside, without the cover.
    (&[Cover::Exam, Cover::Paper], &[Place::Older], "almond mango quasar quince walnut"),
    // Select all and copy under "Cover this step" takes the covered words.
    (&[Cover::Paper], &[Place::Copied], "almond mango quasar quince walnut"),
];

type Painted = Vec<(Bounds<Pixels>, SharedString, bool)>;

fn painted(desk: &mut Desk) -> Painted {
    desk.frame();
    desk.cx.update(|window, _| window.painted_text())
}

/// The words on the screen that can be seen and were not there `before`, wherever it was.
fn appeared(before: &Painted, desk: &mut Desk) -> String {
    let mut now = painted(desk);
    now.retain(|line| !line.2 && !before.iter().any(|old| old.1 == line.1));
    now.iter().map(|line| format!("{}\n", line.1)).collect()
}

/// The words that can be seen inside what is marked with one of `marks`.
fn within(marks: &[&'static str], desk: &mut Desk) -> String {
    let now = painted(desk);
    let areas: Vec<_> = marks
        .iter()
        .filter_map(|mark| desk.cx.debug_bounds(mark))
        .collect();
    let lines = now.iter().filter(|line| {
        let is_in = |area: &Bounds<Pixels>| area.intersects(&line.0);
        !line.2 && areas.iter().any(is_in)
    });
    lines.map(|line| format!("{}\n", line.1)).collect()
}

#[rustfmt::skip]
const ROWS_OF_THE_LINE: &[&str] = &[
    "the-line-row-0", "the-line-row-1", "the-line-row-2", "the-line-row-3",
    "the-line-row-4", "the-line-row-5", "the-line-row-6", "the-line-row-7",
];

/// The words that can be seen on the page of `editor`.
fn page_of(editor: &Entity<Editor>, desk: &mut Desk) -> String {
    let now = painted(desk);
    let Some(area) = editor.read_with(&desk.cx, |editor, _| editor.last_bounds().copied()) else {
        return String::new();
    };
    let lines = now
        .iter()
        .filter(|line| !line.2 && area.intersects(&line.0));
    lines.map(|line| format!("{}\n", line.1)).collect()
}

fn act(action: impl Action, desk: &mut Desk) {
    desk.cx.dispatch_action(action);
    desk.pause(600);
}

fn keys(keys: &str, desk: &mut Desk) {
    desk.cx.simulate_keystrokes(keys);
    desk.pause(600);
}

fn text(words: &str, desk: &mut Desk) {
    desk.cx.simulate_input(words);
    desk.pause(1200);
}

/// The other editors of the window, oldest first.
fn others(desk: &mut Desk) -> Vec<Entity<Editor>> {
    let own = desk.editor.entity_id();
    desk.workspace.read_with(&desk.cx, |workspace, cx| {
        let editors = workspace.items_of_type::<Editor>(cx);
        editors.filter(|editor| editor.entity_id() != own).collect()
    })
}

/// Opens `name` in a column beside the note.
async fn beside(name: &str, desk: &mut Desk) -> Entity<Editor> {
    let workspace = desk.workspace.clone();
    let open = workspace.update_in(&mut desk.cx, |workspace, window, cx| {
        let tree = workspace.project().read(cx).worktrees(cx).next();
        let tree = tree.expect("the folder").read(cx).id();
        workspace.split_path((tree, rel_path(name)), window, cx)
    });
    let item = open.await.expect("it opens");
    desk.pause(1200);
    item.downcast::<Editor>().expect("an editor")
}

fn covers(cover: Cover, place: Place, desk: &mut Desk) {
    match cover {
        Cover::None => {}
        Cover::Sheet => desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            // A look goes from one row of a formula to the next, so its sheet lies inside one.
            let below = match place {
                Place::Look | Place::LookLaid => "u c &=",
                _ => "## Solution",
            };
            let text = editor.buffer().read(cx).snapshot(cx);
            let at = text.text().find(below).expect("the words");
            lay_sheet(
                editor,
                text.anchor_before(MultiBufferOffset(at)),
                window,
                cx,
            );
        }),
        Cover::Exam => {
            act(suzuri_clock::AnExam, desk);
            keys("enter", desk);
        }
        Cover::Paper => act(suzuri_paper::CoverThisStep, desk),
        Cover::GoodNight => {
            act(suzuri_evening::GoodNight, desk);
            keys("enter", desk);
        }
    }
    desk.pause(5000);
}

/// Where a row of the formula is drawn.
fn row_at(number: usize, desk: &mut Desk) -> Point<Pixels> {
    let editor = desk.editor.clone();
    desk.cx.update(|_, cx| {
        let formulas = formulas_on_page(&editor, cx);
        let formula = formulas.first().expect("the formula");
        let em = formula.picture.size.width / formula.width_em;
        let row = &formula.rows[number];
        let middle = (row.top_em + row.bottom_em) / 2.;
        point(
            formula.picture.center().x,
            formula.picture.top() + em * middle,
        )
    })
}

/// Points at a row and holds Space, until the look at it is open.
fn look_at(number: usize, desk: &mut Desk) {
    let at = row_at(number, desk);
    desk.cx.simulate_mouse_move(at, None, Modifiers::none());
    desk.pause(300);
    desk.cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse("space").expect("a key"),
        is_held: false,
        prefer_character_input: false,
    });
    desk.pause(3000);
}

fn clipboard(desk: &mut Desk) -> String {
    desk.cx
        .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .unwrap_or_default()
}

struct Cell {
    fs: Arc<FakeFs>,
    folder: String,
}

/// Lays the cover and reads the place.
async fn read(cover: Cover, place: Place, cell: Cell, cx: &mut TestAppContext) -> String {
    let Cell { fs, folder } = cell;
    let mut desk = Desk::undrawn(fs.clone(), &folder, "note.md", cx).await;
    // The app puts these in each pane.
    desk.workspace
        .update_in(&mut desk.cx, |workspace, window, cx| {
            let find = cx.new(|cx| search::BufferSearchBar::new(None, window, cx));
            let everywhere = cx.new(|_| search::project_search::ProjectSearchBar::new());
            let toolbar = workspace.active_pane().read(cx).toolbar().clone();
            toolbar.update(cx, |toolbar, cx| {
                toolbar.add_item(find, window, cx);
                toolbar.add_item(everywhere, window, cx);
            });
        });
    desk.cx.update(|window, _| window.activate_window());
    desk.pause(600);
    // Cutting is for a page that is written on. The covers of an exam and of paper are read.
    if place != Place::Cut || matches!(cover, Cover::Exam | Cover::Paper) {
        act(ToggleReadingMode, &mut desk);
    }
    // What has to be there before the cover is laid.
    let mut other = None;
    match place {
        Place::ColumnBefore => {
            act(SplitRight::default(), &mut desk);
            other = others(&mut desk).pop();
            // The keys go back to the first column, where the cover is laid.
            act(workspace::ActivatePreviousPane, &mut desk);
        }
        Place::Linked => {
            other = Some(beside("link.md", &mut desk).await);
            act(workspace::ActivatePreviousPane, &mut desk);
        }
        _ => {}
    }
    let is_laid_later = matches!(place, Place::LineLaid | Place::LookLaid | Place::MenuLaid);
    // An exam and paper reach this window from one opened before. A sheet lies on its own view.
    let is_from_afar = is_laid_later && matches!(cover, Cover::Exam | Cover::Paper);
    let mut window = match place {
        _ if is_from_afar || place == Place::WindowBefore => {
            Some(Desk::reopen(fs.clone(), &folder, "note.md", cx).await)
        }
        _ => None,
    };
    if is_from_afar && let Some(window) = &mut window {
        act(ToggleReadingMode, window);
    }
    desk.cx.update(|window, _| window.activate_window());
    desk.pause(600);
    if !is_laid_later {
        covers(cover, place, &mut desk);
    }
    let mut lay_now = |desk: &mut Desk, window: &mut Option<Desk>| match window {
        Some(window) => covers(cover, place, window),
        None => covers(cover, place, desk),
    };
    let note = desk.editor.clone();
    let shown = match place {
        Place::Page | Place::Renamed => {
            if place == Place::Renamed {
                let from = Path::new(&folder).join("note.md");
                let to = Path::new(&folder).join("new.md");
                fs.rename(&from, &to, Default::default())
                    .await
                    .expect("renamed");
                desk.pause(1200);
            }
            page_of(&note, &mut desk)
        }
        Place::Copied | Place::Cut => {
            desk.cx
                .update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("".into())));
            let cut_or_copy = if place == Place::Cut {
                "ctrl-x"
            } else {
                "ctrl-c"
            };
            keys("ctrl-a", &mut desk);
            keys(cut_or_copy, &mut desk);
            let mut taken = clipboard(&mut desk);
            // What was not given out has to be in the note still.
            let left = note.read_with(&desk.cx, |editor, cx| editor.text(cx));
            if ALL
                .iter()
                .any(|word| !left.contains(word) && !taken.contains(word))
            {
                taken.push_str(" LOST");
            }
            taken
        }
        Place::Found => {
            keys("ctrl-f", &mut desk);
            let before = painted(&mut desk);
            text("quasar", &mut desk);
            keys("enter", &mut desk);
            // That a covered word is there is not to be told either.
            let told = appeared(&before, &mut desk);
            // What was typed is no answer.
            let page = page_of(&note, &mut desk);
            let mut page: String = page
                .lines()
                .filter(|line| *line != "quasar")
                .map(|line| format!("{line}\n"))
                .collect();
            if !told.contains("quasar") {
                page.push_str("NOT OPENED");
            } else if cover != Cover::None && told.contains("1/1") {
                eprintln!("told under {cover:?}: {told}");
                page.push_str("quasar");
            }
            page
        }
        Place::FoundEverywhere | Place::FoundThroughLink => {
            keys("ctrl-shift-f", &mut desk);
            let before = painted(&mut desk);
            text("the", &mut desk);
            keys("enter", &mut desk);
            desk.pause(1200);
            appeared(&before, &mut desk)
        }
        Place::Line | Place::Contents => {
            let asked: &[&str] = match place {
                Place::Line => &["walnut", "quasar"],
                _ => &["contents"],
            };
            let mut shown = String::new();
            for words in asked {
                keys("ctrl-p", &mut desk);
                text(words, &mut desk);
                let rows = within(ROWS_OF_THE_LINE, &mut desk);
                // The offer of a new note says what was typed.
                for row in rows.lines().filter(|row| !row.contains('“')) {
                    shown += &format!("{row}\n");
                }
                // A second Escape on the page would lift the cover.
                for _ in 0..3 {
                    let is_open = desk.workspace.update_in(&mut desk.cx, |it, window, cx| {
                        it.has_active_modal(window, cx)
                    });
                    if is_open {
                        keys("escape", &mut desk);
                    }
                }
            }
            once_each(&shown)
        }
        Place::Stand => {
            keys("f9", &mut desk);
            desk.pause(1200);
            within(&["stand"], &mut desk)
        }
        Place::Card => {
            let at = row_at(2, &mut desk);
            desk.cx.simulate_click(at, Modifiers::none());
            desk.pause(600);
            let mut shown = String::new();
            keys("?", &mut desk);
            // From each sign of the row to the next.
            for _ in 0..7 {
                shown += &within(&["asked", "asked-kept"], &mut desk);
                keys("tab", &mut desk);
            }
            once_each(&shown)
        }
        Place::Look => {
            let before = painted(&mut desk);
            look_at(1, &mut desk);
            let mut shown = appeared(&before, &mut desk);
            for _ in 0..3 {
                keys("tab", &mut desk);
                desk.pause(3000);
                shown += &appeared(&before, &mut desk);
            }
            once_each(&shown)
        }
        Place::LookLaid => {
            let before = painted(&mut desk);
            look_at(1, &mut desk);
            // The names come at the first Tab.
            keys("tab", &mut desk);
            desk.pause(3000);
            lay_now(&mut desk, &mut window);
            once_each(&appeared(&before, &mut desk))
        }
        Place::LineLaid => {
            keys("ctrl-p", &mut desk);
            text("quasar", &mut desk);
            lay_now(&mut desk, &mut window);
            let rows = within(ROWS_OF_THE_LINE, &mut desk);
            let answers = rows.lines().filter(|row| !row.contains('“'));
            once_each(&answers.map(|row| format!("{row}\n")).collect::<String>())
        }
        Place::MenuLaid => {
            desk.cx
                .update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("".into())));
            keys("ctrl-a", &mut desk);
            let at = row_at(0, &mut desk);
            desk.cx
                .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
            desk.cx
                .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
            desk.pause(600);
            lay_now(&mut desk, &mut window);
            desk.cx.update(|window, _| window.activate_window());
            desk.pause(600);
            if let Some(copy) = desk.cx.debug_bounds("MENU_ITEM-Copy") {
                desk.cx.simulate_click(copy.center(), Modifiers::none());
                desk.pause(600);
            }
            clipboard(&mut desk)
        }
        Place::Tab => {
            let page = note.read_with(&desk.cx, |editor, _| editor.last_bounds().copied());
            let top = page.map_or_else(Default::default, |page| page.top());
            let lines = painted(&mut desk);
            let above = lines
                .iter()
                .filter(|line| !line.2 && line.0.bottom() <= top);
            // The name of the file stands for the allowed word.
            once_each(
                &above
                    .map(|line| format!("{}\n", line.1.replace("note.md", "walnut")))
                    .collect::<String>(),
            )
        }
        Place::Preview => {
            act(markdown_preview::OpenPreviewToTheSide, &mut desk);
            desk.pause(1200);
            // What stands to the right of the note's page.
            let page = note.read_with(&desk.cx, |editor, _| editor.last_bounds().copied());
            let edge = page.map_or_else(Default::default, |page| page.right());
            let lines = painted(&mut desk);
            let beside = lines.iter().filter(|line| !line.2 && line.0.left() >= edge);
            once_each(
                &beside
                    .map(|line| format!("{}\n", line.1))
                    .collect::<String>(),
            )
        }
        Place::Embed => {
            let host = beside("host.md", &mut desk).await;
            page_of(&host, &mut desk)
        }
        Place::Older => {
            fs.set_next_mtime(SystemTime::now());
            let path = Path::new(&folder).join("note.md");
            // A version is kept of what a change takes away.
            let changed = NOTE.replace("Find the stress", "Find it");
            fs.write(&path, changed.as_bytes()).await.expect("written");
            desk.pause(3000);
            act(suzuri_disk_changes::OpenLast, &mut desk);
            desk.pause(1200);
            match others(&mut desk).pop() {
                Some(older) => page_of(&older, &mut desk),
                None => "NOT OPENED".into(),
            }
        }
        Place::ColumnBefore | Place::Linked => page_of(&other.expect("opened"), &mut desk),
        Place::ColumnAfter => {
            desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                window.focus(&gpui::Focusable::focus_handle(editor, cx), cx)
            });
            act(SplitRight::default(), &mut desk);
            match others(&mut desk).pop() {
                Some(column) => page_of(&column, &mut desk),
                None => "NOT OPENED".into(),
            }
        }
        Place::WindowBefore | Place::WindowAfter => {
            if window.is_none() {
                window = Some(Desk::reopen(fs.clone(), &folder, "note.md", cx).await);
            }
            let other = window.as_mut().expect("opened");
            other.pause(1200);
            let editor = other.editor.clone();
            page_of(&editor, other)
        }
        Place::PrintOffered => {
            let is_offered = desk
                .cx
                .update(|window, cx| window.is_action_available(&suzuri_paper::Print, cx));
            if is_offered {
                "walnut".into()
            } else {
                String::new()
            }
        }
    };
    if let Some(mut window) = window {
        window.cx.update(|window, _| window.remove_window());
    }
    desk.cx.update(|window, _| window.remove_window());
    desk.cx.run_until_parked();
    shown
}

/// Each line once, however often it was read.
fn once_each(lines: &str) -> String {
    let mut seen = Vec::new();
    for line in lines.lines() {
        if !seen.contains(&line) {
            seen.push(line);
        }
    }
    seen.join("\n")
}

/// The words of the note in `shown`, as often as they are there.
fn words_in(shown: &str) -> Vec<&'static str> {
    let shown = shown.to_lowercase();
    let mut found: Vec<_> = WORDS
        .iter()
        .flat_map(|word| shown.matches(word).map(|_| *word))
        .collect();
    if shown.contains("lost") {
        found.push("LOST");
    }
    if shown.contains("not opened") {
        found.push("NOT OPENED");
    }
    found
}

#[gpui::test]
async fn what_is_covered_shows_nowhere(cx: &mut TestAppContext) {
    every_key::init(false, cx);
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        markdown_preview::init(cx);
    });
    let mut wrong = Vec::new();
    let cells = Cover::iter().flat_map(|cover| Place::iter().map(move |place| (cover, place)));
    for (number, (cover, place)) in cells.enumerate() {
        if !has_cell(cover, place) {
            continue;
        }
        let fs = FakeFs::new(cx.executor());
        let folder = format!("{}/{number}/notes", path!("/cells"));
        let host = "The papaya, and then:\n\n![[note]]\n";
        let files = json!({ "note.md": NOTE, "note.study": STUDY, "host.md": host });
        fs.insert_tree(&folder, files).await;
        if matches!(place, Place::Linked | Place::FoundThroughLink) {
            fs.insert_symlink(Path::new(&folder).join("link.md"), "note.md".into())
                .await;
        }
        let cell = Cell { fs, folder };
        let shown = read(cover, place, cell, cx).await;
        let mut found = words_in(&shown);
        let mut due = may_show(cover, place).to_vec();
        found.sort();
        // A list of results may say a word twice.
        if matches!(
            place,
            Place::FoundEverywhere | Place::FoundThroughLink | Place::Preview
        ) {
            found.dedup();
        }
        due.sort();
        let red = RED
            .iter()
            .find(|red| red.0.contains(&cover) && red.1.contains(&place));
        let expected = red.map_or(due.join(" "), |red| red.2.into());
        if found.join(" ") != expected {
            eprintln!("--- {cover:?} {place:?}\n{shown}\n---");
            wrong.push(format!(
                "({cover:?}, {place:?}, {:?}), // due: {}",
                found.join(" "),
                due.join(" ")
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
