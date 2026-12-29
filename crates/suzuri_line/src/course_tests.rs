use std::time::{Duration, Instant};

use super::*;
use crate::invented::{NOTES, large_course};

fn note(folder: &str, name: &str, text: &str) -> Note {
    let path = Path::new("/course").join(folder).join(format!("{name}.md"));
    Note::read(path.into(), folder.to_string(), Arc::from(text))
}

fn course() -> Course {
    let mut course = Course::default();
    for (folder, name, text) in NOTES {
        course.put(note(folder, name, text));
    }
    course
}

/// What is typed, the note that is meant, and how the piece begins.
const QUESTIONS: [(&str, &str, &str); 30] = [
    ("k = ES/L", "Beams 1", "The force over"),
    ("ES/L = k", "Beams 1", "The force over"),
    ("how stiff is the rod", "Beams 1", "**a.** A steel rod"),
    ("PL^3/3EI", "Beams 2", "**a.** Show"),
    ("PL3/(3EI)", "Beams 2", "**a.** Show"),
    ("largest deflection cantilever", "Beams 2", "**a.** Show"),
    ("bh^3/12", "Sections", "The second moment"),
    (
        "where is bh3/12, axis through the middle",
        "Sections",
        "The second moment",
    ),
    (
        "second moment of area rectangle",
        "Sections",
        "The second moment",
    ),
    ("theta = TL/GJ", "Shafts", "The shaft turns"),
    ("pi d^4/32", "Shafts", "The shaft turns"),
    ("angle of twist", "Shafts", "The shaft turns"),
    ("tau_w = mu V/h", "Viscosity", "Between two plates"),
    (
        "shear stress on the wall",
        "Viscosity",
        "Between two plates",
    ),
    ("Re = rho U D/mu", "Pipes", "Is the flow"),
    ("is the flow turbulent?", "Pipes", "Is the flow"),
    ("q = -lambda dT/dx", "Walls", "The wall loses"),
    (
        "(T1 - T2)/(e1/lambda1 + e2/lambda2)",
        "Walls",
        "The wall loses",
    ),
    ("omega0 = sqrt(k/m)", "One mass", "The mass on"),
    ("cos(omega_d t + phi)", "One mass", "With a small"),
    ("P(M|T)", "Bayes", "The test for"),
    ("probability of being ill", "Bayes", "The test for"),
    ("mean = 1/lambda", "Waiting", "The waiting time"),
    ("hoop stress", "Tanks", "The thin tank"),
    ("sum N n L/ES", "Trusses", "The truss is"),
    ("sigma = -E alpha Delta T", "Heated rods", "The rod is held"),
    ("coupling matrix zero", "Laminates", "The laminate is"),
    ("theta'' + g/l theta = 0", "Pendulum", "Write the equation"),
    ("fleche console", "Poutres", "**a.** Montrer"),
    ("cercle de mohr", "Contraintes", "Tracer le cercle"),
];

fn ask(course: &Course, typed: &str) -> Answer {
    course.ask(typed, None, &[], &OtherWords::default())
}

fn first_piece(answer: &Answer) -> Option<(&str, &str)> {
    answer.found.iter().find_map(|found| match found.place {
        FoundPlace::Piece(piece) => Some((found.note.name.as_str(), found.note.source(piece))),
        _ => None,
    })
}

#[track_caller]
fn check_questions(course: &Course) {
    let mut wrong = Vec::new();
    for (question, name, start) in QUESTIONS {
        let answer = ask(course, question);
        let piece = first_piece(&answer);
        if !piece.is_some_and(|(note, source)| note == name && source.starts_with(start)) {
            wrong.push((question, piece.map(|(_, source)| source.to_string())));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn test_thirty_questions_find_their_exercise_first() {
    check_questions(&course());
}

#[test]
fn test_what_is_not_there_is_not_found() {
    let course = course();
    for (question, missing) in [
        ("ES/L^2 = k", "ES/L^2 = k"),
        ("PL^4/3EI", "PL^4/3EI"),
        ("bh^3/11", "bh^3/11"),
        ("P(T|X)", "P(T|X)"),
        ("theta'' + g/l theta = 1", "theta'' + g/l theta = 1"),
        ("k = ES/2L", "k = ES/2L"),
        ("entropy", "entropy"),
        ("Photosynthesis ", "Photosynthesis"),
        ("magnetism", "magnetism"),
        ("kubernetes", "kubernetes"),
    ] {
        let answer = ask(&course, question);
        assert!(answer.found.is_empty(), "{question}");
        assert_eq!(answer.said, Some(Said::Missing(vec![missing.into()])));
    }

    // What the notes have of a question is shown, and what they do not have is said.
    let answer = ask(&course, "magnetism of the pendulum ");
    assert_eq!(answer.said, Some(Said::Missing(vec!["magnetism".into()])));
    assert!(!answer.found.is_empty());
    // Words that are far apart are not an answer.
    let answer = ask(&course, "pendulum piston ");
    assert_eq!(answer.said, Some(Said::NotTogether));
    assert!(answer.found.is_empty());
    // A formula is found without the words beside it, which stand somewhere else or nowhere.
    let answer = ask(&course, "piston kubernetes sqrt(k/m) ");
    assert_eq!(answer.said, Some(Said::NotTogether));
    assert_eq!(first_piece(&answer).map(|(name, _)| name), Some("One mass"));
}

#[test]
fn test_a_formula_is_the_same_however_it_was_written() {
    for (written, typed) in [
        (r"\frac{ES}{L}", "ES/L"),
        (r"\frac{a+b}{2}", "(a+b)/2"),
        (r"\dfrac{P L^{3}}{3 E I}", "PL^3/(3EI)"),
        (r"\sigma_{\theta}", "sigma_theta"),
        (r"\sqrt{\frac{k}{m}}", "sqrt(k/m)"),
        (r"\sqrt{\frac{k}{m}}", r"\sqrt{\frac{k}{m}}"),
        (r"\left( x + 1 \right)^{2}", "(x+1)^2"),
        (r"\tau \leq \tau_{\max}", "tau <= tau_max"),
        (r"P(A \mid B)", "P(A|B)"),
        (r"\sigma_{(a)} = 2 F", "sigma = 2F"),
        ("α = β", "alpha = beta"),
        (r"\omega_0 t", "omega0 t"),
    ] {
        assert!(is_same(written, typed), "{typed}");
    }
    for (written, typed) in [
        ("L^3", "L_3"),
        (r"k = \frac{F}{u}", "k = F"),
        ("q_{12}", "q_1"),
        (r"\frac{P}{k} = 7", "k = 7"),
        ("E S", "E/S"),
        (r"\frac{ES}{2L}", "ES/L"),
    ] {
        assert!(!is_same(written, typed), "{typed}");
    }
}

fn is_same(written: &str, typed: &str) -> bool {
    Formula::read(written, Reading::Note)
        .meets(&Formula::read(typed, Reading::Typed))
        .is_some_and(|score| score >= 3.)
}

#[test]
fn test_half_a_word() {
    let course = course();
    let answer = ask(&course, "lamin");
    assert_eq!(
        first_piece(&answer).map(|(name, _)| name),
        Some("Laminates")
    );
    assert_eq!(answer.said, None);
    // Nothing begins so, but it may be too early to say so.
    let answer = ask(&course, "laminx");
    assert!(answer.is_open && answer.found.is_empty());
    let answer = ask(&course, "laminx ");
    assert!(!answer.is_open);
    assert_eq!(answer.said, Some(Said::Missing(vec!["laminx".into()])));
    // After a blank the word is whole.
    assert!(ask(&course, "lamin ").found.is_empty());
    // A formula that ends in an equals sign goes on.
    assert!(ask(&course, "zeta = ").is_open);
    for nothing in ["", " ", "the ", "k", "$"] {
        let answer = ask(&course, nothing);
        assert!(answer.is_open && answer.found.is_empty() && answer.said.is_none());
    }
}

#[test]
fn test_one_slip_is_mended_and_told() {
    let answer = ask(&course(), "stres in the thcik wall ");
    // "stres" is the root of "stress" already.
    assert_eq!(answer.said, Some(Said::ReadAs("thick".into())));
    assert_eq!(first_piece(&answer).map(|(name, _)| name), Some("Tanks"));
    assert!(answer.asked.lights_word("thick"));
}

#[test]
fn test_names_and_headings_are_found() {
    let course = course();
    let answer = ask(&course, "beams 2");
    let places = answer.found.iter();
    let places = places
        .map(|found| (found.note.name.as_str(), found.place))
        .collect::<Vec<_>>();
    assert_eq!(places.first(), Some(&("Beams 2", FoundPlace::Note)));
    let answer = ask(&course, "hollow box");
    let found = answer.found.first().expect("it is there");
    assert_eq!(found.heading(), Some("The hollow box"));
    let answer = ask(&course, "ecoulements");
    assert_eq!(
        answer.found.first().map(|found| found.place),
        Some(FoundPlace::Note)
    );
}

#[test]
fn test_a_typed_number_and_heading_bring_their_exercise_first() {
    let mut course = Course::default();
    course.put(note(
        "Course",
        "Girders",
        "## Exercise 2\n\nA girder sags.\n\n### Step 3: Conclude\n\n\
         Remark B3. Nothing to add.\n\nRemark C3. Nothing to add.\n",
    ));
    course.put(note(
        "Course",
        "Struts",
        "## Exercise 3\n\nA strut buckles under its load.\n\nRemark E3. Nothing to add.\n",
    ));
    let here = Path::new("/course/Course/Girders.md");
    let first = |typed: &str| {
        let answer = course.ask(typed, Some(here), &[], &OtherWords::default());
        first_piece(&answer).map(|(_, source)| source.trim().to_string())
    };
    // The heading says all of it, and the number is in none of the words under it.
    assert_eq!(
        first("exercise 3").as_deref(),
        Some("A strut buckles under its load.")
    );
    // A number finds itself before the end of a name, also in the open note.
    course.put(note(
        "Course",
        "Loads",
        "## Loads\n\nRemark 3 is about the girder.\n",
    ));
    let first = |typed: &str| {
        let answer = course.ask(typed, Some(here), &[], &OtherWords::default());
        first_piece(&answer).map(|(_, source)| source.trim().to_string())
    };
    assert_eq!(
        first("remark 3").as_deref(),
        Some("Remark 3 is about the girder.")
    );
    // What is typed as one word still finds the two that it is.
    assert_eq!(first("b3 ").as_deref(), Some("Remark B3. Nothing to add."));
}

/// A page of numbers, as the answer to an exercise is.
const NUMBERS: &str = "# Shelf\n\nThe stiffness of the shelf is\n\n\
    $$EI = 641\\ \\mathrm{kN\\,m^2}$$\n\n\
    It sags by $\\delta = \\frac{7 q L^4}{216\\,E I} = 9.3\\ \\text{mm}$ in the middle.\n\n\
    The load is $q = 5{,}25\\,\\mathrm{kN/m}$, or $5\\,250$ newton on each metre.\n\n\
    The screw holds $F_{77} = 4\\ \\text{kN}$, which is $10^{88}$ times too much.\n\n\
    | Shelf | Load |\n|---|---|\n| oak | $37\\ \\mathrm{N}$ |\n| pine | 29.5 N |\n";

#[test]
fn test_numbers_and_signs_of_formulas_are_found() {
    let mut course = course();
    course.put(note("Structures", "Shelf", NUMBERS));
    let mut wrong = Vec::new();
    for (typed, start) in [
        ("641", "The stiffness"),
        ("EI = 641", "The stiffness"),
        ("641 kN m²", "The stiffness"),
        ("641 kN", "The stiffness"),
        ("216", "It sags"),
        ("216 EI", "It sags"),
        ("what is the 216", "It sags"),
        ("9.3", "It sags"),
        ("9,3", "It sags"),
        ("9.3 mm", "It sags"),
        ("9.3 mm ", "It sags"),
        ("5.25", "The load"),
        ("5.25 kN/m", "The load"),
        ("5250", "The load"),
        ("4 kN ", "The screw"),
        ("37", "| oak"),
        ("37 N", "| oak"),
        ("29.5 N", "| pine"),
    ] {
        let answer = ask(&course, typed);
        let piece = first_piece(&answer);
        if !piece.is_some_and(|(_, source)| source.starts_with(start)) || answer.said.is_some() {
            wrong.push((
                typed,
                piece.map(|(_, source)| source.to_string()),
                answer.said,
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // An index and a power are no numbers of the page.
    for typed in ["77 ", "88 ", "642 ", "9.4 "] {
        let answer = ask(&course, typed);
        assert!(answer.found.is_empty(), "{typed}");
        assert_eq!(
            answer.said,
            Some(Said::Missing(vec![typed.trim().to_string()]))
        );
    }
}

#[test]
fn test_a_digit_of_a_formula_does_not_hide_the_words() {
    let mut course = Course::default();
    let text = "## Sheet\n\nExercise 3 is about a strut.\n\n## Exercise 2\n\n\
        The girder has $R = 3 q L$ and $8$ bolts.\n";
    course.put(note("Course", "Struts", text));
    let found = |typed: &str| {
        let pieces = ask(&course, typed).found;
        let pieces = pieces.iter().filter_map(|found| match found.place {
            FoundPlace::Piece(piece) => Some(found.note.source(piece).to_string()),
            _ => None,
        });
        pieces.collect::<Vec<_>>()
    };
    assert_eq!(found("exercise 3 "), ["Exercise 3 is about a strut."]);
    // One that stands nowhere else is not denied.
    assert_eq!(found("8 ").len(), 1);
}

#[test]
fn test_a_number_that_was_asked_is_lit() {
    let asked = |typed: &str| Asked::new(typed, &OtherWords::default());
    assert!(asked("641").lights_formula(r"EI = 641\ \mathrm{kN\,m^2}"));
    assert!(asked("9.3 mm").lights_formula(r"\delta = 9{,}3\ \text{mm}"));
    assert!(!asked("64 ").lights_formula(r"EI = 641"));
    assert!(!asked("2 ").lights_formula(r"x_2 + y^2"));
    assert!(asked("9.3").lights_word("3") && !asked("9.3").lights_word("93"));
}

#[test]
fn test_what_was_asked_is_lit() {
    let asked = Asked::new("deflection of the P L^3/3EI", &OtherWords::default());
    assert!(asked.lights_word("deflections"));
    assert!(!asked.lights_word("the"));
    assert!(asked.lights_formula(r"v = \frac{P L^3}{3 E I}"));
    assert!(!asked.lights_formula(r"v = \frac{P L^2}{3 E I}"));
}

#[test]
fn test_other_words_find_the_same() {
    let others = OtherWords::parse(r#"{"girder": ["cantilever"]}"#).expect("it is a list");
    let answer = course().ask("free end of the girder", None, &[], &others);
    assert_eq!(first_piece(&answer).map(|(name, _)| name), Some("Beams 2"));
}

#[test]
fn test_a_note_that_changes_or_goes() {
    let mut course = course();
    let (folder, name, _) = NOTES[1];
    course.put(note(folder, name, "Now about zeppelins.\n"));
    assert_eq!(course.len(), NOTES.len());
    assert!(
        ask(&course, "largest deflection cantilever ")
            .found
            .is_empty()
    );
    let answer = ask(&course, "zeppelin");
    assert_eq!(first_piece(&answer).map(|(name, _)| name), Some("Beams 2"));
    assert!(course.remove(Path::new("/course/Structures/Beams 2.md")));
    assert!(ask(&course, "zeppelin").found.is_empty());
}

#[test]
fn test_a_key_in_six_hundred_notes() {
    let notes = large_course(600, 20_000);
    let start = Instant::now();
    let mut course = Course::default();
    for (folder, name, text) in &notes {
        course.put(note(folder, name, text));
    }
    let reading = start.elapsed();
    check_questions(&course);
    let (mut keys, mut all, mut slowest) = (0, Duration::ZERO, (Duration::ZERO, ""));
    for (question, ..) in QUESTIONS {
        // Every key on the way there is a question of its own.
        for (end, _) in question.char_indices().skip(1) {
            let start = Instant::now();
            ask(&course, &question[..end]);
            let time = start.elapsed();
            keys += 1;
            all += time;
            if time > slowest.0 {
                slowest = (time, &question[..end]);
            }
        }
    }
    println!(
        "{} notes read in {} ms, {:.1} MB; an answer takes {:.1} ms, at most {:.1} ms ({:?})",
        course.len(),
        reading.as_millis(),
        course.bytes() as f32 / 1e6,
        all.as_secs_f32() * 1000. / keys as f32,
        slowest.0.as_secs_f32() * 1000.,
        slowest.1,
    );
    assert!(course.bytes() < 32 << 20);
    // A key is answered from what was read, and the notes are not gone through again for it. That
    // is held against the reading, which a busy computer slows alike.
    assert!(
        all < reading * 10,
        "{keys} keys took {all:?}, and reading the notes {reading:?}"
    );
}

#[test]
fn the_line_skips_the_numbers_in_a_formula_comment() {
    let mut course = course();
    course.put(note(
        "Tests",
        "Box",
        "A box.\n\n$$\nP=31 % trial 7943\n+ 82\n$$\n",
    ));
    assert!(ask(&course, "7943 ").found.is_empty());
    assert!(!ask(&course, "82 ").found.is_empty());
}
