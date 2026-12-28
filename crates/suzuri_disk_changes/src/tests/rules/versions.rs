//! Rule 6: no version of a note disappears, whatever another program does with its file.
//!
//! The steps of a row and what is looked at after each are in `steps.rs`.

use super::super::*;
use super::program::Start;
use super::steps::Step::*;
use super::steps::{AT_REST, STRIP, *};
use suzuri_kept::Why;

/// The one note of every row.
const N: &str = "note.md";
const NEW: &str = "new.md";
const CAPITALS: &str = "Note.md";
const ASIDE: &str = "note.old.md";
const SECOND_FILE: &str = "note.sync-conflict-20261225-101010-ABCDEFG.md";
const CONFLICTED_COPY: &str = "note (conflicted copy 2026-12-25 101010).md";
const DELETED: &str = "deleted-elsewhere";
const THE_OTHER: &str = "Take the other one";
/// Long enough for saving by itself to have come due and begun.
const DUE: u64 = 1500;
/// Until a line about a kept version has been read, and goes.
const READ: u64 = 25_000;

/// The paragraphs of a note, as the file has them.
macro_rules! note {
    ($first:literal $(, $next:literal)*) => {
        concat!($first $(, "\n\n", $next)*, "\n")
    };
}

/// Of three paragraphs, a first one that both have changed is asked about beside it. Of two, the
/// line below the page asks.
const NOTE: &str = note!("The beam holds.", "The wall stands.", "The roof stays.");
const MINE: &str = note!(
    "Alpha:The beam holds.",
    "The wall stands.",
    "The roof stays."
);
const THEIRS: &str = note!(
    "The long beam holds.",
    "The wall stands.",
    "The roof stays."
);
const THEIR_ROOF: &str = note!(
    "The beam holds.",
    "The wall stands.",
    "The long roof stays."
);
const JOINED: &str = note!(
    "Alpha:The beam holds.",
    "The wall stands.",
    "The long roof stays."
);
const MINE_OMEGA: &str = note!(
    "Alpha:The beam holds.",
    "The wall stands.",
    "The roof stays.Omega"
);

const SHORT: &str = note!("The beam holds.", "The wall stands.");
const SHORT_MINE: &str = note!("Alpha:The beam holds.", "The wall stands.");
const SHORT_THEIRS: &str = note!("The long beam holds.", "The wall stands.");
const SHORT_BOTH: &str = note!(
    "Alpha:The beam holds.",
    "The long beam holds.",
    "The wall stands."
);
const SHORT_THIRD: &str = note!("The third beam holds.", "The wall stands.");
const SHORT_MINE_AND_THIRD: &str = note!(
    "Alpha:The beam holds.",
    "The third beam holds.",
    "The wall stands."
);

const TURNS: &str = note!("The beam holds.", "The wall stands.", "Turns = 10");
const FORMULA: &str = note!("$$\n\\mu = 2\n$$", "The block slides.", "The end.");

const EACH: &[Saves] = &[Saves::ByItself, Saves::ByHand];
const BY_ITSELF: &[Saves] = &[Saves::ByItself];

const OPEN: &[Step] = &[Start(Start::Folder), Open(N)];
const ALONE: &[Step] = &[Start(Start::File)];

struct Row {
    says: &'static str,
    note: &'static str,
    saves: &'static [Saves],
    steps: &'static [&'static [Step]],
}

fn all(cx: &TestAppContext, rows: &[Row]) {
    let mut table = Table::new(cx, KNOWN);
    for row in rows {
        for &saves in row.saves {
            let how = match saves {
                Saves::ByItself => "by itself",
                Saves::ByHand => "by hand",
            };
            let name = format!("{}, saved {how}", row.says);
            table.row(name, json!({ N: row.note }), saves, &row.steps.concat());
        }
    }
    table.done();
}

/// What both have done to a note before either knew of the other.
struct Both {
    says: &'static str,
    note: &'static str,
    typed: &'static [Step],
    /// What the other program writes over with what.
    theirs: (&'static str, &'static str),
    /// The page once it has seen the other version.
    after: &'static str,
    outcome: Outcome,
}

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    /// Both are on the page, and these words of the page before, which the other program put in
    /// other words, are kept and told of.
    Joined(&'static str),
    /// The paragraph stays as it was written here, and the other version of it can be chosen.
    AskedBesideIt,
    /// Nothing is saved until there is an answer below the page. Saving by hand is one: then the
    /// page has this.
    AskedBelow(&'static str),
}

/// When the file was written, as its own time says.
const TIMES: &[(&str, &[Step])] = &[
    ("newer", &[]),
    ("older", &[HoursAgo(3)]),
    ("with the same time", &[SameTime(N)]),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    ByItself,
    ByItselfNotHeardOf,
    ByHandOnceItIsSaid,
    ByHandBeforeItIsSaid,
    ByHandNotHeardOf,
}

const WAYS: &[Way] = &[
    Way::ByItself,
    Way::ByItselfNotHeardOf,
    Way::ByHandOnceItIsSaid,
    Way::ByHandBeforeItIsSaid,
    Way::ByHandNotHeardOf,
];

fn both_changed(cx: &TestAppContext, both: Both) {
    let mut table = Table::new(cx, KNOWN);
    for &(when, time) in TIMES {
        for &way in WAYS {
            let is_same_time = when == "with the same time";
            let is_heard_of = !matches!(way, Way::ByItselfNotHeardOf | Way::ByHandNotHeardOf);
            let (old, new) = both.theirs;
            let mut steps = OPEN.to_vec();
            steps.extend(both.typed);
            steps.extend(time);
            if !is_heard_of {
                steps.push(HoldNews(true));
            }
            steps.extend([Elsewhere(N, old, new), Stays(new)]);
            let saves = match way {
                Way::ByItself => Saves::ByItself,
                Way::ByItselfNotHeardOf => {
                    steps.push(Wait(DUE));
                    Saves::ByItself
                }
                Way::ByHandOnceItIsSaid => {
                    steps.extend([Wait(AT_REST), Press(keys::SAVE)]);
                    Saves::ByHand
                }
                Way::ByHandBeforeItIsSaid | Way::ByHandNotHeardOf => {
                    steps.push(Press(keys::SAVE));
                    Saves::ByHand
                }
            };
            if !is_heard_of {
                steps.push(HoldNews(false));
            }
            steps.extend([Wait(AT_REST), Wait(AT_REST), OnPageOrTold(new)]);
            // A file with the time that the page knows is looked into only when it is written over:
            // what is in it is kept then, whatever it is.
            if is_same_time {
                steps.extend([Saved(N), ShowsNot(STRIP)]);
            } else {
                match both.outcome {
                    Outcome::Joined(gave_way) => steps.extend([
                        Front(both.after),
                        Saved(N),
                        ShowsNot(STRIP),
                        ShowsNot(QUESTION),
                        PutAside(N, Why::GaveWay, gave_way),
                        TellsOf(Why::GaveWay),
                    ]),
                    Outcome::AskedBesideIt => steps.extend([
                        Front(both.after),
                        Saved(N),
                        ShowsAnywhere(QUESTION),
                        ShowsNot(STRIP),
                        ShowsNot(LINE),
                    ]),
                    Outcome::AskedBelow(_) if saves == Saves::ByItself => {
                        steps.extend([Front(both.after), ShowsAnywhere(STRIP), ShowsNot(QUESTION)]);
                    }
                    Outcome::AskedBelow(with_both) => {
                        steps.extend([Front(with_both), Saved(N), Silent]);
                    }
                }
            }
            let name = format!("{}, {when}, {way:?}", both.says);
            table.row(name, json!({ N: both.note }), saves, &steps);
        }
    }
    table.done();
}

const KNOWN: Known = &[(
    "an old copy, made without a line saved here, and saving by hand after it",
    "\"The wall stands.\" stands 2 times on the page",
    "What is between two empty rows is one piece: where one line of it differs, keeping both puts \
     the whole piece on the page twice.",
    &[Saved(N)],
)];

/// For a second after a third version has come, the one asked about is only noted down in the store
/// and not yet kept. So each row says from when on its words have to be in reach.
const ASKED_BELOW: &[Step] = &[
    Top("Alpha:"),
    Elsewhere(N, "The beam", "The long beam"),
    Wait(AT_REST),
    ShowsAnywhere(STRIP),
];
const ASKED_BESIDE_IT: &[Step] = &[
    Top("Alpha:"),
    Elsewhere(N, "The beam", "The long beam"),
    Stays("The long beam"),
    Wait(AT_REST),
    ShowsAnywhere(QUESTION),
];
/// Both versions are opened at the paragraph, and the one from elsewhere is chosen.
const TAKE_THEIRS: &[Step] = &[Click(QUESTION), Press("tab"), Press("enter")];

const ASKED_BELOW_THE_PAGE: &[Row] = &[
    Row {
        says: "a short note opened alone, both changes to the first paragraph are kept",
        note: SHORT,
        saves: BY_ITSELF,
        steps: &[
            ALONE,
            &[Type("Mine:"), Writes(N, SHORT_THEIRS), Wait(AT_REST)],
            &[
                Front("Mine:The beam holds.\n\nThe wall stands.\n"),
                File(N, SHORT_THEIRS),
            ],
            &[Button("Keep both"), Wait(AT_REST)],
            &[Written(
                N,
                "Mine:The beam holds.\n\nThe long beam holds.\n\nThe wall stands.\n",
            )],
        ],
    },
    Row {
        says: "nobody else writes, and nothing is said",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[Top("one "), Wait(250), Silent, Wait(250), Silent],
            &[Wait(250), Silent, Wait(250), Silent, Wait(250), Silent],
            &[Type("two "), Wait(250), Silent, Wait(250), Silent],
            &[Wait(250), Silent, Wait(250), Silent, Wait(250), Silent],
            &[Type("three "), Wait(AT_REST), Silent, Saved(N)],
            &[Front(note!(
                "one two three The beam holds.",
                "The wall stands.",
                "The roof stays."
            ))],
            &[NothingPutAside(N)],
        ],
    },
    Row {
        says: "both write the same",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Writes(N, MINE), Wait(AT_REST), Silent],
            &[Front(MINE), Bottom("Omega"), Press(keys::SAVE)],
            &[Wait(AT_REST), Silent, Front(MINE_OMEGA), Saved(N)],
            &[NothingPutAside(N)],
        ],
    },
    Row {
        says: "typing on while it is asked below the page writes nothing",
        note: SHORT,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[Type("Bravo"), Wait(700), Type("Charlie"), Wait(700)],
            &[Type("Delta"), Wait(700), File(N, SHORT_THEIRS)],
            &[ShowsAnywhere(STRIP), Wait(AT_REST), Wait(AT_REST)],
            &[File(N, SHORT_THEIRS), ShowsAnywhere(STRIP)],
        ],
    },
    Row {
        says: "the messages are taken away, and the line below the page stays",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[SweepsMessages, ShowsAnywhere(STRIP), Bottom("Omega")],
            &[Wait(AT_REST), ShowsAnywhere(STRIP)],
        ],
    },
    Row {
        says: "saved here, then both change one paragraph, theirs with an older time",
        note: SHORT,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Wait(AT_REST), Saved(N), Bottom("Omega")],
            &[HoursAgo(3), Elsewhere(N, "The wall", "The old wall")],
            &[Stays("The old wall"), Wait(AT_REST)],
            &[File(
                N,
                note!("Alpha:The beam holds.", "The old wall stands."),
            )],
            &[
                ShowsAnywhere(STRIP),
                Button("Keep both"),
                Wait(AT_REST),
                Silent,
            ],
            &[Saved(N)],
            &[Front(note!(
                "Alpha:The beam holds.",
                "The wall stands.Omega",
                "The old wall stands."
            ))],
        ],
    },
    Row {
        says: "an old copy, made without a paragraph saved here, and both are kept",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[Press(keys::BOTTOM), Press("enter enter")],
            &[Type("Written here."), Wait(AT_REST), Saved(N)],
            &[Top("Alpha:"), Writes(N, THEIR_ROOF)],
            &[Stays("The long roof"), Wait(AT_REST), ShowsAnywhere(STRIP)],
            &[Button("Keep both"), Wait(AT_REST), Silent, Saved(N)],
            &[Once("The beam holds."), Once("The wall stands.")],
            &[Once("The long roof stays."), Once("Written here.")],
        ],
    },
    Row {
        says: "an old copy, made without a line saved here, and saving by hand after it",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[Press(keys::TOP), Press("down"), Type("Written here.")],
            &[Wait(AT_REST), Saved(N), Top("Alpha:"), Writes(N, NOTE)],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N)],
            &[Once("Written here."), Once("The wall stands.")],
        ],
    },
    Row {
        says: "an old copy, made without what was saved here, and nothing typed since",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Press(keys::SAVE), Wait(AT_REST), Saved(N)],
            &[Writes(N, THEIR_ROOF), Wait(AT_REST), Front(THEIR_ROOF)],
            &[PutAside(N, Why::GaveWay, "Alpha:"), TellsOf(Why::GaveWay)],
            &[ShowsAnywhere(LINE), ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "nothing typed, and saving by hand over a version not heard of",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[HoldNews(true), HoursAgo(3), Writes(N, THEIR_ROOF)],
            &[Press(keys::SAVE), Wait(AT_REST), File(N, THEIR_ROOF)],
            &[HoldNews(false), Wait(AT_REST), Front(THEIR_ROOF)],
            &[File(N, THEIR_ROOF), ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "in a window with the note alone, another version with the same time",
        note: NOTE,
        saves: EACH,
        steps: &[
            ALONE,
            &[Top("Alpha:"), SameTime(N), Writes(N, THEIR_ROOF)],
            &[Stays("The long roof"), Press(keys::SAVE), Wait(AT_REST)],
            &[Saved(N), OnPageOrTold("The long roof"), ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "closed, and the answer comes when both are joined already",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Elsewhere(N, "The roof", "The long roof")],
            &[Stays("The long roof"), Press(keys::TAB)],
            &[Asks("also changed somewhere else"), Wait(AT_REST)],
            &[File(N, JOINED), Answer("Keep both"), Wait(AT_REST)],
            &[File(N, JOINED), Tabs(&[])],
        ],
    },
    Row {
        says: "a third version comes while it is asked, and the second is kept and told of",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[Writes(N, SHORT_THIRD), Wait(AT_REST), ShowsAnywhere(STRIP)],
            &[Stays("The long beam"), Stays("The third beam")],
            &[PutAside(N, Why::Replaced, "The long beam")],
            &[TellsOf(Why::Replaced), Button("Keep both"), Wait(AT_REST)],
            &[Saved(N), Front(SHORT_MINE_AND_THIRD), ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "a third version that nobody has heard of when both are kept",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[HoldNews(true), Writes(N, SHORT_THIRD)],
            &[Button("Keep both"), HoldNews(false), Wait(AT_REST)],
            &[Wait(AT_REST), Stays("The long beam")],
            &[Stays("The third beam"), Saved(N), ShowsNot(STRIP)],
            &[Front(SHORT_MINE_AND_THIRD)],
            &[PutAside(N, Why::Replaced, "The long beam")],
            &[TellsOf(Why::Replaced)],
        ],
    },
    Row {
        says: "a third version that nobody has heard of when the other one is taken",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[HoldNews(true), Writes(N, SHORT_THIRD), Button(THE_OTHER)],
            &[HoldNews(false), Wait(AT_REST), Wait(AT_REST)],
            &[Stays("The long beam"), Stays("The third beam"), Saved(N)],
            &[ShowsNot(STRIP), Front(SHORT_THIRD)],
            &[PutAside(N, Why::GaveWay, "Alpha:")],
            &[PutAside(N, Why::Replaced, "The long beam")],
            &[TellsOf(Why::GaveWay), TellsOf(Why::Replaced)],
        ],
    },
    Row {
        says: "a third version comes, and the program is killed before it has heard of it",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[HoldNews(true), Writes(N, SHORT_THIRD), Crash],
            &[HoldNews(false), Start(Start::Folder), Open(N)],
            &[Wait(AT_REST), Stays("The long beam")],
            &[
                PutAside(N, Why::Replaced, "The long beam"),
                ShowsAnywhere(STRIP),
            ],
            &[Front(SHORT_MINE)],
        ],
    },
    Row {
        says: "the other one is taken, and the one from here is kept over a restart",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[Button(THE_OTHER), Wait(AT_REST), Saved(N)],
            &[Front(SHORT_THEIRS), ShowsNot(STRIP)],
            &[PutAside(N, Why::GaveWay, "Alpha:"), Quit],
            &[Start(Start::File), Wait(AT_REST), Front(SHORT_THEIRS)],
            &[PutAside(N, Why::GaveWay, "Alpha:")],
        ],
    },
    Row {
        says: "nobody answers",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[Wait(30_000), ShowsAnywhere(STRIP), Front(SHORT_MINE)],
            &[File(N, SHORT_THEIRS)],
        ],
    },
];

const ASKED_BESIDE_A_PARAGRAPH: &[Row] = &[
    Row {
        says: "asked beside the paragraph, and saving goes on",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            &[Front(MINE), Saved(N), ShowsNot(STRIP), ShowsNot(LINE)],
            &[PutAside(N, Why::OtherVersion, "The long beam")],
            &[Bottom("Omega"), Press(keys::TOP), Type("Bravo")],
            &[
                Wait(AT_REST),
                Saved(N),
                ShowsAnywhere(QUESTION),
                ShowsNot(STRIP),
            ],
            &[ShowsNot(LINE)],
        ],
    },
    Row {
        says: "asked beside the paragraph in a window with the note alone",
        note: NOTE,
        saves: EACH,
        steps: &[
            ALONE,
            ASKED_BESIDE_IT,
            &[Front(MINE), Saved(N), ShowsNot(STRIP), ShowsNot(LINE)],
        ],
    },
    Row {
        says: "asked beside one paragraph, and what they alone have changed comes in",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:")],
            &[Writes(
                N,
                note!(
                    "The long beam holds.",
                    "The wall stands.",
                    "The long roof stays."
                ),
            )],
            &[Stays("The long beam"), Stays("The long roof")],
            &[
                Wait(AT_REST),
                Front(JOINED),
                Saved(N),
                ShowsAnywhere(QUESTION),
            ],
            &[ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "the question cannot be written down on a full disk, and saving waits",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Elsewhere(N, "The beam", "The long beam")],
            &[Stays("The long beam"), FilesFull(true), Wait(AT_REST)],
            &[ShowsAnywhere(STRIP), ShowsNot(QUESTION), File(N, THEIRS)],
            &[Front(MINE), FilesFull(false), Button("Keep both")],
            &[Wait(AT_REST), Saved(N), ShowsNot(STRIP)],
            &[Once("The long beam holds.")],
            &[Once("Alpha:The beam holds.")],
        ],
    },
    Row {
        says: "theirs is chosen beside the paragraph, and it is written on",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            TAKE_THEIRS,
            &[Front(THEIRS), ShowsNot(QUESTION)],
            &[PutAside(N, Why::OtherVersion, "Alpha:"), Top("Bravo")],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N), Silent],
        ],
    },
    Row {
        says: "the one from here is chosen beside the paragraph, and it is written on",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            &[Click(QUESTION), Press("enter"), Front(MINE)],
            &[ShowsNot(QUESTION), Top("Bravo"), Press(keys::SAVE)],
            &[Wait(AT_REST), Saved(N), Silent],
        ],
    },
    Row {
        says: "asked beside the paragraph, which another program then changes once more",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            &[Writes(
                N,
                note!(
                    "The third beam holds.",
                    "The wall stands.",
                    "The roof stays."
                ),
            )],
            &[Stays("The third beam"), Wait(AT_REST), Saved(N)],
            &[OnPageOrTold("The third beam"), ShowsAnywhere(LINE)],
        ],
    },
    Row {
        says: "asked beside the paragraph, which both then change once more",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            &[Top("Bravo")],
            &[Writes(
                N,
                note!(
                    "The third beam holds.",
                    "The wall stands.",
                    "The roof stays."
                ),
            )],
            &[Stays("The third beam"), Wait(AT_REST)],
            &[OnPageOrTold("The third beam")],
        ],
    },
    Row {
        says: "of a paragraph that stands twice they take one out, and one is changed here",
        note: note!(
            "The beam holds.",
            "The wall stands.",
            "The beam holds.",
            "The roof stays.",
            "The end."
        ),
        saves: EACH,
        steps: &[
            OPEN,
            &[Stays("\n\nThe beam holds.\n"), Top("Alpha:")],
            &[Writes(
                N,
                note!(
                    "The beam holds.",
                    "The wall stands.",
                    "The roof stays.",
                    "The end."
                ),
            )],
            &[Wait(AT_REST), Wait(AT_REST)],
            &[OnPageOrTold("\n\nThe beam holds.\n")],
        ],
    },
    Row {
        says: "of a paragraph that stands twice they take one out, and nothing is typed",
        note: note!(
            "The beam holds.",
            "The wall stands.",
            "The beam holds.",
            "The roof stays."
        ),
        saves: EACH,
        steps: &[
            OPEN,
            &[
                Writes(N, NOTE),
                Wait(AT_REST),
                Front(NOTE),
                ShowsAnywhere(LINE),
            ],
            &[PutAside(
                N,
                Why::GaveWay,
                "The wall stands.\n\nThe beam holds.",
            )],
        ],
    },
    Row {
        says: "a paragraph that stands twice stands so after a join",
        note: note!(
            "The beam holds.",
            "The wall stands.",
            "The roof stays.",
            "The beam holds."
        ),
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Elsewhere(N, "The roof", "The long roof")],
            &[Stays("The long roof"), Wait(AT_REST), Saved(N)],
            &[ShowsNot(STRIP)],
            &[Front(note!(
                "Alpha:The beam holds.",
                "The wall stands.",
                "The long roof stays.",
                "The beam holds."
            ))],
        ],
    },
    Row {
        says: "the note is deleted while it is being saved",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[SavingTakes(2000), Top("Alpha:"), Wait(DUE), Deletes(N)],
            &[Wait(AT_REST), Wait(AT_REST), Wait(AT_REST), Front(MINE)],
        ],
    },
    Row {
        says: "the note is deleted while it is being written over",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[WrittenOver, SavingTakes(2000), Top("Alpha:"), Wait(DUE)],
            &[Deletes(N), Wait(AT_REST), Wait(AT_REST), Wait(AT_REST)],
            &[Front(MINE)],
        ],
    },
];

/// Another version lands while the page is being saved. Where two files can change places it can
/// also land right after they have: the page is saved then, and follows it.
fn it_comes_while_saving(cx: &TestAppContext, is_written_over: bool, is_held: bool) {
    const SWAPPED_AFTER: u64 = 500;
    let drive = if is_written_over {
        "written over"
    } else {
        "swapped"
    };
    let heard = if is_held { "not heard of" } else { "heard of" };
    let mut table = Table::new(cx, KNOWN);
    for &(when, time) in &[TIMES[0], TIMES[2]] {
        for (what, old, new) in [
            ("the same paragraph", "The beam", "The long beam"),
            ("another paragraph", "The roof", "The long roof"),
        ] {
            for into in [25, 250, 450, 550, 950] {
                let mut steps = OPEN.to_vec();
                if is_written_over {
                    steps.push(WrittenOver);
                }
                steps.extend([SavingTakes(SWAPPED_AFTER), Top("Alpha:"), Wait(1000 + into)]);
                steps.push(HoldNews(is_held));
                steps.extend(time);
                steps.extend([Elsewhere(N, old, new), Stays(new), Wait(AT_REST)]);
                steps.extend([HoldNews(false), Wait(AT_REST), Wait(AT_REST), Wait(AT_REST)]);
                steps.push(Saved(N));
                steps.extend(match is_written_over || into < SWAPPED_AFTER {
                    true => [Front(MINE), TellsOf(Why::CameWhileSaving)],
                    false => [OnPageOrTold("Alpha:"), TellsOf(Why::GaveWay)],
                });
                let name = format!("{drive}, {what}, {when}, {heard}, {into} ms into the saving");
                table.row(name, json!({ N: NOTE }), Saves::ByItself, &steps);
            }
        }
    }
    table.done();
}

/// Another note.
const THIRD_NOTE: &str = "The road is wet.\n";
const HALF: &str = SHORT;
const HALF_A_WORD: &str = "The beam holds.\n\nThe wa";
/// What another program makes of a note as a whole.
const ANOTHER: &str = note!("One sun.", "Two suns.", "Red suns.", "Blue suns.");

/// The files that another program can leave when it stops halfway, or shows for a moment.
const HALVES: &[(&str, &str)] = &[
    ("half", HALF),
    ("in the middle of a word", HALF_A_WORD),
    ("empty", ""),
];

/// `is_typed`: whether something here is not saved yet.
fn half_a_file(cx: &TestAppContext, is_typed: bool) {
    let mut table = Table::new(cx, KNOWN);
    for &(what, half) in HALVES {
        for &saves in EACH {
            let mut open = OPEN.to_vec();
            if is_typed {
                open.push(Top("Alpha:"));
            }
            open.extend([Stays("The wall stands."), Stays("The roof stays.")]);
            let typed = if is_typed { "typed" } else { "nothing typed" };
            let name = |then: &str| format!("{what}, {typed}, {then}, {saves:?}");
            let notes = || json!({ N: NOTE });

            // It stays so.
            let mut steps = open.clone();
            steps.extend([Writes(N, half), Wait(AT_REST), Wait(AT_REST), File(N, half)]);
            if is_typed {
                steps.extend([
                    Front(MINE),
                    ShowsAnywhere(STRIP),
                    Button("Keep both"),
                    Wait(AT_REST),
                ]);
                steps.extend([Saved(N), ShowsNot(STRIP), Once("The wall stands.")]);
                steps.push(Once("The roof stays."));
            } else {
                steps.extend([
                    Front(half),
                    PutAside(N, Why::GaveWay, NOTE),
                    ShowsAnywhere(LINE),
                ]);
                steps.extend([Top("Alpha:"), Press(keys::SAVE), Wait(AT_REST), Saved(N)]);
            }
            table.row(name("and it stays so"), notes(), saves, &steps);

            // The rest comes a moment later.
            for moment in [100, 300, 900] {
                let mut steps = open.clone();
                steps.extend([Writes(N, half), Wait(moment), Writes(N, THEIR_ROOF)]);
                steps.extend([Stays("The long roof"), Wait(AT_REST), Wait(AT_REST)]);
                let after = if is_typed { JOINED } else { THEIR_ROOF };
                steps.extend([Front(after), Saved(N), ShowsNot(STRIP), ShowsNot(QUESTION)]);
                let then = format!("and whole again after {moment} ms");
                table.row(name(&then), notes(), saves, &steps);
            }
        }
    }
    table.done();
}

const OTHER_HALVES: &[Row] = &[
    Row {
        says: "fewer words in a paragraph that was saved here",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Bottom(" But not in water."), Press(keys::SAVE)],
            &[Wait(AT_REST), Saved(N), Writes(N, NOTE), Wait(AT_REST)],
            &[Front(NOTE), ShowsAnywhere(LINE)],
            &[PutAside(
                N,
                Why::GaveWay,
                "The roof stays. But not in water.",
            )],
        ],
    },
    Row {
        says: "half of what another program wrote as a whole",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Writes(N, ANOTHER), Wait(AT_REST), Front(ANOTHER)],
            &[Wait(READ), ShowsNot(LINE), Stays("Blue suns.")],
            &[Writes(N, note!("One sun.", "Two suns.")), Wait(AT_REST)],
            &[PutAside(N, Why::GaveWay, ANOTHER), ShowsAnywhere(LINE)],
        ],
    },
    Row {
        says: "nothing of what another program wrote as a whole",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Writes(N, ANOTHER), Wait(AT_REST), Front(ANOTHER)],
            &[Wait(READ), ShowsNot(LINE), Stays("Blue suns.")],
            &[Writes(N, ""), Wait(AT_REST)],
            &[PutAside(N, Why::GaveWay, ANOTHER), ShowsAnywhere(LINE)],
        ],
    },
    Row {
        says: "deleted, and there again with nothing in it when the program starts",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Stays("The roof stays."), Deletes(N), Wait(AT_REST), Quit],
            &[Writes(N, ""), Start(Start::Folder), Wait(AT_REST)],
            &[File(N, ""), PutAside(N, Why::Deleted, NOTE), Quit],
            &[Start(Start::Folder)],
        ],
    },
];

const JOINS: &[Step] = &[
    Top("Alpha:"),
    Elsewhere(N, "The roof", "The long roof"),
    Stays("The long roof"),
    Wait(AT_REST),
    Front(JOINED),
    TellsOf(Why::GaveWay),
    Wait(READ),
    Silent,
];

const UNDONE: &[Row] = &[
    Row {
        says: "a join",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            JOINS,
            &[
                Press(keys::UNDO),
                Front(MINE),
                Wait(AT_REST),
                ShowsAnywhere(LINE),
            ],
            &[PutAside(N, Why::Undone, "The long roof")],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N), Front(MINE)],
        ],
    },
    Row {
        says: "a join, and redone",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            JOINS,
            &[Press(keys::UNDO), Press(keys::REDO), Front(JOINED)],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N), Front(JOINED)],
            &[ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "a join, and redone once it is said",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            JOINS,
            &[Press(keys::UNDO), Press(keys::SAVE), Wait(AT_REST)],
            &[ShowsAnywhere(LINE), Press(keys::REDO), Front(JOINED)],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N), Front(JOINED)],
            &[ShowsNot(LINE), ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "a join, written on, and redo does nothing then",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            JOINS,
            &[Press(keys::UNDO), Bottom("Omega"), Press(keys::REDO)],
            &[Front(MINE_OMEGA), Press(keys::SAVE), Wait(AT_REST)],
            &[Saved(N), Front(MINE_OMEGA)],
            &[
                PutAside(N, Why::Undone, "The long roof"),
                ShowsAnywhere(LINE),
            ],
        ],
    },
    Row {
        says: "a join, long after it and after other words",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            JOINS,
            &[Wait(10_000), Bottom("z"), Press(keys::UNDO)],
            &[Front(JOINED), Silent, Press(keys::UNDO), Front(MINE)],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N)],
            &[
                PutAside(N, Why::Undone, "The long roof"),
                ShowsAnywhere(LINE),
            ],
        ],
    },
    Row {
        says: "both that were kept by the answer below the page",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[Button("Keep both"), Wait(AT_REST), Front(SHORT_BOTH)],
            &[Press(keys::UNDO), Front(SHORT_MINE), Press(keys::SAVE)],
            &[Wait(AT_REST), Saved(N), Front(SHORT_MINE)],
            &[ShowsNot(STRIP), PutAside(N, Why::Undone, "The long beam")],
            &[ShowsAnywhere(LINE), Press(keys::REDO), Front(SHORT_BOTH)],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N)],
        ],
    },
    Row {
        says: "theirs that was taken by the answer below the page",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[Button(THE_OTHER), Wait(AT_REST), Front(SHORT_THEIRS)],
            &[Press(keys::UNDO), Front(SHORT_MINE), Press(keys::SAVE)],
            &[Wait(AT_REST), Saved(N), Front(SHORT_MINE)],
            &[ShowsNot(STRIP), PutAside(N, Why::Undone, "The long beam")],
            &[ShowsAnywhere(LINE), Press(keys::REDO), Front(SHORT_THEIRS)],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N)],
            &[PutAside(N, Why::GaveWay, "Alpha:")],
        ],
    },
    Row {
        says: "theirs that was chosen beside the paragraph, before it is saved",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            TAKE_THEIRS,
            &[Front(THEIRS), ShowsNot(QUESTION), Press(keys::UNDO)],
            &[Front(MINE), Press(keys::SAVE), Wait(AT_REST), Saved(N)],
            &[Front(MINE), ShowsAnywhere(QUESTION), Press(keys::REDO)],
            &[Front(THEIRS), ShowsNot(QUESTION), Press(keys::SAVE)],
            &[Wait(AT_REST), Saved(N), Front(THEIRS)],
            &[PutAside(N, Why::OtherVersion, "Alpha:")],
        ],
    },
    Row {
        says: "theirs that was chosen beside the paragraph, after it is saved, and a restart",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            TAKE_THEIRS,
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N), Front(THEIRS)],
            &[Press(keys::UNDO), Front(MINE), ShowsAnywhere(QUESTION)],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N)],
            &[
                ShowsAnywhere(QUESTION),
                Quit,
                Start(Start::File),
                Wait(AT_REST),
            ],
            &[Front(MINE), ShowsAnywhere(QUESTION)],
        ],
    },
    Row {
        says: "an older version that was put back over what was saved here",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Press(keys::SAVE), Wait(AT_REST), Saved(N)],
            &[HoursAgo(3), Writes(N, THEIR_ROOF), Stays("The long roof")],
            &[Wait(AT_REST), Front(THEIR_ROOF)],
            &[PutAside(N, Why::GaveWay, "Alpha:"), ShowsAnywhere(LINE)],
            &[Press(keys::UNDO), Front(MINE), Press(keys::SAVE)],
            &[Wait(AT_REST), Saved(N), Front(MINE)],
            &[
                PutAside(N, Why::Undone, "The long roof"),
                ShowsAnywhere(LINE),
            ],
            &[Press(keys::REDO), Front(THEIR_ROOF), Press(keys::SAVE)],
            &[Wait(AT_REST), Saved(N)],
        ],
    },
    Row {
        says: "an older version that took two paragraphs out of a join",
        note: note!(
            "The beam holds.",
            "The wall stands.",
            "Written yesterday.",
            "This too.",
            "The roof stays."
        ),
        saves: EACH,
        steps: &[
            OPEN,
            &[Stays("Written yesterday."), Stays("This too.")],
            &[Top("Alpha:"), HoursAgo(3), Writes(N, NOTE), Wait(AT_REST)],
            &[Front(MINE), Saved(N), ShowsNot(STRIP)],
            &[PutAside(N, Why::GaveWay, "This too."), ShowsAnywhere(LINE)],
            &[Press(keys::UNDO)],
            &[Front(note!(
                "Alpha:The beam holds.",
                "The wall stands.",
                "Written yesterday.",
                "This too.",
                "The roof stays."
            ))],
            &[Press(keys::SAVE), Wait(AT_REST), Saved(N)],
        ],
    },
];

const GONE: &[Row] = &[
    Row {
        says: "deleted elsewhere, and nothing is typed",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Stays("The roof stays."), Deletes(N), Wait(AT_REST)],
            &[
                ShowsAnywhere(DELETED),
                NoFile(N),
                PutAside(N, Why::Deleted, NOTE),
            ],
            &[Front(NOTE)],
        ],
    },
    Row {
        says: "deleted elsewhere, then typed, and the answer is to keep it",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[Deletes(N), Wait(AT_REST), Top("Alpha:"), Wait(AT_REST)],
            &[
                ShowsAnywhere(STRIP),
                NoFile(N),
                Button("Keep it"),
                Wait(AT_REST),
            ],
            &[Saved(N), ShowsNot(STRIP), Bottom("Omega"), Wait(AT_REST)],
            &[Saved(N), Front(MINE_OMEGA), ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "typed, then deleted elsewhere",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[
                Top("Alpha:"),
                Deletes(N),
                Wait(AT_REST),
                ShowsAnywhere(STRIP),
            ],
            &[NoFile(N), Front(MINE), Button("Keep it"), Wait(AT_REST)],
            &[Saved(N), ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "saved here, deleted elsewhere, and its tab is closed later",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Press(keys::SAVE), Wait(AT_REST), Saved(N)],
            &[Deletes(N), Wait(AT_REST)],
            &[PutAside(N, Why::Deleted, "Alpha:"), Press(keys::TAB)],
            &[Asks("deleted somewhere else"), Answer("Close"), Tabs(&[])],
            &[Wait(AT_REST), NoFile(N)],
            &[PutAside(N, Why::Deleted, "Alpha:")],
        ],
    },
    Row {
        says: "saved here, deleted elsewhere, and its tab is closed at once",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Press(keys::SAVE), Wait(AT_REST), Saved(N)],
            &[Deletes(N), Press(keys::TAB)],
            &[Asks("deleted somewhere else")],
            &[AnswerGivesUp("Close", "Alpha:"), Tabs(&[])],
            // What need not be kept is kept all the same, a second later.
            &[Wait(AT_REST), NoFile(N)],
            &[PutAside(N, Why::Deleted, "Alpha:")],
        ],
    },
    Row {
        says: "saved here, deleted elsewhere, its tab closed at once, and then a crash",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            &[Writes(NEW, THIRD_NOTE)],
            OPEN,
            &[Open(NEW), Bottom("Omega"), Press(keys::SAVE)],
            &[Open(N), Top("Alpha:"), Press(keys::SAVE), Wait(AT_REST)],
            &[Deletes(N), Press(keys::TAB)],
            &[AnswerGivesUp("Close", "Alpha:"), Crash],
            &[Start(Start::Folder), Wait(AT_REST), NoFile(N), Saved(NEW)],
        ],
    },
    Row {
        says: "replaced, told of, deleted elsewhere, not closed, then closed and kept",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Writes(N, "Shorter.\n"), Wait(AT_REST), ShowsAnywhere(LINE)],
            &[ShowsNot(DELETED), Deletes(N), Wait(AT_REST)],
            &[
                ShowsAnywhere(DELETED),
                TellsOf(Why::Deleted),
                Press(keys::TAB),
            ],
            &[Asks("deleted somewhere else"), Answer("Cancel")],
            &[Tabs(&[N]), NoFile(N), Front("Shorter.\n")],
            &[Press(keys::TAB), Answer("Keep it"), Wait(AT_REST)],
            &[File(N, "Shorter.\n"), Tabs(&[])],
        ],
    },
    Row {
        says: "deleted here",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[DeletesHere(N), Wait(AT_REST), Silent, NoFile(N)],
            &[NothingPutAside(N)],
        ],
    },
];

/// How a note goes for a moment, as when another program saves it by deleting it or by putting it
/// aside, or for long. `is_typed`: whether something here is not saved yet.
fn it_goes_and_comes_back(cx: &TestAppContext, is_typed: bool) {
    let goes: &[(&str, &[Step], &[Step])] = &[
        ("deleted for a moment", &[Deletes(N), Wait(300)], &[]),
        ("deleted for long", &[Deletes(N), Wait(AT_REST)], &[]),
        (
            "put aside for a moment",
            &[Renames(N, ASIDE), Wait(300)],
            &[],
        ),
        (
            "put aside unheard of",
            &[HoldNews(true), Renames(N, ASIDE)],
            &[HoldNews(false)],
        ),
    ];
    let mut table = Table::new(cx, KNOWN);
    for &(how, goes, comes) in goes {
        for (what, text) in [("the same", NOTE), ("changed", THEIR_ROOF)] {
            for &(when, time) in TIMES {
                let mut steps = OPEN.to_vec();
                if is_typed {
                    steps.push(Top("Alpha:"));
                }
                steps.extend(time);
                steps.extend(goes);
                let is_said = is_typed && how == "deleted for long";
                steps.push(if is_said {
                    ShowsAnywhere(STRIP)
                } else {
                    ShowsNot(STRIP)
                });
                steps.push(Writes(N, text));
                steps.extend(comes);
                steps.extend([
                    Wait(AT_REST),
                    Wait(AT_REST),
                    ShowsNot(STRIP),
                    ShowsNot(DELETED),
                ]);
                match (is_typed, what) {
                    (false, _) => steps.extend([Front(text), Saved(N)]),
                    (true, "the same") => steps.extend([Front(MINE), Saved(N)]),
                    // With the time that the page knows it is seen when the file is written over.
                    (true, _) => steps.extend([OnPageOrTold("The long roof"), Saved(N)]),
                }
                if what == "changed" {
                    steps.push(Stays("The long roof"));
                }
                steps.extend([Bottom("Omega"), Wait(AT_REST), Saved(N)]);
                let name = format!("{how}, comes back {what}, {when}");
                table.row(name, json!({ N: NOTE }), Saves::ByItself, &steps);
            }
        }
    }
    table.done();
}

const CLOSED_AND_DELETED: &[Step] = &[
    Top("Alpha:"),
    Wait(AT_REST),
    Press(keys::TAB),
    GivesUp("Alpha:"),
    Deletes(N),
    Wait(AT_REST),
];

const RENAMED: &[Row] = &[
    Row {
        says: "renamed elsewhere with something unsaved, and written on",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Renames(N, NEW), Wait(AT_REST)],
            &[Bottom("Omega"), Press(keys::SAVE), Wait(AT_REST)],
            &[File(NEW, MINE_OMEGA), Page(NEW, MINE_OMEGA), NoFile(N)],
            &[Silent],
        ],
    },
    Row {
        says: "renamed elsewhere, and the question beside a paragraph goes along",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            &[
                Renames(N, NEW),
                Wait(4000),
                ShowsAnywhere(QUESTION),
                Saved(NEW),
            ],
            &[NoFile(N)],
            &[PutAside(NEW, Why::OtherVersion, "The long beam"), Quit],
            &[Start(Start::Folder), Open(NEW), Wait(AT_REST)],
            &[Front(MINE), ShowsAnywhere(QUESTION)],
            TAKE_THEIRS,
            &[Front(THEIRS), Press(keys::SAVE), Wait(AT_REST)],
            &[Saved(NEW), ShowsNot(QUESTION)],
        ],
    },
    Row {
        says: "renamed elsewhere, and the kept versions go along",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Press(keys::SAVE), Wait(AT_REST)],
            &[Writes(N, NOTE), Wait(AT_REST)],
            &[PutAside(N, Why::GaveWay, "Alpha:"), ShowsAnywhere(LINE)],
            &[Renames(N, NEW), Wait(4000)],
            &[PutAside(NEW, Why::GaveWay, "Alpha:"), ShowsAnywhere(LINE)],
            &[NothingPutAside(N)],
        ],
    },
    Row {
        says: "renamed elsewhere, and a new question comes under the new name at once",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            &[Renames(N, NEW), Bottom("Omega")],
            &[Writes(
                NEW,
                note!(
                    "Alpha:The beam holds.",
                    "The wall stands.",
                    "The long roof stays."
                ),
            )],
            &[Stays("The long roof"), Wait(AT_REST), Wait(4000)],
            &[Saved(NEW), ShowsAnywhere(QUESTION)],
            &[PutAside(NEW, Why::OtherVersion, "The long beam")],
            &[PutAside(NEW, Why::OtherVersion, "The long roof")],
        ],
    },
    Row {
        says: "renamed elsewhere while it is asked below the page",
        note: SHORT,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BELOW,
            &[Renames(N, NEW), Wait(4000), ShowsAnywhere(STRIP)],
            &[File(NEW, SHORT_THEIRS), NoFile(N), Button("Keep both")],
            &[Wait(AT_REST), Page(NEW, SHORT_BOTH), Saved(NEW)],
            &[ShowsNot(STRIP)],
        ],
    },
    Row {
        says: "renamed elsewhere, and later there is another note with the old name",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Renames(N, NEW), Wait(AT_REST)],
            &[Writes(N, THIRD_NOTE), Wait(AT_REST), Bottom("Omega")],
            &[Press(keys::SAVE), Wait(AT_REST), Front(MINE_OMEGA)],
            &[Saved(NEW), File(N, THIRD_NOTE), ShowsNot(STRIP), Open(N)],
            &[Front(THIRD_NOTE)],
        ],
    },
    Row {
        says: "renamed elsewhere and named back",
        note: NOTE,
        saves: EACH,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            &[Renames(N, NEW), Wait(4000), Renames(NEW, N), Wait(4000)],
            &[ShowsAnywhere(QUESTION), Saved(N), Front(MINE)],
            &[PutAside(N, Why::OtherVersion, "The long beam")],
        ],
    },
    Row {
        says: "renamed elsewhere, in a window with the note alone",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            ALONE,
            &[Elsewhere(N, "The wall stands.", ""), Wait(AT_REST)],
            &[PutAside(N, Why::GaveWay, "The wall")],
            &[Renames(N, NEW), Wait(AT_REST), Wait(AT_REST)],
            &[PutAside(NEW, Why::GaveWay, "The wall"), NothingPutAside(N)],
        ],
    },
    Row {
        says: "renamed elsewhere twice in a moment, open in two windows",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            ASKED_BESIDE_IT,
            &[NewWindow(N), Wait(AT_REST), Renames(N, ASIDE), Wait(300)],
            &[Renames(ASIDE, NEW), Wait(500), ShowsAnywhere(QUESTION)],
            &[PutAside(NEW, Why::OtherVersion, "The long beam")],
            &[Bottom("Omega"), Wait(AT_REST), Page(NEW, MINE_OMEGA)],
            &[Saved(NEW), ShowsAnywhere(QUESTION), NothingPutAside(N)],
            &[PutAside(NEW, Why::OtherVersion, "The long beam")],
            &[NothingPutAside(ASIDE)],
        ],
    },
    Row {
        says: "renamed elsewhere, and only its capitals change",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            &[NoCapitals],
            OPEN,
            ASKED_BESIDE_IT,
            &[Renames(N, CAPITALS), Wait(4000), ShowsAnywhere(QUESTION)],
            &[Page(CAPITALS, MINE)],
            &[PutAside(CAPITALS, Why::OtherVersion, "The long beam")],
            &[Quit, Start(Start::Folder), Open(CAPITALS), Wait(AT_REST)],
            &[Page(CAPITALS, MINE), ShowsAnywhere(QUESTION)],
        ],
    },
    Row {
        says: "renamed elsewhere to the name of a note that was deleted",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            &[Writes(NEW, THIRD_NOTE)],
            OPEN,
            &[Open(NEW), Top("Gamma:"), Wait(AT_REST), Saved(NEW)],
            &[Press(keys::TAB), GivesUp("Gamma:"), DeletesHere(NEW)],
            &[Open(N), Wait(AT_REST), Renames(N, NEW), Wait(4000)],
            &[LeftAside(NEW, Why::WhileClosed, "Gamma:"), Front(NOTE)],
            &[TellsOf(Why::WhileClosed)],
        ],
    },
    Row {
        says: "put aside in the place of an older copy that is open too",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            &[Writes(ASIDE, THIRD_NOTE), Start(Start::Folder)],
            &[Open(ASIDE), Open(N), Wait(AT_REST), HoldNews(true)],
            &[Deletes(ASIDE), Renames(N, ASIDE), Writes(N, THEIR_ROOF)],
            &[HoldNews(false), Wait(AT_REST)],
            &[Page(N, THEIR_ROOF), Page(ASIDE, NOTE)],
            &[Writes(ASIDE, THEIRS), Writes(N, JOINED), Wait(AT_REST)],
            &[Page(N, JOINED), Page(ASIDE, THEIRS)],
        ],
    },
    Row {
        says: "deleted elsewhere, and saved under another name",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Wait(AT_REST), Writes(N, NOTE)],
            &[Wait(AT_REST), PutAside(N, Why::GaveWay, "Alpha:")],
            &[Deletes(N), Wait(AT_REST), SaveAs(NEW), Wait(4000)],
            &[File(NEW, NOTE), NoFile(N), Saved(NEW)],
            &[PutAside(NEW, Why::GaveWay, "Alpha:")],
        ],
    },
    Row {
        says: "closed, deleted elsewhere, and a new page is saved under its name",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            CLOSED_AND_DELETED,
            &[Press(keys::NEW_PAGE), Type("The road is wet."), SaveAs(N)],
            &[Wait(AT_REST), LeftAside(N, Why::WhileClosed, "Alpha:")],
            &[Saved(N), Press(keys::TAB), Open(N), Wait(30_000)],
            &[ShowsNot(LINE), Press(keys::LAST), Tabs(&["note.md"])],
            // The list says whose it is, and finds it by that.
            &[Press("e a r l i e r enter"), Wait(AT_REST), Front(MINE)],
        ],
    },
    Row {
        says: "closed, deleted elsewhere, and another note is saved under its name",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            &[Writes(ASIDE, THIRD_NOTE)],
            OPEN,
            CLOSED_AND_DELETED,
            &[Open(ASIDE), Wait(AT_REST), SaveAs(N), Wait(AT_REST)],
            &[File(N, THIRD_NOTE)],
            &[LeftAside(N, Why::WhileClosed, "Alpha:")],
        ],
    },
    Row {
        says: "closed, deleted elsewhere, and a page is opened at its name",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            CLOSED_AND_DELETED,
            &[Open(N), Type("The road is wet."), Press(keys::SAVE)],
            &[Wait(AT_REST), File(N, "The road is wet.")],
            &[Top("Today: "), Press(keys::SAVE), Wait(AT_REST)],
            &[
                File(N, "Today: The road is wet."),
                LeftAside(N, Why::WhileClosed, "Alpha:"),
            ],
        ],
    },
    Row {
        says: "renamed elsewhere, and at once a new page is saved under the old name",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Wait(AT_REST), Writes(N, NOTE)],
            &[Wait(AT_REST), Renames(N, NEW), Wait(300)],
            &[Press(keys::NEW_PAGE), Type("The road is wet."), SaveAs(N)],
            &[Wait(4000), File(N, "The road is wet."), File(NEW, NOTE)],
            &[Page(N, "The road is wet."), Page(NEW, NOTE)],
            &[Press(keys::TAB), Front(NOTE), Top("Alpha:"), Wait(AT_REST)],
            &[File(NEW, MINE), File(N, "The road is wet.")],
            &[NothingPutAside(N), PutAside(NEW, Why::GaveWay, "Alpha:")],
        ],
    },
    Row {
        says: "deleted elsewhere, and saved again under its own name",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[Top("Alpha:"), Wait(AT_REST), Writes(N, NOTE)],
            &[Wait(AT_REST), Deletes(N), Wait(AT_REST), SaveAs(N)],
            &[Wait(AT_REST), Saved(N)],
            &[PutAside(N, Why::GaveWay, "Alpha:")],
        ],
    },
];

/// So long after a renaming something else happens. Another program can still lay a new file in the
/// place of the one it has put aside at the first two, and no more at the others.
const MOMENTS: &[(&str, u64)] = &[
    ("at once", 300),
    ("a moment later", 1500),
    ("later", 2500),
    ("much later", 4100),
];

const SECOND_FILES: &[Row] = &[
    Row {
        says: "a second file with something new comes",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            OPEN,
            &[Writes(SECOND_FILE, THEIRS), Stays("The long beam")],
            &[Wait(AT_REST), ShowsAnywhere(LINE)],
            &[PutAside(N, Why::SecondFile, "The long beam")],
            &[Deletes(SECOND_FILE), Wait(AT_REST)],
            &[PutAside(N, Why::SecondFile, "The long beam"), Front(NOTE)],
        ],
    },
    Row {
        says: "a second file with something new was there before",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            &[Writes(SECOND_FILE, THEIRS)],
            OPEN,
            &[Wait(AT_REST), TellsOf(Why::SecondFile), ShowsAnywhere(LINE)],
            &[PutAside(N, Why::SecondFile, "The long beam")],
        ],
    },
    Row {
        says: "a copy with another name was there before",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            &[Writes(CONFLICTED_COPY, THEIRS)],
            OPEN,
            &[Wait(AT_REST), TellsOf(Why::SecondFile), ShowsAnywhere(LINE)],
            &[PutAside(N, Why::SecondFile, "The long beam")],
        ],
    },
    Row {
        says: "a second file with nothing new was there before",
        note: NOTE,
        saves: BY_ITSELF,
        steps: &[
            &[Writes(SECOND_FILE, HALF)],
            OPEN,
            &[Wait(AT_REST), Silent, NothingPutAside(N)],
        ],
    },
];

/// The tests of a list of rows.
macro_rules! tests {
    ($($name:ident: $rows:ident;)*) => {
        $(
            #[gpui::test]
            fn $name(cx: &mut TestAppContext) {
                all(cx, $rows);
            }
        )*
    };
}

mod a_change_elsewhere_is_joined_or_asked {
    use super::*;

    #[gpui::test]
    fn of_the_same_paragraph_of_a_short_note(cx: &mut TestAppContext) {
        both_changed(
            cx,
            Both {
                says: "the same paragraph of two",
                note: SHORT,
                typed: &[Top("Alpha:")],
                theirs: ("The beam", "The long beam"),
                after: SHORT_MINE,
                outcome: Outcome::AskedBelow(SHORT_BOTH),
            },
        );
    }

    #[gpui::test]
    fn of_the_same_paragraph(cx: &mut TestAppContext) {
        both_changed(
            cx,
            Both {
                says: "the same paragraph",
                note: NOTE,
                typed: &[Top("Alpha:")],
                theirs: ("The beam", "The long beam"),
                after: MINE,
                outcome: Outcome::AskedBesideIt,
            },
        );
    }

    #[gpui::test]
    fn of_another_paragraph(cx: &mut TestAppContext) {
        both_changed(
            cx,
            Both {
                says: "another paragraph",
                note: NOTE,
                typed: &[Top("Alpha:")],
                theirs: ("The roof", "The long roof"),
                after: JOINED,
                outcome: Outcome::Joined("The roof stays."),
            },
        );
    }

    #[gpui::test]
    fn of_a_number(cx: &mut TestAppContext) {
        both_changed(
            cx,
            Both {
                says: "a shorter number in another paragraph",
                note: TURNS,
                typed: &[Top("Alpha:")],
                theirs: ("Turns = 10\n", "Turns = 1\n"),
                after: note!("Alpha:The beam holds.", "The wall stands.", "Turns = 1"),
                outcome: Outcome::Joined("Turns = 10"),
            },
        );
    }

    /// A formula above is changed here, and a new one below rests on it there. Joined they are a
    /// derivation that nobody wrote.
    #[gpui::test]
    fn of_a_formula(cx: &mut TestAppContext) {
        both_changed(
            cx,
            Both {
                says: "a new formula",
                note: FORMULA,
                typed: &[Press(keys::TOP), Press("down end"), Type("55")],
                theirs: ("The end.", "$$\nF = 2 N\n$$\n\nThe end."),
                after: note!("$$\n\\mu = 255\n$$", "The block slides.", "The end."),
                outcome: Outcome::AskedBelow(note!(
                    "$$\n\\mu = 255\n$$",
                    "The block slides.",
                    "$$\nF = 2 N\n$$",
                    "The end."
                )),
            },
        );
    }

    tests! {
        one_after_the_other: ASKED_BELOW_THE_PAGE;
        asked_beside_a_paragraph: ASKED_BESIDE_A_PARAGRAPH;
    }

    #[gpui::test]
    fn that_comes_while_saving(cx: &mut TestAppContext) {
        it_comes_while_saving(cx, false, false);
    }

    #[gpui::test]
    fn that_comes_unheard_of_while_saving(cx: &mut TestAppContext) {
        it_comes_while_saving(cx, false, true);
    }

    #[gpui::test]
    fn that_comes_while_writing_over(cx: &mut TestAppContext) {
        it_comes_while_saving(cx, true, false);
    }

    #[gpui::test]
    fn that_comes_unheard_of_while_writing_over(cx: &mut TestAppContext) {
        it_comes_while_saving(cx, true, true);
    }
}

mod half_a_file_is_never_taken_for_the_note {
    use super::*;

    #[gpui::test]
    fn with_nothing_typed(cx: &mut TestAppContext) {
        half_a_file(cx, false);
    }

    #[gpui::test]
    fn with_something_typed(cx: &mut TestAppContext) {
        half_a_file(cx, true);
    }

    tests! { of_other_halves: OTHER_HALVES; }
}

tests! { undo_loses_no_version: UNDONE; }

mod a_note_that_goes_and_comes_back {
    use super::*;

    tests! {
        deleted: GONE;
        renamed: RENAMED;
        a_second_file: SECOND_FILES;
    }

    #[gpui::test]
    fn with_nothing_typed(cx: &mut TestAppContext) {
        it_goes_and_comes_back(cx, false);
    }

    #[gpui::test]
    fn with_something_typed(cx: &mut TestAppContext) {
        it_goes_and_comes_back(cx, true);
    }
}

mod a_link_to_a_note {
    use super::*;

    const LINK: &str = "link.md";

    #[gpui::test]
    fn another_target_is_not_a_version_of_this_note(cx: &mut TestAppContext) {
        let mut table = Table::new(cx, KNOWN);
        for other in [THEIR_ROOF, MINE, NOTE] {
            for held in [false, true] {
                let mut steps = vec![
                    Links(LINK, N),
                    Start(Start::Folder),
                    Open(LINK),
                    Top("Alpha:"),
                ];
                if held {
                    steps.extend([
                        HoldNews(true),
                        SameTime(N),
                        Writes(NEW, other),
                        NamesLocked(true),
                    ]);
                }
                steps.extend([
                    Links(LINK, NEW),
                    Wait(AT_REST),
                    Front(MINE),
                    File(NEW, other),
                    File(N, NOTE),
                    ShowsAnywhere(STRIP),
                    ShowsAnywhere("suzuri-answer-Save As"),
                    Unasked(NEW),
                    NothingPutAside(NEW),
                ]);
                table.row(
                    format!("other {other:?}, held {held}"),
                    json!({ N: NOTE, NEW: other }),
                    Saves::ByItself,
                    &steps,
                );
            }
        }
        table.done();
    }

    #[gpui::test]
    fn a_renamed_link_takes_no_versions_along(cx: &mut TestAppContext) {
        let mut table = Table::new(cx, KNOWN);
        for (written, read) in [(N, NEW), (LINK, N)] {
            table.row(
                format!("write {written}, read {read}"),
                json!({ N: SHORT }),
                Saves::ByItself,
                &[
                    Links(LINK, N),
                    Start(Start::Folder),
                    Open(written),
                    Top("Alpha:"),
                    Writes(N, SHORT_THEIRS),
                    Wait(AT_REST),
                    ShowsAnywhere(STRIP),
                    Button(THE_OTHER),
                    Wait(AT_REST),
                    Renames(LINK, NEW),
                    Wait(AT_REST),
                    PutAside(N, Why::GaveWay, "Alpha:"),
                    NothingPutAside(NEW),
                    NothingPutAside(LINK),
                    Quit,
                    Start(Start::Folder),
                    Open(read),
                    Wait(READ),
                    Press(keys::LAST),
                    Wait(AT_REST),
                    Front(SHORT_MINE),
                ],
            );
        }
        table.done();
    }

    #[gpui::test]
    fn when_the_file_behind_a_link_moves(cx: &mut TestAppContext) {
        let mut table = Table::new(cx, KNOWN);
        let typed = note!("Beta:The long beam holds.", "The wall stands.");
        for swap in [false, true] {
            let mut steps = vec![
                Links(LINK, N),
                Start(Start::Folder),
                Open(LINK),
                Top("Alpha:"),
                Writes(N, SHORT_THEIRS),
                Wait(AT_REST),
                Button(THE_OTHER),
                Wait(AT_REST),
                PutAside(N, Why::GaveWay, "Alpha:"),
                Top("Beta:"),
                HoldNews(true),
            ];
            let notes = if swap {
                // The link still points to the same name, now occupied by the other note.
                steps.extend([Renames(N, ASIDE), Renames(NEW, N), Renames(ASIDE, NEW)]);
                json!({ N: SHORT, NEW: THIRD_NOTE })
            } else {
                steps.extend([Renames(N, NEW), Links(LINK, NEW)]);
                json!({ N: SHORT })
            };
            steps.extend([
                HoldNews(false),
                Wait(AT_REST),
                Front(typed),
                PutAside(NEW, Why::GaveWay, "Alpha:"),
                NothingPutAside(N),
                NothingPutAside(LINK),
            ]);
            if swap {
                steps.extend([
                    File(N, THIRD_NOTE),
                    File(NEW, SHORT_THEIRS),
                    ShowsAnywhere("suzuri-answer-Save As"),
                ]);
            } else {
                steps.extend([NoFile(N), File(NEW, typed)]);
            }
            table.row(
                format!("the linked file moves, swap {swap}"),
                notes,
                Saves::ByItself,
                &steps,
            );
        }
        table.row(
            "the linked folder moves before Save".into(),
            json!({ "first": { N: NOTE } }),
            Saves::ByHand,
            &[
                Links("here", "first"),
                Start(Start::Folder),
                Open("here/note.md"),
                Top("Alpha:"),
                HoldNews(true),
                Renames("first", "second"),
                Links("here", "second"),
                HoldNews(false),
                Wait(AT_REST),
                Front(MINE),
                File("second/note.md", NOTE),
                Press(keys::SAVE),
                Wait(AT_REST),
                File("second/note.md", MINE),
                NoFile("first/note.md"),
                NothingPutAside("here/note.md"),
            ],
        );
        table.row(
            "a link takes the place of the note while it is being saved".into(),
            json!({ N: NOTE, NEW: THIRD_NOTE }),
            Saves::ByHand,
            &[
                Start(Start::Folder),
                Open(N),
                Top("Alpha:"),
                HoldNews(true),
                // The save has looked at the link and waits to write.
                NamesLocked(true),
                Press(keys::SAVE),
                Wait(300),
                Links(N, NEW),
                NamesLocked(false),
                Wait(AT_REST),
                Front(MINE),
                File(NEW, THIRD_NOTE),
                File(N, THIRD_NOTE),
            ],
        );
        table.done();
    }

    #[gpui::test]
    fn a_change_during_the_write_cannot_redirect_it(cx: &mut TestAppContext) {
        let mut table = Table::new(cx, KNOWN);
        for over in [false, true] {
            let mut steps = vec![
                Links("here", "first"),
                Start(Start::Folder),
                Open("here/note.md"),
            ];
            if over {
                steps.push(WrittenOver);
            }
            steps.extend([
                HoldNews(true),
                SavingTakes(1000),
                Top("Alpha:"),
                Wait(DUE),
                Links("here", "second"),
                Wait(AT_REST),
                File("second/note.md", THEIRS),
                File("first/note.md", MINE),
                NothingPutAside("second/note.md"),
            ]);
            table.row(
                format!("linked folder, in place {over}"),
                json!({ "first": { N: NOTE }, "second": { N: THEIRS } }),
                Saves::ByItself,
                &steps,
            );
        }
        table.done();
    }

    #[cfg(unix)]
    #[gpui::test]
    async fn a_project_save_checks_the_whole_chain(cx: &mut TestAppContext) {
        use std::{fs, os::unix::fs::symlink};

        init_test(cx);
        cx.executor().allow_parking();
        let folder = TempTree::new(json!({ N: NOTE, NEW: NOTE }));
        let root = folder.path();
        symlink(N, root.join("middle")).unwrap();
        symlink("middle", root.join(LINK)).unwrap();
        let fs = RealFs::new(None, cx.executor());
        let (workspace, editor, mut cx) = open_window(fs, root, LINK, cx).await;
        let project = workspace.read_with(&cx, |w, _| w.project().clone());
        let buffer = editor.read_with(&cx, |e, cx| e.buffer().read(cx).as_singleton().unwrap());
        write(&editor, "The beam", "Our beam", &mut cx);
        project
            .update(&mut cx, |p, cx| p.save_buffer(buffer.clone(), cx))
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.join(N)).unwrap(),
            NOTE.replace("The beam", "Our beam")
        );
        assert_eq!(fs::read_link(root.join(LINK)).unwrap(), Path::new("middle"));
        write(&editor, "Our beam", "The beam", &mut cx);
        project
            .update(&mut cx, |p, cx| p.save_buffer(buffer.clone(), cx))
            .await
            .unwrap();
        write(&editor, "The beam", "Our beam", &mut cx);
        symlink(NEW, root.join("next")).unwrap();
        fs::rename(root.join("next"), root.join("middle")).unwrap();
        let saved = project
            .update(&mut cx, |p, cx| p.save_buffer(buffer.clone(), cx))
            .await;
        assert_eq!(fs::read_to_string(root.join(NEW)).unwrap(), NOTE);
        assert_eq!(fs::read_to_string(root.join(N)).unwrap(), NOTE);
        assert!(saved.is_err());
        assert!(buffer.read_with(&cx, |b, _| b.is_dirty() && b.has_conflict()));
        assert_eq!(page(&editor, &cx), NOTE.replace("The beam", "Our beam"));
        assert_eq!(fs::read_link(root.join(LINK)).unwrap(), Path::new("middle"));
    }
}

mod a_note_takes_everything_along_to_a_new_name {
    use super::*;
    /// The page and what is kept of its note never go to two names, also with a second window that has
    /// the note alone, or with no page by the time the new file comes.
    #[gpui::test]
    fn and_a_new_file_comes_to_the_old_one(cx: &mut TestAppContext) {
        let mut table = Table::new(cx, KNOWN);
        for &(when, time) in MOMENTS {
            for windows in [1, 2, 0] {
                let mut steps = OPEN.to_vec();
                steps.extend(ASKED_BESIDE_IT);
                if windows == 2 {
                    steps.extend([NewWindow(N), Wait(AT_REST)]);
                }
                steps.extend([Renames(N, ASIDE), Wait(150)]);
                if windows == 0 {
                    steps.push(Press(keys::TAB));
                }
                steps.extend([Wait(time - 150), Writes(N, THIRD_NOTE)]);
                steps.extend([Wait(AT_REST), Wait(AT_REST)]);
                let is_back = time < 2000;
                let (note, other) = if is_back { (N, ASIDE) } else { (ASIDE, N) };
                steps.extend([
                    PutAside(note, Why::OtherVersion, "The long beam"),
                    NothingPutAside(other),
                ]);
                if windows > 0 && is_back {
                    steps.extend([Page(N, THIRD_NOTE), ShowsNot(QUESTION)]);
                    if windows == 2 {
                        // It has only the file that was put aside.
                        steps.push(Page(ASIDE, MINE));
                    }
                } else if windows > 0 {
                    steps.extend([Page(ASIDE, MINE), ShowsAnywhere(QUESTION)]);
                }
                let name = format!("put aside, and a new file comes {when}, {windows} windows");
                table.row(name, json!({ N: NOTE }), Saves::ByItself, &steps);
            }
        }
        table.done();
    }

    /// Another program puts an old copy under the new name, over what was saved there since.
    #[gpui::test]
    fn and_an_old_copy_comes_to_the_new_one(cx: &mut TestAppContext) {
        let ends: &[(&str, &[Step], &[Step])] = &[
            ("its page is open", &[], &[Wait(AT_REST), Quit]),
            (
                "its page is closed",
                &[Press(keys::TAB)],
                &[Wait(4000), Quit],
            ),
            ("the program ends", &[Press(keys::TAB)], &[Crash]),
        ];
        let mut table = Table::new(cx, KNOWN);
        for &(when, time) in MOMENTS {
            for &(how, before, after) in ends {
                let mut steps = OPEN.to_vec();
                steps.extend([Renames(N, NEW), Wait(150), Top("Alpha:")]);
                steps.extend([Press(keys::SAVE), Wait(time - 150)]);
                steps.extend(before);
                // Without a page they are only noted down, and kept when the note is opened.
                steps.extend([GivesUp("Alpha:"), Writes(NEW, NOTE)]);
                steps.extend(after);
                steps.extend([Start(Start::Folder), Open(NEW), Wait(AT_REST)]);
                steps.extend([Stays("Alpha:"), Saved(NEW), Front(NOTE)]);
                let name = format!("renamed, saved, and an old copy comes {when}, {how}");
                table.row(name, json!({ N: NOTE }), Saves::ByItself, &steps);
            }
        }
        table.done();
    }

    /// Each of the two has a kept version, and it stays with the note and not with the name.
    #[gpui::test]
    fn when_two_swap(cx: &mut TestAppContext) {
        let both_open = [Open(NEW), Top("Gamma:"), Press(keys::SAVE), Open(N)];
        let mut table = Table::new(cx, KNOWN);
        for (how, before, between, after) in [
            ("unheard of", Some(HoldNews(true)), Wait(0), HoldNews(false)),
            ("in a moment", None, Wait(300), Wait(0)),
            ("one by one", None, Wait(4000), Wait(0)),
        ] {
            for (pages, close) in [
                ("both", &[][..]),
                ("one", &[Open(NEW), Press(keys::TAB), Wait(AT_REST)][..]),
                (
                    "none",
                    &[Open(NEW), Press(keys::TAB), Press(keys::TAB), Wait(AT_REST)][..],
                ),
                (
                    "two windows",
                    &[Press(keys::TAB), NewWindow(N), Wait(AT_REST)][..],
                ),
                ("restart", &[][..]),
            ] {
                let mut steps = vec![Writes(NEW, THIRD_NOTE), Start(Start::Folder)];
                steps.extend(both_open);
                steps.extend([Top("Alpha:"), Press(keys::SAVE), Wait(AT_REST)]);
                steps.extend([Writes(N, NOTE), Writes(NEW, THIRD_NOTE), Wait(AT_REST)]);
                steps.extend([
                    PutAside(N, Why::GaveWay, "Alpha:"),
                    PutAside(NEW, Why::GaveWay, "Gamma:"),
                ]);
                steps.extend(close);
                steps.extend(before);
                steps.extend([Renames(N, ASIDE), between, Renames(NEW, N), between]);
                steps.extend([Renames(ASIDE, NEW), after]);
                if pages == "restart" {
                    steps.extend([Wait(500), Crash, Start(Start::Folder)]);
                    steps.extend([Open(N), Open(NEW)]);
                }
                steps.push(Wait(4000));
                if pages == "none" {
                    steps.push(Open(NEW));
                }
                if matches!(pages, "none" | "one") {
                    steps.push(Open(N));
                }
                steps.extend([
                    Page(NEW, NOTE),
                    Page(N, THIRD_NOTE),
                    PutAside(NEW, Why::GaveWay, "Alpha:"),
                    PutAside(N, Why::GaveWay, "Gamma:"),
                ]);

                let name = format!("two notes swap their names {how}, {pages}");
                table.row(name, json!({ N: NOTE }), Saves::ByItself, &steps);
            }
        }
        table.done();
    }

    #[gpui::test]
    fn when_a_note_is_closed(cx: &mut TestAppContext) {
        let mut table = Table::new(cx, KNOWN);
        for (how, before, after) in [
            ("program closed", &[Quit][..], &[Start(Start::Folder)][..]),
            (
                "note closed",
                &[Press(keys::TAB), Wait(AT_REST)][..],
                &[][..],
            ),
        ] {
            let mut steps = OPEN.to_vec();
            steps.extend([Top("Alpha:"), Wait(AT_REST), Writes(N, NOTE), Wait(AT_REST)]);
            steps.extend(before);
            steps.extend([
                Renames(N, NEW),
                Wait(4000),
                Writes(N, "Rain.\n"),
                Wait(4000),
            ]);
            steps.extend(after);
            steps.extend([Open(NEW), Wait(AT_REST), Open(N), Wait(AT_REST)]);
            if after.is_empty() {
                steps.extend([PutAside(NEW, Why::GaveWay, "Alpha:"), NothingPutAside(N)]);
            } else {
                steps.extend([
                    LeftAside(N, Why::GaveWay, "Alpha:"),
                    Wait(30_000),
                    Press(keys::LAST),
                    Press("e a r l i e r space b e f o r e enter"),
                    Wait(AT_REST),
                    Front(MINE),
                ]);
            }
            table.row(how.into(), json!({ N: NOTE }), Saves::ByItself, &steps);
        }
        let mut steps = OPEN.to_vec();
        steps.extend([
            Top("Alpha:"),
            Wait(AT_REST),
            FilesFull(true),
            Renames(N, NEW),
            Wait(AT_REST),
        ]);
        steps.extend([
            FilesFull(false),
            Top("Beta:"),
            Press(keys::SAVE),
            Wait(AT_REST),
            Saved(NEW),
        ]);
        table.row(
            "rename while full".into(),
            json!({ N: NOTE }),
            Saves::ByItself,
            &steps,
        );
        table.done();
    }

    /// The second window has the new file before the first one has heard of it.
    #[gpui::test]
    fn and_no_page_is_refused_for_good(cx: &mut TestAppContext) {
        let mut table = Table::new(cx, KNOWN);
        for &saves in EACH {
            let mut steps = OPEN.to_vec();
            steps.extend([HoldNews(true), Renames(N, ASIDE), Writes(N, THIRD_NOTE)]);
            steps.extend([NewWindow(N), Wait(AT_REST), HoldNews(false), Wait(4000)]);
            steps.extend([Window(0), Top("Beta:"), Press(keys::SAVE), Wait(AT_REST)]);
            steps.extend([Saved(N), File(N, "Beta:The road is wet.\n")]);
            let name = format!("a second window has the new file first, {saves:?}");
            table.row(name, json!({ N: NOTE }), saves, &steps);
        }
        table.done();
    }

    #[gpui::test]
    fn and_its_own_words_are_no_earlier_note(cx: &mut TestAppContext) {
        let mut table = Table::new(cx, KNOWN);
        for (typed, words) in [(&[][..], NOTE), (&[Top("Alpha:")][..], MINE)] {
            for (how, moves, end) in [
                (
                    "saved under another name after its file went",
                    &[Deletes(N), Wait(AT_REST)][..],
                    &[SaveAs(NEW)][..],
                ),
                (
                    "renamed and saved while the names are locked",
                    &[NamesLocked(true), Renames(N, NEW), Wait(3000)][..],
                    &[Press(keys::SAVE), Wait(4000), NamesLocked(false)][..],
                ),
            ] {
                let mut steps = OPEN.to_vec();
                steps.extend([Wait(AT_REST)]);
                steps.extend(moves);
                steps.extend(typed);
                steps.extend(end);
                steps.extend([Wait(AT_REST), Wait(AT_REST)]);
                steps.extend([File(NEW, words), Saved(NEW), NothingLeftAside(NEW)]);
                let name = format!("{how}, {} words typed", typed.len());
                table.row(name, json!({ N: NOTE }), Saves::ByHand, &steps);
            }
        }
        table.done();
    }
}
