use super::*;
use crate::reach::invented::{BOOK, NOTE};

const HERE: &str = "/course/Heat/Exercise 3.md";

fn reach(note: &str, second_file: Option<&str>) -> Reach {
    Reach::new("Exercise 3", note.into(), second_file)
}

/// The block that begins like this.
fn line(reach: &Reach, start: &str) -> usize {
    let mut lines = (0..reach.blocks.all.len())
        .filter(|index| reach.blocks.all[*index].text.starts_with(start));
    let line = lines.next().expect("it is in the note");
    assert!(lines.next().is_none(), "{start} is there twice");
    line
}

fn course(notes: &[(&str, &str)]) -> Course {
    let mut course = Course::default();
    for (path, text) in notes {
        let path = Arc::from(Path::new(path));
        course.put(Note::read(path, "Heat".into(), (*text).into()));
    }
    course
}

fn with_book() -> Course {
    course(&[("/course/Formula Book.md", BOOK), (HERE, NOTE)])
}

/// The formula and the heading of the place in the book.
fn in_book(reach: &Reach, block: usize, course: &Course) -> Option<(String, String)> {
    let wish = reach.wishes(block).book?;
    let place = reach.in_book(&wish, Path::new(HERE), course)?;
    let text = |index: usize| place.blocks.all[index].text.clone();
    Some((
        text(place.heading),
        place.formula.map(text).unwrap_or_default(),
    ))
}

#[test]
fn test_a_note_without_a_second_file() {
    let reach = reach(NOTE, None);
    let balance = line(&reach, "\\rho c");
    let wishes = reach.wishes(balance);
    assert_eq!(
        wishes.question.map(|question| question.text).as_deref(),
        Some(
            "Find the temperature in the wall of the kiln, and the heat that goes through each \
             square metre of it."
        )
    );
    assert_eq!(
        wishes.sheet,
        Some(SheetWish {
            file: "Kilns.pdf".into(),
            page: Some(2),
            exercise: SheetExercise::Named(ExerciseName {
                is_question: false,
                number: "3".into()
            }),
        })
    );
    let course = with_book();
    let (heading, formula) = in_book(&reach, balance, &course).expect("it is in the book");
    assert_eq!(heading, "The balance of a body");
    assert!(formula.starts_with("\\rho c"));

    let wool = line(&reach, "q = \\frac{T_1");
    let question = reach.wishes(wool).question.expect("part b");
    assert!(question.text.starts_with("How thick"), "{question:?}");
    let place = in_book(&reach, wool, &course).map(|(heading, _)| heading);
    assert_eq!(place.as_deref(), Some("Layers in a row"));

    // What is left over is not in the book, and neither is a sentence.
    for start in ["\\frac{d^2 T}", "Only one term", "Integrating twice"] {
        assert_eq!(
            in_book(&reach, line(&reach, start), &course),
            None,
            "{start}"
        );
    }
    // The questions themselves need none.
    assert_eq!(reach.wishes(line(&reach, "**a.**")).question, None);
}

/// What the reader's own book keeps as a picture is that picture.
#[test]
fn test_a_formula_that_the_book_keeps_as_a_picture() {
    let file = r#"{"beside": [{"at": "F = \\rho g h A", "book": "Formula Book#Push on a wall",
        "formula": "F = \\rho g h_c A"}]}"#;
    let reach = reach("The push:\n\n$$F = \\rho g h A$$\n", Some(file));
    let balance = line(&reach, "F =");
    let in_book_of = |body: &str| {
        let book = format!("# Formula Book\n\n## Push on a wall\n\n{body}\n\n## Lift\n\nNone.\n");
        in_book(
            &reach,
            balance,
            &course(&[("/course/Formula Book.md", &book)]),
        )
        .map(|(_, formula)| formula)
    };
    let picture = |name: &str| Some(name.to_string());
    assert_eq!(in_book_of("![[push.svg]]"), picture("![[push.svg]]"));
    assert_eq!(
        in_book_of("> [!note]\n> ![push](fig/push%20wall.png)"),
        picture("![push](fig/push%20wall.png)")
    );
    // Which of two is meant cannot be told, and a formula that is written is read.
    assert_eq!(in_book_of("![[push.svg]]\n\n![[lift.svg]]"), None);
    assert_eq!(in_book_of("![[push.svg]]\n\n$$a = b$$"), None);
    assert_eq!(in_book_of("![[Another note]]"), None);
}

#[test]
fn test_two_places_in_the_book_are_none() {
    let twice = format!(
        "{BOOK}\n## 3. Again\n\n$$q = \\dfrac{{T_1 - T_2}}{{\\frac{{e_1}}{{\\lambda_1}} + \\frac{{e_2}}{{\\lambda_2}}}}$$\n"
    );
    let reach = reach(NOTE, None);
    let wool = line(&reach, "q = \\frac{T_1");
    let of = |notes: &[(&str, &str)]| in_book(&reach, wool, &course(notes)).is_some();
    assert!(of(&[("/course/Formula Book.md", BOOK)]));
    assert!(!of(&[("/course/Formula Book.md", &twice)]));
    // The nearest book is meant, and of two in one folder neither is.
    assert!(of(&[
        ("/course/Heat/Formulaire.md", BOOK),
        ("/course/Formula Book.md", &twice)
    ]));
    assert!(!of(&[
        ("/course/Formulaire.md", BOOK),
        ("/course/Formula Book.md", BOOK)
    ]));
    assert!(!of(&[("/course/Fluids/Formula Book.md", BOOK)]));
}

#[test]
fn test_the_same_formula_in_another_hand() {
    let same = |one: &str, other: &str| {
        let [one, other] = [one, other].map(|latex| Formula::read(latex, Reading::Exact));
        one.is_same_as(&other)
    };
    for (one, other) in [
        (r"\sigma = \frac{P R}{e} \tag{9}", r"\sigma = \dfrac{PR}{e}"),
        (
            r"\cancelto{\text{cont.}}{a b} + c = \mathbf{d} e.",
            r"ab + c = \vec{d}\, e",
        ),
        (r"q = w L = 3 \lambda s L", r"q = 3 \lambda s L"),
        (
            r"\begin{aligned} T &= A x + B \\[4pt] q &= -\lambda A \frac{dT}{dx} \end{aligned}",
            r"q = -\lambda A \frac{dT}{dx}",
        ),
    ] {
        assert!(same(one, other), "{one} | {other}");
    }
    for (one, other) in [
        // Too short to tell, though every sign is the same.
        (r"u = 0", r"u = 0"),
        (r"q = w L = 3 \lambda s", r"q = 3 \lambda s"),
        (r"\bar{u} = \frac{Q}{S L t}", r"u = \frac{Q}{S L t}"),
        (r"Q = \int_0^R u r dr", r"Q = \int_0^L u r dr"),
        (r"x = a b \pm c", r"x = a b c"),
        (r"F = k u^2 L", r"F = k u_2 L"),
        (r"F = k u L s", r"F = k U L s"),
        (r"a b c = d e", r"d e = a b c"),
    ] {
        assert!(!same(one, other), "{one} | {other}");
    }
}

#[test]
fn test_the_second_file_speaks_first() {
    let file = r##"{"study": 1, "beside": [
        {"at": "$$\\frac{d^2 T}{dx^2} = 0$$", "question": "How thick has the wool to be, so that nobody is burnt who touches the wall?",
         "book": "Formula Book#2a. Walls and layers", "formula": "q = \\frac{T_1 - T_2}{\\frac{e_1}{\\lambda_1} + \\frac{e_2}{\\lambda_2}}",
         "sheet": "Kilns.pdf#page=1", "exercise": "Exercise 1"},
        {"at": "Only one term", "book": "Formula Book#Conduction", "question": "This is not in the note."},
        {"at": "So the", "book": "Formula Book#Layers", "sheet": "Kilns.docx"},
        {"at": "Everything", "nth": [1, 2], "book": "Formula Book#Conduction"},
        {"at": 7}, "nothing"
    ]}"##;
    let reach = reach(NOTE, Some(file));
    let course = with_book();
    let zero = line(&reach, "\\frac{d^2 T}");
    let wishes = reach.wishes(zero);
    assert!(
        wishes
            .question
            .is_some_and(|question| question.text.starts_with("How thick"))
    );
    assert_eq!(
        wishes.sheet.map(|sheet| (sheet.page, sheet.exercise)),
        Some((Some(1), SheetExercise::Words("Exercise 1".into())))
    );
    let place = in_book(&reach, zero, &course).map(|(heading, _)| heading);
    assert_eq!(place.as_deref(), Some("Layers in a row"));

    let only = line(&reach, "Only one term");
    assert_eq!(reach.wishes(only).question, None, "it is not guessed");
    assert_eq!(
        in_book(&reach, only, &course),
        Some(("Conduction".into(), String::new()))
    );
    let falls = line(&reach, "So the");
    assert_eq!(in_book(&reach, falls, &course), None, "no such heading");
    assert_eq!(reach.wishes(falls).sheet, None, "no PDF");
    let known = line(&reach, "Everything");
    assert_eq!(in_book(&reach, known, &course), None, "it is there once");
}

#[test]
fn test_links_in_the_note() {
    let page = |note: &str, start: &str| {
        let reach = reach(note, None);
        let sheet = reach.wishes(line(&reach, start)).sheet?;
        Some((sheet.file, sheet.page))
    };
    let two = "## Exercise 1\n\n[one](Sheets/One%20wall.pdf#page=3)\n\nFirst.\n\n## Exercise 2\n\n![[Two.pdf]]\n\nSecond.\n";
    assert_eq!(
        page(two, "First."),
        Some(("Sheets/One wall.pdf".into(), Some(3)))
    );
    assert_eq!(page(two, "Second."), Some(("Two.pdf".into(), None)));
    let both = "## Exercise 1\n\n[[One.pdf]] and [[Two.pdf]]\n\nFirst.\n";
    assert_eq!(page(both, "First."), None);
    let own = "---\nsheet: \"[[Own.pdf#page=4]]\"\n---\n[[One.pdf]] and [[Two.pdf]]\n\nFirst.\n";
    assert_eq!(page(own, "First."), Some(("Own.pdf".into(), Some(4))));
    assert_eq!(page("Nothing here.\n", "Nothing"), None);
    // The name of the note says which exercise it is. Without one the page alone is enough, and a
    // file alone is not.
    let reach = Reach::new("Notes", "[[One.pdf]]\n\nFirst.\n".into(), None);
    assert_eq!(reach.wishes(1).sheet, None);

    let hidden =
        "The flux. %%[[Formula Book#Layers in a row]]%%\n\nAnother line, [[Other#Layers]].\n";
    let reach = super::tests::reach(hidden, None);
    let place = in_book(&reach, 0, &with_book()).map(|(heading, _)| heading);
    assert_eq!(place.as_deref(), Some("Layers in a row"));
    assert_eq!(reach.wishes(1).book, None);
}

#[test]
fn test_the_question_of_a_line() {
    let question = |note: &str, start: &str| {
        let reach = reach(note, None);
        let question = reach.wishes(line(&reach, start)).question;
        question.map(|question| question.text)
    };
    let under = "# Exercise 4\n\n**a.** Write the flux.\n\nIt is small.\n\n**b.** How thick is it?\n\nQuite thick.\n";
    assert_eq!(question(under, "It is").as_deref(), Some("Write the flux."));
    assert_eq!(
        question(under, "Quite").as_deref(),
        Some("How thick is it?")
    );
    let title = "**a.** The velocity\n\nIt is small.\n";
    assert_eq!(question(title, "It is"), None, "it asks nothing");
    let listed = "**a.** How thick?\n\n**b.** How warm?\n\nIt is small.\n";
    assert_eq!(question(listed, "It is"), None, "which of them?");
    let callout = "> [!question] Exercise 3\n> How warm is the wall?\n\nIt is warm.\n";
    assert_eq!(
        question(callout, "It is").as_deref(),
        Some("How warm is the wall?")
    );
    let exercises =
        "## Exercise 1\n\n**a.** How thick?\n\n## Exercise 2\n\n### a. Thickness\n\nIt is small.\n";
    assert_eq!(question(exercises, "It is"), None, "it is another exercise");
}

#[test]
fn test_no_note_is_too_strange() {
    for note in [
        "",
        "\n",
        "---\n",
        "---\nsheet:\n",
        "$$",
        "$$\n",
        "$$ $$",
        ">",
        "> [!",
        "> [!question]",
        "#",
        "%%",
        "%%\n",
        "<!--",
        "```",
        "[[",
        "[[]]",
        "](",
        "](<",
        "%",
        "](%é.pdf)",
        "**",
        "**a.**",
        "a.",
        "Exercise",
        "# Exercise 1.",
        "# Exercise n°é",
        "é",
        "- ",
        "1.",
        "\\",
        "$$\\$$",
        "# Exercise 1\n## a.\n",
    ] {
        let reach = reach(note, Some(r#"{"beside": [{"at": " "}, {"at": "$$"}]}"#));
        for block in 0..reach.blocks.all.len() + 1 {
            let wishes = reach.wishes(block);
            if let Some(wish) = &wishes.book {
                reach.in_book(wish, Path::new(HERE), &with_book());
            }
        }
        reach.blocks.at(0);
    }
}

#[test]
fn study_keys_an_explicit_link_can_choose_the_quarto_note() {
    let course = course(&[
        ("/course/Heat/Wall.qmd", "First."),
        ("/course/Heat/Wall.md", "Second."),
    ]);
    let found = named_note("Wall.qmd", Path::new(HERE), &course).expect("a Quarto note");
    assert_eq!(found.path.as_ref(), Path::new("/course/Heat/Wall.qmd"));
    for name in ["Heat/Wall.qmd", "Heat/Wall.MD", "Heat/Wall.markdown"] {
        assert_eq!(name_of(name), "Wall", "{name}");
    }
}

/// A rename asks this: a link that changes must not take an entry's place in another line.
#[test]
fn study_places_tell_when_a_change_of_words_moves_an_entry() {
    let list = r#"{"beside": [{"at": "Use [[New", "book": "Formula Book#Heat"}]}"#;
    let note = "Use [[Newark]].\n\nUse [[Old]].\n";
    let renamed = "Use [[Newark]].\n\nUse [[New]].\n";
    assert_eq!(study_places(note, list), [(0, None)]);
    assert_eq!(study_places(renamed, list), []);
}

/// What a rename asks, to leave each note the book it has.
#[test]
fn a_rename_can_ask_what_the_line_takes_for_a_book() {
    let own = "---\nbook: \"[[Notes]]\"\n---\nWords.\n";
    for (note, link, is_one) in [
        ("", "Formula Book", true),
        ("", "Heat/Formulas.qmd", true),
        ("", "Notes", false),
        (own, "Heat/Notes.md", true),
        (own, "Laws", false),
    ] {
        assert_eq!(names_a_book(note, link), is_one, "{note}{link}");
    }

    // A formula of two letters says too little to be found by.
    let book = "# Heat\n\n$$\nq = -\\lambda \\frac{dT}{dx}\n$$\n";
    for (note, finds) in [
        ("$$\nq = -\\lambda \\frac{dT}{dx}\n$$\n", true),
        ("So $q = -\\lambda \\frac{dT}{dx}$ here.\n", true),
        ("$$\nF = m a + \\mu N\n$$\n", false),
        ("Words.\n", false),
        (
            "---\nbook: Laws\n---\n$$\nq = -\\lambda \\frac{dT}{dx}\n$$\n",
            false,
        ),
    ] {
        assert_eq!(finds_formulas(note, book), finds, "{note}");
    }

    let here = Path::new("/course/Heat/Exercise 3.md");
    let near = Path::new("/course/Heat/Formulas.md");
    let above = Path::new("/course/Formula Book.md");
    let second = Path::new("/course/Heat/Formulary.md");
    assert_eq!(book_near_path(here, &[above, near]), Some(near.into()));
    assert_eq!(book_near_path(here, &[above]), Some(above.into()));
    assert_eq!(book_near_path(here, &[above, near, second]), None);
}

/// Several books stand in reach, and a note takes that of its subject, by the names of the files.
#[test]
fn test_each_subject_has_its_book() {
    let at = |name: &str| PathBuf::from(format!("/course/{name}.md"));
    let flm_and_ml: &[&str] = &["FLM_FormulaBook", "ML_FormulaBook"];
    for (here, books, wanted) in [
        ("FLM_Week1", flm_and_ml, Some("FLM_FormulaBook")),
        ("ML_Week1", flm_and_ml, Some("ML_FormulaBook")),
        // No subject, or one that no book has: none is taken for another.
        ("Week 1", flm_and_ml, None),
        ("FLM_Week1", &["Thermo_FormulaBook", "ML_FormulaBook"], None),
        (
            "FLM_Week1",
            &["FLM_FormulaBook_2027", "ML_FormulaBook"],
            Some("FLM_FormulaBook_2027"),
        ),
        (
            "FLM_Week1",
            &["FLM_FormulaBook", "FLM_FormulaBook_2027"],
            None,
        ),
        (
            "Thermo week",
            &["Thermo Formula-Book", "ml formula_book"],
            Some("Thermo Formula-Book"),
        ),
        (
            "Heat exercise 3",
            &["Formula Book - Heat", "Formula Book - Mechanics"],
            Some("Formula Book - Heat"),
        ),
        // The book of its subject, higher up, goes before a nearer one of another.
        (
            "Labs/FLM_Week1",
            &["FLM_FormulaBook", "Labs/ML_FormulaBook"],
            Some("FLM_FormulaBook"),
        ),
        // A lone book of another subject is not it, also where it stands nearer.
        ("FLM_Week1", &["ML_FormulaBook"], None),
        (
            "FLM_Week1",
            &["ML_FormulaBook", "Labs/FLM_FormulaBook"],
            None,
        ),
        ("ML-Week1", &["FLM_FormulaBook"], None),
        // A lone book serves a note whose name holds no code, and a book without a subject all.
        ("TD_3", &["FLM_FormulaBook"], Some("FLM_FormulaBook")),
        ("TP1", &["FLM_FormulaBook"], Some("FLM_FormulaBook")),
        ("Intro_Week1", &["FLM_FormulaBook"], Some("FLM_FormulaBook")),
        ("FLM_Week1", &["Formula Book"], Some("Formula Book")),
        (
            "FLM_Week1",
            &["Formula Book", "ML_FormulaBook"],
            Some("Formula Book"),
        ),
        // Words that say nothing of the subject do not count against a book.
        (
            "FLM_Week1",
            &["FLM_FormulaBook_v2", "ML_FormulaBook"],
            Some("FLM_FormulaBook_v2"),
        ),
        (
            "FLM_Week1",
            &["My FLM Formula Book", "ML_FormulaBook"],
            Some("My FLM Formula Book"),
        ),
        (
            "FLM_Week1",
            &["FLM_FormulaBook_final"],
            Some("FLM_FormulaBook_final"),
        ),
        (
            "Lois de Thermo",
            &["Formulaire de Thermo", "Formulaire de ML"],
            Some("Formulaire de Thermo"),
        ),
        // The own book of a course folder goes before one above that shares a word.
        (
            "Thermo/Heat loss 3",
            &["Thermo/Formula Book", "Heat Formula Book"],
            Some("Thermo/Formula Book"),
        ),
        // A code before a space, a year or other words of the name changes nothing.
        ("FLM Week 1", &["ML Formula Book"], None),
        (
            "FLM Week 1",
            &["FLM Formula Book", "ML Formula Book"],
            Some("FLM Formula Book"),
        ),
        ("FLM_2027_Week1", &["ML_FormulaBook"], None),
        (
            "Labs/FLM_Heat loss",
            &["FLM_FormulaBook", "Labs/Heat formulas"],
            Some("FLM_FormulaBook"),
        ),
        (
            "FLM_Heat loss",
            &["FLM_FormulaBook", "Heat formulas"],
            Some("FLM_FormulaBook"),
        ),
        // A number on a code is part of it, and a version only after the words of the book.
        (
            "S08_Week1",
            &["S08_FormulaBook", "S09_FormulaBook"],
            Some("S08_FormulaBook"),
        ),
        ("S08_Week1", &["S09_FormulaBook"], None),
        (
            "M1_Week1",
            &["FormulaBook_M1", "FormulaBook_M2"],
            Some("FormulaBook_M1"),
        ),
        (
            "FLM_Week1",
            &["FLM_FormulaBook_S1", "ML_FormulaBook"],
            Some("FLM_FormulaBook_S1"),
        ),
        // What may name a kind of work keeps its book, and so does a word before a space where no
        // book goes by a code.
        (
            "TD Correction",
            &["ML Formula Book"],
            Some("ML Formula Book"),
        ),
        (
            "TP1_Correction",
            &["ML_FormulaBook"],
            Some("ML_FormulaBook"),
        ),
        ("TD_Heat", &["Heat Formula Book"], Some("Heat Formula Book")),
        (
            "DC circuits",
            &["Physics Formula Book"],
            Some("Physics Formula Book"),
        ),
        // The name of a kind of work is no subject, with a number or without.
        (
            "TD_Correction",
            &["FLM_FormulaBook"],
            Some("FLM_FormulaBook"),
        ),
        ("W1_Notes", &["FLM_FormulaBook"], Some("FLM_FormulaBook")),
        ("L3_Fluids", &["FLM_FormulaBook"], Some("FLM_FormulaBook")),
        (
            "EX2_Solutions",
            &["FLM_FormulaBook"],
            Some("FLM_FormulaBook"),
        ),
        ("LAB1_Report", &["FLM_FormulaBook"], Some("FLM_FormulaBook")),
        ("Week_2", &["FLM_FormulaBook"], Some("FLM_FormulaBook")),
        ("CC1_2024", &["FLM_FormulaBook"], Some("FLM_FormulaBook")),
        // A code stays one before a number, and before a space where a kind of work follows.
        ("FLM_3", &["ML_FormulaBook"], None),
        ("M1_3", &["ML_FormulaBook"], None),
        ("FLM TD 3", &["ML_FormulaBook"], None),
        ("FLM Exercise 2", &["ML_FormulaBook"], None),
        ("FLM W1", &["ML_FormulaBook"], None),
        ("FLM lab", &["ML_FormulaBook"], None),
        ("FLM 2027 Week 1", &["ML_FormulaBook"], None),
        ("FLM Week 1", &["Thermo Formula Book"], None),
        ("DC Lab 1", &["Physics Formula Book"], None),
        // Of the books of a code, the one that shares the most words.
        (
            "FLM_Heat loss",
            &["FLM Heat Formula Book", "FLM Flow Formula Book"],
            Some("FLM Heat Formula Book"),
        ),
        (
            "FLM_Week1",
            &["FLM Heat Formula Book", "FLM Flow Formula Book"],
            None,
        ),
        (
            "FLM_Heat loss",
            &["FLM Flow Formula Book"],
            Some("FLM Flow Formula Book"),
        ),
        (
            "FLM Heat loss",
            &["FLM Formula Book", "Heat formulas"],
            Some("FLM Formula Book"),
        ),
        // A version is no subject, also where the name says no other.
        ("FLM_Week1", &["Formula Book v2"], Some("Formula Book v2")),
        ("FLM_Week1", &["FormulaBook_v2"], Some("FormulaBook_v2")),
        // Before a space a word alone is no code, whatever stands higher up, until a book has it.
        (
            "Physics/DC circuits",
            &["Physics/Physics Formula Book", "ML_FormulaBook"],
            Some("Physics/Physics Formula Book"),
        ),
        ("DC circuits", &["ML Formula Book"], Some("ML Formula Book")),
        (
            "DC circuits",
            &["DC Formula Book", "Physics Formula Book"],
            Some("DC Formula Book"),
        ),
        // One book serves a note without a subject.
        ("Week 1", &["FLM_formulabook"], Some("FLM_formulabook")),
        // A year or a number after a code makes it one, also before a space.
        ("FLM_2027", &["ML_FormulaBook"], None),
        ("FLM 2027", &["ML_FormulaBook"], None),
        ("FLM 3", &["ML_FormulaBook"], None),
        ("FLM 3", &["Thermo Formula Book"], None),
        // The kind of work may stand before the code.
        ("TD3_FLM", &["ML_FormulaBook"], None),
        ("TD_3_FLM", &["ML_FormulaBook"], None),
        ("TD_FLM", &["ML_FormulaBook"], None),
        ("TD_FLM_3", &["ML_FormulaBook"], None),
        ("TD FLM 3", &["ML_FormulaBook"], None),
        ("TD_FLM_3", flm_and_ml, Some("FLM_FormulaBook")),
        // Short capitals need not name a subject. Where they are read as one, no book of another
        // is taken.
        ("TD_SOL", &["FLM_FormulaBook"], None),
        ("CH 3", &["FLM_FormulaBook"], None),
        (
            "Physics/TD 3 - DC circuits",
            &["Physics/Physics Formula Book", "Formula Book"],
            Some("Physics/Physics Formula Book"),
        ),
        // After a kind of work, a sign makes a code at the end one, but not one with a title.
        ("TD 3 - FLM", &["ML_FormulaBook"], None),
        ("TD3_FLM_Heat", &["ML_FormulaBook"], None),
        (
            "Physics/TD 3 - DC circuits",
            &["Physics/Physics Formula Book"],
            Some("Physics/Physics Formula Book"),
        ),
        (
            "Physics/TD 3 - DC circuits",
            &["Physics/Physics Formula Book", "ML_FormulaBook"],
            Some("Physics/Physics Formula Book"),
        ),
        // A kind of work in the name of a book is no subject of it.
        ("FLM_TD3", &["TD Formula Book"], Some("TD Formula Book")),
        (
            "Thermo/Heat loss 3",
            &["Thermo/TD formulas", "Heat formulas"],
            Some("Thermo/TD formulas"),
        ),
    ] {
        let mut books = books.iter().map(|book| at(book)).collect::<Vec<_>>();
        // A book of something else far above changes nothing.
        for above in [None, Some(PathBuf::from("/XYZ_FormulaBook.md"))] {
            books.extend(above);
            let paths = books.iter().map(PathBuf::as_path).collect::<Vec<_>>();
            let found = book_near_path(&at(here), &paths);
            assert_eq!(found, wanted.map(at), "{here} {paths:?}");
        }
    }
    // A folder that is called so is no book.
    let notes = at("FormulaBook/Notes");
    assert_eq!(book_near_path(&at("FormulaBook/Week 1"), &[&notes]), None);
}

/// The same formula stands in two books, and another only in one of them.
#[test]
fn test_a_formula_is_not_taken_from_another_subject() {
    let shared = "$$\nq = -\\lambda \\frac{dT}{dx}\n$$\n";
    let other = "$$\nF = \\rho g h A\n$$\n";
    let flm = format!("# Heat\n\n{shared}");
    let ml = format!("# Heat\n\n{shared}\n# Walls\n\n{other}");
    let books = course(&[
        ("/course/FLM_FormulaBook.md", &flm),
        ("/course/ML_FormulaBook.md", &ml),
    ]);
    let chosen = format!("---\nbook: ML_FormulaBook\n---\n{shared}");
    for (name, note, wanted) in [
        ("FLM_Week1", shared, Some("FLM_FormulaBook")),
        ("ML_Week1", shared, Some("ML_FormulaBook")),
        ("Week 1", shared, None),
        ("Week 1", other, None),
        ("FLM_Week1", other, None),
        ("ML_Week1", other, Some("ML_FormulaBook")),
        // What the note names is taken, whatever its own name says.
        ("FLM_Week1", chosen.as_str(), Some("ML_FormulaBook")),
    ] {
        let reach = Reach::new(name, note.into(), None);
        let wish = (0..reach.blocks.all.len()).find_map(|block| reach.wishes(block).book);
        let here = format!("/course/{name}.md");
        let place = reach.in_book(&wish.expect("a formula"), Path::new(&here), &books);
        let found = place.map(|place| place.note.path.to_path_buf());
        let wanted = wanted.map(|book| PathBuf::from(format!("/course/{book}.md")));
        assert_eq!(found, wanted, "{name}: {note}");
    }
}
