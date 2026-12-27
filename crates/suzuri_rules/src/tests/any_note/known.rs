//! What the random runs have found and nobody has mended yet. Each entry is played on its own,
//! so that one that is gone is told and leaves the list; and a random run that finds it again
//! does not fail for it, for a move of the page only in a long run.
//!
//! An entry asks for all that its find shows: the piece in the note, the kind of step, and which
//! widgets changed their height or how the page moved. A find that shows anything else is new.

use std::time::Duration;

use super::{Find, Kind, Moved, Run, STUCK, Step, play};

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
            let is_mouse = matches!(
                step(run, find),
                Some(Step::Click(..) | Step::WindowClick(..) | Step::Drag(..))
            );
            is_mouse
                && has_table_or_drawing_in_a_quote(&run.note)
                && find.message.contains("while it is already being updated")
        },
    },
    Known {
        name: "turning reading on or off draws the page at one place and then at another",
        kind: Kind::Jump,
        seed: 65,
        note: || {
            "---\na: 1\na: 2\n---\na &= b \\\\\n&= c\n\\end{aligned}\n$$x$$ behind $y\nFoot[^1] and[^none].\n\n\
               [^1]: The foot with $x$.\n[[nowhere]] [[a|b]] [text]( ![[ ]] [[\n| --- | --- |\n| \\| | $$ |\n".into()
        },
        steps: &[Step::Scroll(-11), Step::Reading],
        is_it: |run, find| {
            let turns = matches!(
                step(run, find),
                Some(Step::Reading | Step::Leave | Step::Exam | Step::Stand)
            );
            turns
                && moved(find).is_some_and(|moved| {
                    moved.turned_reading && moved.last_row > 0 && only_scrolled(moved)
                })
        },
    },
    Known {
        name: "while reading a note of one line, a key draws it 32 pixels higher for one frame",
        kind: Kind::Jump,
        seed: 5001,
        note: || "".into(),
        steps: &[
            Step::Letter('='),
            Step::Line,
            Step::Letter('*'),
            Step::Exam,
            Step::Letter('j'),
        ],
        is_it: |_, find| {
            moved(find).is_some_and(|moved| !moved.turned_reading && jumps_in_an_empty_note(moved))
        },
    },
    Known {
        name: "turning reading on draws a note of one line 32 pixels higher for one frame",
        kind: Kind::Jump,
        seed: 1,
        note: || "".into(),
        steps: &[Step::Letter('u'), Step::Line, Step::Reading],
        is_it: |_, find| {
            moved(find).is_some_and(|moved| moved.turned_reading && jumps_in_an_empty_note(moved))
        },
    },
    Known {
        name: "while reading, a key that goes far moves the page and a frame later moves it again",
        kind: Kind::Jump,
        seed: 1143,
        note: || "---\n![[tables#Tables]]\n\n---\n>   > [!note] in it\n".into(),
        steps: &[
            Step::Drag(601, 330, 1, 35),
            Step::Letter('{'),
            Step::Leave,
            Step::Reading,
            Step::Key("end"),
        ],
        is_it: |run, find| {
            const GOES_FAR: &[&str] = &[
                "home",
                "end",
                "pageup",
                "pagedown",
                "ctrl-home",
                "ctrl-end",
                "ctrl-f",
            ];
            let goes_far =
                matches!(step(run, find), Some(Step::Key(key)) if GOES_FAR.contains(&key));
            goes_far
                && moved(find).is_some_and(|moved| {
                    moved.is_reading
                        && !moved.turned_reading
                        && moved.last_row > 0
                        && only_scrolled(moved)
                })
        },
    },
    Known {
        name: "boxes in one another take their height a frame late, and what is below them moves",
        kind: Kind::Jump,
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
        is_it: |_, find| moved(find).is_some_and(|moved| every_widget(moved, is_box_in_a_box)),
    },
    Known {
        name: "undo draws an embed or a diagram at one height and then at another",
        kind: Kind::Jump,
        seed: 1005,
        note: || {
            "\n```mermaid\nflowchart LR\n  Stress --> Strain\n```\n\n| Figure | What it shows |\n\
               An embed of another note:\n\n![[callouts]]\n"
                .into()
        },
        steps: &[Step::Outside(0, false), Step::Undo],
        is_it: |run, find| {
            step(run, find) == Some(Step::Undo)
                && moved(find).is_some_and(|moved| every_widget(moved, is_embed_or_diagram))
        },
    },
    Known {
        name: "after another program wrote into a long note, undo takes three frames to scroll there",
        kind: Kind::Jump,
        seed: 296,
        note: || "a long line with $x$ and more, ".repeat(200) + "\n![](gone.png)\n",
        steps: &[Step::Outside(0, false), Step::Undo],
        is_it: |run, find| {
            step(run, find) == Some(Step::Undo)
                && run.note.lines().any(|line| line.len() > 2000)
                && moved(find).is_some_and(|moved| {
                    // The picture at the end takes its height on the way.
                    !moved.is_reading
                        && !moved.turned_reading
                        && moved.scrolled
                        && moved.widgets.iter().all(|lines| lines.starts_with("!["))
                })
        },
    },
    Known {
        name: "leaving reading, a table takes its height a frame late and the page moves with it",
        kind: Kind::Jump,
        seed: 202,
        note: || {
            "# Pictures and drawings\nA picture:\n\n![A rod](rod.png)\n\nThe same, narrower:\n\n\
                 ![[rod.png|120]]\n\nA drawing:\n\n![[force.svg]]\n\nA diagram:\n\n```mermaid\n\
                 flowchart LR\n  Stress --> Strain\n```\n\nA picture in a table and one in a callout:\n\n\
                 | Figure | What it shows |\n| --- | --- |\n"
            .into()
        },
        steps: &[
            Step::Cover,
            Step::Cover,
            Step::Click(693, 973),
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
        is_it: |run, find| {
            matches!(step(run, find), Some(Step::Reading | Step::Leave))
                && moved(find).is_some_and(|moved| {
                    moved.turned_reading && every_widget(moved, |lines| lines.starts_with('|'))
                })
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

fn moved(find: &Find) -> Option<&Moved> {
    find.moved.as_ref()
}

/// The page was at another place of the note and nothing on it changed.
fn only_scrolled(moved: &Moved) -> bool {
    moved.widgets.is_empty() && moved.kept_rows && moved.scrolled
}

/// While reading, a note with one row is 32 pixels away for one frame, and back again.
fn jumps_in_an_empty_note(moved: &Moved) -> bool {
    moved.is_reading
        && moved.widgets.is_empty()
        && moved.last_row == 0
        && moved
            .down
            .is_some_and(|down| (down.abs() - 32.).abs() < 0.5)
}

/// Widgets changed their height, and each of them is of this sort.
fn every_widget(moved: &Moved, is_of_the_sort: fn(&str) -> bool) -> bool {
    !moved.widgets.is_empty() && moved.widgets.iter().all(|lines| is_of_the_sort(lines))
}

/// A callout or quote that holds another callout or quote.
fn is_box_in_a_box(lines: &str) -> bool {
    lines.starts_with('>')
        && lines.lines().any(|line| {
            let text = line.trim_start_matches(['>', ' ']);
            line[..line.len() - text.len()].matches('>').count() >= 2
        })
}

fn is_embed_or_diagram(lines: &str) -> bool {
    lines.starts_with("![[") || lines.starts_with("```mermaid")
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
