//! Rule 7: a note is written within five seconds and on leaving.
//!
//! The steps of a row and what is looked at after each are in `steps.rs`. A file is compared byte
//! for byte.

use super::super::*;
use super::program::Start;
use super::steps::Step::*;
use super::steps::{AT_REST, STRIP, *};

const NOTE: &str = "The beam holds.\n";
const OTHER: &str = "The road is wet.\n";
const THEIRS: &str = "Theirs.\n";

/// Rows in which the program does something else than the row says. The words are on the page all
/// the same, and come back.
/// A new `.study` page that is left in this way.
macro_rules! study {
    ($way:literal, $found:ident, $then:expr) => {
        (
            concat!(".study, ", $way, ", NewPage"),
            $found,
            NEVER_BY_ITSELF,
            $then,
        )
    };
}
const KNOWN: Known = &[
    study!("TypingOn, ByItself", NOT_SAID, TYPED_COMES_BACK),
    study!("Pause, ByItself", NO_STUDY_FILE, &[Front("Alpha:")]),
    study!("TabClosed, ByItself", NO_STUDY_FILE, STILL_ASKS),
    study!("TabClosed, ByHand", NO_STUDY_FILE, STILL_ASKS),
    study!(
        "AnotherInFront, ByItself",
        NO_STUDY_FILE,
        &[Open("NewPage.study"), Front("Alpha:")]
    ),
    study!("WindowClosed, ByItself", NO_STUDY_FILE, IN_THE_FOLDER_AGAIN),
    study!("WindowClosed, ByHand", NO_STUDY_FILE, IN_THE_FOLDER_AGAIN),
    study!("Quit, ByItself", NO_STUDY_FILE, AFTER_A_START),
    study!("Quit, ByHand", NO_STUDY_FILE, AFTER_A_START),
    study!(
        "KilledAfterSixSeconds, ByItself",
        NOT_SAID,
        TYPED_COMES_BACK
    ),
];
const NOT_SAID: &str = "a page has differed from its file for 5500 ms, and nothing says so";
const NO_STUDY_FILE: &str = "there is no NewPage.study";
const NEVER_BY_ITSELF: &str = "A new .study page is never saved by itself: saving after a delay \
    writes nothing, and closing its tab asks whether to save. A .md page is saved unasked.";
const TYPED_COMES_BACK: &[Step] = &[Crash, Start(Start::Nothing), Front("abcdefghijk")];
const STILL_ASKS: &[Step] = &[Answer("Cancel"), Front("Alpha:")];
const IN_THE_FOLDER_AGAIN: &[Step] =
    &[Start(Start::Folder), Open("NewPage.study"), Front("Alpha:")];
const AFTER_A_START: &[Step] = &[Start(Start::Nothing), Front("Alpha:")];

/// Saving after a delay waits this long after the last letter, in the rows that do not say.
const PAUSE: u64 = 1500;
/// One letter every half second: never a pause as long as saving after a delay waits for.
const LETTERS: &str = "abcdefghijklmnopqrstuv";
/// Of these letters, those that are in the file after eleven seconds of typing, and after six.
const AFTER_ELEVEN: usize = 20;
const AFTER_SIX: usize = 10;

/// The ways in which a note is left, or typed in without being left.
#[derive(Clone, Copy, Debug)]
enum Way {
    TypingOn,
    Pause,
    TabClosed,
    AnotherInFront,
    WindowClosed,
    Quit,
    KilledAfterSixSeconds,
}

const WAYS: [Way; 7] = [
    Way::TypingOn,
    Way::Pause,
    Way::TabClosed,
    Way::AnotherInFront,
    Way::WindowClosed,
    Way::Quit,
    Way::KilledAfterSixSeconds,
];

/// What a row types into: a note that has a file, or a page that has a name and no file yet.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Note,
    NewPage,
}

/// Types letters, one every half second.
fn typing(letters: usize) -> Vec<Step> {
    (0..letters)
        .flat_map(|at| [Type(&LETTERS[at..at + 1]), Wait(500)])
        .collect()
}

fn text(typed: &str, kind: Kind) -> &'static str {
    let rest = match kind {
        Kind::Note => NOTE,
        Kind::NewPage => "",
    };
    format!("{typed}{rest}").leak()
}

/// The steps of one row of the big table.
fn row(name: &'static str, way: Way, saves: Saves, kind: Kind) -> Vec<Step> {
    let by_itself = saves == Saves::ByItself;
    let is_new = kind == Kind::NewPage;
    // What the file has, or that there is none, while nothing has been written.
    let untouched = if is_new {
        NoFile(name)
    } else {
        File(name, NOTE)
    };
    let word = text("Alpha:", kind);

    let mut steps = vec![Start(Start::Folder), Open(name)];
    match kind {
        Kind::Note => steps.extend([Front(NOTE), Press(keys::TOP)]),
        Kind::NewPage => steps.extend([Front(""), NoFile(name)]),
    }
    let one_word = [Type("Alpha:"), untouched];
    match way {
        Way::TypingOn => {
            steps.extend(typing(LETTERS.len()));
            let all = text(LETTERS, kind);
            if by_itself {
                steps.push(File(name, text(&LETTERS[..AFTER_ELEVEN], kind)));
                steps.extend([Wait(PAUSE), File(name, all)]);
            } else {
                steps.extend([Wait(AT_REST), untouched]);
            }
            steps.push(Front(all));
        }
        Way::Pause => {
            steps.extend(one_word);
            if by_itself {
                steps.extend([Wait(PAUSE), File(name, word), Silent]);
            } else {
                steps.extend([Wait(AT_REST), Wait(AT_REST), untouched]);
            }
        }
        Way::TabClosed => {
            steps.extend(one_word);
            steps.push(Press(keys::TAB));
            // A new page gets its file however saving is set. A note asks.
            if by_itself || is_new {
                steps.extend([File(name, word), Tabs(&[]), Silent]);
            } else {
                steps.extend([
                    Asks("unsaved edits"),
                    untouched,
                    Answer("Cancel"),
                    Front(word),
                ]);
            }
        }
        Way::AnotherInFront => {
            steps.extend(one_word);
            steps.extend([Open("other.md"), Wait(UNSAID_AT_MOST)]);
            steps.push(if by_itself {
                File(name, word)
            } else {
                untouched
            });
            steps.extend([Open(name), Front(word)]);
        }
        Way::WindowClosed => {
            steps.extend(one_word);
            steps.extend([Press(keys::WINDOW), Gone]);
            if by_itself || is_new {
                steps.push(File(name, word));
            } else {
                steps.push(untouched);
            }
            steps.extend([Start(Start::Folder), Wait(AT_REST), Open(name), Front(word)]);
        }
        Way::Quit => {
            steps.extend(one_word);
            steps.extend([Quit, Gone]);
            if by_itself || is_new {
                steps.push(File(name, word));
            } else {
                steps.push(untouched);
            }
            steps.extend([Start(Start::Nothing), Wait(AT_REST), Front(word)]);
        }
        Way::KilledAfterSixSeconds => {
            steps.extend(typing(12));
            let all = text(&LETTERS[..12], kind);
            steps.push(Crash);
            let written = if by_itself {
                File(name, text(&LETTERS[..AFTER_SIX], kind))
            } else {
                untouched
            };
            // The next start has the rest too, from what was noted down.
            steps.extend([written, Start(Start::Nothing), Front(all), Wait(AT_REST)]);
            if by_itself {
                steps.push(File(name, all));
            } else {
                steps.push(untouched);
            }
        }
    }
    steps
}

fn one_of_the_ending(table: &mut Table, ending: &str, (way, saves, kind): (Way, Saves, Kind)) {
    let name: &'static str = format!("{kind:?}{ending}").leak();
    let mut notes = json!({ "other.md": OTHER });
    if kind == Kind::Note {
        notes[name] = NOTE.into();
    }
    let title = format!("{ending}, {way:?}, {saves:?}, {kind:?}");
    table.row(title, notes, saves, &row(name, way, saves, kind));
}

/// Every way of leaving, with a note and with a new page.
fn of_the_ending(cx: &TestAppContext, ending: &str, saves: Saves) {
    let mut table = Table::new(cx, KNOWN);
    for way in WAYS {
        for kind in [Kind::Note, Kind::NewPage] {
            one_of_the_ending(&mut table, ending, (way, saves, kind));
        }
    }
    table.done();
}

/// A new page that has a name and, until it is first saved, no file.
const BLUE: &str = "Blue.md";
const NEW: &[Step] = &[
    Start(Start::Folder),
    Open(BLUE),
    Type("Alpha"),
    NoFile(BLUE),
];

/// The trailing spaces are line breaks in Markdown.
const TWO_BREAKS: &[Step] = &[
    Start(Start::Folder),
    Open(BLUE),
    Type("North  "),
    Press("enter"),
    Type("South  "),
    Press("enter"),
    Type("East"),
];
const BREAKS_KEPT: &str = "North  \nSouth  \nEast";

struct Row {
    says: &'static str,
    saves: &'static [Saves],
    steps: &'static [&'static [Step]],
}

const BOTH: &[Saves] = &[Saves::ByItself, Saves::ByHand];

const FIRST_SAVE: &[Row] = &[
    Row {
        says: "a file of that name appears before the first save: it is not written over",
        saves: BOTH,
        steps: &[
            NEW,
            &[Writes(BLUE, THEIRS), Wait(AT_REST), Wait(AT_REST)],
            &[File(BLUE, THEIRS), Front("Alpha"), Shows(STRIP)],
        ],
    },
    Row {
        says: "two new pages with one name: either gets the file, the other's words are kept and told",
        saves: &[Saves::ByItself],
        steps: &[
            NEW,
            &[NewWindow(BLUE), Front(""), Type("Bravo"), NoFile(BLUE)],
            &[
                Wait(AT_REST),
                Wait(AT_REST),
                EitherStays(BLUE, ["Alpha", "Bravo"], ["Alpha", "Bravo"]),
            ],
        ],
    },
    Row {
        says: "two tabs closed at once, both get their files unasked",
        saves: BOTH,
        steps: &[
            NEW,
            &[
                Open("Green.md"),
                Type("Bravo"),
                Press("secondary-k secondary-w"),
                Tabs(&[]),
            ],
            &[File(BLUE, "Alpha"), File("Green.md", "Bravo"), Silent],
        ],
    },
    Row {
        says: "a full disk at quitting: quitting asks nothing and the words come back",
        saves: BOTH,
        steps: &[
            &[FilesFull(true)],
            NEW,
            &[Quit, Gone, NoFile(BLUE), FilesFull(false)],
            &[Start(Start::Nothing), Wait(AT_REST), Front("Alpha")],
        ],
    },
    Row {
        says: "quit before the program heard of a file of that name",
        saves: BOTH,
        steps: &[
            &[HoldNews(true)],
            NEW,
            &[
                Writes(BLUE, THEIRS),
                Quit,
                Gone,
                File(BLUE, THEIRS),
                HoldNews(false),
            ],
            &[
                Start(Start::Nothing),
                Wait(AT_REST),
                Wait(AT_REST),
                Front("Alpha"),
            ],
            &[File(BLUE, THEIRS), Shows(STRIP)],
        ],
    },
    Row {
        says: "killed before the first save: after the start, closing the tab saves it",
        saves: &[Saves::ByHand],
        steps: &[
            NEW,
            &[
                Wait(AT_REST),
                Crash,
                NoFile(BLUE),
                Start(Start::Nothing),
                Wait(AT_REST),
            ],
            &[
                Front("Alpha"),
                NoFile(BLUE),
                Press(keys::TAB),
                File(BLUE, "Alpha"),
                Silent,
            ],
        ],
    },
    Row {
        says: "trailing line breaks are kept when the tab is closed",
        saves: BOTH,
        steps: &[
            TWO_BREAKS,
            &[Press(keys::TAB), File(BLUE, BREAKS_KEPT), Tabs(&[])],
        ],
    },
    Row {
        says: "trailing line breaks are kept when saved by hand",
        saves: &[Saves::ByHand],
        steps: &[
            TWO_BREAKS,
            &[Press(keys::SAVE), Wait(AT_REST), File(BLUE, BREAKS_KEPT)],
        ],
    },
    Row {
        says: "before Markdown is loaded, trailing line breaks are kept when the tab is closed",
        saves: &[Saves::ByHand],
        steps: &[
            &[NoMarkdown],
            TWO_BREAKS,
            &[Press(keys::TAB), File(BLUE, BREAKS_KEPT), Tabs(&[])],
        ],
    },
    Row {
        says: "before Markdown is loaded, trailing line breaks are kept when saved by hand",
        saves: &[Saves::ByHand],
        steps: &[
            &[NoMarkdown],
            TWO_BREAKS,
            &[Press(keys::SAVE), Wait(AT_REST), File(BLUE, BREAKS_KEPT)],
        ],
    },
    Row {
        says: "before Markdown is loaded, trailing line breaks are kept when quitting",
        saves: &[Saves::ByHand],
        steps: &[
            &[NoMarkdown],
            TWO_BREAKS,
            &[Quit, Gone, File(BLUE, BREAKS_KEPT)],
        ],
    },
    Row {
        says: "before Markdown is loaded, trailing line breaks are kept when the window is closed",
        saves: &[Saves::ByHand],
        steps: &[
            &[NoMarkdown],
            TWO_BREAKS,
            &[Press(keys::WINDOW), Gone, File(BLUE, BREAKS_KEPT)],
        ],
    },
];

#[gpui::test]
fn what_is_typed_is_in_the_file_at_the_first_save(cx: &mut TestAppContext) {
    let mut table = Table::new(cx, KNOWN);
    for row in FIRST_SAVE {
        for &saves in row.saves {
            let title = format!("{}, {saves:?}", row.says);
            let notes = json!({ "other.md": OTHER });
            table.row(title, notes, saves, &row.steps.concat());
        }
    }
    table.done();
}

#[gpui::test]
fn what_is_typed_is_in_the_file_and_no_other_file_sooner(cx: &mut TestAppContext) {
    let mut table = Table::new(cx, KNOWN);

    let mut steps = vec![Start(Start::Both)];
    steps.extend(typing(12));
    let all = text(&LETTERS[..12], Kind::Note);
    steps.extend([
        Front(all),
        Crash,
        File("note.md", text(&LETTERS[..AFTER_SIX], Kind::Note)),
        Start(Start::Nothing),
        Front(all),
        Wait(AT_REST),
        File("note.md", all),
    ]);
    table.row(
        "killed after six seconds with the folder and the note open".into(),
        json!({ "note.md": NOTE }),
        Saves::ByItself,
        &steps,
    );

    // A file that is no note waits for a pause, as in Zed.
    let mut steps = vec![Start(Start::Folder), Open("data.rs"), Press(keys::TOP)];
    steps.extend(typing(LETTERS.len()));
    steps.extend([
        File("data.rs", NOTE),
        Wait(PAUSE),
        File("data.rs", text(LETTERS, Kind::Note)),
    ]);
    table.row(
        "a .rs file is written at a pause only".to_string(),
        json!({ "data.rs": NOTE }),
        Saves::ByItself,
        &steps,
    );

    // A delay longer than five seconds does not hold a note back, also one that was opened alone.
    let mut steps = vec![Start(Start::Folder), NewWindow("note.md"), Press(keys::TOP)];
    steps.extend(typing(LETTERS.len()));
    steps.push(File("note.md", text(&LETTERS[..AFTER_ELEVEN], Kind::Note)));
    table.row_set(
        "a note opened alone, with a delay of eight seconds".to_string(),
        json!({ "note.md": NOTE }),
        AutosaveSetting::AfterDelay {
            milliseconds: settings::DelayMs(8000),
        },
        Saves::ByItself,
        &steps,
    );
    table.done();
}

/// Both ways of saving for these endings.
macro_rules! endings {
    ($($module:ident: $ending:literal),*) => {
        $(
            mod $module {
                use super::*;

                #[gpui::test]
                fn saving_by_itself(cx: &mut TestAppContext) {
                    of_the_ending(cx, $ending, Saves::ByItself);
                }

                #[gpui::test]
                fn saving_by_hand(cx: &mut TestAppContext) {
                    of_the_ending(cx, $ending, Saves::ByHand);
                }
            }
        )*
    };
}

mod what_is_typed_is_in_the_file {
    use super::*;

    endings!(md: ".md", study: ".study");

    /// The other spellings of a Markdown note are taken as one by the same few places.
    #[gpui::test]
    fn of_the_other_spellings(cx: &mut TestAppContext) {
        let mut table = Table::new(cx, KNOWN);
        for ending in [".markdown", ".qmd", ".MD"] {
            for tried in [
                (Way::TypingOn, Saves::ByItself, Kind::Note),
                (Way::TypingOn, Saves::ByItself, Kind::NewPage),
                (Way::TabClosed, Saves::ByHand, Kind::NewPage),
                (Way::KilledAfterSixSeconds, Saves::ByItself, Kind::Note),
            ] {
                one_of_the_ending(&mut table, ending, tried);
            }
        }
        table.done();
    }
}
