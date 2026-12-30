//! Rules 9 and 6: after a restart all is as it was left, and no version of a note is lost in two
//! windows.
//!
//! The steps of a row and what is looked at after each are in `steps.rs`.

use super::super::*;
use super::program::Start;
use super::steps::Step::*;
use super::steps::{AT_REST, STRIP, *};
use suzuri_kept::Why;

/// Three paragraphs of a note, as the file has them.
macro_rules! note {
    ($first:literal, $second:literal, $third:literal) => {
        concat!($first, "\n\n", $second, "\n\n", $third, "\n")
    };
}

const NOTE: &str = note!("The beam holds.", "The wall stands.", "The roof stays.");
/// `NOTE` with something typed before its first paragraph, or behind its last.
const ALPHA: &str = note!(
    "Alpha:The beam holds.",
    "The wall stands.",
    "The roof stays."
);
const ALPHA_BETA: &str = note!(
    "Alpha:BetaThe beam holds.",
    "The wall stands.",
    "The roof stays."
);
const BRAVO: &str = note!(
    "Bravo:The beam holds.",
    "The wall stands.",
    "The roof stays."
);
const OMEGA: &str = note!(
    "The beam holds.",
    "The wall stands.",
    "The roof stays.Omega"
);
const ALPHA_OMEGA: &str = note!(
    "Alpha:The beam holds.",
    "The wall stands.",
    "The roof stays.Omega"
);
/// What another program makes of `NOTE`: of its first paragraph, or of its second.
const THEIRS: &str = note!(
    "The long beam holds.",
    "The wall stands.",
    "The roof stays."
);
const THEIR_WALL: &str = note!("The beam holds.", "The old wall stands.", "The roof stays.");
const ALPHA_THEIR_WALL: &str = note!(
    "Alpha:The beam holds.",
    "The old wall stands.",
    "The roof stays."
);
/// A note whose first paragraph changed twice is asked about below the page, not at the paragraph.
const SHORT: &str = "The beam holds.\n\nThe wall stands.\n";
const SHORT_ALPHA: &str = "Alpha:The beam holds.\n\nThe wall stands.\n";
const SHORT_THEIRS: &str = "The long beam holds.\n\nThe wall stands.\n";
const SHORT_BRAVO: &str = "Bravo:The beam holds.\n\nThe wall stands.\n";
const SHORT_TWICE: &str = "Bravo:The beam holds.\n\nAlpha:The beam holds.\n\nThe wall stands.\n";
const SHORT_BOTH: &str = "Alpha:The beam holds.\n\nThe long beam holds.\n\nThe wall stands.\n";
const OTHER: &str = "The road is wet.\n";
const BRAVO_OTHER: &str = "Bravo:The road is wet.\n";
const THIRD: &str = "The sun is low.\n";
const DELTA_THIRD: &str = "Delta:The sun is low.\n";
const TABLE: &str = "| a | b |\n| --- | --- |\n| 1 | 2 |\n\nEnd.\n";
const TABLE_TYPED: &str = "| a | b |\n| --- | --- |\n| 1Alpha | 2 |\n\nEnd.\n";

const SECOND_FILE: &str = "note.sync-conflict-20261225-101010-ABCDEFG.md";

const KNOWN: Known = &[
    (
        "saved, and deleted while closed",
        ALPHA_IS_NOWHERE,
        "A note deleted while Suzuri was closed comes back as an empty tab, with no line, no \
         question and no kept version of its text.",
        &[Open("note.md"), Front(""), Silent],
    ),
    (
        "unsaved, and killed where no drafts are to be restored",
        ALPHA_IS_NOWHERE,
        "With autosave and the restoring of unsaved text both off, words not saved are gone if \
         the program is killed.",
        &[Open("note.md"), Front(NOTE), File("note.md", NOTE)],
    ),
    (
        "words that a field could not write into its note, then quit",
        NOT_IN_TIME,
        "Quitting with words that a table cell could not take always waits until it is cut off, \
         and logs an error. The words are kept.",
        STILL_KEPT,
    ),
    (
        "words that a field could not write into its note, saved when quitting asks",
        "the program is still there",
        "A locked note with unsaved words: answering Save when quitting does nothing, and \
         Suzuri stays open without saying why.",
        STILL_KEPT,
    ),
];
const ALPHA_IS_NOWHERE: &str =
    "\"Alpha:\" is not on a page of note.md, in its file or in a kept version of it";
/// The words that a table cell could not take are there also for a program that was killed.
const STILL_KEPT: &[Step] = &[
    Crash,
    Start(Start::Folder),
    Open("table.md"),
    COPY_OF_THE_REFUSED,
];

fn folder() -> serde_json::Value {
    json!({
        "note.md": NOTE,
        "other.md": OTHER,
        "third.md": THIRD,
        "table.md": TABLE,
        "short.md": SHORT,
    })
}

/// One way in which a note is open twice and written in.
struct Twice {
    says: &'static str,
    saves: Saves,
    steps: &'static [&'static [Step]],
}

/// The note in two windows, the second in front. Both show what the file has.
const TWO_WINDOWS: &[Step] = &[
    Start(Start::Folder),
    Open("note.md"),
    NewWindow("note.md"),
    Front(NOTE),
];
/// Another program changed the paragraph that was being written, which is asked about there.
const ASKED_AT_THE_PARAGRAPH: &[Step] = &[
    Start(Start::Folder),
    Open("note.md"),
    Top("Alpha:"),
    Elsewhere("note.md", "The beam", "The long beam"),
    Wait(AT_REST),
    Shows(QUESTION),
];
/// The note in two columns of one window, the right one in front.
const TWO_COLUMNS: &[Step] = &[
    Start(Start::Folder),
    Open("note.md"),
    SecondColumn,
    Front(NOTE),
];

const IN_TWO_COLUMNS: &[Twice] = &[
    Twice {
        says: "a note with a question whose only tab is taken away is told again when it is back",
        saves: Saves::ByItself,
        steps: &[
            ASKED,
            &[TakeTabAway, Tabs(&[]), Wait(AT_REST), ShowsNot(STRIP)],
            &[
                PutTabBack,
                Wait(AT_REST),
                Shows(KEEP_BOTH),
                Front(SHORT_ALPHA),
            ],
        ],
    },
    Twice {
        says: "with a view for reading beside it, the page that writes is told, and both follow",
        saves: Saves::ByItself,
        steps: &[
            &[Start(Start::Folder), Open("short.md"), ReadingBeside],
            &[LeftColumn, Top("Alpha:")],
            &[
                Elsewhere("short.md", "The beam", "The long beam"),
                Wait(AT_REST),
                Shows(KEEP_BOTH),
                Front(SHORT_ALPHA),
                Button("Keep both"),
                Wait(AT_REST),
            ],
            &[
                Front(SHORT_BOTH),
                RightColumn,
                InVain("Zulu"),
                Front(SHORT_BOTH),
                File("short.md", SHORT_BOTH),
                ShowsNot(STRIP),
            ],
        ],
    },
    Twice {
        says: "a question at the paragraph that the other answer wins goes, the words here kept",
        saves: Saves::ByItself,
        steps: &[
            ASKED_AT_THE_PARAGRAPH,
            &[
                Writes("note.md", THEIRS),
                Wait(AT_REST),
                Wait(AT_REST),
                Front(THEIRS),
                ShowsNot(QUESTION),
                Unasked("note.md"),
                Kept("note.md", "Alpha:"),
            ],
        ],
    },
    Twice {
        says: "written in both columns, both have both, and the file",
        saves: Saves::ByItself,
        steps: &[
            TWO_COLUMNS,
            &[Bottom("Omega"), LeftColumn, Top("Alpha:"), Wait(AT_REST)],
            &[Written("note.md", ALPHA_OMEGA), Silent],
        ],
    },
    Twice {
        says: "written in both columns, both tabs closed and the note opened again",
        saves: Saves::ByItself,
        steps: &[
            TWO_COLUMNS,
            &[Bottom("Omega"), LeftColumn, Top("Alpha:")],
            // The first closes without a word, as the note is still open beside it.
            &[
                Press(keys::TAB),
                Press(keys::TAB),
                Tabs(&[]),
                Open("note.md"),
            ],
            &[Front(ALPHA_OMEGA), File("note.md", ALPHA_OMEGA), Silent],
        ],
    },
    Twice {
        says: "saving by hand: one tab of two closes unasked, and the other keeps the words",
        saves: Saves::ByHand,
        steps: &[
            TWO_COLUMNS,
            &[Top("Alpha:"), Press(keys::TAB), Silent, Tabs(&["note.md"])],
            &[Front(ALPHA), File("note.md", NOTE)],
        ],
    },
    Twice {
        says: "read in one column is read in both, and back",
        saves: Saves::ByItself,
        steps: &[
            TWO_COLUMNS,
            &[
                Read,
                InVain("Zulu"),
                LeftColumn,
                InVain("Zulu"),
                Read,
                Top("Alpha:"),
            ],
            &[Wait(AT_REST), Written("note.md", ALPHA), Silent],
        ],
    },
    Twice {
        says: "a note turned to reading is still told, and Keep both saves both",
        saves: Saves::ByItself,
        steps: &[
            &[Start(Start::Folder), Open("short.md"), Top("Alpha:")],
            &[
                Elsewhere("short.md", "The beam", "The long beam"),
                Read,
                Wait(AT_REST),
            ],
            &[InVain("Zulu"), Shows(KEEP_BOTH), Front(SHORT_ALPHA)],
            &[Button("Keep both"), Wait(AT_REST), Front(SHORT_BOTH)],
            &[File("short.md", SHORT_BOTH), ShowsNot(STRIP)],
            &[UndoIsCalled("Out of reading mode, Undo")],
        ],
    },
    Twice {
        says: "a note with a question whose first tab is closed is still told in the other",
        saves: Saves::ByItself,
        steps: &[
            &[Start(Start::Folder), Open("short.md"), Top("Alpha:")],
            &[
                Elsewhere("short.md", "The beam", "The long beam"),
                Wait(AT_REST),
            ],
            &[
                Shows(KEEP_BOTH),
                SecondColumn,
                LeftColumn,
                Press(keys::TAB),
                Wait(AT_REST),
            ],
            &[
                Shows(KEEP_BOTH),
                Front(SHORT_ALPHA),
                Button("Keep both"),
                Wait(AT_REST),
            ],
            &[
                Front(SHORT_BOTH),
                File("short.md", SHORT_BOTH),
                ShowsNot(STRIP),
            ],
        ],
    },
];

/// What "Keep both" makes of two pages that were quit at once.
const EVERY_VERSION: &str = concat!(
    "Alpha:The beam holds.\n\n",
    note!(
        "The beam holds.",
        "The wall stands.",
        "The roof stays.\n\nThe roof stays.Omega"
    )
);

const SAME_FOLDER: &[Step] = &[
    Start(Start::Both),
    Wait(AT_REST),
    NewWindow(""),
    Wait(AT_REST),
    Windows(2),
    Front(NOTE),
];

// Make the first window write its layout last even on a test desk without a mouse click.
const BACK_TO_FIRST: &[Step] = &[
    Wait(AT_REST),
    Window(0),
    Front(NOTE),
    Open("other.md"),
    Press(keys::TAB),
    Front(NOTE),
    Wait(5000),
    Crash,
];

const IN_TWO_WINDOWS: &[Twice] = &[
    Twice {
        says: "one folder, a new page opened in both windows comes back once",
        saves: Saves::ByItself,
        steps: &[
            &[
                Start(Start::Both),
                Press(keys::NEW_PAGE),
                Type("Delta"),
                Wait(AT_REST),
            ],
            &[NewWindow(""), Wait(AT_REST), Front("Delta"), Crash],
            &[
                Start(Start::Folder),
                Tabs(&["note.md", UNTITLED]),
                Page(UNTITLED, "Delta"),
            ],
            &[
                Wait(AT_REST),
                Crash,
                Start(Start::Folder),
                Tabs(&["note.md", UNTITLED]),
                Front("Delta"),
                Press(keys::TAB),
                GivesUp("Delta"),
                Answer("Don't Save"),
                Wait(AT_REST),
                Crash,
                Start(Start::Folder),
                Tabs(&["note.md"]),
                NoPageWith("Delta"),
            ],
        ],
    },
    Twice {
        says: "two separate new pages with the same words keep both tabs",
        saves: Saves::ByItself,
        steps: &[
            &[Start(Start::Both), Press(keys::NEW_PAGE), Type("Delta")],
            &[Press(keys::NEW_PAGE), Type("Delta"), Wait(AT_REST), Crash],
            &[
                Start(Start::Folder),
                Tabs(&["note.md", UNTITLED, UNTITLED]),
                Page(UNTITLED, "Delta"),
            ],
        ],
    },
    Twice {
        says: "one folder, back to the first window before a crash, the new page comes back",
        saves: Saves::ByItself,
        steps: &[
            SAME_FOLDER,
            &[Press(keys::NEW_PAGE), Type("Delta")],
            BACK_TO_FIRST,
            &[
                Start(Start::Folder),
                Tabs(&["note.md", UNTITLED]),
                Front("Delta"),
                File("note.md", NOTE),
                Wait(AT_REST),
                Quit,
                Start(Start::Folder),
                Tabs(&["note.md", UNTITLED]),
                Page(UNTITLED, "Delta"),
            ],
        ],
    },
    Twice {
        says: "one folder, back to the first window before a crash, the draft comes back once",
        saves: Saves::ByHand,
        steps: &[
            SAME_FOLDER,
            &[Top("Alpha:")],
            BACK_TO_FIRST,
            &[
                Start(Start::Both),
                Tabs(&["note.md"]),
                Front(ALPHA),
                File("note.md", NOTE),
                Wait(AT_REST),
                Quit,
                Start(Start::Both),
                Tabs(&["note.md"]),
                Front(ALPHA),
                File("note.md", NOTE),
            ],
        ],
    },
    Twice {
        says: "written in the second window, the first has the old text and then follows",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Top("Alpha:"),
                Window(0),
                Front(NOTE),
                Wait(AT_REST),
                Front(ALPHA),
            ],
            &[Written("note.md", ALPHA), Silent],
        ],
    },
    Twice {
        says: "written in two paragraphs in two windows, all come to have both",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Window(0),
                Top("Alpha:"),
                Wait(300),
                Window(1),
                Front(NOTE),
                Bottom("Omega"),
            ],
            &[Wait(AT_REST), Wait(AT_REST), Wait(AT_REST), Wait(AT_REST)],
            &[Written("note.md", ALPHA_OMEGA), ShowsNot(STRIP)],
        ],
    },
    Twice {
        says: "written in one paragraph in two windows: one stays, the other is kept and told",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Top("Bravo:"),
                Window(0),
                Front(NOTE),
                Top("Alpha:"),
                Press(keys::SAVE),
            ],
            &[Window(1), Wait(AT_REST), Written("note.md", BRAVO)],
            &[
                PutAside("note.md", Why::OtherVersion, "Alpha:"),
                Shows(QUESTION),
            ],
        ],
    },
    Twice {
        says: "a second window for reading, another version from elsewhere: told, both kept",
        saves: Saves::ByItself,
        steps: &[
            &[
                Start(Start::Folder),
                Open("short.md"),
                NewWindow("short.md"),
                Read,
            ],
            &[InVain("Zulu"), Window(0), Top("Alpha:")],
            &[
                Elsewhere("short.md", "The beam", "The long beam"),
                Wait(AT_REST),
            ],
            &[
                Shows(KEEP_BOTH),
                Front(SHORT_ALPHA),
                File("short.md", SHORT_THEIRS),
            ],
            &[
                Button("Keep both"),
                Wait(AT_REST),
                Page("short.md", SHORT_BOTH),
            ],
            &[File("short.md", SHORT_BOTH), ShowsNot(STRIP)],
        ],
    },
    Twice {
        says: "written in the first window, the second closed and opened again has it",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Window(0),
                Top("Alpha:"),
                Window(1),
                Press(keys::WINDOW),
                Window(0),
            ],
            &[Wait(AT_REST), NewWindow("note.md"), Front(ALPHA)],
            &[Written("note.md", ALPHA), Silent],
        ],
    },
    Twice {
        says: "written in both windows, the second closed at once and opened again",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Window(0),
                Top("Alpha:"),
                Window(1),
                Bottom("Omega"),
                Press(keys::WINDOW),
            ],
            &[
                Window(0),
                Wait(AT_REST),
                Wait(AT_REST),
                NewWindow("note.md"),
                Front(ALPHA_OMEGA),
            ],
            &[Written("note.md", ALPHA_OMEGA)],
        ],
    },
    Twice {
        says: "written in both windows, both come to have both, quit and started",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Window(0),
                Top("Alpha:"),
                Wait(300),
                Window(1),
                Bottom("Omega"),
            ],
            &[Wait(AT_REST), Wait(AT_REST), Wait(AT_REST), Wait(AT_REST)],
            &[Quit, Start(Start::Nothing), Wait(AT_REST)],
            &[Written("note.md", ALPHA_OMEGA)],
        ],
    },
    Twice {
        says: "written in both windows in the same moment: one stays, the other is kept and told",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[Window(0), Top("Alpha:"), Window(1), Bottom("Omega")],
            &[
                Wait(AT_REST),
                Wait(AT_REST),
                EitherStays("note.md", [ALPHA, OMEGA], ["Alpha:", "Omega"]),
            ],
        ],
    },
    Twice {
        says: "written in both windows and quit at once, the words of both are there after",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Window(0),
                Top("Alpha:"),
                Window(1),
                Bottom("Omega"),
                Quit,
                Start(Start::Nothing),
            ],
            &[
                Wait(AT_REST),
                Page("note.md", ALPHA),
                File("note.md", OMEGA),
            ],
            &[
                PutAside("note.md", Why::WhileClosed, "Omega"),
                Shows(KEEP_BOTH),
            ],
            &[Button("Keep both"), Wait(AT_REST), Front(EVERY_VERSION)],
            &[File("note.md", EVERY_VERSION), ShowsNot(STRIP)],
        ],
    },
    Twice {
        says: "saving by hand: unsaved words in both windows are there after quit and start",
        saves: Saves::ByHand,
        steps: &[
            TWO_WINDOWS,
            &[
                Window(0),
                Top("Alpha:"),
                Window(1),
                Bottom("Omega"),
                Quit,
                Start(Start::Nothing),
            ],
            // Each window comes back with its own words.
            &[Wait(AT_REST), Windows(2), Window(0), Front(ALPHA)],
            &[Window(1), Front(OMEGA), File("note.md", NOTE)],
        ],
    },
    Twice {
        says: "written in the first window, a second one for reading follows and takes nothing",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Read,
                InVain("Zulu"),
                Window(0),
                Top("Alpha:"),
                Wait(AT_REST),
            ],
            &[Window(1), Front(ALPHA), InVain("Zulu")],
            &[Written("note.md", ALPHA), Silent],
        ],
    },
    Twice {
        says: "a window for reading is closed while the other has unwritten words",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Read,
                Window(0),
                Top("Alpha:"),
                Window(1),
                Press(keys::WINDOW),
                Window(0),
            ],
            &[Front(ALPHA), Wait(AT_REST), File("note.md", ALPHA), Silent],
        ],
    },
    Twice {
        says: "saving by hand: the second window follows what the first saved",
        saves: Saves::ByHand,
        steps: &[
            TWO_WINDOWS,
            &[
                Window(0),
                Top("Alpha:"),
                Window(1),
                Front(NOTE),
                File("note.md", NOTE),
            ],
            &[
                Window(0),
                Press(keys::SAVE),
                Window(1),
                Wait(AT_REST),
                Front(ALPHA),
            ],
            &[Written("note.md", ALPHA)],
        ],
    },
    Twice {
        says: "saving by hand: what the first window saves is joined into the second's words",
        saves: Saves::ByHand,
        steps: &[
            TWO_WINDOWS,
            &[
                Bottom("Omega"),
                Window(0),
                Front(NOTE),
                Top("Alpha:"),
                Press(keys::SAVE),
            ],
            &[
                Window(1),
                Wait(AT_REST),
                Front(ALPHA_OMEGA),
                Window(0),
                Front(ALPHA_OMEGA),
            ],
            &[File("note.md", ALPHA_OMEGA), ShowsNot(STRIP)],
        ],
    },
    Twice {
        says: "saving by hand: a window that closes with unsaved words asks, and Save writes them",
        saves: Saves::ByHand,
        steps: &[
            TWO_WINDOWS,
            &[Bottom("Omega"), Press(keys::WINDOW), Asks("note.md")],
            &[Answer("Save"), File("note.md", OMEGA)],
            &[Window(0), Wait(AT_REST), Front(OMEGA)],
        ],
    },
    Twice {
        says: "saving by hand: a window that closes with unsaved words asks, and may give them up",
        saves: Saves::ByHand,
        steps: &[
            TWO_WINDOWS,
            &[Bottom("Omega"), Press(keys::WINDOW), Asks("note.md")],
            &[GivesUp("Omega"), Answer("Don't Save"), Wait(AT_REST)],
            &[Window(0), Front(NOTE), File("note.md", NOTE)],
            &[NothingPutAside("note.md"), Silent],
        ],
    },
    Twice {
        says: "deleted elsewhere and written in both windows, each asks and keeps its words",
        saves: Saves::ByItself,
        steps: &[
            TWO_WINDOWS,
            &[
                Deletes("note.md"),
                Window(0),
                Top("Alpha:"),
                Window(1),
                Top("Bravo:"),
            ],
            &[Wait(AT_REST), Press(keys::TAB)],
            &[Asks("note.md"), Asks("unsaved edits"), Answer("Cancel")],
            &[Front(BRAVO), Window(0), Press(keys::TAB)],
            &[Asks("note.md"), Asks("unsaved edits"), Answer("Cancel")],
            &[Front(ALPHA)],
            &[NoFile("note.md")],
        ],
    },
    Twice {
        says: "saved in one window while the other has words: told, and both follow the answer",
        saves: Saves::ByHand,
        steps: &[
            &[
                Start(Start::Folder),
                Open("short.md"),
                NewWindow("short.md"),
                Top("Bravo:"),
            ],
            &[
                Window(0),
                Top("Alpha:"),
                Press(keys::SAVE),
                Window(1),
                Wait(AT_REST),
            ],
            &[
                Shows(KEEP_BOTH),
                Front(SHORT_BRAVO),
                File("short.md", SHORT_ALPHA),
            ],
            &[Button("Keep both"), Wait(AT_REST), Front(SHORT_TWICE)],
            &[Window(0), Front(SHORT_TWICE), ShowsNot(STRIP)],
        ],
    },
];

fn twice(cx: &TestAppContext, rows: &[Twice]) {
    let mut table = Table::new(cx, KNOWN);
    for row in rows {
        table.row(
            row.says.to_string(),
            folder(),
            row.saves,
            &row.steps.concat(),
        );
    }
    table.done();
}

mod two_windows_lose_nothing {
    use super::*;

    #[gpui::test]
    fn in_two_columns(cx: &mut TestAppContext) {
        twice(cx, IN_TWO_COLUMNS);
    }

    #[gpui::test]
    fn in_two_windows(cx: &mut TestAppContext) {
        twice(cx, IN_TWO_WINDOWS);
    }
}

/// How the program is left: the steps, and what goes with them.
type Leaving = &'static [Step];
const QUIT: Leaving = &[Quit, Gone];
const CRASH: Leaving = &[Crash];
/// The last window is closed, which quits the program as on Linux and Windows.
const CLOSE: Leaving = &[Press(keys::WINDOW), Gone];
/// Quitting asks about unsaved words where no drafts are kept.
const THROW_AWAY: Leaving = &[
    QuitAsks("note.md"),
    GivesUp("Alpha:"),
    Answer("Don't Save"),
    Gone,
];
const SAVE_WHEN_ASKED: Leaving = &[QuitAsks("note.md"), Answer("Save"), Gone];

const STARTS: [Start; 4] = [Start::Nothing, Start::Folder, Start::File, Start::Both];
const BOTH: &[Saves] = &[Saves::ByItself, Saves::ByHand];
const BY_ITSELF: &[Saves] = &[Saves::ByItself];
const BY_HAND: &[Saves] = &[Saves::ByHand];
/// With drafts kept, without, or each in turn.
const KEPT: &[bool] = &[true];
const NOT_KEPT: &[bool] = &[false];
const EITHER: &[bool] = &[true, false];

/// At which of the four starts each way of saving and leaving of a row is tried.
#[derive(Clone, Copy)]
enum At {
    /// Where unsaved or changed words have to find their way back.
    Every,
    /// One or two of them, others for each way, so that a row meets all four.
    One,
    Two,
    /// Where the start is what the row is about, or the program never gets as far as it.
    Only(&'static [Start]),
}

impl At {
    fn has(self, start: Start, turn: usize) -> bool {
        let is = |turn: usize| STARTS[turn % STARTS.len()] == start;
        match self {
            At::Every => true,
            At::One => is(turn),
            At::Two => is(turn) || is(turn + 2),
            At::Only(starts) => starts.contains(&start),
        }
    }
}

/// A state in which the program is left, and how all is after the next start. It is tried with each
/// of these ways of saving and leaving.
struct Left {
    says: &'static str,
    saves: &'static [Saves],
    drafts: &'static [bool],
    leaving: &'static [Leaving],
    at: At,
    before: &'static [&'static [Step]],
    /// What happens while the program is closed.
    meanwhile: &'static [Step],
    after: &'static [&'static [Step]],
}

/// What most rows are.
const LEFT: Left = Left {
    says: "",
    saves: BOTH,
    drafts: KEPT,
    leaving: &[QUIT, CRASH],
    at: At::One,
    before: &[],
    meanwhile: &[],
    after: &[],
};

const NOTE_OPEN: &[Step] = &[Start(Start::Folder), Open("note.md")];

const SAVED: &[Left] = &[
    Left {
        says: "saved by hand",
        drafts: EITHER,
        before: &[
            NOTE_OPEN,
            &[Top("Alpha:"), Press(keys::SAVE), Wait(AT_REST)],
        ],
        after: &[&[Written("note.md", ALPHA), Silent]],
        ..LEFT
    },
    Left {
        says: "written by itself",
        saves: BY_ITSELF,
        drafts: EITHER,
        before: &[
            NOTE_OPEN,
            &[Top("Alpha:"), Wait(AT_REST), File("note.md", ALPHA)],
        ],
        after: &[&[Written("note.md", ALPHA), Silent]],
        ..LEFT
    },
    Left {
        says: "left right after the last letter",
        saves: BY_ITSELF,
        drafts: EITHER,
        leaving: &[QUIT],
        before: &[NOTE_OPEN, &[Top("Alpha:")]],
        meanwhile: &[File("note.md", ALPHA)],
        after: &[&[Written("note.md", ALPHA), Silent]],
        ..LEFT
    },
    Left {
        says: "killed half a second after the last letter",
        saves: BY_ITSELF,
        leaving: &[CRASH],
        before: &[
            NOTE_OPEN,
            &[Top("Alpha:"), Wait(500), File("note.md", NOTE)],
        ],
        after: &[&[Written("note.md", ALPHA)]],
        ..LEFT
    },
    Left {
        says: "saved, then started empty, where the note opens at the old place",
        saves: BY_ITSELF,
        leaving: &[QUIT],
        // Quit at once, before the place is written down for the move itself.
        before: &[&[EmptyStart], NOTE_OPEN, &[Top("Alpha:")]],
        after: &[&[
            Open("note.md"),
            Type("Beta"),
            Wait(AT_REST),
            Written("note.md", ALPHA_BETA),
        ]],
        ..LEFT
    },
];

const UNSAVED: &[Left] = &[
    Left {
        says: "unsaved",
        saves: BY_HAND,
        at: At::Every,
        before: &[NOTE_OPEN, &[Top("Alpha:"), Wait(AT_REST)]],
        meanwhile: &[File("note.md", NOTE)],
        after: &[&[Page("note.md", ALPHA), File("note.md", NOTE), Silent]],
        ..LEFT
    },
    Left {
        says: "unsaved, thrown away when quitting asks",
        saves: BY_HAND,
        drafts: NOT_KEPT,
        leaving: &[THROW_AWAY],
        before: &[NOTE_OPEN, &[Top("Alpha:"), Wait(AT_REST)]],
        after: &[&[
            Open("note.md"),
            Front(NOTE),
            File("note.md", NOTE),
            NothingPutAside("note.md"),
            Silent,
        ]],
        ..LEFT
    },
    Left {
        says: "unsaved, saved when quitting asks",
        saves: BY_HAND,
        drafts: NOT_KEPT,
        leaving: &[SAVE_WHEN_ASKED],
        before: &[NOTE_OPEN, &[Top("Alpha:"), Wait(AT_REST)]],
        meanwhile: &[File("note.md", ALPHA)],
        after: &[&[
            Open("note.md"),
            Front(ALPHA),
            File("note.md", ALPHA),
            Silent,
        ]],
        ..LEFT
    },
    Left {
        says: "unsaved, and killed where no drafts are to be restored",
        saves: BY_HAND,
        drafts: NOT_KEPT,
        leaving: &[CRASH],
        before: &[NOTE_OPEN, &[Top("Alpha:"), Wait(AT_REST)]],
        after: &[&[
            File("note.md", NOTE),
            PutAside("note.md", Why::NotOpened, "Alpha"),
        ]],
        ..LEFT
    },
    Left {
        says: "unsaved, and restoring turned off before the next start",
        saves: BY_HAND,
        at: At::Every,
        before: &[NOTE_OPEN, &[Top("Alpha:"), Wait(AT_REST)]],
        meanwhile: &[NoDrafts],
        after: &[&[
            File("note.md", NOTE),
            PutAside("note.md", Why::NotOpened, "Alpha"),
            Shows(LINE),
        ]],
        ..LEFT
    },
    Left {
        says: "words thrown away with Don't Save stay gone",
        saves: BY_HAND,
        before: &[
            NOTE_OPEN,
            &[
                Top("Alpha:"),
                Wait(AT_REST),
                Press(keys::TAB),
                Asks("note.md"),
            ],
            &[GivesUp("Alpha:"), Answer("Don't Save"), Wait(AT_REST)],
        ],
        after: &[&[
            Open("note.md"),
            Front(NOTE),
            File("note.md", NOTE),
            NothingPutAside("note.md"),
            Silent,
        ]],
        ..LEFT
    },
    Left {
        says: "a folder that cannot be written, told again after the start",
        saves: BY_ITSELF,
        before: &[
            NOTE_OPEN,
            &[
                ReadOnly(Some("")),
                Top("Alpha:"),
                Wait(AT_REST),
                Wait(AT_REST),
                Shows(STRIP),
            ],
        ],
        meanwhile: &[File("note.md", NOTE)],
        after: &[&[
            Wait(AT_REST),
            Open("note.md"),
            Front(ALPHA),
            File("note.md", NOTE),
            Shows(STRIP),
            // The page still takes words.
            Bottom("Omega"),
            Front(ALPHA_OMEGA),
        ]],
        ..LEFT
    },
    Left {
        says: "a folder that cannot be written, and the page still takes words after the start",
        saves: BY_HAND,
        before: &[
            NOTE_OPEN,
            &[
                ReadOnly(Some("")),
                Top("Alpha:"),
                Press(keys::SAVE),
                Wait(AT_REST),
            ],
            &[Asks("Failed to save"), Answer("OK")],
        ],
        meanwhile: &[File("note.md", NOTE)],
        after: &[&[
            Open("note.md"),
            Front(ALPHA),
            File("note.md", NOTE),
            Bottom("Omega"),
            Front(ALPHA_OMEGA),
        ]],
        ..LEFT
    },
    Left {
        says: "a disk that takes no file",
        saves: BY_ITSELF,
        before: &[
            NOTE_OPEN,
            &[
                FilesFull(true),
                Top("Alpha:"),
                Press(keys::SAVE),
                Wait(AT_REST),
            ],
        ],
        meanwhile: &[File("note.md", NOTE), FilesFull(false)],
        after: &[&[Written("note.md", ALPHA)]],
        ..LEFT
    },
    Left {
        says: "a disk that takes no file",
        saves: BY_HAND,
        before: &[
            NOTE_OPEN,
            &[
                FilesFull(true),
                Top("Alpha:"),
                Press(keys::SAVE),
                Wait(AT_REST),
            ],
        ],
        meanwhile: &[File("note.md", NOTE), FilesFull(false)],
        after: &[&[Page("note.md", ALPHA), File("note.md", NOTE)]],
        ..LEFT
    },
];

const ASKED: &[Step] = &[
    Start(Start::Folder),
    Open("short.md"),
    Top("Alpha:"),
    Elsewhere("short.md", "The beam", "The long beam"),
    Wait(AT_REST),
    Shows(KEEP_BOTH),
];
const BOTH_AND_OMEGA: &str =
    "Alpha:The beam holds.\n\nThe long beam holds.\n\nThe wall stands.Omega\n\nThe wall stands.\n";

const WAITING: &[Left] = &[
    Left {
        says: "a question drawn at the paragraph",
        at: At::Two,
        before: &[
            NOTE_OPEN,
            &[
                Top("Alpha:"),
                Elsewhere("note.md", "The beam", "The long beam"),
            ],
            &[Wait(AT_REST), Shows(QUESTION)],
        ],
        after: &[&[
            Open("note.md"),
            Front(ALPHA),
            PutAside("note.md", Why::OtherVersion, "The long beam"),
            Shows(QUESTION),
            ShowsNot(LINE),
        ]],
        ..LEFT
    },
    Left {
        says: "a question waiting",
        at: At::Two,
        before: &[ASKED],
        meanwhile: &[File("short.md", SHORT_THEIRS)],
        after: &[&[
            Open("short.md"),
            Front(SHORT_ALPHA),
            File("short.md", SHORT_THEIRS),
            Shows(KEEP_BOTH),
            // Typing on writes nothing while the question waits.
            Bottom("Omega"),
            Wait(AT_REST),
            Wait(AT_REST),
            File("short.md", SHORT_THEIRS),
            Button("Keep both"),
            Wait(AT_REST),
            Front(BOTH_AND_OMEGA),
            File("short.md", BOTH_AND_OMEGA),
            ShowsNot(STRIP),
        ]],
        ..LEFT
    },
    Left {
        says: "a question that the file answers while the program is closed",
        before: &[ASKED],
        meanwhile: &[Writes("short.md", SHORT_ALPHA)],
        after: &[&[
            Open("short.md"),
            Front(SHORT_ALPHA),
            File("short.md", SHORT_ALPHA),
            ShowsNot(STRIP),
        ]],
        ..LEFT
    },
    Left {
        says: "a question that the other answer wins while the program is closed",
        saves: BY_ITSELF,
        before: &[ASKED_AT_THE_PARAGRAPH],
        meanwhile: &[Writes("note.md", THEIRS)],
        after: &[&[
            Open("note.md"),
            Front(THEIRS),
            File("note.md", THEIRS),
            ShowsNot(QUESTION),
            Unasked("note.md"),
            Kept("note.md", "Alpha:"),
        ]],
        ..LEFT
    },
    Left {
        says: "quit before the program heard of another version",
        saves: BY_ITSELF,
        leaving: &[QUIT],
        before: &[
            NOTE_OPEN,
            &[
                HoldNews(true),
                Top("Alpha:"),
                Elsewhere("note.md", "The beam", "The long beam"),
            ],
        ],
        meanwhile: &[File("note.md", THEIRS), HoldNews(false)],
        after: &[&[
            Open("note.md"),
            Front(ALPHA),
            File("note.md", THEIRS),
            Shows(KEEP_BOTH),
        ]],
        ..LEFT
    },
    Left {
        says: "saved over another version the program had not heard of",
        saves: BY_ITSELF,
        before: &[
            NOTE_OPEN,
            &[
                HoldNews(true),
                Top("Alpha:"),
                Elsewhere("note.md", "The beam", "The long beam"),
            ],
            &[Wait(AT_REST)],
        ],
        meanwhile: &[File("note.md", ALPHA), HoldNews(false)],
        after: &[&[
            Open("note.md"),
            Front(ALPHA),
            File("note.md", ALPHA),
            PutAside("note.md", Why::OtherVersion, "The long beam"),
            Shows(QUESTION),
        ]],
        ..LEFT
    },
    Left {
        says: "a question in one tab, unsaved words in another, and a page without a file",
        saves: BY_HAND,
        at: At::Two,
        before: &[
            &[Start(Start::Folder), Open("other.md"), Top("Bravo:")],
            &[Press(keys::NEW_PAGE), Type("Delta")],
            &[Open("short.md"), Top("Alpha:")],
            &[
                Elsewhere("short.md", "The beam", "The long beam"),
                Wait(AT_REST),
                Shows(KEEP_BOTH),
            ],
        ],
        // Started twice, one after the other.
        after: &[
            &[Page("short.md", SHORT_ALPHA), Page("other.md", BRAVO_OTHER)],
            &[
                Page(UNTITLED, "Delta"),
                File("short.md", SHORT_THEIRS),
                File("other.md", OTHER),
            ],
            &[
                Quit,
                Start(Start::Folder),
                Wait(AT_REST),
                Page("short.md", SHORT_ALPHA),
            ],
            &[Page("other.md", BRAVO_OTHER), Page(UNTITLED, "Delta")],
            &[File("short.md", SHORT_THEIRS)],
        ],
        ..LEFT
    },
];

const NO_FILE: &[Left] = &[
    Left {
        says: "a page without a file",
        before: &[&[
            Start(Start::Folder),
            Press(keys::NEW_PAGE),
            Type("Alpha"),
            Wait(AT_REST),
        ]],
        after: &[&[Page(UNTITLED, "Alpha"), Silent]],
        ..LEFT
    },
    Left {
        says: "a page without a file, thrown away when quitting asks",
        drafts: NOT_KEPT,
        leaving: &[&[
            QuitAsks("unsaved"),
            GivesUp("Alpha"),
            Answer("Don't Save"),
            Gone,
        ]],
        before: &[&[
            Start(Start::Folder),
            Press(keys::NEW_PAGE),
            Type("Alpha"),
            Wait(AT_REST),
        ]],
        after: &[&[NoPageWith("Alpha"), Silent]],
        ..LEFT
    },
    Left {
        says: "a new page with a name, and a file of that name made while closed",
        saves: BY_HAND,
        leaving: &[CRASH],
        before: &[&[
            Start(Start::Folder),
            Open("Blue.md"),
            Type("Alpha"),
            Wait(AT_REST),
        ]],
        meanwhile: &[NoFile("Blue.md"), Writes("Blue.md", "Theirs.\n")],
        after: &[&[
            Wait(AT_REST),
            Open("Blue.md"),
            Front("Alpha"),
            File("Blue.md", "Theirs.\n"),
            Shows(STRIP),
        ]],
        ..LEFT
    },
];

const SAVED_ALPHA: &[Step] = &[
    Start(Start::Folder),
    Open("note.md"),
    Top("Alpha:"),
    Press(keys::SAVE),
    Wait(AT_REST),
];
const UNSAVED_ALPHA: &[Step] = &[
    Start(Start::Folder),
    Open("note.md"),
    Top("Alpha:"),
    Wait(AT_REST),
];
/// What was joined by nobody waits to be asked about.
const NOT_JOINED: &[Step] = &[
    Open("note.md"),
    Front(ALPHA),
    File("note.md", THEIR_WALL),
    Shows(KEEP_BOTH),
];

const CHANGED: &[Left] = &[
    Left {
        says: "saved, and changed while closed, which is told once",
        drafts: EITHER,
        before: &[SAVED_ALPHA],
        meanwhile: &[Elsewhere("note.md", "The wall", "The old wall")],
        after: &[
            &[Open("note.md"), Front(ALPHA_THEIR_WALL)],
            &[File("note.md", ALPHA_THEIR_WALL), Shows(LINE)],
            &[PutAside("note.md", Why::WhileClosed, "The wall stands.")],
            // Long enough to be read.
            &[
                Wait(25_000),
                Quit,
                Start(Start::Nothing),
                Wait(AT_REST),
                Open("note.md"),
            ],
            &[Front(ALPHA_THEIR_WALL), ShowsNot(LINE)],
        ],
        ..LEFT
    },
    Left {
        says: "unsaved, and another paragraph changed while closed",
        saves: BY_HAND,
        at: At::Every,
        before: &[UNSAVED_ALPHA],
        meanwhile: &[Elsewhere("note.md", "The wall", "The old wall")],
        after: &[NOT_JOINED],
        ..LEFT
    },
    Left {
        says: "unsaved, and changed while closed with the time the file had",
        saves: BY_HAND,
        before: &[UNSAVED_ALPHA],
        meanwhile: &[
            SameTime("note.md"),
            Elsewhere("note.md", "The wall", "The old wall"),
        ],
        after: &[
            NOT_JOINED,
            &[PutAside("note.md", Why::WhileClosed, "The old wall")],
        ],
        ..LEFT
    },
    Left {
        says: "saved, and a second file of a sync program came while closed, told once",
        before: &[SAVED_ALPHA],
        meanwhile: &[Writes(SECOND_FILE, "Words from afar.\n")],
        after: &[
            &[
                Open("note.md"),
                Front(ALPHA),
                File("note.md", ALPHA),
                Shows(LINE),
            ],
            &[PutAside("note.md", Why::SecondFile, "Words from afar.")],
            &[
                Wait(25_000),
                Quit,
                Start(Start::Nothing),
                Wait(AT_REST),
                Open("note.md"),
            ],
            &[Front(ALPHA), ShowsNot(LINE)],
        ],
        ..LEFT
    },
];

/// A note that was deleted is still on its page, and its file is not made again unasked.
const STILL_THERE: &[Step] = &[Page("note.md", ALPHA), NoFile("note.md")];
const ASKS_AT_CLOSING: &[Step] = &[
    Open("note.md"),
    Press(keys::TAB),
    Asks("deleted"),
    Answer("Cancel"),
    Front(ALPHA),
    NoFile("note.md"),
];

const DELETED: &[Left] = &[
    Left {
        says: "saved, and deleted while closed",
        drafts: EITHER,
        before: &[SAVED_ALPHA],
        meanwhile: &[Deletes("note.md")],
        after: &[STILL_THERE, ASKS_AT_CLOSING],
        ..LEFT
    },
    Left {
        says: "unsaved, and deleted while closed",
        saves: BY_HAND,
        before: &[UNSAVED_ALPHA],
        meanwhile: &[Deletes("note.md")],
        after: &[
            STILL_THERE,
            &[
                Open("note.md"),
                Shows(STRIP),
                Press(keys::TAB),
                Asks("unsaved edits"),
            ],
            &[Answer("Cancel"), Front(ALPHA), NoFile("note.md")],
        ],
        ..LEFT
    },
    Left {
        says: "saved, and put back with other words while closed",
        before: &[SAVED_ALPHA],
        meanwhile: &[Deletes("note.md"), Writes("note.md", "New words.\n")],
        after: &[&[
            Open("note.md"),
            Front("New words.\n"),
            File("note.md", "New words.\n"),
            PutAside("note.md", Why::WhileClosed, "Alpha"),
            Shows(LINE),
        ]],
        ..LEFT
    },
];

const AGAIN: &[Step] = &[Quit, Start(Start::Nothing), Wait(AT_REST)];

const DELETED_BEFORE_LEAVING: &[Left] = &[
    Left {
        says: "deleted elsewhere before leaving, then written in",
        leaving: &[QUIT, CRASH, CLOSE],
        before: &[SAVED_ALPHA, &[Deletes("note.md"), Wait(AT_REST)]],
        meanwhile: &[NoFile("note.md")],
        after: &[
            STILL_THERE,
            AGAIN,
            STILL_THERE,
            &[
                Open("note.md"),
                Bottom("Omega"),
                Wait(AT_REST),
                NoFile("note.md"),
                Shows(STRIP),
            ],
            &[
                Quit,
                Start(Start::Nothing),
                Wait(AT_REST),
                Page("note.md", ALPHA_OMEGA),
            ],
            &[NoFile("note.md")],
        ],
        ..LEFT
    },
    Left {
        says: "deleted elsewhere before leaving, with no drafts",
        drafts: NOT_KEPT,
        leaving: &[QUIT, CRASH, CLOSE],
        before: &[SAVED_ALPHA, &[Deletes("note.md"), Wait(AT_REST)]],
        meanwhile: &[NoFile("note.md")],
        after: &[STILL_THERE, AGAIN, STILL_THERE],
        ..LEFT
    },
    Left {
        says: "deleted elsewhere before leaving, and put back after the start",
        before: &[SAVED_ALPHA, &[Deletes("note.md"), Wait(AT_REST)]],
        after: &[
            STILL_THERE,
            &[
                Writes("note.md", "Returned.\n"),
                Wait(AT_REST),
                Open("note.md"),
                Front("Returned.\n"),
                File("note.md", "Returned.\n"),
                PutAside("note.md", Why::Deleted, ALPHA),
            ],
        ],
        ..LEFT
    },
    Left {
        says: "deleted elsewhere before leaving, and put back with other words while closed",
        leaving: &[QUIT, CRASH, CLOSE],
        before: &[SAVED_ALPHA, &[Deletes("note.md"), Wait(AT_REST)]],
        meanwhile: &[Writes("note.md", "New words.\n")],
        after: &[&[
            Open("note.md"),
            Front("New words.\n"),
            File("note.md", "New words.\n"),
            Kept("note.md", ALPHA),
        ]],
        ..LEFT
    },
];

const THREE_TABS: &[&[Step]] = &[
    NOTE_OPEN,
    &[
        Top("Alpha:"),
        Open("other.md"),
        Top("Bravo:"),
        Open("third.md"),
        Top("Delta:"),
    ],
    &[Open("other.md"), Wait(AT_REST)],
];
const ALL_THREE: &[Step] = &[
    Windows(1),
    Tabs(&["note.md", "other.md", "third.md"]),
    Page("note.md", ALPHA),
    Page("other.md", BRAVO_OTHER),
    Page("third.md", DELTA_THIRD),
    Silent,
];

const TABS: &[Left] = &[
    Left {
        says: "three tabs, the second in front",
        at: At::Only(&[Start::Nothing, Start::Folder]),
        before: THREE_TABS,
        after: &[ALL_THREE, &[Front(BRAVO_OTHER)]],
        ..LEFT
    },
    Left {
        says: "three tabs, and the start asks for the first",
        at: At::Only(&[Start::File, Start::Both]),
        before: THREE_TABS,
        after: &[ALL_THREE, &[Front(ALPHA)]],
        ..LEFT
    },
];

const HELD_IN_A_FIELD: &[Step] = &[
    Start(Start::Folder),
    Open("table.md"),
    Click("mdlp-cell-0-0"),
    Type("Alpha"),
    LockedAsComes("x", "Alphax"),
    Wait(AT_REST),
];
/// A copy of the words that the cell could not take. The app says so once the field is gone: until
/// then they are on the screen.
const COPY_OF_THE_REFUSED: Step = PutAside("table.md", Why::NotWritten, "1Alphax");
const THE_REFUSED_KEPT: &[Step] = &[COPY_OF_THE_REFUSED, Shows(LINE)];
const TYPED_AND_SAVED: &[Step] = &[
    Open("table.md"),
    Front(TABLE_TYPED),
    File("table.md", TABLE_TYPED),
];
const TYPED_AND_NOT_SAVED: &[Step] = &[
    Open("table.md"),
    Front(TABLE_TYPED),
    File("table.md", TABLE),
];

const IN_A_FIELD: &[Left] = &[
    Left {
        says: "words that a field could not write into its note, then quit",
        leaving: &[QUIT],
        at: At::Only(&[Start::Folder]),
        before: &[HELD_IN_A_FIELD, &[COPY_OF_THE_REFUSED]],
        after: &[&[Open("table.md"), Front(TABLE_TYPED)], THE_REFUSED_KEPT],
        ..LEFT
    },
    Left {
        says: "words that a field could not write into its note, saved when quitting asks",
        drafts: NOT_KEPT,
        leaving: &[&[QuitAsks("table.md"), Answer("Save"), Gone]],
        at: At::Only(&[Start::Folder]),
        before: &[HELD_IN_A_FIELD, &[COPY_OF_THE_REFUSED]],
        after: &[TYPED_AND_SAVED, THE_REFUSED_KEPT],
        ..LEFT
    },
    Left {
        says: "words that a field could not write into its note, then killed",
        saves: BY_ITSELF,
        leaving: &[CRASH],
        before: &[HELD_IN_A_FIELD],
        after: &[TYPED_AND_SAVED, THE_REFUSED_KEPT],
        ..LEFT
    },
    Left {
        says: "words that a field could not write into its note, then killed",
        saves: BY_HAND,
        leaving: &[CRASH],
        before: &[HELD_IN_A_FIELD],
        after: &[TYPED_AND_NOT_SAVED, THE_REFUSED_KEPT],
        ..LEFT
    },
    Left {
        says: "words that a field could not write into its note, then killed with no drafts",
        drafts: NOT_KEPT,
        leaving: &[CRASH],
        before: &[HELD_IN_A_FIELD],
        after: &[
            &[Open("table.md"), Front(TABLE), File("table.md", TABLE)],
            THE_REFUSED_KEPT,
        ],
        ..LEFT
    },
];

fn left(cx: &TestAppContext, start: Start, parts: &[&[Left]]) {
    let mut table = Table::new(cx, KNOWN);
    // The same in the tests of all four starts.
    let mut turn = 0;
    for row in parts.iter().copied().flatten() {
        for &saves in row.saves {
            for &drafts in row.drafts {
                for &leaving in row.leaving {
                    turn += 1;
                    if row.at.has(start, turn) {
                        let kept = if drafts { "" } else { ", no drafts" };
                        let name = format!(
                            "{}, {saves:?}{kept}, {:?}, start with {start:?}",
                            row.says, leaving[0]
                        );
                        let mut steps = Vec::new();
                        if !drafts {
                            steps.push(NoDrafts);
                        }
                        steps.extend(row.before.concat());
                        steps.extend_from_slice(leaving);
                        steps.extend_from_slice(row.meanwhile);
                        steps.extend([Start(start), Wait(AT_REST)]);
                        steps.extend(row.after.concat());
                        table.row(name, folder(), saves, &steps);
                    }
                }
            }
        }
    }
    table.done();
}

/// The everyday notes of the rule tests.
macro_rules! everyday {
    ($($name:literal),*) => {
        [$((
            $name,
            include_str!(concat!("../../../../suzuri_rules/notes/everyday/", $name)),
        )),*]
    };
}

/// One table, a test for each part of it and each of the four starts.
macro_rules! after_each_start {
    ($($module:ident: $start:ident),*) => {
        $(
            mod $module {
                use super::*;

                #[gpui::test]
                fn of_what_is_saved(cx: &mut TestAppContext) {
                    left(cx, Start::$start, &[SAVED]);
                }

                #[gpui::test]
                fn of_what_is_not_saved(cx: &mut TestAppContext) {
                    left(cx, Start::$start, &[UNSAVED]);
                }

                #[gpui::test]
                fn of_a_question_that_waits(cx: &mut TestAppContext) {
                    left(cx, Start::$start, &[WAITING]);
                }

                #[gpui::test]
                fn of_a_file_changed_while_closed(cx: &mut TestAppContext) {
                    left(cx, Start::$start, &[CHANGED]);
                }

                #[gpui::test]
                fn of_a_file_deleted(cx: &mut TestAppContext) {
                    left(cx, Start::$start, &[DELETED]);
                }

                #[gpui::test]
                fn of_a_file_deleted_before_leaving(cx: &mut TestAppContext) {
                    left(cx, Start::$start, &[DELETED_BEFORE_LEAVING]);
                }

                #[gpui::test]
                fn of_pages_without_a_file_tabs_and_fields(cx: &mut TestAppContext) {
                    left(cx, Start::$start, &[NO_FILE, TABS, IN_A_FIELD]);
                }
            }
        )*
    };
}

mod a_restart_loses_nothing {
    use super::*;

    after_each_start!(
        with_nothing: Nothing,
        with_the_folder: Folder,
        with_the_file: File,
        with_folder_and_file: Both
    );

    /// Each everyday note is opened, one letter typed, quit and started: the same whole text and
    /// no message.
    #[gpui::test]
    fn of_the_everyday_notes(cx: &mut TestAppContext) {
        let notes = everyday![
            "callouts.md",
            "empty.md",
            "long.md",
            "one-line.md",
            "pictures.md",
            "properties.md",
            "tables.md",
            "windows.md"
        ];
        let mut table = Table::new(cx, KNOWN);
        for (name, text) in notes {
            // Under a table at the end of a note the program leaves an empty line.
            let typed = if name == "tables.md" { "\nx" } else { "x" };
            let page: &str = format!("{}{typed}", text.replace("\r\n", "\n")).leak();
            let file: &str = format!("{text}{typed}").leak();
            let steps = [
                Start(Start::Folder),
                Open(name),
                End("x"),
                Quit,
                Start(Start::Nothing),
                Wait(AT_REST),
                Page(name, page),
                File(name, file),
                Silent,
            ];
            let notes = json!({ name: text });
            table.row(name.to_string(), notes, Saves::ByItself, &steps);
        }
        table.done();
    }
}
