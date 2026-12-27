//! The shortest runs that once moved the page while nobody did, or drew it without end, one for each
//! way in which it came about. A find leaves `known.rs` for here only if no other row has its cause.

use super::{Run, STUCK, Step, play};

struct Mended {
    /// What came a frame late.
    what: &'static str,
    /// In which order the tasks of the app run; it can matter.
    seed: u64,
    note: fn() -> String,
    steps: &'static [Step],
}

const MENDED: &[Mended] = &[
    Mended {
        what: "the scroll of a page that begins to be read",
        seed: 65,
        note: || {
            "---\na: 1\na: 2\n---\na &= b \\\\\n&= c\n\\end{aligned}\n$$x$$ behind $y\nFoot[^1] and[^none].\n\n\
               [^1]: The foot with $x$.\n[[nowhere]] [[a|b]] [text]( ![[ ]] [[\n| --- | --- |\n| \\| | $$ |\n".into()
        },
        steps: &[Step::Scroll(-11), Step::Reading],
    },
    Mended {
        what: "the heights of an embedded note, after a key that goes far",
        seed: 1143,
        note: || "---\n![[tables#Tables]]\n\n---\n>   > [!note] in it\n".into(),
        steps: &[
            Step::Drag(601, 330, 1, 35),
            Step::Letter('{'),
            Step::Leave,
            Step::Reading,
            Step::Key("end"),
        ],
    },
    Mended {
        what: "a new formula in boxes in one another",
        seed: 1078,
        note: || {
            "# Callouts and quotes\n\n> A quote.\n> Its second line.\n\n> [!note] A callout\n\
               > With text and $a + b$.\n>\n> > >   - an item below it\n> > > $$\n> > > E = m c^2\n\
               > > > $$\n"
                .into()
        },
        steps: &[
            Step::WindowClick(79, 370),
            Step::Letter('v'),
            Step::Key("ctrl-home"),
        ],
    },
    Mended {
        what: "the scroll to what undo gave back",
        seed: 296,
        note: || "a long line with $x$ and more, ".repeat(200) + "\n![](gone.png)\n",
        steps: &[Step::Outside(0, false), Step::Undo],
    },
    Mended {
        what: "the text of a widget that is new on the page",
        seed: 362015,
        note: || "title: Every form of a property\n---\n".into(),
        steps: &[Step::Line, Step::Reading],
    },
    Mended {
        what: "the scroll to the line that F7 covers",
        seed: 362291,
        note: || include_str!("../../../notes/everyday/tables.md").into(),
        steps: &[Step::Drag(53, 878, 797, 456), Step::Cover],
    },
    Mended {
        what: "the tables of an embedded note above what is seen of it",
        seed: 362163,
        note: || "Words in a line.\n![[tables#Tables]]\n::: {.callout-note}\nQuarto\n\n".into(),
        steps: &[Step::Key("ctrl-end"), Step::Column(1)],
    },
    Mended {
        what: "the drawings of a note in a second column",
        seed: 362025,
        note: || "![[force.svg]]\n".into(),
        steps: &[Step::Column(0)],
    },
    Mended {
        what: "the scroll of a page that begins to be read under the line of Ctrl+P",
        seed: 5022,
        note: || "| here |\n".into(),
        steps: &[Step::Line, Step::Reading],
    },
    Mended {
        what: "a diagram that was drawn before, in a widget made anew",
        seed: 5075,
        note: || "A diagram:\n\n```mermaid\nflowchart LR\n```\n\n".into(),
        steps: &[Step::Cover, Step::Reading, Step::Column(0), Step::Leave],
    },
    Mended {
        what: "the text at the top, as a callout that was out of sight said where it once was",
        seed: 5020,
        note: || {
            "A diagram:\n\n```mermaid\nflowchart LR\n  Load --> Stress\n  Stress --> Strain\n```\n\n\
               A picture in a table and one in a callout:\n\n| ![](rod.png) | a rod |\n\n\
               > [!example] A drawing in a box\n> ![[force.svg]]\n\nOne that is not there:\n\n\
               ![gone](not-there.png)\n\nAn embed of another note:\n\n![[callouts]]\n\n\
               After the embed.\n"
                .into()
        },
        steps: &[Step::Key("ctrl-end"), Step::Stand],
    },
    Mended {
        what: "the height of a quote in a quote in a quote, twelve deep",
        seed: 5048,
        note: || {
            "---\ntitle: never ended\n\n>>>>>>>>>>>> very deep\n\n\
               ![a picture](does-not-exist.png) ![[gone.svg|900]]\n\n\
               | a | b |\n| --- | --- |\n| 1 |\n| 2 | 3 | 4 | 5 | 6 |\n\n# A title\n\n***\n___\n\n\
               ````\n\n- one\n  - > [!warning]-\n    > | a |\n    > | - |\n    > | 1 |\n\n\
               A price of 5 $ and of 7 $.\n\n![[note]]\n\n$$\na &= b\n"
                .into()
        },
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
    Mended {
        what: "the end of the drawing, as a formula with an open row had two heights in turn",
        seed: 5062,
        note: || include_str!("../../../notes/everyday/long.md").into(),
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
];

pub(super) fn check() {
    let mut again = Vec::new();
    for mended in MENDED {
        let run = Run {
            seed: mended.seed,
            note: (mended.note)(),
            steps: mended.steps.to_vec(),
            only_types: false,
            goes_past_known: false,
        };
        if let (Some(find), _) = play(&run, STUCK) {
            again.push(format!("{}: {find:#?}", mended.what));
        }
    }
    assert!(again.is_empty(), "{}", again.join("\n\n"));
}
