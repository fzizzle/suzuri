//! The page stays where I was. Whatever I do or another program does, the first frame shows the text
//! that I look at where the last frame shows it, and the page comes to rest. What is opened, typed in
//! and left again moves nothing around it, as long as the text has no more lines than before. The
//! page scrolls only for a cursor whose line is not whole in sight, and only as far as shows it.
//!
//! The rows are the everyday notes with what happens to a note, and each way in which the page once
//! moved (`page_stays/once.rs`). After each step a row prints what its frames took: see
//! `editor::page_counts`.

mod once;

use super::any_note::{Run, STUCK, Seen, Stays, Step, notes, play};

struct Row {
    what: String,
    /// In which order the tasks of the app run; it can matter.
    seed: u64,
    note: String,
    steps: Vec<(Step, Stays)>,
    parses_late: bool,
    /// Stands in the note at the end, so that a row that types nowhere is told.
    writes: &'static str,
}

/// A step of a row that still moves the page, and why. It has to move: a row that stays is told, so
/// that it leaves the list, and so is one that moves and is not named.
struct StillMoves {
    /// A name that begins with a colon is that of a row of each note.
    row: &'static str,
    steps: &'static [usize],
    #[allow(dead_code, reason = "for whoever reads the list")]
    why: &'static str,
}

const NEW_PICTURE: &str = "a picture nobody has seen has no height before it is read";
const LATE_BOX: &str = "P4: the height of a box is known only once its text is parsed";
const COVERED: &str = "P3: F7 closes what is open at the cursor, and the line of the cursor moves";
/// Behind what is left the cursor gets three lines of air to the edge of the window.
const AIR: &str = "P3: the page scrolls 69 pixels more than the 262 that show the line";

const STILL_MOVES: &[StillMoves] = &[
    StillMoves {
        row: ": a picture that arrives late",
        steps: &[0],
        why: NEW_PICTURE,
    },
    StillMoves {
        row: "properties.md: writing",
        steps: &[0],
        why: "P3: the page scrolls 84 pixels, and the line was in sight. P2: 46 of them are for \
              properties that are measured two rows too high",
    },
    StillMoves {
        row: "properties.md: a value",
        steps: &[4],
        why: "P3: the page scrolls 38 pixels, and the line was in sight",
    },
    StillMoves {
        row: "properties.md: a value given up",
        steps: &[4],
        why: "P3: the page scrolls 84 pixels, and the line was in sight. P2: 46 of them are for \
              properties that are measured two rows too high",
    },
    StillMoves {
        row: "tables.md: a cell",
        steps: &[4],
        why: AIR,
    },
    StillMoves {
        row: "tables.md: a cell given up",
        steps: &[4],
        why: AIR,
    },
    StillMoves {
        row: "long.md: writing",
        steps: &[2, 3],
        why: COVERED,
    },
    StillMoves {
        row: "properties.md: writing",
        steps: &[2, 3],
        why: COVERED,
    },
    StillMoves {
        row: "windows.md: writing",
        steps: &[2, 3],
        why: COVERED,
    },
    StillMoves {
        row: "pictures.md, further down: writing",
        steps: &[7],
        why: COVERED,
    },
    StillMoves {
        row: "pictures.md, further down: writing",
        steps: &[5],
        why: "meant: right under a table a letter gets a paragraph of its own, an empty line on \
              either side",
    },
    StillMoves {
        row: "long.md: a row of a formula",
        steps: &[4],
        why: "P3: the page scrolls 17.5 pixels, and the line was in sight",
    },
    StillMoves {
        row: "windows.md: a cell given up",
        steps: &[4],
        why: "P2: a table that is made anew is measured a row too high in its first frame, not known \
              why",
    },
    StillMoves {
        row: once::LATE_PARSE,
        steps: &[1],
        why: "the widgets of a text are made only once it is parsed",
    },
    StillMoves {
        row: "the parse of a callout on a busy computer",
        steps: &[0, 1],
        why: LATE_BOX,
    },
    StillMoves {
        row: "the parse of a quote on a busy computer",
        steps: &[0, 1],
        why: LATE_BOX,
    },
    StillMoves {
        row: "the parse of an embedded note on a busy computer",
        steps: &[0],
        why: LATE_BOX,
    },
    StillMoves {
        row: once::SEED_9017,
        steps: &[1],
        why: "P2: the table has another height in the narrower column",
    },
    StillMoves {
        row: once::SEED_9058,
        steps: &[2],
        why: "P2: a horizontal rule is 24 pixels high and then 1",
    },
    StillMoves {
        row: once::SEED_9072,
        steps: &[3],
        why: "P4: the size of a drawing is forgotten when the note is opened again",
    },
    StillMoves {
        row: once::SEED_9096,
        steps: &[0],
        why: "P4: the size of a drawing is not known before it is read",
    },
    StillMoves {
        row: "the scroll to what another program wrote, while the note is read",
        steps: &[2],
        why: "the property above it loses 44 pixels four frames later, while the line of Ctrl+P is \
              open, not known why",
    },
    StillMoves {
        row: "the scroll to what undo gave back",
        steps: &[1],
        why: "P3: the page has 23 pixels less at its foot by then, so `bring_into_sight` scrolls again",
    },
];

fn still_moves(row: &str, step: usize) -> bool {
    STILL_MOVES.iter().any(|known| {
        let is_row = match known.row.starts_with(": ") {
            true => row.ends_with(known.row),
            false => row == known.row,
        };
        is_row && known.steps.contains(&step)
    })
}

/// What is opened at a place, typed in and left again.
#[derive(Clone, Copy)]
struct Field {
    what: &'static str,
    place: &'static str,
    /// Stays where it is while letters come in.
    holder: &'static str,
    letters: &'static str,
    leave: &'static str,
}

const CELL: Field = Field {
    what: "a cell",
    place: "mdlp-cell-0-0",
    holder: "mdlp-cell-0-0",
    letters: "hey",
    leave: "enter",
};
const VALUE: Field = Field {
    what: "a value",
    place: "mdlp-property-field-0",
    holder: "mdlp-property-words-0",
    letters: "hey",
    leave: "enter",
};
const FORMULA: Field = Field {
    what: "a row of a formula",
    place: "mdlp-math",
    holder: "mdlp-math",
    letters: "xyz",
    leave: "escape",
};

fn field_row(name: &str, note: String, field: &Field) -> Row {
    let holder = field.holder;
    let is_formula = field.place == FORMULA.place;
    // The row of a formula that is open is another drawing than the formula.
    let (opened, left) = if is_formula {
        (Stays::LinesAbove, Stays::LinesAbove)
    } else {
        (Stays::LinesAnd(holder), Stays::LinesAndHeightOf(holder))
    };
    let mut steps = vec![(Step::Place(field.place), opened)];
    steps.extend(
        field
            .letters
            .chars()
            .map(|letter| (Step::Letter(letter), opened)),
    );
    steps.push((Step::Key(field.leave), left));
    Row {
        what: format!("{name}: {}", field.what),
        seed: 0,
        note,
        steps,
        parses_late: false,
        // What Escape leaves is as it was, but for a formula, which is written at once.
        writes: if field.leave == "escape" && !is_formula {
            ""
        } else {
            field.letters
        },
    }
}

/// What happens to every note, each in a window of its own. `before` brings the page to a place.
fn everyday_rows(name: &str, note: &str, before: &[Step]) -> Vec<Row> {
    let happens: [(&str, &[(Step, Stays)]); 3] = [
        (
            "writing",
            &[
                (Step::Letter('a'), Stays::Held),
                (Step::Undo, Stays::Held),
                (Step::Cover, Stays::Held),
                (Step::Cover, Stays::Held),
                (Step::Line, Stays::Glides),
                (Step::Key("escape"), Stays::LinesOfTheStepBefore),
            ],
        ),
        (
            "reading",
            &[
                (Step::Reading, Stays::Nothing),
                (Step::Line, Stays::Glides),
                (Step::Key("escape"), Stays::LinesOfTheStepBefore),
                (Step::Reading, Stays::Nothing),
            ],
        ),
        (
            "others",
            &[
                (Step::Outside(6, false), Stays::Held),
                (Step::Outside(0, false), Stays::Held),
                (Step::Narrower, Stays::Nothing),
                (Step::Column(0), Stays::Nothing),
                (Step::Column(1), Stays::Nothing),
            ],
        ),
    ];
    let rows = happens.iter().map(|(what, steps)| {
        let before = before.iter().map(|step| (*step, Stays::Nothing));
        Row {
            what: format!("{name}: {what}"),
            seed: 0,
            note: note.into(),
            steps: before.chain(steps.iter().copied()).collect(),
            parses_late: false,
            writes: "",
        }
    });
    rows.collect()
}

/// Returns what the row says that is not as it should be.
fn check(row: &Row) -> Vec<String> {
    let run = Run {
        seed: row.seed,
        note: row.note.clone(),
        steps: row.steps.iter().map(|(step, _)| *step).collect(),
        watched: Some(row.steps.iter().map(|(_, stays)| *stays).collect()),
        parses_late: row.parses_late,
        ..Run::default()
    };
    let played = play(&run, STUCK);
    let mut wrong = Vec::new();
    if let Some(find) = &played.find {
        wrong.push(format!("{}: {find:#?}", row.what));
    }
    for (index, seen) in played.seen.iter().enumerate() {
        let step = run.steps[index];
        say_counts(row, index, step, seen);
        if seen.layouts_at_rest != 1 {
            let count = seen.layouts_at_rest;
            wrong.push(format!(
                "{}, step {index}: {count} layouts at rest",
                row.what
            ));
        }
        let is_known = still_moves(&row.what, index);
        if is_known && seen.moved.is_empty() {
            wrong.push(format!("{}, step {index}: it stays now", row.what));
        } else if !is_known && !seen.moved.is_empty() {
            let moved = seen.moved.join("\n  ");
            wrong.push(format!("{}, step {index}, {step:?}:\n  {moved}", row.what));
        }
    }
    if played.find.is_none() && !played.text.contains(row.writes) {
        wrong.push(format!("{}: {:?} is not in the note", row.what, row.writes));
    }
    wrong
}

/// A line for each step, to be read by a person or a script.
fn say_counts(row: &Row, index: usize, step: Step, seen: &Seen) {
    let counts = seen.counts;
    eprintln!(
        "counts ~ {} ~ {index} ~ {step:?} ~ frames {} ~ layouts {} ~ most {} ~ new heights {} ~ \
         changed widgets {} ~ late moves {} ~ asked {} ~ at rest {} ~ first {:?} ~ still {:?} ~ awaited {:?}",
        row.what,
        counts.frames,
        counts.layouts,
        counts.most_layouts_in_a_frame,
        seen.new_heights,
        seen.changed_widgets,
        counts.late_moves,
        seen.asked_frames,
        seen.layouts_at_rest,
        seen.first_frame,
        seen.at_rest,
        seen.awaited.join(", "),
    );
    for moved in &seen.moved {
        eprintln!("moves ~ {} ~ {index} ~ {step:?} ~ {moved}", row.what);
    }
}

fn check_all(rows: Vec<Row>) {
    assert!(!rows.is_empty());
    let wrong = rows.iter().flat_map(check).collect::<Vec<_>>();
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// One test for each note, so that they run side by side and each stays short.
mod the_page_stays_where_i_was {
    use super::*;

    fn text_of(name: &str) -> &'static str {
        let mut notes = notes::EVERYDAY.iter();
        notes.find(|(file, _)| *file == name).expect("a note").1
    }

    /// The cursor leaves the first row on the screen, or the next letter scrolls the page, as it
    /// does in any text of Zed.
    const FURTHER_DOWN: &[Step] = &[
        Step::Key("pagedown"),
        Step::Key("down"),
        Step::Key("down"),
        Step::Key("down"),
        Step::Key("down"),
    ];

    /// At the top of the note, and further down.
    macro_rules! everyday {
        ($($name:ident, $further_down:ident: $file:literal),*) => {
            $(#[test]
            fn $name() {
                check_all(everyday_rows($file, text_of($file), &[]));
            }

            #[test]
            fn $further_down() {
                let name = concat!($file, ", further down");
                check_all(everyday_rows(name, text_of($file), FURTHER_DOWN));
            })*
        };
    }

    everyday! {
        callouts, callouts_further_down: "callouts.md",
        empty, empty_further_down: "empty.md",
        long, long_further_down: "long.md",
        one_line, one_line_further_down: "one-line.md",
        pictures, pictures_further_down: "pictures.md",
        properties, properties_further_down: "properties.md",
        tables, tables_further_down: "tables.md",
        windows, windows_further_down: "windows.md"
    }

    fn check_fields(fields: &[(&str, Field)]) {
        let rows = fields
            .iter()
            .map(|(file, field)| field_row(file, text_of(file).into(), field));
        check_all(rows.collect());
    }

    #[test]
    fn a_field_of_the_long_note() {
        check_fields(&[("long.md", VALUE), ("long.md", FORMULA)]);
    }

    #[test]
    fn a_field_of_another_note() {
        check_fields(&[
            ("properties.md", VALUE),
            ("tables.md", CELL),
            ("windows.md", CELL),
            ("windows.md", VALUE),
            ("windows.md", FORMULA),
        ]);
    }

    #[test]
    fn a_field_that_is_given_up() {
        let value = Field {
            what: "a value given up",
            leave: "escape",
            ..VALUE
        };
        let cell = Field {
            what: "a cell given up",
            leave: "escape",
            ..CELL
        };
        check_fields(&[
            ("tables.md", cell),
            ("windows.md", cell),
            ("properties.md", value),
            ("windows.md", value),
        ]);
    }

    #[test]
    fn a_picture_that_arrives_late() {
        let rows = notes::EVERYDAY.iter().map(|(name, note)| Row {
            what: format!("{name}: a picture that arrives late"),
            seed: 0,
            note: note.to_string(),
            steps: vec![(Step::Paste("![](new.png)\n\nunder it"), Stays::Nothing)],
            parses_late: false,
            writes: "under it",
        });
        check_all(rows.collect());
    }

    /// Alone between two lines, with a word that makes its column wider, and left with Enter.
    #[test]
    fn a_field_between_two_lines() {
        let word = |field| Field {
            letters: "helloworld",
            leave: "enter",
            ..field
        };
        let centred = Field {
            what: "a centred cell",
            place: "mdlp-cell-0-1",
            ..CELL
        };
        let rows = [
            (
                "Above.\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\nBelow.\n",
                CELL,
            ),
            (
                "Above.\n\n| a | b |\n| :---: | :---: |\n| 1 | 2 |\n\nBelow.\n",
                centred,
            ),
            ("---\ntitle: abc\nauthor: z\n---\n\nBelow.\n", VALUE),
        ];
        let rows = rows.map(|(note, field)| field_row("two lines", note.into(), &word(field)));
        check_all(rows.into());
    }

    #[test]
    fn where_it_once_moved() {
        let mut rows = once::rows(once::SHORT);
        rows.push(once::undone_after_another_program());
        check_all(rows);
    }

    #[test]
    fn where_it_once_moved_in_a_note_with_tables() {
        check_all(once::rows(once::WITH_TABLES));
    }

    #[test]
    fn where_it_once_moved_with_a_line_over_it() {
        check_all(once::rows(once::UNDER_THE_LINE));
    }

    #[test]
    fn where_it_once_moved_by_what_is_drawn_late() {
        check_all(once::rows(once::DRAWN_LATE));
    }

    #[test]
    fn where_it_once_moved_after_much_else() {
        check_all(once::rows(once::AFTER_MUCH_ELSE));
    }

    #[test]
    fn where_a_random_run_moved_it() {
        check_all(once::rows(once::FOUND));
    }

    #[test]
    fn where_it_once_moved_in_a_random_run() {
        check_all(vec![once::in_a_random_run()]);
    }

    #[test]
    fn what_comes_late() {
        let mut rows = once::rows(once::LATE);
        rows.extend(once::rows_parsed_late());
        check_all(rows);
    }
}

/// How long a frame of the long note takes, while a letter is typed and at rest. It is only asked for
/// with `PAGE_TIMES`, on a computer that does nothing else.
#[test]
fn what_a_frame_takes() {
    if std::env::var_os("PAGE_TIMES").is_none() {
        return;
    }
    const LETTERS: usize = 60;
    let run = Run {
        note: notes::EVERYDAY[2].1.into(),
        steps: vec![Step::Letter('a'); LETTERS],
        watched: Some(vec![Stays::Nothing; LETTERS]),
        ..Run::default()
    };
    let played = play(&run, STUCK);
    assert!(played.find.is_none(), "{:?}", played.find);
    let middle = |of: fn(&Seen) -> std::time::Duration| {
        let mut times = played.seen.iter().map(of).collect::<Vec<_>>();
        times.sort();
        let at = |part: usize| times[times.len() * part / 10];
        (at(1), at(5), at(9))
    };
    eprintln!(
        "page times ~ typing ~ {:?}",
        middle(|seen| seen.first_frame)
    );
    eprintln!("page times ~ at rest ~ {:?}", middle(|seen| seen.at_rest));
}
