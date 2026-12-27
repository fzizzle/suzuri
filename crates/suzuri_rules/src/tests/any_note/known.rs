//! What the random runs have found and nobody has mended yet. Each entry is played on its own,
//! so that one that is gone is told and leaves the list; and a random run that finds it again
//! does not fail for it.

use std::time::Duration;

use super::{Find, Kind, Run, STUCK, Step, play};

struct Known {
    /// What a person at the keyboard would meet.
    name: &'static str,
    kind: Kind,
    note: &'static str,
    steps: &'static [Step],
    /// Whether what a random run found is this one.
    is_it: fn(&Run, &Find) -> bool,
}

const KNOWN: &[Known] = &[
    Known {
        name: "a click on a callout with a table in a quote ends the app",
        kind: Kind::Crash,
        note: "# Callouts and quotes\n\n> A quote.\n> Its second line.\n\n> [!note] A callout\n\
               > With text and $a + b$.\n>\n> > A quote in the callout.\n> A quote that holds a \
               callout:\n>\n> > [!tip]+ Open\n> > | a | b |\n> > | --- | --- |\n> > | 1 | 2 |\n",
        steps: &[Step::Click(747, 478)],
        is_it: |_, find| find.message.contains("while it is already being updated"),
    },
    Known {
        name: "a drawing with a style rule that asks for more groups than there are is never drawn",
        kind: Kind::Hang,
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
            seed: 0,
            note: known.note.to_string(),
            steps: known.steps.to_vec(),
            only_types: false,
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
