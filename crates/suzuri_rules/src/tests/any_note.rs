//! Any note, any key. Random steps on the everyday notes and on notes put together from awkward
//! pieces. After each step the app must be alive, draw the page where it drew it a frame before,
//! have written what the page says, and put a letter typed in plain text where the cursor is.
//!
//! `ANY_NOTE_RUNS` is the number of runs and `ANY_NOTE_SEED` the first seed; each night has others.
//! With `ANY_NOTE_RUNS` a run goes on past a move of the page if `known.rs` holds it. It holds none
//! now, and at a push any move fails.
//! A run is told by its seed alone: the seed chooses the note and the steps. A run that finds
//! something is shortened to the fewest steps and lines that still show it, ready for `known.rs`;
//! `ANY_NOTE_SHORTEN` is the number of seconds that may take, and 0 leaves it.
//! The rows of `page_stays.rs` are played here too, and asked more.

mod known;
pub(super) mod notes;
mod run;

use std::{
    collections::BTreeMap,
    sync::mpsc,
    time::{Duration, Instant},
};

use editor::page_counts::PageCounts;
use rand::{Rng as _, SeedableRng as _, rngs::StdRng, seq::SliceRandom as _};

use super::every_key::{KEYS, LINE_KEYS};

const STEPS: usize = 40;
/// A step that takes longer than this is a hang.
pub(super) const STUCK: Duration = Duration::from_secs(45);
/// What shortening one find may take, in seconds.
const SHORTENING: u64 = 150;

/// What a person or another program does. Places are in thousandths, so that a step means the same
/// on every note.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Key(&'static str),
    Letter(char),
    /// In the text.
    Click(u16, u16),
    /// Anywhere in the window.
    WindowClick(u16, u16),
    Drag(u16, u16, u16, u16),
    /// In lines.
    Scroll(i8),
    Save,
    /// Closes the note and opens it again; `true` right after a letter.
    Reopen(bool),
    /// Another program writes the note, in one of a few ways; `true` right after a letter.
    Outside(u8, bool),
    /// Opens a second column, goes to the other one, or closes it.
    Column(u8),
    Undo,
    Cover,
    Reading,
    Exam,
    Stand,
    Line,
    /// Escape a few times, and out of reading.
    Leave,
    /// Clicks what is drawn under this name, at its left. This one and those below are only for
    /// the table of `page_stays.rs`; no random run takes them.
    Place(&'static str),
    /// The window becomes narrower.
    Narrower,
    Paste(&'static str),
}

impl Step {
    fn name(&self) -> &'static str {
        match self {
            Step::Key(_) => "key",
            Step::Letter(_) => "letter",
            Step::Click(..) => "click",
            Step::WindowClick(..) => "window click",
            Step::Drag(..) => "drag",
            Step::Scroll(_) => "scroll",
            Step::Save => "save",
            Step::Reopen(_) => "close and open",
            Step::Outside(..) => "outside",
            Step::Column(_) => "column",
            Step::Undo => "undo",
            Step::Cover => "cover",
            Step::Reading => "reading",
            Step::Exam => "exam",
            Step::Stand => "stand",
            Step::Line => "line",
            Step::Leave => "leave",
            Step::Place(_) => "place",
            Step::Narrower => "narrower",
            Step::Paste(_) => "paste",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Crash,
    Hang,
    /// A frame took longer than two seconds.
    Slow,
    /// Two frames with nothing between them show the page at two places.
    Jump,
    /// The page and the file differ, and nothing asks about it.
    NotInFile,
    /// A letter typed in plain text did not come to stand at the cursor, once and alone.
    Letter,
    /// Undo, to the beginning, does not give the note back.
    Undo,
}

#[derive(Clone, Debug)]
pub(super) struct Find {
    pub kind: Kind,
    /// Of the steps; their number for what is asked after the last one.
    pub step: usize,
    pub message: String,
    pub moved: Option<Moved>,
}

/// What a move of the page shows, so that `known.rs` can tell one move from another.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Moved {
    pub is_reading: bool,
    /// The step turned reading on or off.
    pub turned_reading: bool,
    /// The lines of each widget that did not keep its height from one frame to the next.
    pub widgets: Vec<String>,
    /// The last row of all that there is to draw, in the second frame.
    pub last_row: u32,
    /// As many rows in the second frame as in the first.
    pub kept_rows: bool,
    /// The page was at another place of the note.
    pub scrolled: bool,
    /// How far down the first row went that is in both frames and not at the same place, in pixels.
    pub down: Option<f32>,
}

/// How often each step was taken and each thing asked, so that none is silently never done.
pub(super) type Tally = BTreeMap<&'static str, usize>;

#[derive(Clone, Default)]
pub(super) struct Run {
    pub seed: u64,
    pub note: String,
    pub steps: Vec<Step>,
    /// It only types and moves, so undo must give the note back at the end.
    pub only_types: bool,
    /// A move of the page that is known does not end the run. Only so in a long run: the seeds of a
    /// push meet none, so that a push sees any move at all.
    pub goes_past_known: bool,
    /// For a row of `page_stays.rs`: what each step leaves where it was. Such a run is watched more
    /// closely and goes on past any move.
    pub watched: Option<Vec<Stays>>,
    /// The note and what is in a box are parsed only after the frame that follows a change, as on a
    /// busy computer.
    pub parses_late: bool,
}

/// What stands where it stood before the step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stays {
    /// The page is another one now, so only its own frames are compared.
    Nothing,
    /// Undo removed a paragraph added at the end. A notice can cover the last line.
    LastLine,
    /// The page goes somewhere for all to see, as it does for the line of Ctrl+P. It has to come to
    /// rest, and the step after it says where.
    Glides,
    /// The line that is written, or else the first one on the screen.
    Held,
    /// Each line that was on the screen before the step before this one.
    LinesOfTheStepBefore,
    /// Each line above the one that is written, which itself takes another form.
    LinesAbove,
    /// Each line, and what is drawn under this name.
    LinesAnd(&'static str),
    /// The same, but it may go sideways, as a table that is left does.
    LinesAndHeightOf(&'static str),
}

/// What one step of a watched run showed.
#[derive(Clone, Debug, Default)]
pub(super) struct Seen {
    /// In words. Empty for a page that stayed.
    pub moved: Vec<String>,
    /// Of the note's editor.
    pub counts: PageCounts,
    /// Of the widgets in the note and in all the boxes in it.
    pub new_heights: usize,
    /// Widgets that were not as high in the first frame after an input as in the last, in pixels.
    /// Most of them round to as many rows as before.
    pub changed_widgets: usize,
    /// What the first frame after an input still waited for.
    pub awaited: Vec<&'static str>,
    /// How many frames were asked for after the first one, until none was.
    pub asked_frames: usize,
    /// For one more frame, with nothing left to do.
    pub layouts_at_rest: usize,
    /// How long it took to draw the first frame and that last one.
    pub first_frame: Duration,
    pub at_rest: Duration,
}

#[derive(Default)]
pub(super) struct Played {
    pub find: Option<Find>,
    pub tally: Tally,
    /// Of a watched run, for each step that was taken.
    pub seen: Vec<Seen>,
    /// The note at the end.
    pub text: String,
}

enum Said {
    Step(usize),
    Done(Played),
}

/// On a thread of its own, so that a crash ends only this run and a hang can be told.
pub(super) fn play(run: &Run, stuck: Duration) -> Played {
    let found = |find| Played {
        find: Some(find),
        ..Played::default()
    };
    let (said, heard) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name(format!("seed-{}", run.seed))
        .stack_size(16 * 1024 * 1024)
        .spawn({
            let run = run.clone();
            move || run::play(&run, said)
        })
        .expect("a thread");
    let mut at = 0;
    loop {
        match heard.recv_timeout(stuck) {
            Ok(Said::Step(step)) => at = step,
            Ok(Said::Done(mut played)) => {
                // The window is taken down after this. A crash there is one too.
                let ended = thread.join();
                played.find = played
                    .find
                    .or_else(|| ended.err().map(|why| crash(at, why)));
                return played;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let why = thread
                    .join()
                    .err()
                    .map(|why| crash(at, why))
                    .expect("a run that ends says so");
                return found(why);
            }
            // The thread cannot be stopped. It goes when the test does.
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let message = format!("no end of step {at} within {stuck:?}");
                let find = Find {
                    kind: Kind::Hang,
                    step: at,
                    message,
                    moved: None,
                };
                return found(find);
            }
        }
    }
}

fn crash(step: usize, why: Box<dyn std::any::Any + Send>) -> Find {
    let message = why
        .downcast_ref::<&str>()
        .map(|message| message.to_string())
        .or_else(|| why.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without words".into());
    Find {
        kind: Kind::Crash,
        step,
        message,
        moved: None,
    }
}

/// What the run of this seed is.
pub(super) fn run_of(seed: u64) -> Run {
    let rng = &mut StdRng::seed_from_u64(seed);
    let note = notes::of(seed, rng);
    let only_types = seed % 5 == 4;
    let steps = if only_types {
        typing_steps(rng)
    } else {
        any_steps(rng)
    };
    Run {
        seed,
        note,
        steps,
        only_types,
        goes_past_known: number("ANY_NOTE_RUNS").is_some(),
        ..Run::default()
    }
}

fn letter(rng: &mut StdRng) -> char {
    const SIGNS: &[char] = &[
        ' ', '$', '|', '`', '*', '[', ']', '(', '#', '>', '-', '\\', '{', '}', ':', '=',
    ];
    if rng.random_bool(0.25) {
        SIGNS[rng.random_range(0..SIGNS.len())]
    } else {
        rng.random_range('a'..='z')
    }
}

fn key(rng: &mut StdRng) -> Step {
    let count = KEYS.len() + LINE_KEYS.len();
    let index = rng.random_range(0..count);
    Step::Key(KEYS.iter().chain(LINE_KEYS).nth(index).expect("a key"))
}

fn place(rng: &mut StdRng) -> (u16, u16) {
    (rng.random_range(0..1000), rng.random_range(0..1000))
}

fn click(rng: &mut StdRng) -> Step {
    let (x, y) = place(rng);
    Step::Click(x, y)
}

/// How often each kind of step is taken among the others, and how one is made. A new kind has its
/// line here, its name in `Step::name` and what it does in `World::act`. It changes the steps of
/// every seed, so the seeds of a push have to be tried again.
const KINDS_OF_STEPS: [(u32, fn(&mut StdRng) -> Step); 17] = [
    (30, |rng| Step::Letter(letter(rng))),
    (28, key),
    (14, click),
    (2, |rng| {
        let (x, y) = place(rng);
        Step::WindowClick(x, y)
    }),
    (3, |rng| {
        let (x, y) = place(rng);
        let (other_x, other_y) = place(rng);
        Step::Drag(x, y, other_x, other_y)
    }),
    (5, |rng| Step::Scroll(rng.random_range(-12..=12))),
    (2, |_| Step::Save),
    (1, |rng| Step::Reopen(rng.random_bool(0.5))),
    (2, |rng| {
        Step::Outside(rng.random_range(0..6), rng.random_bool(0.5))
    }),
    (2, |rng| Step::Column(rng.random_range(0..2))),
    (4, |_| Step::Undo),
    (1, |_| Step::Cover),
    (1, |_| Step::Reading),
    (0, |_| Step::Exam),
    (0, |_| Step::Stand),
    (1, |_| Step::Line),
    (4, |_| Step::Leave),
];

/// Every kind of step at least once, so that none is left out of any run.
fn any_steps(rng: &mut StdRng) -> Vec<Step> {
    let mut steps = KINDS_OF_STEPS
        .iter()
        .map(|(_, make)| make(rng))
        .collect::<Vec<_>>();
    // A mode swallows most keys, so there are ways out.
    steps.extend([Step::Leave; 3]);
    let all = KINDS_OF_STEPS.iter().map(|(weight, _)| weight).sum::<u32>();
    while steps.len() < STEPS {
        let mut left = rng.random_range(0..all);
        let (_, make) = KINDS_OF_STEPS
            .iter()
            .find(|(weight, _)| {
                let is_it = left < *weight;
                left = left.saturating_sub(*weight);
                is_it
            })
            .expect("a kind");
        steps.push(make(rng));
    }
    steps.shuffle(rng);
    steps
}

/// Letters, the keys that move and take away, and scrolling: all in one view. A click would open a
/// cell or a property, which has an undo of its own.
fn typing_steps(rng: &mut StdRng) -> Vec<Step> {
    const MOVES: &[&str] = &[
        "left",
        "right",
        "up",
        "down",
        "home",
        "end",
        "pageup",
        "pagedown",
        "ctrl-home",
        "ctrl-end",
        "backspace",
        "delete",
        "enter",
    ];
    (0..STEPS)
        .map(|_| match rng.random_range(0..100) {
            0..50 => Step::Letter(if rng.random_bool(0.15) {
                ' '
            } else {
                rng.random_range('a'..='z')
            }),
            50..92 => Step::Key(MOVES[rng.random_range(0..MOVES.len())]),
            _ => Step::Scroll(rng.random_range(-12..=12)),
        })
        .collect()
}

/// The same find, however far the text of its message has changed with the note.
fn is_same(find: &Find, other: &Find) -> bool {
    let start = |find: &Find| find.message.chars().take(40).collect::<String>();
    // Shortening one move of the page must not end at another.
    let sort = |find: &Find| {
        find.moved.as_ref().map(|moved| {
            let has_widgets = !moved.widgets.is_empty();
            (
                moved.is_reading,
                moved.turned_reading,
                has_widgets,
                moved.kept_rows,
            )
        })
    };
    find.kind == other.kind
        && sort(find) == sort(other)
        && (find.kind != Kind::Crash || start(find) == start(other))
}

/// Takes away ever smaller pieces for as long as the same is still found.
fn shortest<T: Clone>(
    mut whole: Vec<T>,
    until: Instant,
    mut shows: impl FnMut(&[T]) -> bool,
) -> Vec<T> {
    let mut size = (whole.len() / 2).max(1);
    loop {
        let mut start = 0;
        while start < whole.len() && Instant::now() < until {
            let end = (start + size).min(whole.len());
            let mut without = whole[..start].to_vec();
            without.extend_from_slice(&whole[end..]);
            if shows(&without) {
                whole = without;
            } else {
                start = end;
            }
        }
        if size == 1 || Instant::now() >= until {
            return whole;
        }
        size /= 2;
    }
}

fn shorten(run: &Run, find: &Find) -> Run {
    let time = number("ANY_NOTE_SHORTEN").unwrap_or(SHORTENING);
    if time == 0 {
        return run.clone();
    }
    let until = Instant::now() + Duration::from_secs(time);
    // A hang is waited for each time, so less long than the first time.
    let stuck = Duration::from_secs(if find.kind == Kind::Hang { 15 } else { 45 });
    let still = |run: &Run| {
        play(run, stuck)
            .find
            .is_some_and(|other| is_same(find, &other))
    };
    let mut run = run.clone();
    let at_the_end = find.step >= run.steps.len();
    if !at_the_end {
        run.steps.truncate(find.step + 1);
    }
    let steps = |run: &Run| {
        shortest(run.steps.clone(), until, |steps| {
            still(&Run {
                steps: steps.to_vec(),
                ..run.clone()
            })
        })
    };
    run.steps = steps(&run);
    let lines = run.note.split_inclusive('\n').collect::<Vec<_>>();
    let note = shortest(lines, until, |lines| {
        still(&Run {
            note: lines.concat(),
            ..run.clone()
        })
    })
    .concat();
    run.note = note;
    run.steps = steps(&run);
    run
}

fn number(name: &str) -> Option<u64> {
    let value = std::env::var(name).ok()?;
    Some(value.parse().unwrap_or_else(|_| panic!("{name}={value}")))
}

/// The runs of one note: the seeds that choose it, among those of this time.
fn check(kind: u64) {
    let first = number("ANY_NOTE_SEED").unwrap_or(0);
    let runs = number("ANY_NOTE_RUNS").unwrap_or(notes::KINDS);
    check_seeds((first..first + runs).filter(|seed| seed % notes::KINDS == kind));
}

fn check_seeds(seeds: impl Iterator<Item = u64>) {
    let mut unknown = Vec::new();
    // Each sort of find is shortened once; a later one of the same sort is only named.
    let mut shortened: Vec<Find> = Vec::new();
    let mut tally = Tally::new();
    for seed in seeds {
        let run = run_of(seed);
        // Shown when the test fails, and to whoever wants to read what was made.
        let beginning = run.note.chars().take(1500).collect::<String>();
        eprintln!("seed {seed} note: {beginning:?}");
        let started = Instant::now();
        let Played {
            find, tally: done, ..
        } = play(&run, STUCK);
        for (name, count) in done {
            *tally.entry(name).or_default() += count;
        }
        eprintln!("seed {seed}: {:?} in {:?}", find, started.elapsed());
        let Some(find) = find else {
            continue;
        };
        if let Some(known) = known::excused(&run, &find) {
            eprintln!("seed {seed}: known, {known}");
            continue;
        }
        let is_hang = find.kind == Kind::Hang;
        eprintln!("seed {seed}: new, {find:#?}");
        for name in known::all_of(&run, &find) {
            eprintln!("seed {seed}: held for a long run as: {name}");
        }
        if shortened.iter().any(|earlier| is_same(earlier, &find)) {
            unknown.push(format!("seed {seed}: {:?}, {}", find.kind, find.message));
            continue;
        }
        shortened.push(find.clone());
        let short = shorten(&run, &find);
        unknown.push(format!(
            "seed {seed}: {:?}, {}\n  note: {:?}\n  steps: {:?}\n  only types: {}",
            find.kind, find.message, short.note, short.steps, short.only_types
        ));
        // A thread that hangs stays behind and takes a core with it.
        if is_hang {
            break;
        }
    }
    eprintln!("{tally:?}");
    assert!(unknown.is_empty(), "{}", unknown.join("\n\n"));
}

/// One test for each note, so that they run side by side and each stays short.
mod any_note_and_any_key {
    macro_rules! notes {
        ($($name:ident: $kind:literal),*) => {
            $(#[test]
            fn $name() {
                super::check($kind);
            })*
        };
    }

    notes! {
        callouts: 0, empty: 1, long: 2, one_line: 3, pictures: 4, properties: 5, tables: 6,
        windows: 7, made_1: 8, made_2: 9, made_3: 10
    }

    /// The first note that is made with a table row of too many bars, which no push seed above
    /// has. A test of its own, as it takes long; a long run has its seed anyway.
    #[test]
    fn made_with_too_many_bars() {
        if super::number("ANY_NOTE_RUNS").is_none() {
            super::check_seeds([21].into_iter());
        }
    }

    /// Shortened from seed 362268. Undo takes a letter back in the search bar, below which a notice
    /// has taken a line of the page, and the search goes to its match again.
    #[test]
    fn a_search_keeps_lines_free_around_its_match() {
        use super::Step;
        let note = "---\ntitle: Every form of a property\nsubtitle: \"With a colon: inside quotes\"\nquoted: 'single quotes and a # that is no comment'\nnumber: 42\ndecimal: -3.5\ndone: true\nopen: false\ndate: 2026-03-18\ntime: 2026-03-18T14:30:00\nempty:\nnothing: null\ntags: [beam, heat]\naliases:\nkey with a space: yes\nunicode: température in °C, Δ and σ\nlink: \"[[tables]]\"\nlong: a value that goes on and on a value that goes on and on a value that goes on and on a value that goes on and on a value that goes on and on a value that goes on and on a value that goes on and on a value that goes on and on and ends here\n---\n";
        let run = super::Run {
            seed: 362268,
            note: note.into(),
            steps: vec![
                Step::Reopen(true),
                Step::Column(1),
                Step::Exam,
                Step::Column(1),
                Step::Reading,
                Step::Key("ctrl-f"),
                Step::Outside(2, true),
                Step::Undo,
            ],
            ..super::Run::default()
        };
        let played = super::play(&run, super::STUCK);
        assert!(played.find.is_none(), "{:#?}", played.find);
        let went = played.tally.get("went to the match of a search");
        assert!(
            went.is_some(),
            "the page did not go as far as the match needs"
        );
    }

    /// A line of hundreds of formulas is one line in the buffer. Selecting all after a sheet
    /// clamps the selection to that line, which must not hold the editor for tens of seconds
    /// building an automaton for the whole line. Shortened from seed 363195.
    #[test]
    fn a_long_line_selected_under_the_sheet_is_quick() {
        let note = format!(
            "{}\n\nAfter.\n",
            "a long line with $x$ and more, ".repeat(645)
        );
        let run = super::Run {
            seed: 363195,
            note: note.clone(),
            steps: vec![super::Step::Cover, super::Step::Key("ctrl-a")],
            ..super::Run::default()
        };
        let played = super::play(&run, super::STUCK);
        assert!(played.find.is_none(), "{:#?}", played.find);
        assert_eq!(played.text, note, "selecting changed no words");
    }

    #[test]
    fn what_is_known_is_still_so() {
        super::known::check();
    }
}
