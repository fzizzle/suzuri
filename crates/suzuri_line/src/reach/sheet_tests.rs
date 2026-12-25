use gpui::rgb;

use super::*;
use crate::reach::invented::sheet;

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
    assert_eq!(place.page, 1);
    assert!((120. ..136.).contains(&place.top), "{place:?}");
    // The next one begins at 490, and the number of the page is not on the sheet.
    assert!((470. ..490.).contains(&place.end), "{place:?}");
    assert!((560. ..800.).contains(&place.bottom), "{place:?}");
    assert!((70. ..75.).contains(&place.left), "{place:?}");

    // Without a page, and from a page where it only is spoken of.
    assert_eq!(find(None, named("3")), Some(place.clone()));
    assert_eq!(find(Some(1), named("3")), Some(place));
    assert_eq!(find(None, named("2")).map(|place| place.page), Some(0));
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
    assert_eq!((place.page, place.top), (0, 0.));
    assert_eq!(find(Some(3), SheetExercise::Unknown), None);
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
    let size = picture.image.size(0);
    assert_eq!(size.width.0, 900);
    assert_eq!(picture.bytes, 900 * size.height.0 as usize * 4);
    let pixels = picture.image.as_bytes(0).expect("one picture");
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
