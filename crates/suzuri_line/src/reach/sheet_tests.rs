use gpui::rgb;

use super::*;
use crate::reach::invented::{long_sheet, sheet};

fn named(number: &str) -> SheetExercise {
    SheetExercise::Named(ExerciseName {
        is_question: false,
        number: number.to_string(),
    })
}

fn find(page: Option<usize>, exercise: SheetExercise) -> Option<SheetPlace> {
    let wish = SheetWish {
        file: String::new(),
        page,
        exercise,
    };
    find_on_sheet(&sheet(), &wish).expect("the sheet is read")
}

#[test]
fn test_an_exercise_is_found_by_its_heading() {
    let place = find(Some(2), named("3")).expect("it is there");
    let [piece] = place.pieces.as_slice() else {
        panic!("it is on one page: {place:?}");
    };
    assert_eq!(piece.page, 1);
    assert!((120. ..136.).contains(&piece.top), "{place:?}");
    // The next one begins at 490, and the number of the page is not on the sheet.
    assert!((470. ..490.).contains(&place.end), "{place:?}");
    assert!((560. ..800.).contains(&piece.bottom), "{place:?}");
    assert!((70. ..75.).contains(&place.left), "{place:?}");

    // Without a page, and from a page where it only is spoken of.
    assert_eq!(find(None, named("3")), Some(place.clone()));
    assert_eq!(find(Some(1), named("3")), Some(place));
    assert_eq!(
        find(None, named("2")).map(|place| place.pieces[0].page),
        Some(0)
    );
    assert_eq!(find(None, named("7")), None);
}

#[test]
fn test_the_words_of_the_second_file_have_to_be_on_their_page() {
    let words = |words: &str| SheetExercise::Words(words.to_string());
    let place = find(Some(2), words("Exercise 3")).expect("it is there");
    assert_eq!(Some(&place), find(Some(2), named("3")).as_ref());
    assert_eq!(find(Some(1), words("Exercise 3")), None);
    assert_eq!(find(Some(2), words("Exercise")), None);
    assert_eq!(find(Some(9), words("Exercise 3")), None);
    assert_eq!(find(None, words("Exercise 3")), Some(place));
}

#[test]
fn test_a_page_alone_is_shown_from_its_top() {
    let place = find(Some(1), SheetExercise::Unknown).expect("the page is there");
    let piece = &place.pieces[0];
    assert_eq!((place.pieces.len(), piece.page, piece.top), (1, 0, 0.));
    assert_eq!(find(Some(3), SheetExercise::Unknown), None);
}

#[test]
fn test_an_exercise_goes_on_over_the_page() {
    let wish = |number| SheetWish {
        file: String::new(),
        page: None,
        exercise: named(number),
    };
    let pdf = long_sheet();
    let find = |number| {
        find_on_sheet(&pdf, &wish(number))
            .expect("the sheet is read")
            .expect("it is there")
    };
    let place = find("5");
    let pages = place.pieces.iter().map(|piece| piece.page);
    assert_eq!(pages.collect::<Vec<_>>(), [0, 1, 2]);
    // Without the line at the top of each page and the one at its foot.
    let [first, second, third] = place.pieces.as_slice() else {
        panic!("three pieces");
    };
    assert!((184. ..200.).contains(&first.top), "{first:?}");
    for piece in [first, second, third] {
        assert!((740. ..799.).contains(&piece.bottom), "{piece:?}");
    }
    for piece in [second, third] {
        assert!((61. ..86.).contains(&piece.top), "{piece:?}");
    }
    assert!((210. ..224.).contains(&place.end), "{place:?}");
    let questions = place.questions.iter();
    let questions = questions.map(|(name, piece, top)| (name.as_str(), *piece, *top as i32));
    assert_eq!(
        questions.collect::<Vec<_>>(),
        [
            ("a", 0, 487),
            ("b", 0, 543),
            ("c", 1, 237),
            ("d", 1, 317),
            ("e", 1, 447),
            ("f", 1, 547),
            ("g", 2, 137),
        ]
    );
    // The one before it ends on its page, and the last one has no page after it.
    assert_eq!(find("4").pieces.len(), 1);
    assert_eq!(find("6").pieces.len(), 1);

    let ink = Ink {
        text: rgb(0x202030),
        is_dark: false,
    };
    let picture = draw_sheet(&pdf, &place, 300., ink).expect("it is drawn");
    assert_eq!(picture.pieces.len(), 3);
    // The empty paper between two pages is gone.
    for pair in picture.pieces.windows(2) {
        let space = pair[1].top - pair[0].top - pair[0].height;
        assert_eq!(space.round(), BETWEEN_PIECES);
    }
    assert!(picture.end < picture.height);
    let (name, top) = &picture.questions[3];
    assert_eq!(name, "d");
    let second = &picture.pieces[1];
    assert!((second.top..second.top + second.height).contains(top));
}

#[test]
fn test_questions_are_told_by_their_letter_or_number() {
    for (line, name) in [
        ("b) Find the flux", "b"),
        ("(b) Find the flux", "b"),
        ("c. Find it", "c"),
        ("2. Find it", "2"),
        ("Question 2: find it", "2"),
        ("12) Find it", "12"),
    ] {
        assert_eq!(question_name(line).as_deref(), Some(name), "{line}");
    }
    for line in [
        "be) quick",
        "2.5 metres",
        "a wall",
        "(b Find",
        "e.g. a wall",
        "1950) a",
    ] {
        assert_eq!(question_name(line), None, "{line}");
    }
}

#[test]
fn test_two_headings_that_are_the_same_are_none() {
    let line = |text: &str, foot: f32| Line {
        text: text.to_string(),
        left: 70.,
        right: 200.,
        foot,
        size: 11.,
    };
    let page = Page {
        width: 600.,
        height: 800.,
        lines: vec![
            line("Exercise 3: a wall", 100.),
            line("as we saw, exercise 3: is hard", 114.),
            line("Exercise 3.1: a door", 200.),
            line("Exercise 3: a wall", 300.),
        ],
        leading: 14.,
        size: 11.,
        left: 70.,
        right: 500.,
        head: 0,
    };
    let is_third = |line: &str| names(line, &named("3"));
    assert_eq!(page.headings(is_third), [0, 3]);
    assert_eq!(page.headings(|line| names(line, &named("3.1"))), [2]);
}

#[test]
fn test_the_picture_has_the_ink_of_the_page() {
    let place = find(Some(2), named("3")).expect("it is there");
    let ink = Ink {
        text: rgb(0xe0e0f0),
        is_dark: true,
    };
    let picture = draw_sheet(&sheet(), &place, 900., ink).expect("it is drawn");
    let image = &picture.pieces[0].image;
    let size = image.size(0);
    assert_eq!(size.width.0, 900);
    assert_eq!(picture.bytes, 900 * size.height.0 as usize * 4);
    let pixels = image.as_bytes(0).expect("one picture");
    let has = |wanted: [u8; 4]| pixels.chunks_exact(4).any(|pixel| *pixel == wanted);
    assert!(has([0; 4]), "the paper is gone");
    assert!(has([0xf0, 0xe0, 0xe0, 255]), "black is the ink of the page");
    let is_red = |pixel: &[u8]| pixel[3] > 200 && pixel[2] > pixel[0].saturating_add(60);
    assert!(pixels.chunks_exact(4).any(is_red), "red stays red");

    let day = Ink {
        text: rgb(0x202030),
        is_dark: false,
    };
    assert_eq!(inked([255; 4], day), [0; 4]);
    assert_eq!(inked([0, 0, 0, 255], day), [0x30, 0x20, 0x20, 255]);
    assert_eq!(inked([0, 0, 255, 255], day), [0, 0, 255, 255]);
}
