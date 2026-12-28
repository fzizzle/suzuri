use std::{cell::RefCell, time::Duration};

use super::*;
use crate::{
    page::{
        Thing, ThingKind, bounds_of, figures_on_page, formulas_on_page, text_on_page, thing_at,
        thing_containing, thing_nearest, thing_of_attention, tinted_boxes,
    },
    page_layer::{LayerElements, LayerOwner, PageLayer, set_page_layer},
    reading::{ToggleReadingMode, measures::Measures, selected_on_page},
};
use editor::{DrawnText, SelectionEffects, TextOverlayContext, display_map::DisplayRow};
use gpui::{Bounds, point, px, size};
use zed_actions::editor::MoveDown;

const DERIVATION: &str = indoc::indoc! {r"
    Beforeˇ

    $$
    \begin{aligned}
    a &= b \\
      &= \frac{c}{d} \\[4pt]
      &= e
    \end{aligned}
    $$

    After
"};

async fn open(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let mut cx = markdown_test_context(cx).await;
    cx.update_editor(|editor, _, cx| editor.set_soft_wrap_mode(SoftWrap::EditorWidth, cx));
    set_note(note, &mut cx);
    cx
}

fn set_note(note: &str, cx: &mut EditorTestContext) {
    cx.set_state(note);
    draw(cx);
}

fn draw(cx: &mut EditorTestContext) {
    // The body of a callout gets its height in the frame after the first.
    for _ in 0..3 {
        cx.executor().run_until_parked();
        cx.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.executor().run_until_parked();
}

fn press(cx: &mut EditorTestContext, action: impl gpui::Action) {
    cx.dispatch_action(action);
    draw(cx);
}

fn drawn(cx: &mut EditorTestContext) -> DrawnText {
    cx.update_editor(|editor, _, _| editor.drawn_text().expect("the note was drawn"))
}

fn text_of(thing: &Thing, cx: &mut EditorTestContext) -> String {
    let range = thing.range.clone();
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        snapshot.text_for_range(range).collect()
    })
}

/// A thing's kind and text.
fn read(thing: Option<Thing>, cx: &mut EditorTestContext) -> Option<(ThingKind, String)> {
    let thing = thing?;
    let text = text_of(&thing, cx);
    Some((thing.kind, text))
}

fn at(y: Pixels, cx: &mut EditorTestContext) -> Option<Thing> {
    let position = point(drawn(cx).text_left() + px(1.), y);
    let editor = cx.editor.clone();
    cx.cx.update(|_, cx| thing_at(&editor, position, cx))
}

fn nearest(y: Pixels, cx: &mut EditorTestContext) -> Option<Thing> {
    let editor = cx.editor.clone();
    cx.cx.update(|_, cx| thing_nearest(&editor, y, cx))
}

fn attention(cx: &mut EditorTestContext) -> Option<Thing> {
    let editor = cx.editor.clone();
    cx.cx.update(|_, cx| thing_of_attention(&editor, cx))
}

fn place(thing: &Thing, cx: &mut EditorTestContext) -> Option<Bounds<Pixels>> {
    let editor = cx.editor.clone();
    cx.cx.update(|_, cx| bounds_of(&editor, thing, cx))
}

/// What `text` of the note is, or is in.
fn named(text: &str, cx: &mut EditorTestContext) -> Option<Thing> {
    let range = cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let start = snapshot.text().find(text).expect("it is in the note");
        snapshot.anchor_after(MultiBufferOffset(start))
            ..snapshot.anchor_before(MultiBufferOffset(start + text.len()))
    });
    let editor = cx.editor.clone();
    cx.cx.update(|_, cx| thing_containing(&editor, range, cx))
}

fn thing(text: &str, cx: &mut EditorTestContext) -> Thing {
    named(text, cx).unwrap_or_else(|| panic!("{text:?} is no thing"))
}

fn place_of(text: &str, cx: &mut EditorTestContext) -> Bounds<Pixels> {
    let thing = thing(text, cx);
    place(&thing, cx).unwrap_or_else(|| panic!("{text:?} is not drawn"))
}

#[track_caller]
fn assert_near(value: Pixels, expected: Pixels) {
    assert!((value - expected).abs() < px(1.), "{value} for {expected}");
}

#[track_caller]
fn assert_near_bounds(bounds: Bounds<Pixels>, expected: Bounds<Pixels>) {
    assert_near(bounds.left(), expected.left());
    assert_near(bounds.top(), expected.top());
    assert_near(bounds.right(), expected.right());
    assert_near(bounds.bottom(), expected.bottom());
}

/// Two and a half times as wide as it is high, and drawn 100 wide.
fn picture(directory: &tempfile::TempDir) -> String {
    let path = directory.path().join("beam.png");
    let image = image::RgbaImage::from_pixel(10, 4, image::Rgba([0, 0, 0, 255]));
    image.save(&path).expect("the picture can be written");
    format!("![beam|100]({})", path.display())
}

#[gpui::test]
async fn test_a_paragraph_is_found_and_measured(cx: &mut TestAppContext) {
    let long = "word ".repeat(80);
    let long = long.trim();
    let mut cx = open(&format!("ˇFirst.\n\n{long}\n\nLast."), cx).await;
    let drawn = drawn(&mut cx);
    let line_height = drawn.row_bounds(DisplayRow(0)).expect("drawn").size.height;

    let bounds = place_of(long, &mut cx);
    let rows = (2..drawn.visible_rows().end.0)
        .take_while(|row| {
            let bounds = drawn.row_bounds(DisplayRow(*row));
            bounds.is_some_and(|bounds| bounds.size.width > px(0.))
        })
        .count();
    assert!(rows > 1, "it is wrapped");
    assert_near(bounds.top(), drawn.bounds().top() + line_height * 2.);
    assert_near(bounds.size.height, line_height * rows as f32);
    assert_eq!(bounds.left(), drawn.text_left());
    assert!(bounds.right() <= drawn.bounds().right());

    // On its first line, its last one and beside it, but not between two.
    for y in [bounds.top() + px(1.), bounds.bottom() - px(1.)] {
        let found = at(y, &mut cx);
        assert_eq!(
            read(found, &mut cx),
            Some((ThingKind::Text, long.to_string()))
        );
    }
    assert!(at(bounds.top() - px(1.), &mut cx).is_none());
    assert!(at(bounds.bottom() + px(1.), &mut cx).is_none());
    assert!(at(drawn.bounds().bottom() - px(1.), &mut cx).is_none());
    assert!(at(drawn.bounds().bottom() + px(1.), &mut cx).is_none());
}

#[gpui::test]
async fn test_the_text_is_where_the_editor_says(cx: &mut TestAppContext) {
    let mut cx = open("ˇ## Heading\n\n   indented\n\n- item", cx).await;
    let drawn = drawn(&mut cx);
    let starts = cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        [(0, 0), (2, 3), (4, 0)].map(|(row, column)| {
            let start = editor::DisplayPoint::new(DisplayRow(row), column);
            editor
                .display_to_pixel_point(start, &snapshot, window, cx)
                .expect("the row is visible")
        })
    });
    for (row, start) in [0, 2, 4].into_iter().zip(starts) {
        let bounds = drawn.row_bounds(DisplayRow(row)).expect("drawn");
        assert_eq!(bounds.top(), drawn.bounds().top() + start.y, "row {row}");
        let indent = start.x - starts[0].x;
        assert_near(bounds.left(), drawn.text_left() + indent);
        assert_eq!(drawn.row_at(bounds.center().y), Some(DisplayRow(row)));
    }
    let heading = drawn.row_bounds(DisplayRow(0)).expect("drawn").size.height;
    let text = drawn.row_bounds(DisplayRow(4)).expect("drawn").size.height;
    assert!(heading > text);
    let found = at(drawn.bounds().top() + heading - px(1.), &mut cx);
    assert_eq!(
        read(found, &mut cx),
        Some((ThingKind::Heading, "## Heading".into()))
    );
}

#[gpui::test]
async fn test_a_formula_is_measured_by_its_ink(cx: &mut TestAppContext) {
    let mut cx = open("Beforeˇ\n\n$$ E = mc^2 $$\n\nAfter", cx).await;
    let drawn = drawn(&mut cx);
    let (width_em, height_em) = cx.update(|_, cx| {
        cx.global::<MathCache>()
            .entries
            .values()
            .find_map(|entry| match entry {
                MathEntry::Ready {
                    width_em,
                    height_em,
                    ..
                } => Some((*width_em, *height_em)),
                _ => None,
            })
            .expect("the formula is typeset")
    });
    let em = cx.update(|_, cx| {
        theme_settings::ThemeSettings::get_global(cx).buffer_font_size(cx)
            * Look::Writing.formula_scale(cx)
    });

    let found = thing("mc^2", &mut cx);
    assert_eq!(
        read(Some(found.clone()), &mut cx),
        Some((ThingKind::Formula, "$$ E = mc^2 $$".into()))
    );
    let bounds = place(&found, &mut cx).expect("drawn");
    assert_near(bounds.size.width, em * width_em);
    assert_near(bounds.size.height, em * height_em);
    assert!(bounds.left() > drawn.text_left() + px(50.), "it is centred");

    let clicked = at(bounds.center().y, &mut cx).expect("the formula");
    assert_eq!(clicked.kind, ThingKind::Formula);
}

#[gpui::test]
async fn test_a_number_is_not_in_the_place_of_its_formula(cx: &mut TestAppContext) {
    let mut cx = open("ˇBefore", cx).await;
    let mut places_with = |first: &str, last: &str| {
        let formula = r"\begin{aligned} a &= b FIRST \\ &= \frac{c}{d} LAST \end{aligned}"
            .replace("FIRST", first)
            .replace("LAST", last)
            .replace(r"\\ ", "\\\\\n");
        set_note(&format!("ˇBefore\n\n$$\n{formula}\n$$\n\nAfter"), &mut cx);
        ["$$\n", "a &= b", r"\frac"].map(|text| place_of(text, &mut cx))
    };
    let expected = places_with("", "");
    assert!(expected[0].size.width > px(20.));
    let numbered = places_with(r"\tag{1}", r"\tag{12}");
    for (numbered, expected) in numbered.into_iter().zip(expected) {
        assert_near_bounds(numbered, expected);
    }
}

#[gpui::test]
async fn test_a_row_of_a_derivation_is_found(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    let whole = thing(
        DERIVATION
            .trim_start_matches("Beforeˇ\n\n")
            .trim_end_matches("\n\nAfter\n"),
        &mut cx,
    );
    assert_eq!(whole.kind, ThingKind::Formula);
    let whole = place(&whole, &mut cx).expect("drawn");

    let mut last_bottom = whole.top();
    for (index, y) in [0.1, 0.5, 0.9].into_iter().enumerate() {
        let found = at(whole.top() + whole.size.height * y, &mut cx).expect("a row");
        assert_eq!(found.kind, ThingKind::FormulaRow { index });
        let bounds = place(&found, &mut cx).expect("drawn");
        assert!(bounds.top() >= last_bottom - px(1.));
        assert!(bounds.bottom() <= whole.bottom() + px(1.));
        assert!(bounds.left() >= whole.left() && bounds.right() <= whole.right() + px(1.));
        assert!(bounds.size.height > px(10.));
        last_bottom = bounds.bottom();
        if index == 1 {
            assert_eq!(text_of(&found, &mut cx), r"&= \frac{c}{d} \\[4pt]");
            assert!(
                bounds.left() > whole.left() + px(5.),
                "it starts at its sign"
            );
        }
    }
}

#[gpui::test]
async fn test_a_source_line_inside_a_derivation_gives_its_row(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    for (line, kind) in [
        ("$$\n", ThingKind::Formula),
        (r"\begin{aligned}", ThingKind::Formula),
        (r"a &= b \\", ThingKind::FormulaRow { index: 0 }),
        (
            "  &= \\frac{c}{d} \\\\[4pt]\n",
            ThingKind::FormulaRow { index: 1 },
        ),
        ("  &= e\n", ThingKind::FormulaRow { index: 2 }),
        (r"\end{aligned}", ThingKind::Formula),
        ("b \\\\\n  &= \\frac", ThingKind::Formula),
    ] {
        assert_eq!(thing(line, &mut cx).kind, kind, "{line:?}");
    }
    // One row is all of the formula.
    set_note(
        "ˇtext\n\n$$\n\\begin{aligned}\na &= b\n\\end{aligned}\n$$",
        &mut cx,
    );
    assert_eq!(thing("a &= b", &mut cx).kind, ThingKind::Formula);
}

#[gpui::test]
async fn test_a_picture_and_a_table_are_found(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a folder");
    let picture = picture(&directory);
    let table = "| a | b |\n| --- | --- |\n| 1 | 2 |";
    let mut cx = open(&format!("ˇtext\n\n{picture}\n\n{table}\n\nend"), cx).await;
    cx.executor().allow_parking();
    let start = std::time::Instant::now();
    loop {
        draw(&mut cx);
        if place_of(&picture, &mut cx).size.width > px(90.) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the picture never took its width"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let page = drawn(&mut cx);
    let middle = (page.text_left() + page.bounds().right()) / 2.;
    let assert_in_the_middle = |bounds: &Bounds<Pixels>| {
        let off = (bounds.center().x - middle).abs();
        assert!(off < px(20.), "{bounds:?} is off {middle:?}");
    };

    let bounds = place_of(&picture, &mut cx);
    // With the border it has when it is selected.
    assert_near(bounds.size.width, px(104.));
    assert_in_the_middle(&bounds);
    let found = at(bounds.center().y, &mut cx);
    assert_eq!(read(found, &mut cx), Some((ThingKind::Picture, picture)));

    let bounds = place_of("| 1 |", &mut cx);
    assert!(bounds.size.width < px(400.));
    assert_in_the_middle(&bounds);
    let found = at(bounds.center().y, &mut cx);
    assert_eq!(
        read(found, &mut cx),
        Some((ThingKind::Table, table.to_string()))
    );
}

#[gpui::test]
async fn test_a_formula_in_a_list_item_is_found_on_its_own(cx: &mut TestAppContext) {
    let mut cx = open("ˇtext\n\n- one\n\n  $$ x = y $$\n\n  more\n- two", cx).await;
    let item = thing("one\n\n  $$ x = y $$", &mut cx);
    assert_eq!(
        read(Some(item.clone()), &mut cx),
        Some((ThingKind::Text, "- one\n\n  $$ x = y $$\n\n  more".into()))
    );
    let item = place(&item, &mut cx).expect("drawn");
    let formula = thing("x = y", &mut cx);
    assert_eq!(formula.kind, ThingKind::Formula);
    let formula = place(&formula, &mut cx).expect("drawn");
    assert!(item.top() < formula.top() && formula.bottom() < item.bottom());
    assert!(item.right() >= formula.right());
    assert_eq!(
        at(formula.center().y, &mut cx).map(|thing| thing.kind),
        Some(ThingKind::Formula)
    );
}

#[gpui::test]
async fn test_things_run_over_by_a_selection_are_one(cx: &mut TestAppContext) {
    let mut cx = open("ˇone\n\ntwo\n\nthree\n\nfour", cx).await;
    let found = thing("wo\n\nthr", &mut cx);
    assert_eq!(text_of(&found, &mut cx), "two\n\nthree");
    let bounds = place(&found, &mut cx).expect("drawn");
    let [two, three] = ["two", "three"].map(|text| place_of(text, &mut cx));
    assert_eq!(bounds, two.union(&three));
    // Blank lines are nothing by themselves.
    assert_eq!(text_of(&thing("\n\nthree", &mut cx), &mut cx), "three");
}

#[gpui::test]
async fn test_a_revealed_formula_covers_source_and_drawing(cx: &mut TestAppContext) {
    let mut cx = open(&DERIVATION.replace("ˇ", "").replace("a &=", "aˇ &="), cx).await;
    let drawn = drawn(&mut cx);
    let first_row = drawn.row_bounds(DisplayRow(2)).expect("the source shows");
    let last_row = drawn.row_bounds(DisplayRow(8)).expect("the source shows");
    let whole = thing("a &= b \\\\\n  &=", &mut cx);
    assert_eq!(whole.kind, ThingKind::Formula);
    let bounds = place(&whole, &mut cx).expect("drawn");
    assert_eq!(bounds.top(), first_row.top());
    assert!(bounds.bottom() > last_row.bottom() + px(40.));

    // Its rows are where the reader is writing them.
    let row = attention(&mut cx).expect("the cursor is in it");
    assert_eq!(row.kind, ThingKind::FormulaRow { index: 0 });
    let row = place(&row, &mut cx).expect("drawn");
    assert_near_bounds(row, drawn.row_bounds(DisplayRow(4)).expect("drawn"));
    let below = at(bounds.bottom() - px(5.), &mut cx).expect("the drawing");
    assert_eq!(below.kind, ThingKind::FormulaRow { index: 2 });
    let on_source = at(last_row.center().y, &mut cx).expect("the source");
    assert_eq!(on_source.kind, ThingKind::Formula);
}

#[gpui::test]
async fn test_nothing_under_the_sheet_is_a_thing(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    let after = thing("After", &mut cx);
    let last_row = thing("&= e", &mut cx);
    let whole = thing(r"\begin{aligned}", &mut cx);
    let whole_bounds = place(&whole, &mut cx).expect("drawn");
    let below = place(&after, &mut cx).expect("drawn").center().y;

    press(&mut cx, ToggleSheet);
    for text in ["$$\n", "&= e", "After", "\n\nAfter"] {
        assert!(named(text, &mut cx).is_none(), "{text:?} is covered");
    }
    for thing in [&whole, &last_row, &after] {
        assert_eq!(place(thing, &mut cx), None);
    }
    assert!(at(below, &mut cx).is_none());
    let before = "Before".to_string();
    let found = nearest(below, &mut cx);
    assert_eq!(
        read(found, &mut cx),
        Some((ThingKind::Text, before.clone()))
    );
    // The end of the last line showing is where the sheet starts.
    let end = attention(&mut cx);
    assert_eq!(read(end, &mut cx), Some((ThingKind::Text, before.clone())));
    let across = thing("fore\n\n$$\n", &mut cx);
    assert_eq!(text_of(&across, &mut cx), before);

    // Of a derivation, the rows that are uncovered.
    press(&mut cx, MoveDown);
    press(&mut cx, MoveDown);
    assert_eq!(
        thing(r"\frac{c}{d}", &mut cx).kind,
        ThingKind::FormulaRow { index: 1 }
    );
    assert!(named("&= e", &mut cx).is_none());
    assert_eq!(place(&last_row, &mut cx), None);
    let shown = place(&whole, &mut cx).expect("drawn");
    let second = place_of(r"\frac{c}{d}", &mut cx);
    assert_near(shown.top(), whole_bounds.top());
    assert_near(shown.bottom(), second.bottom());
    assert!(at(whole_bounds.bottom() - px(5.), &mut cx).is_none());
}

#[gpui::test]
async fn test_a_thing_out_of_sight_has_no_bounds(cx: &mut TestAppContext) {
    let paragraph = "line\n".repeat(6);
    let filler = "more\n\n".repeat(100);
    let mut cx = open(&format!("ˇ{paragraph}\n$$ x = y $$\n\n{filler}end"), cx).await;
    let scroll = |rows: f64, cx: &mut EditorTestContext| {
        cx.update_editor(|editor, window, cx| {
            editor.set_scroll_position(gpui::point(0., rows), window, cx);
        });
        draw(cx);
    };
    let text = thing("line", &mut cx);
    let formula = thing("x = y", &mut cx);
    let whole = place(&text, &mut cx).expect("drawn");
    let end = thing("end", &mut cx);
    assert_eq!(place(&end, &mut cx), None);

    scroll(2., &mut cx);
    let page = drawn(&mut cx).bounds();
    let part = place(&text, &mut cx).expect("a part shows");
    assert_eq!(part.top(), page.top());
    assert_near(part.size.height, whole.size.height * (4. / 6.));
    assert!(place(&formula, &mut cx).is_some());

    scroll(60., &mut cx);
    assert_eq!(place(&text, &mut cx), None);
    assert_eq!(place(&formula, &mut cx), None);
    assert!(attention(&mut cx).is_none(), "the cursor is out of sight");
    assert_eq!(text_of(&thing("line", &mut cx), &mut cx), paragraph.trim());
}

#[gpui::test]
async fn test_a_thing_keeps_its_place_after_an_edit_above(cx: &mut TestAppContext) {
    let mut cx = open("ˇone\n\ntwo words\n\n$$ x = y $$", cx).await;
    let things = ["two words", "x = y"].map(|text| thing(text, &mut cx));
    let before = things
        .clone()
        .map(|thing| place(&thing, &mut cx).expect("drawn"));

    let editor = cx.editor.clone();
    let edit = |place: Range<usize>, text: &str, cx: &mut App| {
        editor.update(cx, |editor, cx| {
            editor.buffer().update(cx, |buffer, cx| {
                let place = MultiBufferOffset(place.start)..MultiBufferOffset(place.end);
                buffer.edit([(place, text)], None, cx)
            })
        })
    };
    // A frame is drawn at the end of the update and not before.
    cx.cx.update(|_, cx| {
        edit(0..0, "zero\n\n", cx);
        for (thing, before) in things.iter().zip(before) {
            assert_eq!(bounds_of(&editor, thing, cx), Some(before));
            let found = thing_at(&editor, before.center(), cx).expect("a thing");
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            assert!(found.is_same(thing, &snapshot));
        }
    });
    draw(&mut cx);
    let snapshot = cx.update_editor(|editor, _, cx| editor.buffer().read(cx).snapshot(cx));
    for ((thing, before), text) in things.iter().zip(before).zip(["two words", "x = y"]) {
        let after = place(thing, &mut cx).expect("drawn");
        assert!(after.top() > before.top() + px(20.));
        assert_eq!(after.size, before.size);
        let found = self::thing(text, &mut cx);
        assert!(found.is_same(thing, &snapshot));
    }
    assert!(!things[0].is_same(&things[1], &snapshot));

    // Typing in a thing leaves it the same one.
    let end = cx.buffer_text().find("words").expect("in the note") + "words".len();
    cx.cx.update(|_, cx| {
        edit(end..end, " more ", cx);
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let new = Thing {
            range: snapshot.anchor_after(MultiBufferOffset(end + 1))
                ..snapshot.anchor_before(MultiBufferOffset(end + 5)),
            kind: ThingKind::Text,
        };
        assert_eq!(bounds_of(&editor, &new, cx), None, "it is not drawn yet");
        assert!(bounds_of(&editor, &things[0], cx).is_some());
    });
    draw(&mut cx);
    let typed = thing("more", &mut cx);
    assert_eq!(text_of(&typed, &mut cx), "two words more");
    let snapshot = cx.update_editor(|editor, _, cx| editor.buffer().read(cx).snapshot(cx));
    assert!(typed.is_same(&things[0], &snapshot));
}

fn insert(place: usize, text: &str, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, _, cx| {
        editor.buffer().update(cx, |buffer, cx| {
            let place = MultiBufferOffset(place);
            buffer.edit([(place..place, text)], None, cx)
        })
    });
    draw(cx);
}

#[gpui::test]
async fn test_a_row_keeps_its_place_when_one_is_added_above_it(cx: &mut TestAppContext) {
    let quoted = DERIVATION
        .trim_start_matches("Beforeˇ\n\n")
        .trim_end_matches("\n\nAfter\n")
        .replace('\n', "\n> ");
    let in_callout = format!("Beforeˇ\n\n> [!example] Worked\n> {quoted}\n\nAfter");
    let mut cx = open(DERIVATION, cx).await;
    for (note, line_start) in [(DERIVATION, ""), (in_callout.as_str(), "> ")] {
        set_note(note, &mut cx);
        let texts = [r"\frac{c}{d}", "&= e"];
        let rows = texts.map(|text| thing(text, &mut cx));
        assert_eq!(rows[0].kind, ThingKind::FormulaRow { index: 1 });
        let written = rows.clone().map(|row| text_of(&row, &mut cx));

        let first_row = cx.buffer_text().find("a &= b").expect("in the note");
        insert(first_row, &format!("z &= y \\\\\n{line_start}"), &mut cx);
        let snapshot = cx.update_editor(|editor, _, cx| editor.buffer().read(cx).snapshot(cx));
        for (index, text) in texts.into_iter().enumerate() {
            let found = thing(text, &mut cx);
            assert_eq!(found.kind, ThingKind::FormulaRow { index: index + 2 });
            assert_eq!(text_of(&rows[index], &mut cx), written[index]);
            let bounds = place(&found, &mut cx).expect("drawn");
            assert_eq!(place(&rows[index], &mut cx), Some(bounds), "{text}");
            assert!(found.is_same(&rows[index], &snapshot), "{text}");
        }
        assert!(!rows[0].is_same(&rows[1], &snapshot));
    }
}

#[gpui::test]
async fn test_what_is_typed_at_the_end_of_a_thing_joins_it(cx: &mut TestAppContext) {
    let mut cx = open(&format!("{DERIVATION}\nlast words"), cx).await;
    for (text, typed) in [
        ("last words", "\n\nnew"),
        (r"&= \frac{c}{d} \\[4pt]", "\n  &= x \\\\"),
    ] {
        let kept = thing(text, &mut cx);
        let end = cx.buffer_text().find(text).expect("in the note") + text.len();
        insert(end, typed, &mut cx);
        assert_eq!(text_of(&kept, &mut cx), format!("{text}{typed}"));
        let both = place_of(text, &mut cx).union(&place_of(typed.trim(), &mut cx));
        assert_eq!(place(&kept, &mut cx), Some(both), "{text}");

        let start = kept.range.start;
        let editor = cx.editor.clone();
        let again = cx
            .cx
            .update(|_, cx| thing_containing(&editor, start..start, cx));
        let again = again.expect("it is still there");
        assert_eq!(text_of(&again, &mut cx), text);
    }
}

#[gpui::test]
async fn test_a_place_is_known_between_frames(cx: &mut TestAppContext) {
    let mut cx = open("ˇtext\n\n$$ x = y $$\n\n- - -\n\nend", cx).await;
    let formula = place_of("x = y", &mut cx);
    // No frame is drawn between these.
    for _ in 0..3 {
        let found = at(formula.center().y, &mut cx).expect("the formula");
        assert_eq!(found.kind, ThingKind::Formula);
        assert_eq!(place(&found, &mut cx), Some(formula));
    }
    // And the next one starts from nothing.
    set_note("ˇtext", &mut cx);
    cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        assert_eq!(addon.places.lock().block_counts(), (0, 0));
    });
}

/// Notes where a thing is while the frame is drawn.
struct Follower {
    thing: Thing,
    seen: RefCell<Vec<Option<Bounds<Pixels>>>>,
}

impl PageLayer for Follower {
    fn draw(
        &self,
        _: &TextOverlayContext,
        editor: &Entity<Editor>,
        _: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        self.seen
            .borrow_mut()
            .push(bounds_of(editor, &self.thing, cx));
        LayerElements::default()
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        false
    }
}

#[gpui::test]
async fn test_a_layer_is_told_places_of_its_own_frame(cx: &mut TestAppContext) {
    let filler = "more\n\n".repeat(60);
    let mut cx = open(&format!("ˇone\n\ntwo\n\n$$ x = y $$\n\n{filler}"), cx).await;
    for text in ["two", "x = y"] {
        let layer = Rc::new(Follower {
            thing: thing(text, &mut cx),
            seen: RefCell::default(),
        });
        cx.update_editor(|editor, _, cx| {
            set_page_layer(editor, LayerOwner::Voice, Some(layer.clone()), cx)
        });
        draw(&mut cx);
        let before = place(&layer.thing, &mut cx).expect("it is on screen");
        for (rows, moved_by) in [(1., -1.), (0., 0.)] {
            layer.seen.borrow_mut().clear();
            cx.update_editor(|editor, window, cx| {
                editor.set_scroll_position(point(0., rows), window, cx);
            });
            let first_seen = layer.seen.borrow().first().copied().flatten();
            let first_seen = first_seen.expect("the layer was drawn");
            assert_eq!(Some(first_seen), place(&layer.thing, &mut cx));
            assert_near(first_seen.top(), before.top() + px(23.) * moved_by);
        }
    }
}

#[gpui::test]
async fn test_the_nearest_thing_to_forty_percent(cx: &mut TestAppContext) {
    let filler = "more\n\n".repeat(60);
    let mut cx = open(
        &format!("ˇFirst.\n\n\n\n\n---\n\n\n\nSecond.\n\n{filler}"),
        cx,
    )
    .await;
    let [first, second] = ["First.", "Second."].map(|text| place_of(text, &mut cx));
    for (y, text) in [
        (first.top() - px(500.), "First."),
        (first.center().y, "First."),
        (first.bottom() + px(5.), "First."),
        (second.top() - px(5.), "Second."),
    ] {
        let found = nearest(y, &mut cx);
        assert_eq!(read(found, &mut cx), Some((ThingKind::Text, text.into())));
    }

    let page = drawn(&mut cx).bounds();
    let y = page.top() + page.size.height * 0.4;
    let found = nearest(y, &mut cx).expect("a thing");
    let bounds = place(&found, &mut cx).expect("it is on screen");
    assert!((bounds.top() - y).abs() < px(40.));

    set_note(DERIVATION, &mut cx);
    let row = place_of(r"\frac{c}{d}", &mut cx);
    let found = nearest(row.center().y, &mut cx).expect("the derivation");
    assert_eq!(found.kind, ThingKind::Formula);
}

#[gpui::test]
async fn test_attention_prefers_the_selected_picture_then_the_table_cell_then_the_cursor(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().expect("a folder");
    let picture = picture(&directory);
    let mut cx = open(
        &format!("ˇtext\n\n{picture}\n\n| a | b |\n| --- | --- |\n| 1 | 2 |"),
        cx,
    )
    .await;
    let kind = |cx: &mut EditorTestContext| attention(cx).map(|thing| thing.kind);
    assert_eq!(kind(&mut cx), Some(ThingKind::Text));

    let editor = cx.editor.clone();
    let cell = cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon
            .applied_blocks
            .iter()
            .find_map(|block| match &block.kind {
                BlockRenderKind::Table(table) => table.cell_at((1, 1)).cloned(),
                _ => None,
            })
            .expect("the table is drawn")
    });
    cx.cx
        .update(|window, cx| start_cell_edit(editor.downgrade(), cell, None, window, cx));
    draw(&mut cx);
    assert_eq!(kind(&mut cx), Some(ThingKind::Table));

    let range = thing(&picture, &mut cx).range;
    cx.update_editor(|editor, _, _| {
        let addon = editor
            .addon_mut::<LivePreviewAddon>()
            .expect("live preview");
        addon.selected_image = Some(range);
    });
    assert_eq!(kind(&mut cx), Some(ThingKind::Picture));

    // Neither is in the note any more.
    set_note("one\n\ntwo\nˇ\n\nthree", &mut cx);
    let found = attention(&mut cx);
    assert_eq!(read(found, &mut cx), Some((ThingKind::Text, "two".into())));
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(SelectionEffects::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(0, 1)..Point::new(2, 1)]);
        });
    });
    draw(&mut cx);
    let found = attention(&mut cx).expect("the selection");
    assert_eq!(text_of(&found, &mut cx), "one\n\ntwo");
}

#[gpui::test]
async fn test_what_a_fold_hides_is_not_drawn(cx: &mut TestAppContext) {
    let mut cx = open(
        "ˇone\n\n## Part\n\nhidden\n\n## Next\n\n%%note%%\n\nend",
        cx,
    )
    .await;
    let hidden = thing("hidden", &mut cx);
    assert!(place(&hidden, &mut cx).is_some());
    let comment = thing("%%note%%", &mut cx);
    assert_eq!(place(&comment, &mut cx), None);
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let start = Point::new(2, 7).to_offset(&snapshot);
        let end = Point::new(5, 0).to_offset(&snapshot);
        editor.fold_ranges(vec![start..end], false, window, cx);
    });
    draw(&mut cx);
    assert_eq!(place(&hidden, &mut cx), None);
    assert!(place(&thing("Part", &mut cx), &mut cx).is_some());
}

#[gpui::test]
async fn test_a_narrow_window_cuts_nothing_off_a_thing(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    cx.simulate_window_resize(cx.window, size(px(300.), px(400.)));
    draw(&mut cx);
    let page = drawn(&mut cx).bounds();
    for text in ["Before", r"\begin{aligned}", "&= e", "After"] {
        let bounds = place_of(text, &mut cx);
        assert!(page.contains(&bounds.origin), "{text}");
        assert!(bounds.right() <= page.right(), "{text}");
    }
}

/// What a note has at each of these texts is what its callout draws there.
fn assert_found_inside(callout: &str, texts: &[(&str, ThingKind)], cx: &mut EditorTestContext) {
    let outer = thing(callout, cx);
    let outer = place(&outer, cx).expect("drawn");
    let mut last_bottom = outer.top();
    for (text, kind) in texts {
        let found = thing(text, cx);
        assert_eq!(found.kind, *kind, "{text}");
        let bounds = place(&found, cx).unwrap_or_else(|| panic!("{text} is not drawn"));
        assert!(
            bounds.top() >= last_bottom - px(1.),
            "{text} is in its order"
        );
        assert!(bounds.bottom() <= outer.bottom() + px(1.), "{text}");
        assert!(bounds.left() >= outer.left(), "{text}");
        assert!(bounds.size.height < outer.size.height, "{text}");
        last_bottom = bounds.bottom();

        let clicked = at(bounds.center().y, cx).expect("a thing");
        let snapshot = cx.update_editor(|editor, _, cx| editor.buffer().read(cx).snapshot(cx));
        assert!(clicked.is_same(&found, &snapshot), "{text}: {clicked:?}");
        let near = nearest(bounds.center().y, cx).expect("a thing");
        assert_eq!(
            place(&near, cx).map(|near| near.contains(&bounds.center())),
            Some(true)
        );
    }
}

#[gpui::test]
async fn test_a_paragraph_in_a_callout_is_found(cx: &mut TestAppContext) {
    use ThingKind::{Heading, Table, Text};
    let callout = "> [!note] Title\n> first line\n> goes on\n>\n> ## Part\n>\n> - item\n>\n> | a |\n> | - |\n> | b |";
    let mut cx = open(&format!("ˇBefore\n\n{callout}\n\nAfter"), cx).await;
    assert_found_inside(
        callout,
        &[
            ("goes", Text),
            ("Part", Heading),
            ("item", Text),
            ("| b", Table),
        ],
        &mut cx,
    );
    let paragraph = thing("first", &mut cx);
    assert_eq!(text_of(&paragraph, &mut cx), "first line\n> goes on");
    // Across two of them, and with the title.
    let across = thing("goes on\n>\n> ## Part\n>\n> - it", &mut cx);
    assert_eq!(across.kind, Text);
    assert!(place(&across, &mut cx).is_some());
    let title = thing("Title", &mut cx);
    assert_eq!(
        read(Some(title.clone()), &mut cx),
        Some((ThingKind::Other, callout.into()))
    );
    let title = place(&title, &mut cx).expect("drawn");
    let clicked = at(title.top() + px(5.), &mut cx);
    assert_eq!(
        read(clicked, &mut cx),
        Some((ThingKind::Other, callout.into()))
    );

    // Opened as text, it is still where it was written.
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(SelectionEffects::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(3, 4)..Point::new(3, 4)]);
        });
    });
    draw(&mut cx);
    let rows = drawn(&mut cx);
    let [first, second] = [3, 4].map(|row| rows.row_bounds(DisplayRow(row)).expect("drawn"));
    assert_near_bounds(
        place(&paragraph, &mut cx).expect("drawn"),
        first.union(&second),
    );
}

#[gpui::test]
async fn test_a_paragraph_in_a_quote_and_in_a_callout_in_a_callout_is_found(
    cx: &mut TestAppContext,
) {
    use ThingKind::Text;
    let quote = "> one\n>\n> two";
    let nested =
        "> [!note] Outer\n> before\n>\n> > [!tip] Inner\n> > deep\n> >\n> > deeper\n>\n> behind";
    let mut cx = open(&format!("ˇtext\n\n{quote}\n\n{nested}\n\nend"), cx).await;
    assert_found_inside(quote, &[("one", Text), ("two", Text)], &mut cx);
    assert_found_inside(
        nested,
        &[
            ("before", Text),
            ("deep\n", Text),
            ("deeper", Text),
            ("behind", Text),
        ],
        &mut cx,
    );
    let inner = thing("Inner", &mut cx);
    assert_eq!(
        read(Some(inner), &mut cx),
        Some((
            ThingKind::Other,
            "> [!tip] Inner\n> > deep\n> >\n> > deeper".into()
        ))
    );
}

#[gpui::test]
async fn test_a_row_of_a_derivation_in_a_callout_is_found(cx: &mut TestAppContext) {
    let derivation = r"$$
\begin{aligned}
a &= b \\
  &= \frac{c}{d} \\
  &= e
\end{aligned}
$$";
    let callout = format!(
        "> [!example] Worked\n> So:\n>\n> {}\n>\n> done",
        derivation.replace('\n', "\n> ")
    );
    let mut cx = open(&format!("ˇBefore\n\n{callout}\n\nAfter"), cx).await;
    assert_found_inside(
        &callout,
        &[
            ("So:", ThingKind::Text),
            ("a &= b", ThingKind::FormulaRow { index: 0 }),
            (r"\frac{c}{d}", ThingKind::FormulaRow { index: 1 }),
            ("&= e", ThingKind::FormulaRow { index: 2 }),
            ("done", ThingKind::Text),
        ],
        &mut cx,
    );
    let whole = thing(r"\begin{aligned}", &mut cx);
    assert_eq!(whole.kind, ThingKind::Formula);
    let whole = place(&whole, &mut cx).expect("drawn");
    let row = place_of(r"\frac{c}{d}", &mut cx);
    assert!(whole.top() < row.top() && row.bottom() < whole.bottom());
    assert_near(whole.right(), row.right());
}

#[gpui::test]
async fn test_a_body_does_not_take_the_places_of_the_page(cx: &mut TestAppContext) {
    let note = "ˇtext\n\n$$ x = y $$\n\n> [!note] One\n> $$ p = q $$\n\n$$ v = w $$\n\n> [!note] Two\n> $$ r = s $$\n\n| a |\n| - |\n| b |";
    let mut cx = open(note, cx).await;
    for _ in 0..3 {
        let mut last_bottom = px(0.);
        for text in ["x = y", "p = q", "v = w", "r = s", "| b |"] {
            let bounds = place_of(text, &mut cx);
            assert!(bounds.top() > last_bottom, "{text}");
            last_bottom = bounds.bottom();
        }
        for title in ["One", "Two"] {
            assert_eq!(thing(title, &mut cx).kind, ThingKind::Other);
            place_of(title, &mut cx);
        }
        draw(&mut cx);
    }
}

#[gpui::test]
async fn test_a_closed_callout_is_one_thing(cx: &mut TestAppContext) {
    let callout = "> [!note]+ Title\n> inside";
    let mut cx = open(&format!("ˇBefore\n\n{callout}\n\nAfter"), cx).await;
    let inside = thing("inside", &mut cx);
    assert_eq!(inside.kind, ThingKind::Text);
    let title = "mdlp-callout-title-Title";
    click_debug_element(&mut cx, title);
    draw(&mut cx);
    assert_eq!(callout_collapse_states(&mut cx), vec![true]);
    assert_eq!(place(&inside, &mut cx), None);
    let closed = thing("inside", &mut cx);
    assert_eq!(
        read(Some(closed.clone()), &mut cx),
        Some((ThingKind::Other, callout.into()))
    );
    assert!(place(&closed, &mut cx).is_some());
}

fn put_cursor(row: u32, column: u32, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(SelectionEffects::default(), window, cx, |selections| {
            let position = Point::new(row, column);
            selections.select_ranges([position..position]);
        });
    });
    draw(cx);
}

#[gpui::test]
async fn test_the_paragraphs_of_a_callout_open_as_text_are_found(cx: &mut TestAppContext) {
    let derivation = "$$\n> \\begin{aligned}\n> a &= b \\\\\n> - c &= d\n> \\end{aligned}\n> $$";
    let callout = format!(
        "> [!note] Title\n> first line\n> goes on\n>\n> {derivation}\n>\n> > [!tip] Inner\n> > deep\n> >\n> > deeper"
    );
    let quote = "> one\n>\n> two";
    let mut cx = open(&format!("ˇBefore\n\n{callout}\n\n{quote}\n\nend"), cx).await;

    let first = "first line\n> goes on";
    // The cursor in its text, on the blank line after it and before the `>`.
    for (row, column) in [(3, 4), (4, 6), (5, 1), (3, 0)] {
        put_cursor(row, column, &mut cx);
        let found = attention(&mut cx);
        let found = read(found, &mut cx);
        assert_eq!(found, Some((ThingKind::Text, first.into())), "{row}");
    }
    let page = drawn(&mut cx);
    let [top, bottom] = [3, 4].map(|row| page.row_bounds(DisplayRow(row)).expect("drawn"));
    assert_near_bounds(place_of("goes", &mut cx), top.union(&bottom));
    let inner = "> [!tip] Inner\n> > deep\n> >\n> > deeper";
    for (row, text) in [(4, first), (8, derivation), (13, inner)] {
        let y = page.row_bounds(DisplayRow(row)).expect("drawn").center().y;
        for found in [at(y, &mut cx), nearest(y, &mut cx)] {
            assert_eq!(
                read(found, &mut cx),
                Some((ThingKind::Text, text.to_string()))
            );
        }
    }
    let across = thing(&format!("goes on\n>\n> {derivation}"), &mut cx);
    assert_eq!(
        text_of(&across, &mut cx),
        format!("{first}\n>\n> {derivation}")
    );
    for text in ["Title", "Title\n> first"] {
        let found = named(text, &mut cx);
        assert_eq!(
            read(found, &mut cx),
            Some((ThingKind::Other, callout.clone()))
        );
    }

    let row = cx.buffer_text().lines().count() as u32 - 3;
    put_cursor(row, 3, &mut cx);
    let found = attention(&mut cx);
    assert_eq!(read(found, &mut cx), Some((ThingKind::Text, "two".into())));
}

#[gpui::test]
async fn test_a_callout_with_only_its_title_on_screen_is_the_nearest(cx: &mut TestAppContext) {
    let mut cx = open("ˇtext", cx).await;
    let page = drawn(&mut cx);
    let line_height = page.row_bounds(DisplayRow(0)).expect("drawn").size.height;
    let last_row = (page.bounds().size.height / line_height).ceil() as usize - 1;
    let callout = "> [!note] Title\n> first\n>\n> second";
    let note = format!("one{}{callout}", "\n".repeat(last_row));
    set_note(&format!("ˇ{note}"), &mut cx);
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            let position = Point::new(last_row as u32 + 1, 3);
            selections.select_ranges([position..position]);
        });
    });
    draw(&mut cx);
    let first = thing("first", &mut cx);
    assert_eq!(first.kind, ThingKind::Text);
    assert_eq!(place(&first, &mut cx), None);
    let found = nearest(page.bounds().bottom(), &mut cx);
    assert_eq!(
        read(found, &mut cx),
        Some((ThingKind::Other, callout.into()))
    );
}

#[gpui::test]
async fn test_a_paragraph_in_a_callout_out_of_sight_is_found(cx: &mut TestAppContext) {
    let filler = "more\n\n".repeat(60);
    let mut cx = open(
        &format!("ˇBefore\n\n{filler}> [!note] Title\n> first\n>\n> second\n\n{filler}end"),
        cx,
    )
    .await;
    let found = thing("second", &mut cx);
    assert_eq!(text_of(&found, &mut cx), "second");
    assert_eq!(place(&found, &mut cx), None);
    cx.update_editor(|editor, window, cx| {
        editor.set_scroll_position(point(0., 118.), window, cx);
    });
    draw(&mut cx);
    let snapshot = cx.update_editor(|editor, _, cx| editor.buffer().read(cx).snapshot(cx));
    assert!(thing("second", &mut cx).is_same(&found, &snapshot));
    let bounds = place(&found, &mut cx).expect("drawn");
    assert!(bounds.top() > place_of("first", &mut cx).bottom());
}

#[gpui::test]
async fn test_an_embed_is_one_thing(cx: &mut TestAppContext) {
    let mut cx = open(
        "ˇBefore\n\n![[#Method]]\n\nAfter\n\n# Method\n\nfirst\n\n$$ x = y $$\n\nlast",
        cx,
    )
    .await;
    let embed = thing("![[#Method]]", &mut cx);
    let bounds = place(&embed, &mut cx).expect("drawn");
    assert!(bounds.size.height > px(80.), "it shows what it embeds");
    for part in [0.1, 0.4, 0.6, 0.9] {
        let y = bounds.top() + bounds.size.height * part;
        for found in [at(y, &mut cx), nearest(y, &mut cx)] {
            assert_eq!(
                read(found, &mut cx),
                Some((ThingKind::Other, "![[#Method]]".into()))
            );
        }
    }
    // What it embeds is where it is written.
    assert!(place_of("first", &mut cx).top() > bounds.bottom());
}

#[gpui::test]
async fn test_a_thing_in_a_callout_is_cut_off_at_the_edge_of_the_page(cx: &mut TestAppContext) {
    let long = "line ".repeat(200);
    let filler = "more\n\n".repeat(60);
    let mut cx = open(&format!("ˇ> [!note] Title\n> {long}\n\n{filler}"), cx).await;
    let set = |scroll: f64, cx: &mut EditorTestContext| {
        cx.update_editor(|editor, window, cx| {
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([Point::new(7, 0)..Point::new(7, 0)]);
            });
            editor.set_scroll_position(point(0., scroll), window, cx);
        });
        draw(cx);
        place_of("line", cx)
    };
    let whole = set(0., &mut cx);
    let part = set(4., &mut cx);
    assert_eq!(part.top(), drawn(&mut cx).bounds().top());
    assert!(part.size.height > px(20.));
    assert!(part.size.height < whole.size.height - px(20.));
}

#[gpui::test]
async fn test_a_paragraph_in_a_quarto_callout_is_found(cx: &mut TestAppContext) {
    let note = "before\n\n::: {.callout-tip}\n\n## Title\n\nfirst\n\nsecond\n:::\n\nafter\n";
    let (editor, _fs, cx) =
        markdown_vault_test_context(cx, &[("Paper.qmd", note)], "Paper.qmd").await;
    assert_eq!(callout_body_editors(&editor, cx).len(), 1);
    let check = |cx: &mut App| {
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let mut last_bottom = px(0.);
        for text in ["first", "second"] {
            let start = note.find(text).expect("in the note");
            let range = snapshot.anchor_before(MultiBufferOffset(start))
                ..snapshot.anchor_after(MultiBufferOffset(start + text.len()));
            let found = thing_containing(&editor, range, cx).expect("a thing");
            assert_eq!(found.kind, ThingKind::Text);
            assert_eq!(found.range.start.to_offset(&snapshot).0, start);
            let bounds = bounds_of(&editor, &found, cx).expect("drawn");
            assert!(bounds.top() > last_bottom);
            last_bottom = bounds.bottom();
            let clicked = thing_at(&editor, bounds.center(), cx).expect("a thing");
            assert!(clicked.is_same(&found, &snapshot));
        }
    };
    cx.update(|_, cx| check(cx));

    // And while it is open as text.
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(6, 1)..Point::new(6, 1)]);
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        check(cx);
    });
    let addon_has_widget = editor.read_with(cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        !addon.applied_blocks.is_empty()
    });
    assert!(!addon_has_widget, "it is open");
}

const PAGE: &str = indoc::indoc! {r"
    ˇ## Heading

    Before

    $$
    \begin{aligned}
    a &= b \\
      &= c + d
    \end{aligned}
    $$

    - item

    > [!note] Remember
    > The rod is long.
    >
    > The plate is wide.

    After
"};

#[gpui::test]
async fn test_things_are_found_on_a_page(cx: &mut TestAppContext) {
    let mut cx = open(PAGE, cx).await;
    cx.cx.simulate_resize(size(px(1400.), px(1200.)));
    press(&mut cx, ToggleReadingMode);
    let page = drawn(&mut cx);
    let (column, line_height) = cx.update(|_, cx| {
        let measures = Measures::new(cx);
        (measures.column_width(), measures.line_height())
    });
    assert!(page.text_left() > page.bounds().left() + px(100.));

    // A line has its own height, without the room that a page has around it.
    for text in ["Before", "item", "After"] {
        let bounds = place_of(text, &mut cx);
        assert_near(bounds.size.height, line_height);
        assert!(bounds.left() >= page.text_left());
        let found = at(bounds.center().y, &mut cx).expect("it is there");
        assert_eq!(text_of(&found, &mut cx).trim_start_matches("- "), text);
    }
    let start = cx.update_editor(|editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let offset = map.buffer_snapshot().text().find("Before").expect("it");
        let position = map
            .buffer_snapshot()
            .anchor_after(MultiBufferOffset(offset));
        editor.window_y_of_text(position, &map, window, cx)
    });
    let start = start.expect("the note is drawn").start;
    assert_near(place_of("Before", &mut cx).top(), start);

    let rows = [place_of("a &= b", &mut cx), place_of("&= c + d", &mut cx)];
    assert!(rows[0].bottom() < rows[1].bottom());
    for (index, row) in rows.into_iter().enumerate() {
        assert!(row.left() > page.text_left() && row.right() < page.text_left() + column);
        let found = at(row.center().y, &mut cx).expect("the row");
        assert_eq!(found.kind, ThingKind::FormulaRow { index });
    }
    let plate = place_of("The plate", &mut cx);
    assert!(plate.left() > page.text_left());
    let found = at(plate.center().y, &mut cx);
    assert_eq!(
        read(found, &mut cx),
        Some((ThingKind::Text, "The plate is wide.".into()))
    );
}

#[gpui::test]
async fn test_on_a_page_only_what_is_selected_has_the_attention(cx: &mut TestAppContext) {
    let mut cx = open(PAGE, cx).await;
    cx.cx.simulate_resize(size(px(1400.), px(1200.)));
    draw(&mut cx);
    assert!(attention(&mut cx).is_some(), "the cursor is there");
    press(&mut cx, ToggleReadingMode);
    assert!(attention(&mut cx).is_none(), "nobody sees the cursor");

    for text in ["Before", "The rod is long."] {
        let row = place_of(text, &mut cx);
        let start = point(row.left() + px(1.), row.center().y);
        let end = point(row.right() + px(20.), row.center().y);
        let none = Modifiers::none();
        cx.cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.cx
            .simulate_mouse_move(end, Some(MouseButton::Left), none);
        cx.cx.simulate_mouse_up(end, MouseButton::Left, none);
        draw(&mut cx);
        let selected = attention(&mut cx);
        assert_eq!(
            read(selected, &mut cx),
            Some((ThingKind::Text, text.to_string()))
        );
        let selected = cx.update_editor(|editor, _, cx| {
            let range = selected_on_page(editor, cx)?;
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            Some(snapshot.text_for_range(range).collect::<String>())
        });
        assert_eq!(selected.as_deref(), Some(text));
    }
}

#[gpui::test]
async fn test_the_formulas_of_a_page_are_told_with_the_paper_under_them(cx: &mut TestAppContext) {
    let note = indoc::indoc! {r"
        Beforeˇ

        $$
        \begin{aligned}
        a &= b \\
          &= c
        \end{aligned}
        $$

        > [!note] Remember
        > $$d = e$$

        After

        $$f = g$$
    "};
    let mut cx = open(note, cx).await;
    cx.cx.simulate_resize(size(px(1400.), px(1200.)));
    press(&mut cx, ToggleReadingMode);
    draw(&mut cx);
    let editor = cx.editor.clone();
    let (formulas, boxes) = cx
        .cx
        .update(|_, cx| (formulas_on_page(&editor, cx), tinted_boxes(&editor, cx)));

    // In the order of the note, the one in the box between the two others.
    let [plain, boxed, last] = formulas.as_slice() else {
        panic!("three formulas, not {formulas:?}");
    };
    assert_eq!(last.source.trim(), "f = g");
    let [callout] = boxes.as_slice() else {
        panic!("one box, not {boxes:?}");
    };
    assert_eq!(plain.rows.len(), 2);
    assert_eq!(plain.rows_shown, 2);
    assert!(plain.source.contains(r"a &= b"));
    assert_eq!(boxed.source.trim(), "d = e");
    assert_eq!(boxed.paper, callout.color);
    assert_ne!(plain.paper, boxed.paper);
    assert!(callout.bounds.contains(&boxed.picture.center()));
    assert!(!callout.bounds.contains(&plain.picture.center()));
    for formula in [plain, boxed] {
        assert!(formula.seen.contains(&formula.picture.center()));
        let range = formula.range.clone();
        let text = cx.update_editor(|editor, _, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            snapshot.text_for_range(range).collect::<String>()
        });
        assert!(text.contains(formula.source.trim().lines().next().unwrap_or_default()));
    }
}

#[gpui::test]
async fn test_words_are_told_where_they_were_drawn(cx: &mut TestAppContext) {
    let mut cx = open(
        "ˇThe first *second* third.\n\n> [!note] Title\n> Words in a box.\n",
        &mut *cx,
    )
    .await;
    press(&mut cx, ToggleReadingMode);
    let words = |text: &str, cx: &mut EditorTestContext| {
        let range = cx.update_editor(|editor, _, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let start = snapshot.text().find(text).expect("it is in the note");
            snapshot.anchor_after(MultiBufferOffset(start))
                ..snapshot.anchor_before(MultiBufferOffset(start + text.len()))
        });
        let editor = cx.editor.clone();
        let mut rows = cx.cx.update(|_, cx| text_on_page(&editor, &range, cx));
        assert_eq!(rows.len(), 1, "{text:?} is on one row");
        rows.remove(0)
    };
    let row = drawn(&mut cx).row_bounds(DisplayRow(0)).expect("drawn");
    let [first, second, third] = ["first", "second", "third"].map(|text| words(text, &mut cx));
    for word in [&first, &second, &third] {
        assert_near(word.words.bounds.top(), row.top());
        assert_near(word.words.bounds.bottom(), row.bottom());
    }
    assert!(first.words.bounds.right() < second.words.bounds.left());
    assert!(second.words.bounds.right() < third.words.bounds.left());

    let inside = words("in a box", &mut cx);
    let paragraph = place_of("Words in a box.", &mut cx);
    assert!(inside.words.bounds.top() >= paragraph.top() - px(1.));
    assert!(inside.words.bounds.bottom() <= paragraph.bottom() + px(1.));
    assert!(inside.words.bounds.left() > paragraph.left());
    assert_ne!(inside.paper, first.paper);
}

#[gpui::test]
async fn test_the_figures_of_a_page_are_the_svg_pictures(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("a folder");
    let figure = directory.path().join("rod.svg");
    std::fs::write(
        &figure,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="80"><path d="M0 0H200V80z"/></svg>"#,
    )
    .expect("the figure can be written");
    let note = format!(
        "Beforeˇ\n\n![rod|300]({})\n\n{}\n\nAfter",
        figure.display(),
        picture(&directory)
    );
    let mut cx = open(&note, cx).await;
    cx.cx.simulate_resize(size(px(1400.), px(1200.)));
    press(&mut cx, ToggleReadingMode);
    draw(&mut cx);
    let editor = cx.editor.clone();
    let figures = cx.cx.update(|_, cx| figures_on_page(&editor, cx));

    // The photo beside it is none.
    let [only] = figures.as_slice() else {
        panic!("one figure, not {figures:?}");
    };
    assert_eq!(only.file.file_name(), figure.file_name());
    assert_near(only.picture.size.width, px(300.));
    assert_near(only.picture.size.height, px(120.));
    assert!(only.seen.contains(&only.picture.center()));
}

struct Beside {
    source: &'static str,
    excerpt: std::cell::OnceCell<crate::PageExcerpt>,
    width: Cell<Pixels>,
    frames: Cell<usize>,
}
impl PageLayer for Beside {
    fn draw(
        &self,
        _: &TextOverlayContext,
        note: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        self.frames.set(self.frames.get() + 1);
        let width = self.width.get();
        let part = self
            .excerpt
            .get_or_init(|| {
                crate::PageExcerpt::prepare(
                    note,
                    std::path::Path::new("course/walls.qmd"),
                    self.source.into(),
                    crate::Excerpt {
                        lit: true,
                        ..Default::default()
                    },
                    width,
                    window,
                    cx,
                )
                .expect("a Markdown note")
            })
            .draw(width, window, cx);
        LayerElements {
            over_page: Some(part.into_any_element()),
            ..Default::default()
        }
    }
    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        false
    }
}

#[gpui::test]
async fn a_page_beside_the_note_keeps_its_wrap_and_gaps(cx: &mut TestAppContext) {
    const SOURCE: &str = "The heat goes straight through the wall, from the fire to the hall. In the brick we begin with the whole balance.\n\n$$x = 1$$\n\nOnly one term is left.\n\n## Heat\n\nA wall\n\n| Wall | Heat |\n| --- | ---: |\n| Stone | 240 |\n\nTake care.\n\n> [!tip] Units\n> Use metres.\n\nEnd.";
    let mut cx = open(&format!("ˇ{SOURCE}"), cx).await;
    cx.cx.simulate_resize(size(px(1000.), px(1400.)));
    press(&mut cx, ToggleReadingMode);
    let width = px(394.);
    cx.update_editor(|editor, _, cx| {
        editor.set_page_column(
            Some(editor::PageColumn {
                width,
                ..editor::PageColumn::FULL
            }),
            cx,
        )
    });
    draw(&mut cx);
    let measure = |note: &Entity<Editor>, cx: &mut EditorTestContext| {
        cx.cx.update(|window, cx| {
            let column = crate::drawn_column(note, window, cx).unwrap();
            let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
            let range = |words: &str| {
                let at = SOURCE.find(words).unwrap();
                snapshot.anchor_after(MultiBufferOffset(at))
                    ..snapshot.anchor_before(MultiBufferOffset(at + words.len()))
            };
            let rows = text_on_page(note, &range(SOURCE.lines().next().unwrap()), cx);
            let top =
                rows[0].words.bounds.top() - note.read(cx).drawn_text().unwrap().bounds().top();
            let widths = rows
                .iter()
                .map(|row| row.words.bounds.size.width)
                .collect::<Vec<_>>();
            let mut bottom = rows.last().unwrap().words.bounds.bottom();
            let gaps = [
                "x = 1",
                "Only one",
                "Heat",
                "A wall",
                "Stone",
                "Take care",
                "Units",
                "End.",
            ]
            .map(|word| {
                let thing = thing_containing(note, range(word), cx).expect(word);
                let bounds = bounds_of(note, &thing, cx).expect(word);
                let gap = bounds.top() - bottom;
                bottom = bounds.bottom();
                gap
            });
            (column.width, widths, gaps, top)
        })
    };
    let plain = measure(&cx.editor.clone(), &mut cx);
    let layer = Rc::new(Beside {
        source: SOURCE,
        excerpt: Default::default(),
        width: Cell::new(width),
        frames: Cell::new(0),
    });
    cx.update_editor(|editor, _, cx| {
        set_page_layer(editor, LayerOwner::Voice, Some(layer.clone()), cx)
    });
    draw(&mut cx);
    let beside = measure(&layer.excerpt.get().unwrap().editor, &mut cx);
    assert_eq!(plain.0, width);
    assert_eq!(beside.0, width);
    assert_eq!(beside.1, plain.1);
    assert_near(
        beside.3,
        cx.cx.update(|_, cx| Measures::new(cx).between_paragraphs()),
    );
    for (a, b) in plain.2.into_iter().zip(beside.2) {
        assert_near(a, b);
    }
}

#[gpui::test]
async fn a_page_beside_the_note_has_its_own_width_and_takes_no_presses(cx: &mut TestAppContext) {
    const SOURCE: &str = "The beam holds\nwith two bolts.\n\n| Wall | Area | Heat |\n| --- | ---: | ---: |\n| Stone | 18 | 240 |\n| Wool | 4 | 35 |\n\n> [!note]+ Heat and area\n> Each row belongs to one wall.\n\n::: {.callout-note}\n## Work\nCheck units.\n:::\n";
    let mut cx = open("ˇOn the page\n\n> [!tip] Keep\n> Hello.", cx).await;
    cx.executor().advance_clock(Duration::from_millis(500));
    let original = place_of("Keep", &mut cx);
    let focus = cx.cx.update(|window, cx| window.focused(cx));
    let layer = Rc::new(Beside {
        source: SOURCE,
        excerpt: Default::default(),
        width: Cell::new(px(320.)),
        frames: Cell::new(0),
    });
    cx.update_editor(|editor, _, cx| {
        set_page_layer(editor, LayerOwner::Voice, Some(layer.clone()), cx)
    });
    draw(&mut cx);
    let body = &layer.excerpt.get().unwrap().editor;
    cx.cx.update(|_, cx| {
        body.update(cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            let text = map.text_chunks(DisplayRow(0)).collect::<String>();
            assert!(text.contains("The beam holds\nwith two bolts."), "{text:?}");
            assert_eq!(
                crate::links::buffer_base_directory(editor, cx),
                Some(std::path::PathBuf::from("course"))
            );
        })
    });
    assert!(cx.cx.debug_bounds("mdlp-callout-title-Work").is_some());
    let at_rest = layer.frames.get();
    cx.executor().advance_clock(Duration::from_millis(300));
    assert_eq!(
        layer.frames.get(),
        at_rest,
        "an idle excerpt should need no more frames"
    );
    let mut previous_width = px(0.);
    for width in [320., 460.] {
        layer.width.set(px(width));
        draw(&mut cx);
        let mut seen = |name| {
            cx.cx
                .debug_bounds(name)
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        let header = seen("mdlp-cell-h-2");
        let value = seen("mdlp-cell-1-2");
        let title = seen("mdlp-callout-title-Heat and area");
        let card = seen("mdlp-callout-Heat and area");
        assert_near(header.left(), value.left());
        assert!(value.bottom() <= title.top());
        assert!(card.size.width > previous_width && card.size.width <= px(width) + px(1.));
        previous_width = card.size.width;
        for at in [value.center(), title.center()] {
            cx.cx.simulate_click(at, Modifiers::none());
            draw(&mut cx);
            assert_eq!(cx.cx.update(|window, cx| window.focused(cx)), focus);
            cx.assert_editor_state("ˇOn the page\n\n> [!tip] Keep\n> Hello.");
            assert_eq!(cx.cx.debug_bounds("mdlp-callout-Heat and area"), Some(card));
            assert_near_bounds(place_of("Keep", &mut cx), original);
            assert!(
                !cx.cx.update(|window, cx| crate::reading::is_window_reading(
                    window.window_handle().window_id(),
                    cx
                ))
            );
        }
    }
}
