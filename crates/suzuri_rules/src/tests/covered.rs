//! Rule 13: what is covered shows nowhere, and what is allowed shows, once.
//!
//! One made-up note, each of its words in one place only. A cell lays a cover, goes to a place
//! where text comes out, and counts the words there. Without a cover every place shows its words,
//! which is the proof that its reader can see them.

mod read;

use std::path::Path;

use gpui::TestAppContext;
use project::FakeFs;
use serde_json::json;
use strum::{EnumIter, IntoEnumIterator as _};
use util::path;

use super::every_key;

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
/// What a cell says when the thing that it reads is not there.
const SHUT: &str = "DOES NOT OPEN";

#[rustfmt::skip]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cover { None, Sheet, Exam, Paper, GoodNight }

#[rustfmt::skip]
#[derive(Clone, Copy, Debug, PartialEq, EnumIter)]
enum Place {
    Page, Copied, Cut, Found, FoundEverywhere, FoundThroughLink, Line, Contents, Stand, Card, Look,
    Tab, Preview, Embed, Older, ColumnBefore, ColumnAfter, WindowBefore, WindowAfter, Linked,
    Renamed, PrintOffered, MenuAfter, CopyLatex, CellCopy, Dragged, Outline,
    // These are open, or selected, when the cover is laid.
    LineLaid, LookLaid, MenuLaid, RowLaid,
}

/// The words that show. All others show nowhere. Two covers paint words and lay ink over them, which
/// is how they work and counts as not shown: "Cover this step" (page, column opened before)
/// and Good Night (page, rename, tab title, preview tab, link, column opened before).
fn may_show(cover: Cover, place: Place) -> &'static [&'static str] {
    use Cover as C;
    use Place as P;
    match (cover, place) {
        // A second note has the word that a list of results can still give.
        (C::None, P::FoundEverywhere | P::FoundThroughLink | P::Embed) => &WORDS,
        (C::GoodNight, P::Embed) => &WORDS,
        // A note with a cover is left out of results and quotations, all of it.
        (_, P::FoundEverywhere | P::FoundThroughLink | P::Embed) => &["papaya"],
        (C::None, P::Stand) => &["quasar", "quince"],
        // An exam holds the keys and the clicks. A page that is only read offers no copy of a cell,
        // and no step of a covered page can be asked about.
        (C::Exam, P::MenuAfter | P::CopyLatex | P::Dragged | P::Look) => &[SHUT],
        (C::Exam | C::Paper, P::Stand | P::Card | P::CellCopy) => &[SHUT],
        (C::None, P::Look | P::LookLaid) => &["mango", "quasar"],
        (C::Sheet, P::Look) => &["mango"],
        (C::None, P::Card) => &["walnut", "mango", "quasar"],
        (C::Sheet, P::Card) => &["walnut", "mango"],
        (C::None, P::Contents | P::Outline) => &["almond", "quince"],
        (C::Sheet | C::Exam | C::Paper, P::Contents | P::Outline) => &["almond"],
        // Only a sheet lies inside a formula. Its menu offers nothing of what shows in part.
        (C::Sheet, P::CopyLatex) => &[SHUT],
        (_, P::CopyLatex) => &["walnut", "quasar"],
        (_, P::CellCopy) => &["mango"],
        (C::None, P::RowLaid) => &["quasar"],
        (_, P::RowLaid) => NOTHING,
        (C::None, P::Dragged) => &["walnut", "mango", "quasar", "quince"],
        (_, P::Dragged) => &["walnut", "mango"],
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
        // The first key or click ends the night.
        #[rustfmt::skip]
        (C::GoodNight, place) => !matches!(place,
            P::Copied | P::Cut | P::Found | P::FoundEverywhere | P::FoundThroughLink | P::Line
                | P::Contents | P::Stand | P::Card | P::Look | P::MenuAfter | P::CopyLatex
                | P::CellCopy | P::Dragged | P::Outline | P::LineLaid | P::LookLaid | P::MenuLaid
                | P::RowLaid),
        _ => true,
    }
}

/// Cells that are not as they should be, and what shows there: each row is a mend still to be made
/// (run 52268675249). A mend takes its cells out of this list, or the test fails.
#[rustfmt::skip]
const RED: &[(&[Cover], &[Place], &str)] = &[
    // A search on the page lifts the sheet, and the whole note shows.
    (&[Cover::Sheet], &[Place::Found], "almond mango quasar quasar quince walnut"),
    // The search bar counts a covered word, though the page stays covered.
    (&[Cover::Exam, Cover::Paper], &[Place::Found], "almond mango quasar walnut"),
    // Search in all notes shows every line of a covered note.
    (&[Cover::Sheet, Cover::Exam, Cover::Paper], &[Place::FoundEverywhere, Place::FoundThroughLink],
        "almond mango papaya quasar quince walnut"),
    // An older version opens beside, without the cover.
    (&[Cover::Exam, Cover::Paper], &[Place::Older], "almond mango quasar quince walnut"),
    // Select all and copy under "Cover this step" takes the covered words.
    (&[Cover::Paper], &[Place::Copied, Place::MenuAfter], "almond mango quasar quince walnut"),
    // So does a selection dragged across the edge of its cover.
    (&[Cover::Paper], &[Place::Dragged], "mango quasar quince walnut"),
    // The outline panel names every heading.
    (&[Cover::Sheet, Cover::Exam, Cover::Paper], &[Place::Outline], "almond quince"),
];

/// The words of the note in `shown`, as often as they are there, and what else a cell can say.
fn words_in(shown: &str) -> Vec<&'static str> {
    let shown = shown.to_lowercase();
    let words = WORDS
        .iter()
        .flat_map(|word| shown.matches(word).map(|_| *word));
    let said = [("lost", "LOST"), ("does not open", SHUT)].into_iter();
    let said = said.filter(|(said, _)| shown.contains(said));
    words.chain(said.map(|(_, says)| says)).collect()
}

// One test for each cover, so that they run side by side.

#[gpui::test]
async fn what_is_covered_shows_nowhere_but_all_shows_without_a_cover(cx: &mut TestAppContext) {
    what_is_covered_shows_nowhere(Cover::None, cx).await;
}

#[gpui::test]
async fn what_is_covered_shows_nowhere_under_a_sheet(cx: &mut TestAppContext) {
    what_is_covered_shows_nowhere(Cover::Sheet, cx).await;
}

#[gpui::test]
async fn what_is_covered_shows_nowhere_in_an_exam(cx: &mut TestAppContext) {
    what_is_covered_shows_nowhere(Cover::Exam, cx).await;
}

#[gpui::test]
async fn what_is_covered_shows_nowhere_on_paper(cx: &mut TestAppContext) {
    what_is_covered_shows_nowhere(Cover::Paper, cx).await;
}

#[gpui::test]
async fn what_is_covered_shows_nowhere_after_good_night(cx: &mut TestAppContext) {
    what_is_covered_shows_nowhere(Cover::GoodNight, cx).await;
}

async fn what_is_covered_shows_nowhere(cover: Cover, cx: &mut TestAppContext) {
    every_key::init(false, cx);
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        markdown_preview::init(cx);
        outline_panel::init(cx);
    });
    let mut wrong = Vec::new();
    for (number, place) in Place::iter().enumerate() {
        if !has_cell(cover, place) {
            continue;
        }
        let fs = FakeFs::new(cx.executor());
        let folder = format!("{}/{number}/notes", path!("/cells"));
        let host = "The papaya, and then:\n\n![[note]]\n";
        // The places that copy from a table have one, above the cover or under it.
        let note = match place {
            Place::CellCopy => NOTE.replace(
                "Then take the mango.",
                "| Then |\n|---|\n| take the mango |",
            ),
            Place::RowLaid => NOTE.replace(
                "Here $c$ is the quasar, as $a$ was.",
                "| Here |\n|---|\n| is the quasar |",
            ),
            _ => NOTE.into(),
        };
        let files = json!({ "note.md": note, "note.study": STUDY, "host.md": host });
        fs.insert_tree(&folder, files).await;
        if matches!(place, Place::Linked | Place::FoundThroughLink) {
            fs.insert_symlink(Path::new(&folder).join("link.md"), "note.md".into())
                .await;
        }
        let shown = read::read(cover, place, fs, folder, cx).await;
        let mut found = words_in(&shown);
        let mut due = may_show(cover, place).to_vec();
        found.sort();
        // A list of results may say a word twice.
        if matches!(place, Place::FoundEverywhere | Place::FoundThroughLink) {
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
