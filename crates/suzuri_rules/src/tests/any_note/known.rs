//! What the random runs have found and nobody has mended yet. Each entry is played on its own,
//! so that one that is gone is told and leaves the list; and a random run that finds it again
//! does not fail for it.

use std::time::Duration;

use super::{
    Find, Kind, Run, STUCK, Step, play,
    run::{GREW, READING},
};

struct Known {
    /// What a person at the keyboard would meet.
    name: &'static str,
    kind: Kind,
    /// In which order the tasks of the app run; it can matter.
    seed: u64,
    note: &'static str,
    steps: &'static [Step],
    /// Whether what a random run found is this one.
    is_it: fn(&Run, &Find) -> bool,
}

const KNOWN: &[Known] = &[
    Known {
        name: "a click on a callout with a table in a quote ends the app",
        kind: Kind::Crash,
        seed: 0,
        note: "# Callouts and quotes\n\n> A quote.\n> Its second line.\n\n> [!note] A callout\n\
               > With text and $a + b$.\n>\n> > A quote in the callout.\n> A quote that holds a \
               callout:\n>\n> > [!tip]+ Open\n> > | a | b |\n> > | --- | --- |\n> > | 1 | 2 |\n",
        steps: &[Step::Click(747, 478)],
        is_it: |run, find| {
            let is_mouse = matches!(
                run.steps.get(find.step),
                Some(Step::Click(..) | Step::WindowClick(..) | Step::Drag(..))
            );
            is_mouse && find.message.contains("while it is already being updated")
        },
    },
    Known {
        name: "turning reading on or off draws the page at one place and then at another",
        kind: Kind::Jump,
        seed: 65,
        note: "---\na: 1\na: 2\n---\na &= b \\\\\n&= c\n\\end{aligned}\n$$x$$ behind $y\nFoot[^1] and[^none].\n\n\
               [^1]: The foot with $x$.\n[[nowhere]] [[a|b]] [text]( ![[ ]] [[\n| --- | --- |\n| \\| | $$ |\n",
        steps: &[Step::Scroll(-11), Step::Reading],
        is_it: |run, find| {
            let turns = matches!(
                run.steps.get(find.step),
                Some(Step::Reading | Step::Leave | Step::Exam | Step::Stand)
            );
            turns && !find.message.contains(GREW)
        },
    },
    Known {
        name: "while reading a note of one line, a key draws it 32 pixels higher for one frame",
        kind: Kind::Jump,
        seed: 5001,
        note: "",
        steps: &[
            Step::Letter('='),
            Step::Line,
            Step::Letter('*'),
            Step::Exam,
            Step::Letter('j'),
        ],
        is_it: |_, find| find.message.contains(READING) && find.message.contains("of 0"),
    },
    Known {
        name: "while reading, a key that goes far moves the page and a frame later moves it again",
        kind: Kind::Jump,
        seed: 1143,
        note: "---\n![[tables#Tables]]\n\n---\n>   > [!note] in it\n",
        steps: &[
            Step::Drag(601, 330, 1, 35),
            Step::Letter('{'),
            Step::Leave,
            Step::Reading,
            Step::Key("end"),
        ],
        is_it: |_, find| find.message.contains(READING) && !find.message.contains(GREW),
    },
    Known {
        name: "boxes in one another take their height a frame late, and what is below them moves",
        kind: Kind::Jump,
        seed: 1078,
        note: "# Callouts and quotes\n\n> A quote.\n> Its second line.\n\n> [!note] A callout\n\
               > With text and $a + b$.\n>\n> > >   - an item below it\n> > > $$\n> > > E = m c^2\n\
               > > > $$\n",
        steps: &[
            Step::WindowClick(79, 370),
            Step::Letter('v'),
            Step::Key("ctrl-home"),
        ],
        is_it: |_, find| find.message.contains(GREW),
    },
    Known {
        name: "undo draws an embed or a diagram at one height and then at another",
        kind: Kind::Jump,
        seed: 1005,
        note: "\n```mermaid\nflowchart LR\n  Stress --> Strain\n```\n\n| Figure | What it shows |\n\
               An embed of another note:\n\n![[callouts]]\n",
        steps: &[Step::Outside(0, false), Step::Undo],
        is_it: |_, find| find.message.contains(GREW),
    },
    Known {
        name: "a drawing with a style rule that asks for more groups than there are is never drawn",
        kind: Kind::Hang,
        seed: 0,
        note: concat!(
            "<svg viewBox=\"0 0 9 9\"><style>",
            "g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g rect{fill:red}</style>",
            "<g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g>",
            "<g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><rect/></g></g></g></g></g></g>",
            "</g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g>",
            "</g></g></g></g></g></g></g></g></svg>\n",
        ),
        steps: &[],
        is_it: |run, _| run.note.contains("<style>g g g"),
    },
];

/// The name of the known fault that this find is.
pub(super) fn of(run: &Run, find: &Find) -> Option<&'static str> {
    KNOWN
        .iter()
        .find(|known| known.kind == find.kind && (known.is_it)(run, find))
        .map(|known| known.name)
}

pub(super) fn check() {
    let mut gone = Vec::new();
    for known in KNOWN {
        let run = Run {
            seed: known.seed,
            note: known.note.to_string(),
            steps: known.steps.to_vec(),
            only_types: false,
            goes_past_known: false,
        };
        // Nothing else here takes long, so what hangs is not waited for as long.
        let stuck = match known.kind {
            Kind::Hang => Duration::from_secs(10),
            _ => STUCK,
        };
        let (find, _) = play(&run, stuck);
        eprintln!("{}: {find:?}", known.name);
        if !find.is_some_and(|find| find.kind == known.kind && (known.is_it)(&run, &find)) {
            gone.push(known.name);
        }
    }
    assert!(gone.is_empty(), "gone, take it off the list: {gone:#?}");
}
