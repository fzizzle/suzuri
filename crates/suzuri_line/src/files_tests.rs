use super::*;

const ROOT: &str = "/course";

fn files() -> Files {
    let mut entries = vec![
        ("Heat", "Kiln.md"),
        ("Heat", "Kiln.study"),
        ("Heat", "Kiln plan.pdf"),
        ("Heat", "Kiln photo.jpg"),
        ("Heat/Year 3", "Sheet 1.pdf"),
        ("Heat/Year 3", "Sheet 10.pdf"),
        ("Heat/Year 3", "Sheet 2.pdf"),
        ("Heat/Year 3", "Sheet 2 answers.pdf"),
        ("Beams", "floorplan.png"),
        ("Beams", "Été.csv"),
        ("Beams", "flow-2-10.svg"),
        ("Beams", "flow-10-2.svg"),
        ("Beams", "flow-2-9.svg"),
        ("Beams", "take.mp3"),
        ("Beams", "take.mp4"),
        ("", "read me"),
    ];
    let settings = (0..=120).map(|setting| format!("kiln-{setting:03}.svg"));
    let settings = settings.collect::<Vec<_>>();
    entries.extend(settings.iter().map(|name| ("Heat/diagram", name.as_str())));
    let sheets = (1..=12).map(|sheet| format!("Exam {sheet}.pdf"));
    let sheets = sheets.collect::<Vec<_>>();
    entries.extend(sheets.iter().map(|name| ("Exams", name.as_str())));
    let steps = (1..=3).flat_map(|step| (1..=8).map(move |turn| format!("turn-{step}-{turn}.svg")));
    let steps = steps.collect::<Vec<_>>();
    entries.extend(steps.iter().map(|name| ("Beams", name.as_str())));
    Files::new(entries.iter().map(|(folder, name)| Entry {
        root: Path::new(ROOT),
        folder,
        name,
        is_note: name.ends_with(".md"),
    }))
}

/// `Heat/Kiln plan.pdf`, and `+120` for others of the same kind.
fn told(found: Vec<FoundFile>) -> Vec<String> {
    let found = found.into_iter().map(|found| {
        let path = found.path.strip_prefix(ROOT).expect("it is in the course");
        let path = path.to_string_lossy().replace('\\', "/");
        match found.more {
            0 => path,
            more => format!("{path} +{more}"),
        }
    });
    found.collect()
}

fn find(typed: &str) -> Vec<String> {
    let named = Named::new(typed);
    let is_whole = named.is_path() || named.place.is_some();
    told(files().find(&named, |_| !is_whole, &[]))
}

#[test]
fn test_files_are_found_by_the_words_of_their_names() {
    for (typed, names) in [
        ("plan", vec!["Heat/Kiln plan.pdf"]),
        ("kil pl", vec!["Heat/Kiln plan.pdf"]),
        ("the plan of the kiln", vec!["Heat/Kiln plan.pdf"]),
        ("floor", vec!["Beams/floorplan.png"]),
        // Only where no word begins like that.
        ("orpla", vec!["Beams/floorplan.png"]),
        ("ete", vec!["Beams/Été.csv"]),
        ("heat photo", vec!["Heat/Kiln photo.jpg"]),
        ("read", vec!["read me"]),
        ("take.mp4", vec!["Beams/take.mp4"]),
        ("take", vec!["Beams/take.mp3", "Beams/take.mp4"]),
        // A folder alone is no name.
        ("heat", vec![]),
        ("kiln zither", vec![]),
        ("", vec![]),
        ("?", vec![]),
    ] {
        assert_eq!(find(typed), names, "{typed}");
    }
}

#[test]
fn test_names_that_differ_in_their_numbers_are_one() {
    for (typed, names) in [
        (
            "kiln",
            vec![
                "Heat/Kiln plan.pdf",
                "Heat/Kiln photo.jpg",
                "Heat/diagram/kiln-000.svg +120",
            ],
        ),
        ("kiln svg", vec!["Heat/diagram/kiln-000.svg +120"]),
        ("kiln 7", vec!["Heat/diagram/kiln-007.svg"]),
        ("kiln-012", vec!["Heat/diagram/kiln-012.svg"]),
        // Not whole yet.
        ("kiln 12", vec!["Heat/diagram/kiln-012.svg"]),
        (
            "sheet 2",
            vec!["Heat/Year 3/Sheet 2.pdf", "Heat/Year 3/Sheet 2 answers.pdf"],
        ),
        (
            "year 3 sheet",
            vec![
                "Heat/Year 3/Sheet 1.pdf",
                "Heat/Year 3/Sheet 2.pdf",
                "Heat/Year 3/Sheet 10.pdf",
                "Heat/Year 3/Sheet 2 answers.pdf",
            ],
        ),
        // The number itself, and then what begins like it.
        (
            "sheet 1",
            vec!["Heat/Year 3/Sheet 1.pdf", "Heat/Year 3/Sheet 10.pdf"],
        ),
        // A few are no series.
        (
            "flow",
            vec![
                "Beams/flow-2-9.svg",
                "Beams/flow-2-10.svg",
                "Beams/flow-10-2.svg",
            ],
        ),
        ("flow 9", vec!["Beams/flow-2-9.svg"]),
        ("turn", vec!["Beams/turn-1-1.svg +23"]),
        ("turn 1", vec!["Beams/turn-1-1.svg +9"]),
        (
            "turn 8",
            vec![
                "Beams/turn-1-8.svg",
                "Beams/turn-2-8.svg",
                "Beams/turn-3-8.svg",
            ],
        ),
        ("kiln 300", vec![]),
    ] {
        assert_eq!(find(typed), names, "{typed}");
    }
}

#[test]
fn test_sheets_are_never_one() {
    let sheets = (1..=12).map(|sheet| format!("Exams/Exam {sheet}.pdf"));
    assert_eq!(find("exam"), sheets.collect::<Vec<_>>());
}

#[test]
fn test_a_study_file_is_found_by_its_ending_alone() {
    assert_eq!(find("kiln.study"), ["Heat/Kiln.study"]);
    assert_eq!(find(".study"), ["Heat/Kiln.study"]);
    assert!(find("study").is_empty());
}

#[test]
fn test_a_way_with_slashes() {
    for (typed, names) in [
        ("heat/kiln.md", vec!["Heat/Kiln.md"]),
        ("beams/plan", vec!["Beams/floorplan.png"]),
        (
            "he/ye/she",
            vec![
                "Heat/Year 3/Sheet 1.pdf",
                "Heat/Year 3/Sheet 2.pdf",
                "Heat/Year 3/Sheet 10.pdf",
                "Heat/Year 3/Sheet 2 answers.pdf",
            ],
        ),
        (
            "course/year 3/sheet 2 ans",
            vec!["Heat/Year 3/Sheet 2 answers.pdf"],
        ),
        ("./read", vec!["read me"]),
        (
            "heat/kiln",
            vec![
                "Heat/Kiln.md",
                "Heat/Kiln plan.pdf",
                "Heat/Kiln photo.jpg",
                "Heat/diagram/kiln-000.svg +120",
            ],
        ),
        ("beams/kiln", vec![]),
        ("year/heat/sheet", vec![]),
        ("/", vec![]),
    ] {
        assert_eq!(find(typed), names, "{typed}");
    }
    assert_eq!(find("diagram/"), ["Heat/diagram/kiln-000.svg +120"]);
}

#[test]
fn test_a_line_is_typed_after_a_name() {
    let place = |typed: &str| {
        let place = Named::new(typed).place;
        place.map(|place| (place.line, place.letter))
    };
    assert_eq!(place("kiln:40"), Some((40, 1)));
    assert_eq!(place("heat/kiln.md:40:3"), Some((40, 3)));
    for typed in ["kiln", "kiln:", "kiln:0", "kiln:x", "1:12", ":12"] {
        assert_eq!(place(typed), None, "{typed}");
    }
    assert_eq!(find("kiln plan:12"), ["Heat/Kiln plan.pdf"]);
    assert_eq!(find("kiln.md:12"), ["Heat/Kiln.md"]);
}

#[test]
fn test_what_was_open_lately_comes_first() {
    let recent = [
        "Heat/Kiln photo.jpg",
        "Heat/diagram/kiln-057.svg",
        "gone.pdf",
    ];
    let recent = recent.map(|path| Path::new(ROOT).join(path).into());
    let find = |typed: &str| told(files().find(&Named::new(typed), |_| true, &recent));
    assert_eq!(
        find("kiln"),
        [
            "Heat/Kiln photo.jpg",
            "Heat/diagram/kiln-057.svg +120",
            "Heat/Kiln plan.pdf"
        ]
    );
    assert_eq!(find("kiln 7"), ["Heat/diagram/kiln-007.svg"]);
}

#[test]
fn test_a_file_is_known_by_its_path() {
    let files = files();
    let get = |path: &str| files.get(&Path::new(ROOT).join(path));
    let found = get("Heat/diagram/kiln-057.svg").expect("it is there");
    assert_eq!((found.name.as_str(), found.more), ("kiln-057.svg", 0));
    assert_eq!(get("Heat/Kiln.md").expect("it is there").name, "Kiln");
    assert!(get("read me").is_some());
    assert!(get("Heat/zither.pdf").is_none());
    assert!(files.has_word_beginning("floorp"));
    assert!(!files.has_word_beginning("heat"));
}
