//! What the random runs have found and nobody has mended yet. Each entry is played on its own,
//! so that one that is gone is told and leaves the list; and a random run that finds it again
//! does not fail for it, for a move of the page only in a long run.
//!
//! An entry asks for all that its find shows: the piece in the note, the kind of step, and which
//! widgets changed their height or how the page moved. A find that shows anything else is new.

use std::time::Duration;

use super::{Find, Kind, Run, STUCK, Step, play};

struct Known {
    /// What a person at the keyboard would meet.
    name: &'static str,
    kind: Kind,
    /// In which order the tasks of the app run; it can matter.
    seed: u64,
    note: fn() -> String,
    steps: &'static [Step],
    /// Whether what a random run found is this one.
    is_it: fn(&Run, &Find) -> bool,
}

const KNOWN: &[Known] = &[
    Known {
        name: "a click beside a table or a drawing in a quote or callout ends the app",
        kind: Kind::Crash,
        seed: 0,
        note: || "Text.\n\n> | a | b |\n> | --- | --- |\n> | 1 | 2 |\n".into(),
        steps: &[Step::Click(747, 70)],
        is_it: |run, find| {
            is_mouse(step(run, find))
                && has_table_or_drawing_in_a_quote(&run.note)
                && find.message.contains("while it is already being updated")
        },
    },
    Known {
        name: "a click or drag beside a table in an embedded note ends the app",
        kind: Kind::Crash,
        seed: 0,
        note: || "![[tables#Tables]]\n".into(),
        steps: &[Step::Key("ctrl-end"), Step::Drag(122, 564, 661, 831)],
        is_it: |run, find| {
            is_mouse(step(run, find))
                && !has_table_or_drawing_in_a_quote(&run.note)
                && run.note.lines().any(|line| line.starts_with("![[tables"))
                && find.message.contains("while it is already being updated")
        },
    },
    Known {
        name: "a drawing with a style rule that asks for more groups than there are is never drawn",
        kind: Kind::Hang,
        seed: 0,
        note: || {
            concat!(
            "<svg viewBox=\"0 0 9 9\"><style>",
            "g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g g rect{fill:red}</style>",
            "<g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g>",
            "<g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><g><rect/></g></g></g></g></g></g>",
            "</g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g></g>",
            "</g></g></g></g></g></g></g></g></svg>\n",
        ).into()
        },
        steps: &[],
        is_it: |run, _| run.note.contains("<style>g g g"),
    },
];

fn step(run: &Run, find: &Find) -> Option<Step> {
    run.steps.get(find.step).copied()
}

fn is_mouse(step: Option<Step>) -> bool {
    matches!(
        step,
        Some(Step::Click(..) | Step::WindowClick(..) | Step::Drag(..))
    )
}

fn has_table_or_drawing_in_a_quote(note: &str) -> bool {
    note.lines().any(|line| {
        let line = line.trim_start_matches([' ', '-']);
        let text = line.trim_start_matches(['>', ' ']);
        line.starts_with('>') && (text.starts_with('|') || text.starts_with("!["))
    })
}

/// The entries that this find is. More than one would be a fault of the list.
pub(super) fn all_of(run: &Run, find: &Find) -> Vec<&'static str> {
    KNOWN
        .iter()
        .filter(|known| known.kind == find.kind && (known.is_it)(run, find))
        .map(|known| known.name)
        .collect()
}

/// The entry for which this find does not fail a run. No move of the page is let through at a
/// push, whose seeds meet none.
pub(super) fn excused(run: &Run, find: &Find) -> Option<&'static str> {
    if find.kind == Kind::Jump && !run.goes_past_known {
        return None;
    }
    all_of(run, find).first().copied()
}

pub(super) fn check() {
    let mut wrong = Vec::new();
    for known in KNOWN {
        let run = Run {
            seed: known.seed,
            note: (known.note)(),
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
        match find {
            None => wrong.push(format!(
                "{}: nothing is found, take it off the list",
                known.name
            )),
            Some(find) => {
                let held = all_of(&run, &find);
                if held != [known.name] {
                    wrong.push(format!(
                        "{}: what is found is held as {held:?}: {find:#?}",
                        known.name
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "no longer as known.rs says: {wrong:#?}");
}
