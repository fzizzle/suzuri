//! What study and a question have in the margin of the same page.

use markdown_live_preview::{LayerOwner, dismiss_page_layer, drawn_beside};
use pretty_assertions::assert_eq;

use super::*;

/// What is kept hangs on the line above the two rows. The reason of the second one goes here.
const PLATES: &str = indoc! {r"
    # Plates

    The lift is taken across, and the answer that was kept to this is a long one.[^sz-ask-1]

    $$
    \begin{aligned}
    u + a &= b \\
    u &= b - a
    \end{aligned}
    $$

    FURTHER DOWN

    [^sz-ask-1]: $u$ is how high the plate stands over the floor of the hall once it has come to rest on both of its feet, and not before that
"};

const REASON_STUDY: &str = r#"{"study": 1, "list": ["u  height of the plate", "a  its lift"], "rows": [
    {"row": "\\begin{aligned} @1{u} + @2{a} &= @3{b}"},
    {"row": "@1{u} &= @3{b} - @2{a} \\end{aligned}", "why": "Both sides lose the same length.", "under": 2}
]}"#;

const LEAN_STUDY: &str = r#"{"study": 1, "list": ["c  what was measured"], "uses": [
    {"from": "M = b P \\tag{1}", "at": [{"at": "We use (1)", "by": "(1)"}]}
]}"#;

fn filler() -> String {
    (0..30)
        .map(|line| format!("More about the arm, line {line}.\n\n"))
        .collect()
}

/// The words of the reason are out of sight, so that it is said beside its row.
fn reason() -> String {
    let below = format!("{}Both sides lose the same length.", filler());
    PLATES.replace("FURTHER DOWN", &below)
}

/// The formula that the last line leans on is far above it.
fn lean() -> String {
    let filler = filler();
    format!(
        "# Plates\n\n$$M = b P \\tag{{1}}$$\n\n{filler}We use (1) here with $c$.[^sz-ask-1]\n\n[^sz-ask-1]: $c$ is what was kept\n"
    )
}

impl Desk<'_> {
    /// Where study says that it has something beside the page.
    fn told(&mut self) -> Vec<Bounds<Pixels>> {
        let note = self.note.clone();
        self.cx
            .read(|cx| drawn_beside(note.read(cx), LayerOwner::Study, cx))
    }

    /// One frame, and no more.
    fn frame(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(16));
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn kept(&mut self) -> Option<Bounds<Pixels>> {
        self.cx.debug_bounds("asked-kept")
    }

    /// Where the second row of the only formula is, or the line that leans on another.
    fn show_the_line(&mut self, is_lean: bool) -> Point<Pixels> {
        if is_lean {
            let kept = (0..20).find_map(|turned| {
                self.note.update_in(self.cx, |note, window, cx| {
                    note.set_scroll_position(point(0., 5. * f64::from(turned)), window, cx);
                });
                self.draw();
                self.kept().filter(|kept| kept.bottom() < px(500.))
            });
            let kept = kept.expect("the answer is kept");
            return point(kept.left() - px(400.), kept.center().y);
        }
        let formula = self.formula();
        point(
            formula.center().x,
            formula.bottom() - formula.size.height / 4.,
        )
    }

    /// Space goes down with the pointer at the line.
    fn look_at(&mut self, line: Point<Pixels>) {
        self.point_at(line + point(px(9.), px(0.)));
        self.point_at(line);
        self.space(true);
    }
}

fn is_over(a: Bounds<Pixels>, others: &[Bounds<Pixels>]) -> bool {
    others.iter().any(|other| other.intersects(&a))
}

/// It goes in the very frame in which study has something there, and is back where it was.
async fn a_kept_answer_makes_way(cx: &mut TestAppContext, note: &str, study: &str, is_lean: bool) {
    let mut desk = Desk::open_with(cx, note, study).await;
    let line = desk.show_the_line(is_lean);
    let kept = desk.kept().expect("the answer is kept");
    assert_eq!(desk.told(), []);

    desk.look_at(line);
    let mut has_met = false;
    for _ in 0..100 {
        desk.frame();
        let told = desk.told();
        has_met |= is_over(kept, &told);
        let shown = desk.kept();
        assert_eq!(shown.is_some(), !is_over(kept, &told), "{told:?} {kept:?}");
        assert!(shown.is_none_or(|shown| shown == kept), "it never moves");
    }
    assert!(has_met, "nothing comes to where the answer is");

    desk.space(false);
    desk.wait(Duration::from_secs(1));
    assert_eq!(desk.told(), []);
    assert_eq!(desk.kept(), Some(kept));
}

#[gpui::test]
async fn a_kept_answer_makes_way_for_a_reason(cx: &mut TestAppContext) {
    a_kept_answer_makes_way(cx, &reason(), REASON_STUDY, false).await;
}

#[gpui::test]
async fn a_kept_answer_makes_way_for_what_a_line_leans_on(cx: &mut TestAppContext) {
    a_kept_answer_makes_way(cx, &lean(), LEAN_STUDY, true).await;
}

/// The key asks beside a look that is open: one that Enter has kept, or, as Enter goes to what a
/// line leans on, one for which Space is still down.
async fn a_question_stands_clear(cx: &mut TestAppContext, note: &str, study: &str, is_lean: bool) {
    let mut desk = Desk::open_with(cx, note, study).await;
    let line = desk.show_the_line(is_lean);
    desk.look_at(line);
    desk.wait(Duration::from_secs(3));
    if !is_lean {
        desk.keys("enter");
        desk.space(false);
        desk.wait(Duration::from_secs(1));
    }
    let told = desk.told();
    assert_eq!(told.len(), 1, "one thing is beside the page: {told:?}");

    desk.keys("?");
    desk.wait(Duration::from_secs(1));
    assert_eq!(desk.told(), told, "the look stays beside the question");
    let question = desk.cx.debug_bounds("asked-question").expect("a question");
    assert!(!is_over(question, &told), "{question:?} on {told:?}");

    desk.keys("enter");
    desk.wait(Duration::from_secs(1));
    assert!(desk.answer().is_some());
    for part in ["asked-question", "asked-answer"] {
        let bounds = desk.cx.debug_bounds(part).expect(part);
        assert!(!is_over(bounds, &told), "{part} {bounds:?} on {told:?}");
    }
    let question = desk.cx.debug_bounds("asked-question");

    // The look goes, and what is read does not jump back for that.
    let note = desk.note.clone();
    let has_gone = desk
        .cx
        .update(|window, cx| dismiss_page_layer(&note, LayerOwner::Study, window, cx));
    assert!(has_gone);
    desk.wait(Duration::from_secs(1));
    assert_eq!(desk.told(), []);
    assert_eq!(desk.cx.debug_bounds("asked-question"), question);
}

#[gpui::test]
async fn a_question_stands_clear_of_a_reason(cx: &mut TestAppContext) {
    a_question_stands_clear(cx, &reason(), REASON_STUDY, false).await;
}

#[gpui::test]
async fn a_question_stands_clear_of_what_a_line_leans_on(cx: &mut TestAppContext) {
    a_question_stands_clear(cx, &lean(), LEAN_STUDY, true).await;
}

/// What is kept has gone by the time at which a reason can be read, and comes again after it.
#[gpui::test]
async fn a_kept_answer_fades_before_a_reason_comes(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, &reason(), REASON_STUDY).await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(false));
    let line = desk.show_the_line(false);
    let asked = desk.asked();
    let clear = |desk: &mut Desk| {
        desk.cx.read(|cx| {
            let now = cx.background_executor().now();
            asked.read(cx).kept[0].clear.at(now)
        })
    };
    desk.look_at(line);
    for _ in 0..30 {
        if desk.told().is_empty() {
            desk.frame();
        }
    }
    let first = clear(&mut desk);
    assert!(first > 0.5, "it does not go at once: {first}");
    // The reason begins 615 milliseconds after the look.
    for _ in 0..8 {
        desk.frame();
    }
    assert_eq!(clear(&mut desk), 0.);
    desk.wait(Duration::from_secs(3));
    assert_eq!(clear(&mut desk), 0.);

    desk.space(false);
    for _ in 0..30 {
        if !desk.told().is_empty() {
            assert_eq!(clear(&mut desk), 0., "not while the reason still goes");
            desk.frame();
        }
    }
    assert_eq!(desk.told(), []);
    desk.wait(Duration::from_secs(1));
    assert_eq!(clear(&mut desk), 1.);
}

/// What is from elsewhere takes the whole page beside its line.
#[gpui::test]
async fn a_kept_answer_makes_way_for_what_is_from_elsewhere(cx: &mut TestAppContext) {
    let note = reason();
    let start = note.find("The lift").expect("the first line");
    let beside = std::rc::Rc::new(Beside {
        line: start..start + 3,
        ..Beside::default()
    });
    cx.update(|cx| {
        suzuri_study::look_elsewhere(cx, move |_, _| {
            Some(std::rc::Rc::new(BesideLine(beside.clone())))
        });
    });
    let mut desk = Desk::open_with(cx, &note, r#"{"study": 1}"#).await;
    let kept = desk.kept();
    assert!(kept.is_some());
    desk.space(true);
    desk.wait(Duration::from_secs(1));
    assert_eq!(desk.kept(), None);
    desk.space(false);
    desk.wait(Duration::from_secs(1));
    assert_eq!(desk.kept(), kept);
}

#[gpui::test]
async fn a_small_page_ends_with_a_whole_line_above_the_answer(cx: &mut TestAppContext) {
    let source = format!("$$x = y$$\n\n{}", "One more line.  \n".repeat(60));
    let mut desk = Desk::open_with(cx, &source, LEVER_NAMES).await;
    desk.cx.simulate_resize(size(px(700.), px(900.)));
    desk.draw();
    let formula = desk.formula();
    desk.click_sign(point(formula.left() + px(4.), formula.center().y));
    let mut cuts = 0;
    for height in [900., 885., 870., 856.] {
        desk.cx.simulate_resize(size(px(700.), px(height)));
        desk.draw();
        let answer = desk.cx.debug_bounds("asked").expect("answer at the foot");
        let note = desk.note.clone();
        if let Some(cut) = desk
            .cx
            .read(|cx| markdown_live_preview::line_cut_at(&note, answer.top(), cx))
        {
            cuts += 1;
            let rest = desk
                .cx
                .debug_bounds("suzuri-rest-of-line")
                .expect("the cut line is covered");
            assert!((rest.top() + cut - answer.top()).abs() <= px(1.));
        }
    }
    assert!(cuts > 0);
    assert_eq!(desk.text(), source);
}

#[gpui::test]
async fn at_the_foot_a_question_replaces_what_a_line_leans_on(cx: &mut TestAppContext) {
    let mut desk = Desk::open_with(cx, &lean(), LEAN_STUDY).await;
    desk.show_the_line(true);
    desk.cx.simulate_resize(size(px(640.), px(900.)));
    desk.wait(Duration::from_secs(1));
    let line = desk.words("We use").center();
    desk.look_at(line);
    desk.wait(Duration::from_secs(3));
    let card = desk.told();
    assert_eq!(card.len(), 1);
    desk.keys("?");
    desk.wait(Duration::from_secs(1));
    let question = desk.cx.debug_bounds("asked").expect("the question");
    assert!(question.intersects(&card[0]), "{question:?} and {card:?}");
    assert_eq!(desk.told(), []);
    desk.keys("escape");
    assert_eq!(desk.told(), []);
}
