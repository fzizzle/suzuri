//! A row that nothing is noted about, and the words that a row has without a move.

use std::{cell::RefCell, rc::Rc};

use markdown_live_preview::{RowLine, Thing, bounds_of};
use pretty_assertions::assert_eq;

use super::*;

impl Desk<'_> {
    fn is_shown(&mut self, what: &'static str) -> bool {
        self.cx.debug_bounds(what).is_some()
    }

    /// Whether it is said that nothing is noted, and whether the agent is offered.
    pub(super) fn nothing(&mut self) -> (bool, bool) {
        self.draw();
        (self.is_shown("study-nothing"), self.is_shown("study-ask"))
    }

    /// Takes down the rows that the agent is to be asked about.
    pub(super) fn hear(&mut self) -> Rc<RefCell<Vec<Thing>>> {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let heard = asked.clone();
        self.cx.update(|_, cx| {
            let hear = move |_: &Entity<Editor>, row, _: &mut gpui::Window, _: &mut gpui::App| {
                heard.borrow_mut().push(row);
            };
            crate::on_ask_row(cx, Rc::new(hear));
        });
        asked
    }

    fn scroll_past_the_first_row(&mut self) {
        let first = self.rows()[0];
        let editor = self.editor.clone();
        self.cx.update(|window, cx| {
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
        self.wait(1000);
    }
}

#[gpui::test]
async fn a_row_without_anything_says_so(cx: &mut TestAppContext) {
    says_so(Some(STUDY), cx).await;
}

#[gpui::test]
async fn a_row_of_a_note_without_a_second_file_says_so(cx: &mut TestAppContext) {
    says_so(None, cx).await;
}

async fn says_so(study: Option<&str>, cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), study).await;
    for (width, can_ask) in [(1300., false), (1300., true), (560., true)] {
        let said = format!("{width}, can ask: {can_ask}");
        if can_ask {
            desk.hear();
        }
        desk.cx.simulate_resize(size(px(width), px(700.)));
        desk.wait(300);
        desk.choose(0);
        desk.down("space", false);
        desk.wait(150);
        assert_eq!(desk.nothing(), (false, false), "it may be a tap: {said}");
        desk.wait(400);
        assert_eq!(desk.nothing(), (true, can_ask), "{said}");
        let line = desk.cx.debug_bounds("study-nothing").expect("it is said");
        let row = desk.rows()[0];
        if width > 1000. {
            assert!(
                line.left() > row.right() && line.right() <= px(width),
                "{line:?}"
            );
            assert!(
                line.top() < row.bottom() && line.bottom() > row.top(),
                "{line:?}"
            );
        } else {
            assert!(
                line.top() > row.bottom() && line.bottom() >= px(660.),
                "{line:?}"
            );
        }
        let note = desk.note();
        let held = desk.cx.read(|cx| note.read(cx).row_line());
        assert_eq!(held, RowLine::Held, "the row stays the one that is meant");
        assert!(desk.drawn().is_empty(), "the page is not dimmed");
        desk.up("space");
        desk.wait(400);
        assert_eq!(
            desk.nothing(),
            (false, false),
            "it goes with the key: {said}"
        );
        assert_eq!(desk.scrolled(), 0.);
        let has_layer = desk.editor.read_with(desk.cx, |editor, _| {
            markdown_live_preview::has_page_layer(editor, markdown_live_preview::LayerOwner::Study)
        });
        assert!(!has_layer, "and nothing is left of it");
    }

    // Escape sends it away before it lets go of the row, and Enter does nothing then.
    let asked = desk.hear();
    desk.look();
    desk.press("escape");
    desk.wait(400);
    assert_eq!(desk.nothing(), (false, false));
    assert_eq!(desk.chosen().as_deref(), Some("u + a &= b"));
    desk.press("enter");
    desk.up("space");
    desk.wait(400);
    assert_eq!(asked.borrow().len(), 0);

    // A line of text has no row above it.
    desk.keep_from_view(Keeping::Exam);
    desk.look();
    assert_eq!(
        desk.nothing(),
        (false, false),
        "nothing is said during an exam"
    );
    desk.press("enter");
    desk.up("space");
    desk.wait(400);
    assert_eq!(asked.borrow().len(), 0);
}

#[gpui::test]
async fn what_opens_during_the_line_takes_it_away(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), None).await;
    let asked = desk.hear();
    desk.choose(0);
    desk.look();
    assert_eq!(desk.nothing(), (true, true));
    desk.keep_from_view(Keeping::Covers);
    desk.wait(400);
    assert_eq!(desk.nothing(), (false, false));
    desk.press("enter");
    desk.up("space");
    desk.wait(400);
    assert_eq!(asked.borrow().len(), 0, "and Enter asks nobody");
}

#[gpui::test]
async fn enter_hands_the_row_to_the_hook(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    let asked = desk.hear();
    // The chosen row, wherever the pointer is.
    desk.choose(0);
    desk.point_at(2);
    desk.look();
    desk.point_at(1);
    desk.press("enter");
    desk.wait(100);
    let rows = asked.borrow().clone();
    let [row] = rows.as_slice() else {
        panic!("{rows:?}");
    };
    let editor = desk.editor.clone();
    let bounds = desk.cx.update(|_, cx| bounds_of(&editor, row, cx));
    let first = desk.rows()[0];
    assert!(
        bounds.is_some_and(|row| first.contains(&row.center())),
        "{bounds:?}"
    );
    assert_eq!(
        desk.nothing(),
        (false, false),
        "the question has the place at once"
    );
    desk.press("enter");
    assert_eq!(asked.borrow().len(), 1, "once");
    desk.up("space");
    desk.wait(1000);
    assert_eq!(desk.scrolled(), 0.);

    // Of a row that has something to show nobody is asked.
    desk.choose(1);
    desk.look();
    desk.press("enter");
    desk.up("space");
    desk.wait(400);
    assert_eq!(desk.step(), Some(0), "the look stays");
    assert_eq!(asked.borrow().len(), 1);
}

#[gpui::test]
async fn a_step_from_a_row_that_is_off_the_page_says_that(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    let asked = desk.hear();
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.wait(300);
    desk.choose(1);
    desk.scroll_past_the_first_row();
    desk.look();
    assert_eq!(desk.nothing(), (true, false), "without the offer");
    assert_eq!((desk.step(), desk.unknown_held()), (None, 0));
    desk.press("enter");
    desk.up("space");
    desk.wait(400);
    assert_eq!(asked.borrow().len(), 0);
}

const LED: &str = r"# Spring

$$
k u = F
$$

Step 1, solve it. Divide by $k$:

$$
\begin{aligned}
u &= F / k \\
u &= 3
\end{aligned}
$$

That is all.
";

#[gpui::test]
async fn space_lights_the_words_and_moves_nothing(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(LED), Some(r#"{"study": 1}"#)).await;
    let asked = desk.hear();
    for width in [1300., 560.] {
        desk.cx.simulate_resize(size(px(width), px(700.)));
        desk.wait(300);
        let formulas = [desk.formula(0), desk.formula(1)];
        let words = desk.words("Divide by")[0];
        // The first of the two rows.
        let first = formulas[1].top() + formulas[1].size.height / 4.;
        desk.click(formulas[1].center().x, first);
        desk.wait(1000);
        desk.down("space", false);
        desk.wait(200);
        desk.wait(600);
        // On both sides of the formula in it.
        let lit = desk.lit();
        assert_eq!(
            (lit.len(), lit[0]),
            (2, words),
            "{width}: only the last sentence"
        );
        assert!(lit[1].left() > words.right() && lit[1].top() == words.top());
        assert_eq!(desk.nothing(), (false, false));
        assert_eq!(desk.reason(), None, "it is not said twice");
        assert!(desk.signs().is_empty(), "no formula moves");
        assert_eq!([desk.formula(0), desk.formula(1)], formulas);
        let other = point(formulas[0].center().x, formulas[0].center().y);
        assert!(desk.seen_through(other) < 0.6, "the page is dimmed");
        desk.up("space");
        desk.wait(400);
        assert!(desk.is_clear());

        // They say nothing of the second row.
        let second = formulas[1].bottom() - formulas[1].size.height / 4.;
        desk.click(formulas[1].center().x, second);
        desk.wait(1000);
        desk.look();
        assert_eq!((desk.lit(), desk.nothing()), (vec![], (true, true)));
        desk.up("space");
        desk.wait(400);
    }
    assert_eq!(asked.borrow().len(), 0);
}

#[gpui::test]
async fn a_row_with_words_of_its_own_is_not_unknown(cx: &mut TestAppContext) {
    let note = NOTE.replace("u &= b - a", "u &= b - a && \\text{take it across}");
    let mut desk = Desk::open(cx, &long(&note), Some(r#"{"study": 1}"#)).await;
    desk.choose(1);
    desk.look();
    assert_eq!(desk.unknown_held(), 0);
    assert_eq!(desk.nothing(), (false, false));
    assert_eq!(desk.reason(), None, "it is not said twice");
    assert!(!desk.drawn().is_empty(), "the others are dimmed");
    desk.up("space");
    desk.wait(400);
    assert!(desk.is_clear());
}

fn kept_reason(list: &[&str]) -> String {
    let row = r"u &= b - a";
    let asked = json!([{"row": row, "says": "$a$ was taken off both sides.", "by": "agent", "on": "2024-12-25"}]);
    json!({"study": 1, "list": list, "asked": asked}).to_string()
}

#[gpui::test]
async fn a_kept_reason_is_said_beside_its_row(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(NOTE), Some(&kept_reason(&[]))).await;
    for width in [1300., 560.] {
        desk.cx.simulate_resize(size(px(width), px(700.)));
        desk.wait(300);
        desk.choose(1);
        desk.look();
        let reason = desk.reason().expect("it is said");
        assert!(desk.is_shown("study-by-agent"), "with whose word it is");
        let row = desk.rows()[1];
        assert!(!reason.intersects(&row), "{reason:?} {row:?}");
        assert_eq!(width > 1000., reason.left() > row.right());
        desk.up("space");
        desk.wait(400);
        assert!(desk.is_clear());
    }
}

/// The names take the room under the row, so that a reason goes to the foot of a narrow window.
#[gpui::test]
async fn a_kept_reason_comes_with_the_names(cx: &mut TestAppContext) {
    let study = kept_reason(&["u  the height"]);
    let mut desk = Desk::open(cx, &long(NOTE), Some(&study)).await;
    for width in [1300., 560.] {
        desk.cx.simulate_resize(size(px(width), px(700.)));
        desk.wait(300);
        desk.choose(1);
        desk.look();
        let names = desk.named_at();
        assert_eq!(names.len(), 1);
        assert!(desk.is_shown("study-by-agent"), "{width}");
        let line = desk.cx.debug_bounds("study-by-agent").expect("a line");
        assert!(!line.intersects(&names[0]));
        assert_eq!(width < 1000., desk.reason().is_none());
        desk.up("space");
        desk.wait(400);
    }
}

#[gpui::test]
async fn a_kept_sign_is_among_the_names(cx: &mut TestAppContext) {
    let study = |row: &str, list: &[&str]| {
        let asked =
            json!([{"sign": "a", "row": row, "says": "What it is lifted by.", "by": "agent"}]);
        json!({"study": 1, "list": list, "asked": asked}).to_string()
    };
    let list = ["c  a factor", "u  the height", "b  the whole"];
    let of = |study: String, cx: &mut TestAppContext| {
        let mut cx = cx.clone();
        async move {
            let mut desk = Desk::open(&mut cx, &long(NOTE), Some(&study)).await;
            desk.choose(1);
            desk.look();
            desk.named_in()
        }
    };
    let alone = json!({"study": 1, "list": list}).to_string();
    let alone = of(alone, cx).await;
    let with = of(study(r"u &= b - a", &list), cx).await;
    assert_eq!((alone.len(), with.len()), (2, 3));
    assert_eq!(with[..2], alone, "the others keep their colours");
    assert!(!alone.contains(&with[2]), "and it has one of its own");
    let gone = of(study(r"u &= b - q", &list), cx).await;
    assert_eq!(gone, alone, "it goes with its row");
    let listed = of(study(r"u &= b - a", &["a  the lift"]), cx).await;
    assert_eq!(listed.len(), 1, "the list has the last word");
}

/// Nearly every formula has words before it, so that Tab would hardly come round.
#[gpui::test]
async fn tab_passes_rows_by_that_have_only_words(cx: &mut TestAppContext) {
    let note = NOTE.replace(
        "Take $a$ across.",
        "And so:\n\n$$\nc = d\n$$\n\nTake $a$ across.",
    );
    let study = json!({"study": 1, "list": ["u  the height"]}).to_string();
    let mut desk = Desk::open(cx, &long(&note), Some(&study)).await;
    desk.choose(2);
    desk.look();
    let names = desk.named_at();
    assert!(!names.is_empty());
    desk.press("tab");
    desk.press("tab");
    desk.wait(1000);
    assert_eq!(desk.lit(), [], "it does not go on to them");
    desk.up("space");
    desk.wait(400);
    let formula = desk.formula(1);
    desk.click(formula.center().x, formula.center().y);
    desk.wait(1000);
    desk.look();
    assert_eq!(
        desk.lit(),
        desk.words("And so:"),
        "where Space does show them"
    );
    desk.up("space");
}

/// A row of struck terms that nobody has given reasons, with a second file and without one.
#[gpui::test]
async fn a_struck_row_without_reasons_says_so(cx: &mut TestAppContext) {
    says_that_nothing_is_noted(cx, None).await;
}

#[gpui::test]
async fn a_struck_row_of_a_note_with_a_study_says_so(cx: &mut TestAppContext) {
    says_that_nothing_is_noted(cx, Some(r#"{"study": 1}"#)).await;
}

async fn says_that_nothing_is_noted(cx: &mut TestAppContext, study: Option<&str>) {
    let struck = r"c \cancelto{(1)}{\frac{T}{t}} + \cancelto{\text{cont.}}{u T} = k T + \cancel{p}";
    let note = format!("# Wall\n\nOnly one term is left.\n\n$$\n{struck}\n$$\n\nSo it is.\n");
    let mut desk = Desk::open(cx, &long(&note), study).await;
    desk.hear();
    let formula = desk.formula(0);
    desk.click(formula.center().x, formula.center().y);
    desk.wait(1000);
    desk.look();
    assert_eq!(desk.nothing(), (true, true));
    desk.up("space");
    desk.wait(400);
    // The pointer alone is enough.
    desk.press("escape");
    desk.point_at_formula(0);
    desk.look();
    assert_eq!(desk.nothing(), (true, true), "pointed at");
    desk.up("space");
}

/// Where a page is set like a book the words stand beside the formula.
#[gpui::test]
async fn words_beside_a_formula_light_up(cx: &mut TestAppContext) {
    let note = TANK.replace(
        "**Step 2.** Put in what each of the two is.",
        "**Step 2, fill it in.** Put in what each of the two is:",
    );
    let mut desk = Desk::open(cx, &note, Some(r#"{"study": 1, "list": []}"#)).await;
    desk.cx.simulate_resize(size(px(1000.), px(700.)));
    desk.set_like_a_book(true);
    desk.wait(300);
    let formula = desk.formula(1);
    desk.click(formula.center().x, formula.top() + formula.size.height / 4.);
    desk.wait(1000);
    desk.look();
    let words = desk.words("Put in")[0];
    assert!(words.left() > formula.right(), "{words:?} {formula:?}");
    let lit = desk.lit();
    let (first, end) = (words.origin, words.right());
    assert!(
        lit.iter()
            .any(|line| line.origin == first && line.right() >= end),
        "{lit:?} {words:?}"
    );
    assert_eq!((desk.nothing(), desk.reason()), ((false, false), None));
    desk.up("space");
}
