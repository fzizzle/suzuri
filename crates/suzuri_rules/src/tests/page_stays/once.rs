//! The shortest runs that once moved the page while nobody did, or drew it without end. Each is named
//! after what came a frame late. The number is the seed of the random run that found it.

use super::{Row, Stays, Step};
use crate::tests::any_note::run_of;

pub(super) struct Once {
    what: &'static str,
    seed: u64,
    note: &'static str,
    steps: &'static [Step],
}

const CALLOUTS: &str = include_str!("../../../notes/everyday/callouts.md");
const LONG_NOTE: &str = include_str!("../../../notes/everyday/long.md");
const ONE_LINE: &str = include_str!("../../../notes/everyday/one-line.md");
const PROPERTIES: &str = include_str!("../../../notes/everyday/properties.md");
const TABLES: &str = include_str!("../../../notes/everyday/tables.md");

pub(super) const SHORT: &[Once] = &[
    Once {
        what: "the end of the page as the stand comes over it",
        seed: 248756,
        note: LONG_NOTE,
        steps: &[Step::Reading, Step::Key("ctrl-end"), Step::Stand],
    },
    Once {
        what: "the text after an embed at the end of the note",
        seed: 4,
        note: "\n```mermaid\n  Stress --> Strain\n```\n\n![gone](not-there.png)\n\n![[callouts]]\n\nAfter the embed.\n",
        steps: &[
            Step::Letter('t'),
            Step::Letter('m'),
            Step::Key("end"),
            Step::Letter('r'),
            Step::Key("ctrl-end"),
            Step::Letter('b'),
        ],
    },
    Once {
        what: "the scroll of a page that begins to be read",
        seed: 65,
        note: "---\na: 1\na: 2\n---\na &= b \\\\\n&= c\n\\end{aligned}\n$$x$$ behind $y\n\
               Foot[^1] and[^none].\n\n[^1]: The foot with $x$.\n\
               [[nowhere]] [[a|b]] [text]( ![[ ]] [[\n| --- | --- |\n| \\| | $$ |\n",
        steps: &[Step::Scroll(-11), Step::Reading],
    },
    Once {
        what: "the scroll of a note of one line, by a key while it is read",
        seed: 362198,
        note: "",
        steps: &[
            Step::Letter('h'),
            Step::Line,
            Step::Stand,
            Step::Letter('d'),
        ],
    },
    Once {
        what: "a new formula in boxes in one another",
        seed: 1078,
        note: "# Callouts and quotes\n\n> A quote.\n> Its second line.\n\n> [!note] A callout\n\
               > With text and $a + b$.\n>\n> > >   - an item below it\n> > > $$\n> > > E = m c^2\n\
               > > > $$\n",
        steps: &[
            Step::WindowClick(79, 370),
            Step::Letter('v'),
            Step::Key("ctrl-home"),
        ],
    },
    Once {
        what: "the scroll to what another program wrote, while the note is read",
        seed: 362050,
        note: "tags: [ends]\r\n---\r\n",
        steps: &[Step::Line, Step::Stand, Step::Outside(1, true)],
    },
    Once {
        what: "the text of a widget that is new on the page",
        seed: 362015,
        note: "title: Every form of a property\n---\n",
        steps: &[Step::Line, Step::Reading],
    },
    Once {
        what: "the drawings of a note in a second column",
        seed: 362025,
        note: "![[force.svg]]\n",
        steps: &[Step::Column(0)],
    },
    Once {
        what: "the heights of widgets as reading ends",
        seed: 202,
        note: "# Pictures and drawings\nA picture:\n\n![A rod](rod.png)\n\nThe same, narrower:\n\n\
               ![[rod.png|120]]\n\nA drawing:\n\n![[force.svg]]\n\nA diagram:\n\n```mermaid\n\
               flowchart LR\n  Stress --> Strain\n```\n\nA picture in a table and one in a callout:\n\n\
               | Figure | What it shows |\n| --- | --- |\n",
        steps: &[
            Step::Cover,
            Step::Cover,
            Step::Click(693, 973),
            // To the last line of the diagram.
            Step::Key("down"),
            Step::Key("down"),
            Step::Key("down"),
            Step::Letter('}'),
            Step::Key("alt-up"),
            Step::WindowClick(609, 966),
            Step::Letter('r'),
            Step::Reading,
            Step::Letter('='),
            Step::Key("ctrl-i"),
            Step::Key("ctrl-home"),
            Step::Click(188, 392),
            Step::Leave,
        ],
    },
];

pub(super) const WITH_TABLES: &[Once] = &[
    Once {
        what: "the heights of an embedded note, after a key that goes far",
        seed: 1143,
        note: "---\n![[tables#Tables]]\n\n---\n>   > [!note] in it\n",
        steps: &[
            Step::Drag(601, 330, 1, 35),
            Step::Letter('{'),
            Step::Leave,
            Step::Reading,
            Step::Key("end"),
        ],
    },
    Once {
        what: "the scroll to the line that F7 covers",
        seed: 362291,
        note: TABLES,
        steps: &[Step::Drag(53, 878, 797, 456), Step::Cover],
    },
    Once {
        what: "the scroll of a second column",
        seed: 362027,
        note: TABLES,
        steps: &[
            Step::WindowClick(163, 856),
            Step::Scroll(-10),
            Step::Leave,
            Step::Cover,
            Step::Click(437, 790),
            Step::Stand,
            Step::Key("alt-down"),
            Step::Letter('s'),
            Step::Drag(137, 137, 485, 868),
            Step::Column(1),
        ],
    },
    Once {
        what: "the tables of an embedded note above what is seen of it",
        seed: 362163,
        note: "Words in a line.\n![[tables#Tables]]\n::: {.callout-note}\nQuarto\n\n",
        steps: &[Step::Key("ctrl-end"), Step::Column(1)],
    },
];

/// The line of Ctrl+P stands over a page that begins to be read.
pub(super) const UNDER_THE_LINE: &[Once] = &[
    Once {
        what: "the Line with results as the empty note begins to be read",
        seed: 248788,
        note: "",
        steps: &[Step::Line, Step::Letter('c'), Step::Reading],
    },
    Once {
        what: "under the line, a note of one letter",
        seed: 1,
        note: "",
        steps: &[Step::Letter('u'), Step::Line, Step::Reading],
    },
    Once {
        what: "under the line, one row",
        seed: 5022,
        note: "| here |\n",
        steps: &[Step::Line, Step::Reading],
    },
    Once {
        what: "under the line, a row with Windows line ends",
        seed: 5058,
        note: "| 1 | 2 |\r\n",
        steps: &[Step::Line, Step::Reading],
    },
    Once {
        what: "under the line, callouts",
        seed: 5093,
        note: CALLOUTS,
        steps: &[Step::Line, Step::Reading],
    },
    Once {
        what: "under the line, an exam that ends",
        seed: 5085,
        note: ONE_LINE,
        steps: &[Step::Line, Step::Exam, Step::Reading],
    },
    Once {
        what: "under the line, after an exam",
        seed: 5098,
        note: "  two lines.\nfolded: >\n  Two lines that become\n",
        steps: &[Step::Exam, Step::Line, Step::Reading],
    },
    Once {
        what: "under the line, after much else",
        seed: 5071,
        note: CALLOUTS,
        steps: &[
            Step::Letter('('),
            Step::Save,
            Step::Outside(0, false),
            Step::Leave,
            Step::Drag(69, 772, 314, 274),
            Step::Outside(2, true),
            Step::Key("alt-down"),
            Step::Click(158, 861),
            Step::Leave,
            Step::Scroll(1),
            Step::Key("ctrl-y"),
            Step::Leave,
            Step::Column(0),
            Step::Letter('b'),
            Step::Key("ctrl-end"),
            Step::Undo,
            Step::Line,
            Step::Exam,
            Step::Letter(' '),
            Step::Undo,
            Step::Save,
            Step::Key("delete"),
            Step::Outside(2, true),
            Step::Reading,
        ],
    },
];

const PICTURES_AND_EMBED: &str = "A diagram:\n\n```mermaid\nflowchart LR\n  Load --> Stress\n  \
    Stress --> Strain\n```\n\nA picture in a table and one in a callout:\n\n| ![](rod.png) | a rod |\n\n\
    > [!example] A drawing in a box\n> ![[force.svg]]\n\nOne that is not there:\n\n\
    ![gone](not-there.png)\n\nAn embed of another note:\n\n![[callouts]]\n\nAfter the embed.\n";

pub(super) const DRAWN_LATE: &[Once] = &[
    Once {
        what: "the text at the top, as a callout that was out of sight said where it once was",
        seed: 5020,
        note: PICTURES_AND_EMBED,
        steps: &[Step::Key("ctrl-end"), Step::Stand],
    },
    Once {
        what: "the place of a match that a search found",
        seed: 5031,
        note: "# Pictures and drawings\n\nA picture:\n\n![A rod](rod.png)\nA drawing:\n\n\
               ![[force.svg]]\n\nA diagram:\n\n```mermaid\nflowchart LR\n  Load --> Stress\n  \
               Stress --> Strain\n```\n\nA picture in a table and one in a callout:\n\n\
               | Figure | What it shows |\n| --- | --- |\n| ![](rod.png) | a rod |\n\n\
               > [!example] A drawing in a box\n> ![[force.svg]]\n",
        steps: &[
            Step::Click(885, 786),
            Step::Exam,
            Step::Key("ctrl-f"),
            Step::Letter('['),
        ],
    },
    Once {
        what: "a diagram that was drawn before, as its lines are chosen",
        seed: 5042,
        note: "\n![A rod](rod.png)\n\nThe same, narrower:\n\n![[rod.png|120]]\n\nA drawing:\n\n\
               ![[force.svg]]\n\nA diagram:\n\n```mermaid\nflowchart LR\n  Load --> Stress\n  \
               Stress --> Strain\n```\n\n",
        steps: &[
            Step::Click(775, 905),
            Step::Key("tab"),
            Step::Drag(273, 271, 680, 59),
        ],
    },
    Once {
        what: "a diagram that was drawn before, in a widget made anew",
        seed: 5075,
        note: "A diagram:\n\n```mermaid\nflowchart LR\n```\n\n",
        steps: &[Step::Cover, Step::Reading, Step::Column(0), Step::Leave],
    },
    Once {
        what: "a diagram whose lines were changed just before the page was read",
        seed: 365072,
        note: "\n![A rod](rod.png)\n\nThe same, narrower:\n\n![[rod.png|120]]\n\nA drawing:\n\n\
               ![[force.svg]]\n\nA diagram:\n\n```mermaid\nflowchart LR\n  Stress --> Strain\n```\n",
        steps: &[Step::Click(109, 952), Step::Key("alt-up"), Step::Exam],
    },
];

pub(super) const AFTER_MUCH_ELSE: &[Once] = &[
    Once {
        what: "the height of a quote in a quote in a quote, twelve deep",
        seed: 5048,
        note: "---\ntitle: never ended\n\n>>>>>>>>>>>> very deep\n\n\
               ![a picture](does-not-exist.png) ![[gone.svg|900]]\n\n\
               | a | b |\n| --- | --- |\n| 1 |\n| 2 | 3 | 4 | 5 | 6 |\n\n# A title\n\n***\n___\n\n\
               ````\n\n- one\n  - > [!warning]-\n    > | a |\n    > | - |\n    > | 1 |\n\n\
               A price of 5 $ and of 7 $.\n\n![[note]]\n\n$$\na &= b\n",
        steps: &[
            Step::Undo,
            Step::Click(610, 146),
            Step::Leave,
            Step::Letter('u'),
            Step::Outside(1, false),
            Step::Column(0),
            Step::Key("alt-down"),
            Step::Key("ctrl-z"),
            Step::Leave,
            Step::Reading,
        ],
    },
    Once {
        what: "the end of the drawing, as a formula with an open row had two heights in turn",
        seed: 5062,
        note: LONG_NOTE,
        steps: &[
            Step::Click(811, 851),
            Step::Reading,
            Step::Scroll(-3),
            Step::Key("home"),
            Step::Letter('}'),
            Step::Save,
            Step::Key("ctrl-v"),
            Step::Line,
            Step::Leave,
        ],
    },
    Once {
        what: "the parse of what another program wrote",
        seed: 5063,
        note: ONE_LINE,
        steps: &[Step::Stand, Step::Outside(1, true)],
    },
];

/// What is known only after the first frame, or draws the note again until it is.
pub(super) const LATE: &[Once] = &[Once {
    what: "the foot of an exam, which is drawn again until its height stays",
    seed: 0,
    note: LONG_NOTE,
    steps: &[Step::Exam, Step::Key("pagedown"), Step::Key("escape")],
}];

/// The text of the note or of a box is parsed only after the first frame.
const PARSED_LATE: &[Once] = &[
    Once {
        what: LATE_PARSE,
        seed: 0,
        note: "Above.\n\n$$\na\n$$\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\nBelow.\n",
        steps: &[
            Step::Outside(1, false),
            Step::Paste("\n$$\nE = m c^2\n$$\n"),
        ],
    },
    Once {
        what: "the parse of a callout on a busy computer",
        seed: 0,
        note: "> [!note] Box\n> # One\n>\n> # Two\n>\n> # Three\n>\n> Its end.\n\nBelow.\n",
        steps: &[Step::Key("ctrl-end"), Step::Column(0)],
    },
    Once {
        what: "the parse of a quote on a busy computer",
        seed: 0,
        note: "> # One\n>\n> # Two\n>\n> # Three\n>\n> Its end.\n\nBelow.\n",
        steps: &[Step::Key("ctrl-end"), Step::Column(0)],
    },
    Once {
        what: "the parse of an embedded note on a busy computer",
        seed: 0,
        note: "![[tables#Tables]]\n\nBelow.\n",
        steps: &[Step::Key("ctrl-end"), Step::Column(0)],
    },
];

macro_rules! five_times {
    ($text:expr) => {
        concat!($text, $text, $text, $text, $text)
    };
}

const ONE_LONG_LINE: &str = concat!(
    five_times!(five_times!(five_times!(five_times!(
        "a long line with $x$ and more, "
    )))),
    "\n"
);

pub(super) const JUST_TYPED: &str = "an embedded note whose name is not saved yet";

/// Shortened from random runs. Some still move, as recorded in STILL_MOVES.
pub(super) const FOUND: &[Once] = &[
    Once {
        what: "the pictures that appear when a code fence breaks",
        seed: 364262,
        note: "```python\nnever ends\n\n![[force.svg|9999]] ![](rod.png){width=0}\n\nBelow.\n",
        steps: &[Step::Key("right"), Step::Letter('l')],
    },
    Once {
        what: "one long line with formulas in two columns, after an exam",
        seed: 248730,
        note: ONE_LONG_LINE,
        steps: &[
            Step::Line,
            Step::Reading,
            Step::Leave,
            Step::Exam,
            Step::Column(0),
            Step::Leave,
        ],
    },
    Once {
        what: "an embedded note that shows its source until reading begins",
        seed: 0,
        note: "![[tables#Tables]]\n\nBelow.\n",
        steps: &[Step::Reading],
    },
    Once {
        what: JUST_TYPED,
        seed: 0,
        note: "\n\nBelow.\n",
        steps: &[Step::Paste("![[tables#Tables]]"), Step::Reading],
    },
    Once {
        what: "an embedded note that an undo brings back",
        seed: 362053,
        note: "![[tables#Tables]]\n",
        steps: &[
            Step::Outside(5, false),
            Step::Drag(274, 701, 859, 403),
            Step::Undo,
        ],
    },
    Once {
        what: "the strip that leaves after a save, with no text on the screen",
        seed: 362128,
        note: "```python\nnever ends\n\n$$\na &= b\n\n- one\n",
        steps: &[
            Step::Click(149, 802),
            Step::Outside(5, true),
            Step::Stand,
            Step::Save,
        ],
    },
    Once {
        what: "copying the properties on the stand",
        seed: 18716,
        note: PROPERTIES,
        steps: &[
            Step::Stand,
            Step::Drag(959, 992, 655, 160),
            Step::Key("ctrl-c"),
        ],
    },
    Once {
        what: SEED_18826,
        seed: 18826,
        note: "---\ntitle: A note\n---\n\nThe line below the properties.\n",
        steps: &[
            Step::Place("mdlp-add-property"),
            Step::Letter('x'),
            Step::Key("ctrl-f"),
        ],
    },
    Once {
        what: SEED_9017,
        seed: 9017,
        note: "---\ntitle: never ended\n\n| a | b |\n| --- | --- |\n| 1 |\n| 2 | 3 | 4 | 5 | 6 |\n\n![[force.svg|9999]] ![](rod.png){width=0}\n",
        steps: &[Step::Scroll(-8), Step::Column(1)],
    },
    Once {
        what: "a box with short code comes to rest at once when reading begins",
        seed: 0,
        note: "> [!question] With code\n> ```python\n> x = 1\n> ```\n\nBelow.\n",
        steps: &[Step::Reading],
    },
    Once {
        what: SEED_9058,
        seed: 9058,
        note: PROPERTIES,
        steps: &[Step::Exam, Step::Key("down"), Step::Outside(1, false)],
    },
    Once {
        what: "a drawing that was seen before, in a note opened again",
        seed: 9072,
        note: "a\\\nb  \nc\n%% never closed\n$\nΩ é ü 語中文 😀👨\u{200d}👩\u{200d}👧\u{200d}👦 é\u{302} \u{202e}backwards\u{202c} a\u{a0}b \u{200b}\n![[deep.svg]]\n- [ ] \n- [x]\n1. \n2)\n    indented\n\ttab\nA price of 5 $ and of 7 $.\n- [ ] \n- [x]\n1. \n2)\n~~~\ntildes\n~~~\n>>>>>>>>>>>> very deep\n# A title\nA price of 5 $ and of 7 $.",
        steps: &[Step::Cover, Step::Reopen(false), Step::Exam, Step::Leave],
    },
    Once {
        what: "a drawing that is new under a letter",
        seed: 9096,
        note: "$$\n\\end{aligned}\n$$ {#eq-a}\n![[deep.svg]]\n",
        steps: &[Step::Letter('u')],
    },
    Once {
        what: "a box with a table keeps its height when reading is switched on again",
        seed: 0,
        note: "> [!question] With a table\n> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n\nBelow.\n",
        steps: &[Step::Reading, Step::Reading, Step::Reading],
    },
    Once {
        what: "a box with a formula keeps its height when reading is switched on again",
        seed: 0,
        note: "> [!question] With a formula\n> $$\n> \\frac{a}{b}\n> $$\n\nBelow.\n",
        steps: &[Step::Reading, Step::Reading, Step::Reading],
    },
    Once {
        what: "a box with code keeps its height when reading is switched on again",
        seed: 0,
        note: "> [!question] With code\n> ```python\n> x = 1\n> ```\n\nBelow.\n",
        steps: &[Step::Reading, Step::Reading, Step::Reading],
    },
];

pub(super) const SEED_18826: &str = "opening search from a new property";
pub(super) const SEED_9017: &str = "a table in a column that has become narrower";
pub(super) const SEED_9058: &str = "the rules above what another program wrote";
pub(super) const LATE_PARSE: &str = "the parse of a note on a busy computer";

fn watched(steps: impl Iterator<Item = Step>) -> Vec<(Step, Stays)> {
    // The arrow is pressed in these runs only while the note is read, where it scrolls.
    let watched = steps.map(|step| match step {
        Step::Line | Step::Key("down") => (step, Stays::Glides),
        _ => (step, Stays::Nothing),
    });
    watched.collect()
}

pub(super) fn rows(list: &[Once]) -> Vec<Row> {
    let row = |once: &Once| Row {
        what: once.what.into(),
        seed: once.seed,
        note: once.note.into(),
        steps: watched(once.steps.iter().copied()),
        parses_late: false,
        writes: "",
    };
    list.iter().map(row).collect()
}

pub(super) fn rows_parsed_late() -> Vec<Row> {
    let mut rows = rows(PARSED_LATE);
    rows.iter_mut().for_each(|row| row.parses_late = true);
    rows
}

/// Its note is one long line, thousands of letters.
pub(super) fn undone_after_another_program(long: bool) -> Row {
    Row {
        what: if long {
            "the scroll to what undo gave back"
        } else {
            "undo with room for the notice"
        }
        .into(),
        seed: 296,
        note: "a long line with $x$ and more, ".repeat(if long { 200 } else { 2 })
            + "\n![](gone.png)\n",
        steps: vec![
            (Step::Outside(0, false), Stays::Nothing),
            (Step::Undo, Stays::LastLine),
        ],
        parses_late: false,
        writes: "",
    }
}

/// Undo shows the line of the cursor and moves the page no further than that. Typing itself keeps
/// three free lines below it, so the page is scrolled after the letter.
pub(super) fn undone_after_a_scroll() -> [Row; 2] {
    let row = |what: &str, lines| Row {
        what: what.into(),
        seed: 0,
        note: "A line of a long note.\n".repeat(90),
        steps: vec![
            (Step::Scroll(-20), Stays::Nothing),
            (Step::Click(100, 500), Stays::Nothing),
            (Step::Letter('q'), Stays::Nothing),
            (Step::Scroll(lines), Stays::Nothing),
            (Step::Undo, Stays::Held),
        ],
        parses_late: false,
        writes: "",
    };
    [
        row(
            "undo of a letter in one of the last lines on the screen",
            14,
        ),
        row("undo of a letter that is out of sight", -30),
    ]
}

/// It once took minutes until the stand had read it.
pub(super) fn stand_over_a_long_sentence() -> Row {
    Row {
        what: "the stand over a sentence with hundreds of formulas".into(),
        seed: 18873,
        note: "What is it?\n\n### Step 1: So\n\nFirst.\n\n### Answer\n\n".to_owned()
            + &"a long line with $x$ and more, ".repeat(645)
            + "\n",
        steps: watched([Step::Stand].into_iter()),
        parses_late: false,
        writes: "",
    }
}

/// This one was never made shorter.
pub(super) fn in_a_random_run() -> Row {
    let run = run_of(5053);
    let steps = run.steps.into_iter().take(28);
    Row {
        what: "a diagram that was drawn before, in a long run".into(),
        seed: run.seed,
        note: run.note,
        steps: watched(steps),
        parses_late: false,
        writes: "",
    }
}

// Search runs after the key and the Line glides. Compare the first two frames of each input
// before the animation advances, as in the random runs.
#[test]
fn the_page_under_search_and_the_line() {
    for case in [
        Once {
            what: "the top of an embedded note when the search bar closes",
            seed: 364163,
            note: "![[tables#Tables]]\n\n$$x$$ behind $y\n\n$$\n\n# A title\n\n%% never closed\n\n| a |\n| --- | --- | --- |\n| 1 | 2 |\n",
            steps: &[
                Step::Key("pagedown"),
                Step::Exam,
                Step::Reading,
                Step::Line,
                Step::Click(913, 832),
                Step::Key("ctrl-f"),
                Step::Letter('e'),
                Step::Leave,
            ],
        },
        Once {
            what: "the formula below a property when the Line opens",
            seed: 364223,
            note: "---\ntitle: Made-up notes on mechanics and heat\ntags: [everyday, long]\n---\n\n# Made-up notes on mechanics and heat\n\nNothing here was ever measured. The numbers are invented.\n\n## 1. About a bar in tension\n\nWe look at a bar in tension and ask what N does when A is given.\nThe load is $N = 4$ and the size is $A = 3$.\n\n$$\n\\sigma = \\frac{N}{A}\n$$\n\n- The load is taken as constant.\n- The size does not change along the way, so $A' = 0$.\n- Nothing else acts.\n\n",
            steps: &[
                Step::Letter('a'),
                Step::Click(842, 583),
                Step::WindowClick(966, 63),
                Step::Line,
            ],
        },
    ] {
        let run = super::Run {
            seed: case.seed,
            note: case.note.into(),
            steps: case.steps.to_vec(),
            ..super::Run::default()
        };
        let played = super::play(&run, super::STUCK);
        assert!(played.find.is_none(), "{}: {:#?}", case.what, played.find);
    }
    // The loop above compares no page from before a key with the page after it. Here the word is on
    // the screen, halfway down a long note that is read: neither the search nor the bar that closes
    // may move a line.
    let row = Row {
        what: "a match on a page that is read when the search bar closes".into(),
        seed: 1,
        note: "A line of a long note.\n".repeat(34)
            + "zebra\n"
            + &"A line of a long note.\n".repeat(55),
        steps: vec![
            (Step::Reading, Stays::Nothing),
            (Step::Scroll(-20), Stays::Nothing),
            (Step::Key("ctrl-f"), Stays::Held),
            (Step::Letter('z'), Stays::Held),
            (Step::Key("escape"), Stays::LinesOfTheStepBefore),
        ],
        parses_late: false,
        writes: "",
    };
    let wrong = super::check(&row);
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}
