use markdown_live_preview::{RowLine, chosen_row};
use pretty_assertions::assert_eq;

use super::*;

impl Desk<'_> {
    /// Chooses a row of the first formula with a click.
    pub(super) fn choose(&mut self, row: usize) {
        let at = self.rows()[row].center();
        self.click(at.x, at.y);
        self.wait(1000);
    }

    /// What the chosen row says.
    pub(super) fn chosen(&mut self) -> Option<String> {
        let editor = self.editor.clone();
        self.cx.read(|cx| {
            let editor = editor.read(cx);
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let row = chosen_row(editor)?;
            let text = snapshot
                .text_for_range(row.range.clone())
                .collect::<String>();
            Some(text.trim().trim_end_matches(r"\\").trim_end().to_string())
        })
    }

    fn assert_chosen(&mut self, text: Option<&str>) {
        assert_eq!(self.chosen().as_deref(), text);
    }

    pub(super) fn unknown_held(&mut self) -> usize {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).unknown_held)
    }

    fn row_line(&mut self) -> RowLine {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).row_line())
    }
}

const FIRST: &str = "u + a &= b";
const SECOND: &str = "u &= b - a";
const THIRD: &str = "u c &= (b - a) c";

#[gpui::test]
async fn the_look_is_at_the_chosen_row_wherever_the_pointer_is(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.choose(1);
    desk.assert_chosen(Some(SECOND));
    desk.point_at(2);
    desk.look();
    assert_eq!(desk.step(), Some(0), "the move that ends in the second row");
    desk.up("space");
    // Also while that fades, and the arrows have gone on.
    desk.wait(50);
    desk.press("down");
    desk.assert_chosen(Some(THIRD));
    desk.look();
    assert_eq!(desk.step(), Some(1));
    desk.up("space");
    desk.wait(300);
    // A tap turns the page as ever.
    desk.press("space");
    desk.wait(1000);
    assert_eq!(desk.step(), None);
    assert!(desk.scrolled() > 0.);
}

#[gpui::test]
async fn a_row_with_nothing_known_shows_no_neighbour(cx: &mut TestAppContext) {
    nothing_is_known(Some(STUDY), cx).await;
}

#[gpui::test]
async fn without_a_second_file_a_held_key_turns_no_page_either(cx: &mut TestAppContext) {
    nothing_is_known(None, cx).await;
}

async fn nothing_is_known(study: Option<&str>, cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), study).await;
    for is_chosen in [false, true] {
        let before = desk.unknown_held();
        if is_chosen {
            desk.choose(0);
            desk.assert_chosen(Some(FIRST));
        } else {
            desk.point_at(0);
        }
        desk.down("space", false);
        desk.wait(150);
        assert_eq!(desk.unknown_held(), before);
        desk.wait(50);
        for _ in 0..3 {
            desk.down("space", true);
            desk.wait(300);
        }
        assert_eq!(desk.unknown_held(), before + 1, "chosen: {is_chosen}");
        desk.up("space");
        desk.wait(1000);
        assert_eq!((desk.step(), desk.scrolled()), (None, 0.));
        assert!(desk.drawn().is_empty());
    }

    desk.down("space", false);
    desk.wait(50);
    assert_eq!(desk.scrolled(), 0., "until it is let go nobody can tell");
    desk.up("space");
    desk.wait(1000);
    assert!(desk.scrolled() > 0., "a tap turns the page");
    assert_eq!(desk.unknown_held(), 2);
}

/// Something is known of the second row, but the row it comes from is out of sight.
#[gpui::test]
async fn a_row_whose_step_cannot_be_shown_is_not_called_unknown(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.choose(1);
    let first = desk.rows()[0];
    let editor = desk.editor.clone();
    desk.cx.update(|window, cx| {
        let top = page_in_sight(&editor, cx).map_or(px(0.), |page| page.top());
        editor.update(cx, |editor, cx| {
            let line = editor
                .style(cx)
                .text
                .line_height_in_pixels(window.rem_size());
            let lines = f64::from((first.center().y - top) / line);
            editor.set_scroll_position(point(0., lines), window, cx);
        })
    });
    desk.wait(1000);
    desk.assert_chosen(Some(SECOND));
    let scrolled = desk.scrolled();
    assert!(scrolled > 0.);
    desk.look();
    assert_eq!((desk.step(), desk.unknown_held()), (None, 0));
    desk.up("space");
    desk.wait(1000);
    assert_eq!(desk.scrolled(), scrolled);
}

#[gpui::test]
async fn tab_takes_the_line_along(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.choose(1);
    desk.look();
    desk.press("tab");
    desk.wait(1000);
    assert_eq!(desk.step(), Some(1));
    desk.up("space");
    desk.wait(300);
    desk.assert_chosen(Some(THIRD));
    assert_eq!((desk.step(), desk.scrolled()), (None, 0.));
    // The next look is at that row then.
    desk.look();
    assert_eq!(desk.step(), Some(1));
    desk.up("space");
    desk.wait(300);

    // Nobody has chosen anything: Tab does not either.
    desk.press("escape");
    desk.assert_chosen(None);
    desk.point_at(1);
    desk.look();
    desk.press("tab");
    desk.wait(1000);
    assert_eq!(desk.step(), Some(1));
    desk.up("space");
    desk.wait(300);
    desk.assert_chosen(None);
}

#[gpui::test]
async fn the_line_is_away_during_a_look_and_back_after(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.choose(1);
    assert_eq!(desk.row_line(), RowLine::Free);
    desk.down("space", false);
    desk.wait(100);
    assert_eq!(desk.row_line(), RowLine::Free, "it may still be a tap");
    desk.wait(100);
    assert_eq!(desk.row_line(), RowLine::Hidden);
    desk.press("enter");
    desk.up("space");
    desk.wait(300);
    assert_eq!(desk.row_line(), RowLine::Hidden, "the look stays");
    desk.press("space");
    assert_eq!(desk.row_line(), RowLine::Free);
    desk.wait(300);
    desk.assert_chosen(Some(SECOND));
}

#[gpui::test]
async fn escape_closes_the_look_before_it_lets_go(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.choose(1);
    desk.look();
    desk.press("escape");
    desk.wait(300);
    assert_eq!(desk.step(), None);
    desk.assert_chosen(Some(SECOND));
    desk.up("space");
    desk.press("escape");
    desk.assert_chosen(None);
}

#[gpui::test]
async fn with_nothing_chosen_or_pointed_at_it_is_as_before(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, NOTE, Some(STUDY)).await;
    // The formula is above the middle of the page.
    desk.look();
    assert_eq!(desk.step(), Some(1));
    desk.up("space");
    desk.wait(300);
    desk.assert_chosen(None);
    desk.point_at(0);
    desk.press("shift-space");
    desk.wait(1000);
    // The pointer has not moved since that key.
    desk.look();
    assert_eq!(desk.step(), Some(1));
    assert_eq!(desk.unknown_held(), 0);
}

/// Set like a book, the words of a step and its formula look like one row, and are one.
#[gpui::test]
async fn the_words_of_a_step_mean_its_formula(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, names::CUT, Some(names::CUT_NAMES)).await;
    desk.cx.simulate_resize(size(px(1000.), px(900.)));
    desk.look_at(1);
    let formula = desk.names().map(|(formula, ..)| formula);
    assert!(formula.is_some());
    desk.look_away();
    for is_book in [true, false] {
        desk.set_like_a_book(is_book);
        desk.wait(300);
        let words = desk.words("Take moments about")[0];
        desk.click(words.center().x, words.center().y);
        desk.wait(1000);
        let chosen = desk.chosen().expect("the words are chosen");
        assert!(chosen.contains("Take moments about"), "{chosen}");
        let before = desk.unknown_held();
        desk.look();
        assert_eq!(
            desk.names().map(|(formula, ..)| formula),
            formula.filter(|_| is_book)
        );
        assert_eq!(desk.unknown_held(), before + usize::from(!is_book));
        desk.up("space");
        desk.wait(1000);
        assert_eq!(desk.chosen(), Some(chosen), "the choice stays where it is");
        desk.press("escape");
        desk.wait(300);
    }
}

/// The words that are covered must say what the sign is. That they have a word in common with the
/// list is nothing: the row is there, and its names are what one needs to work with the sheet.
#[gpui::test]
async fn a_row_over_the_sheet_keeps_its_names(cx: &mut TestAppContext) {
    let source = "The first line.\n\n$$\nF = m a\n$$\n\nNow stop it.\n\nA massive wheel turns, \
                  and the push grows with $t$. The mass of a gate is not asked.\n\n\
                  Here $a$ is how fast it speeds up.\n";
    let list = r#"{"study": 1, "list": ["F  push", "m  mass", "a  how fast it speeds up"]}"#;
    let mut desk = Desk::open(cx, &long(source), Some(list)).await;
    desk.point_at_formula(0);
    desk.look();
    assert_eq!(desk.names().map(|(.., things)| things), Some(3));
    desk.up("space");
    desk.wait(500);
    let editor = desk.editor.clone();
    let from = source.find("Now stop").expect("the text") + "Now stop it.".len();
    editor.update_in(desk.cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        lay_sheet(
            editor,
            snapshot.anchor_before(MultiBufferOffset(from)),
            window,
            cx,
        );
    });
    desk.wait(500);
    desk.point_at_formula(0);
    desk.look();
    assert_eq!(
        desk.names().map(|(.., things)| things),
        Some(2),
        "only what a is stands under the sheet"
    );
}

/// The words of a step can be over the sheet while its formula, beside them, is under it.
#[gpui::test]
async fn the_words_of_a_step_say_nothing_of_a_covered_formula(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, names::CUT, Some(names::CUT_NAMES)).await;
    desk.cx.simulate_resize(size(px(1000.), px(900.)));
    desk.set_like_a_book(true);
    desk.wait(300);
    let words = desk.words("Take moments about")[0];
    desk.click(words.center().x, words.center().y);
    desk.wait(500);
    desk.cx.dispatch_action(markdown_live_preview::ToggleSheet);
    desk.wait(1000);
    let editor = desk.editor.clone();
    let covered = editor.update(desk.cx, |editor, cx| {
        let point = markdown_live_preview::covered_from(editor, cx)?;
        let text = editor.buffer().read(cx).snapshot(cx).text();
        let row = text.lines().nth(point.row as usize)?;
        Some(row.to_string())
    });
    assert!(
        covered
            .as_deref()
            .is_some_and(|row| row == "$$" || row.starts_with("M =")),
        "{covered:?}"
    );
    let words = desk.words("Take moments about")[0];
    desk.click(words.center().x, words.center().y);
    desk.wait(500);
    desk.look();
    assert_eq!(desk.names(), None);
}

/// The pointer and a choice over a book's explanation lead to the same formula.
#[gpui::test]
async fn pointing_to_the_words_of_a_step_shows_its_names(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, names::CUT, Some(names::CUT_NAMES)).await;
    desk.cx.simulate_resize(size(px(1000.), px(900.)));
    desk.set_like_a_book(true);
    desk.wait(300);
    desk.look_at(1);
    let formula = desk.names().expect("the second formula has names").0;
    desk.look_away();
    let at = desk.words("Take moments about")[0].center();
    desk.cx.simulate_mouse_move(at, None, Modifiers::none());
    desk.draw();
    desk.look();
    assert_eq!(desk.names().map(|(at, ..)| at), Some(formula));
    desk.look_away();
    desk.assert_chosen(None);
}
