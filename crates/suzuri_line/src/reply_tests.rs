use super::*;
use crate::{files::Entry, invented::NOTES, note::Note, row::RowKey};

const ROOT: &str = "/course";

fn known() -> Known {
    let mut course = Course::default();
    for (folder, name, text) in NOTES {
        let path = Path::new(ROOT).join(folder).join(format!("{name}.md"));
        course.put(Note::read(path.into(), folder.to_string(), text.into()));
    }
    let notes = NOTES.map(|(folder, name, _)| (folder, format!("{name}.md")));
    let others = [
        ("Heat", "Walls.pdf"),
        ("Heat", "Zeppelin plan.pdf"),
        ("Vibrations", "Spring.csv"),
        ("Vibrations", "Pendulum 1.pdf"),
        ("Vibrations", "Pendulum 2.pdf"),
        ("Vibrations", "Pendulum 3.pdf"),
        ("Vibrations", "Pendulum 10.pdf"),
        ("Fluids", "backflow.csv"),
    ];
    let others = others.map(|(folder, name)| (folder, name.to_string()));
    let settings = (0..=60).map(|setting| ("Heat/diagram", format!("walls-{setting}.svg")));
    let path = Path::new(ROOT).join("Heat").join("Reading.md");
    let text = "# Reading\n\nIt is drawn in Walls.pdf.\n";
    course.put(Note::read(path.into(), "Heat".into(), text.into()));
    let entries = notes.into_iter().chain(others).chain(settings);
    let entries = entries.collect::<Vec<_>>();
    Known {
        course,
        files: Files::new(entries.iter().map(|(folder, name)| Entry {
            root: Path::new(ROOT),
            folder,
            name,
            is_note: name.ends_with(".md"),
        })),
        others: Arc::default(),
        recent: Vec::new(),
    }
}

/// The names of the files, and of the notes that are found for what stands in them.
fn rows(typed: &str, known: &Known) -> Vec<String> {
    let rows = Reply::find(typed, None, known).rows();
    let mut names = Vec::new();
    for row in rows {
        let (path, is_page) = match &row.key {
            RowKey::Found(path, ..) => (path.clone(), true),
            RowKey::File(path) => (path.clone(), false),
            RowKey::Visited(_) | RowKey::Heading(_) | RowKey::Unsaved(_) | RowKey::Help(_) => {
                continue;
            }
            RowKey::NewNote => {
                names.push("new".into());
                continue;
            }
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = if is_page {
            name.replace(".md", "")
        } else {
            name.into()
        };
        if names.last() != Some(&name) {
            names.push(name);
        }
    }
    names
}

#[test]
fn test_names_come_first_and_then_pages() {
    let known = known();
    let found = rows("wall", &known);
    assert_eq!(found[..3], ["Walls", "Walls.pdf", "walls-0.svg"]);
    assert!(!found[3..].iter().any(|name| name.contains('.')));
    // Only so many of them.
    assert_eq!(
        rows("pendulum", &known),
        [
            "Pendulum",
            "Pendulum 1.pdf",
            "Pendulum 2.pdf",
            "Pendulum 3.pdf",
            "Pendulum",
            "Pendulum 10.pdf"
        ]
    );
    // What is only in the middle of a word does not come before a page.
    let found = rows("flow", &known);
    assert_eq!(found.last().map(String::as_str), Some("backflow.csv"));
    assert!(found.len() > 1);
    // A formula is no name.
    assert!(
        !rows("T(x) = P", &known)
            .iter()
            .any(|name| name.contains('.'))
    );
}

#[test]
fn test_a_name_that_has_all_of_it_comes_before_pages_that_have_a_part() {
    let known = known();
    assert_eq!(rows("zeppelin", &known), ["Zeppelin plan.pdf", "new"]);
    assert_eq!(rows("spring csv", &known), ["Spring.csv"]);
    assert_eq!(rows("walls 12", &known), ["walls-12.svg", "new"]);
    // Two words that are only begun are no words of a page.
    assert_eq!(rows("bou lay", &known), ["Boundary layer.md"]);
    let reply = Reply::find("zeppeli", None, &known);
    assert!(reply.is_open(), "a new note is not offered at once");
    assert!(reply.answer.said.is_none(), "and nothing is missing");
    assert_eq!(rows("dirigible", &known), ["new"]);
}

#[test]
fn test_a_name_with_its_ending_comes_before_a_page_that_has_it() {
    let known = known();
    assert_eq!(rows("walls.pdf", &known), ["Walls.pdf", "Reading"]);
    assert_eq!(rows("walls pdf", &known), ["Walls.pdf", "Reading"]);
}

#[test]
fn test_ways_and_lines() {
    let known = known();
    assert_eq!(rows("heat/walls.md", &known), ["Walls.md"]);
    assert_eq!(
        rows("heat/wal", &known),
        ["Walls.md", "Walls.pdf", "walls-0.svg"]
    );
    assert_eq!(rows("walls.md:3", &known), ["Walls.md"]);
    // What is typed with a slash may be a formula all the same.
    assert_eq!(
        rows("PL^3/3EI", &known).first().map(String::as_str),
        Some("Beams 2")
    );
}

#[test]
fn test_among_notes_of_one_name_the_last_one_comes_first() {
    let mut known = known();
    for folder in ["Fluids", "Heat", "Vibrations", "Chance"] {
        let path = Path::new(ROOT).join(folder).join("Sheet 4.md");
        let text = "# Sheet 4\n\nNothing yet.\n";
        let note = Note::read(path.into(), folder.to_string(), text.into());
        known.course.put(note);
    }
    let first = |known: &Known| {
        let found = known
            .course
            .ask("sheet 4", None, &known.recent, &known.others);
        found.found.first().map(|found| found.note.folder.clone())
    };
    assert_eq!(first(&known).as_deref(), Some("Chance"));
    let last = Path::new(ROOT).join("Vibrations").join("Sheet 4.md");
    known.recent = vec![last.into()];
    assert_eq!(first(&known).as_deref(), Some("Vibrations"));
}
