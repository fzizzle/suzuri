use pretty_assertions::assert_eq;

use super::*;

/// The parts of a note about a pump, far enough apart that no two are in sight at once.
fn pump() -> String {
    let filler = |what: &str| {
        (0..24)
            .map(|line| format!("More about the {what}, line {line}.\n\n"))
            .collect::<String>()
    };
    format!(
        r"# Lifting water

## 1. Height of the lift

1. **Steady flow.** Nothing changes with time.

The pump works against the height and the loss:

$$H = h + k Q^2 \tag{{1}}$$

{}## 2. Power

$$P = \rho g Q H \tag{{2}}$$

{}## 3. The answer

> [!note] Mind
> The loss grows with the flow (1).

We put (2) and (1) into the balance, for steady flow.

$$
\begin{{aligned}}
P_0 &= P + F \\
P_0 - F &= P
\end{{aligned}}
$$

Take $F$ across.

{}",
        filler("lift"),
        filler("power"),
        filler("answer"),
    )
}

fn study() -> String {
    json!({
        "study": 1,
        "list": [r"F  what the bearings take"],
        "rows": [
            {"row": r"\begin{aligned} @1{P_0} &= @power{P} + @2{F}"},
            {"row": r"@1{P_0} - @2{F} &= @3{P} \end{aligned}", "why": "Take $F$ across.", "under": 2},
        ],
        "uses": [
            {"from": r"H = h + k Q^2 \tag{1}", "name": "the lift, from question 1", "at": [
                {"at": "We put (2) and", "by": "(1)"},
                {"at": "The loss grows with", "by": "(1)"},
                {"at": r"P_0 - F &= P \end{aligned}"}]},
            {"from": r"P = \rho g Q H \tag{2}", "at": [
                {"at": "We put (2) and", "by": "(2)"},
                {"at": "@power"}]},
            {"from": "**Steady flow.**", "at": [{"at": "We put (2) and", "by": "steady flow"}]},
            {"from": "for steady flow", "at": [{"at": "Take $F$ across."}]},
        ],
    })
    .to_string()
}

impl Desk<'_> {
    /// Scrolls until the text is a third down the page, and has the pointer on it.
    pub(super) fn go_to(&mut self, text: &str) {
        let editor = self.editor.clone();
        for _ in 0..4 {
            self.cx.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let start = snapshot.text().find(text).expect("it is in the note");
                    let start = snapshot.anchor_after(MultiBufferOffset(start));
                    editor.scroll_text_to_window_y(start, window.viewport_size().height / 3., cx);
                });
            });
            self.draw();
        }
        self.pointings += 1;
        let words = self.words(text)[0];
        let at = words.center() + point(px((self.pointings % 7) as f32), px(0.));
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.draw();
    }

    /// Where these words of the note are drawn.
    pub(super) fn words(&mut self, text: &str) -> Vec<Bounds<Pixels>> {
        let editor = self.editor.clone();
        self.cx.update(|_, cx| {
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            let start = snapshot.text().find(text).expect("it is in the note");
            let range = snapshot.anchor_after(MultiBufferOffset(start))
                ..snapshot.anchor_before(MultiBufferOffset(start + text.len()));
            text_on_page(&editor, &range, cx)
                .into_iter()
                .map(|row| row.words.bounds)
                .collect()
        })
    }

    pub(super) fn card(&mut self) -> Option<Bounds<Pixels>> {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).card_at)
    }

    pub(super) fn lit(&mut self) -> Vec<Bounds<Pixels>> {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).lit_words.clone())
    }

    pub(super) fn is_clear(&mut self) -> bool {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).holds_nothing()) && self.drawn().is_empty()
    }
}

const LINE: &str = "We put (2) and (1) into the balance, for steady flow.";

#[gpui::test]
async fn what_a_sentence_leans_on_comes_beside_it_one_by_one(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &pump(), Some(&study())).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.go_to(LINE);
    let scrolled = desk.scrolled();
    let line = desk.words(LINE)[0];
    desk.look();
    let mut cards = Vec::new();
    for words in ["(2) and", "(1) into", "steady flow."] {
        let at = desk.words(words)[0];
        let [lit] = desk.lit().try_into().expect("one place is lit");
        assert_eq!((lit.left(), lit.top()), (at.left(), at.top()), "{words}");
        let card = desk.card().expect("it stands beside the line");
        assert!(card.left() > line.right() && !card.intersects(&line));
        cards.push(card);
        desk.press("tab");
        desk.wait(600);
    }
    // They are level with the line. The last Tab went on from there.
    assert!(
        cards
            .iter()
            .all(|card| card.contains(&point(card.center().x, line.center().y)))
    );
    assert_eq!(desk.scrolled(), scrolled, "the page stands still");
    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());
    assert_eq!(desk.scrolled(), scrolled);

    // A short press turns the page as ever.
    desk.press("space");
    desk.wait(1000);
    assert!(desk.scrolled() > scrolled);
}

#[gpui::test]
async fn at_a_row_the_step_is_first_then_what_it_leans_on_then_the_names(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &pump(), Some(&study())).await;
    desk.go_to("Take $F$ across.");
    let shown = |desk: &mut Desk| (desk.step().is_some(), desk.card().is_some());
    let formula = {
        let editor = desk.editor.clone();
        desk.cx
            .update(|_, cx| formulas_on_page(&editor, cx).remove(0).picture)
    };
    let row = |share: f32| {
        point(
            formula.center().x,
            formula.top() + formula.size.height * share,
        )
    };
    desk.cx
        .simulate_mouse_move(row(0.75), None, Modifiers::none());
    desk.look();
    assert_eq!(shown(&mut desk), (true, false));
    desk.press("tab");
    desk.wait(600);
    assert_eq!(shown(&mut desk), (false, true));
    assert!(desk.names().is_none());
    desk.press("tab");
    desk.wait(600);
    assert_eq!(shown(&mut desk), (false, false));
    assert!(desk.names().is_some(), "then the names");
    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());

    // The first row leans on the power with one of its pieces, which has a line above it.
    desk.cx
        .simulate_mouse_move(row(0.25), None, Modifiers::none());
    desk.look();
    assert!(desk.card().is_some());
    let lit = desk.lit_color();
    assert!(desk.signs().iter().any(|(_, color)| *color == lit));
    assert!(
        desk.drawn()
            .iter()
            .any(|s| matches!(s, Stroke::Line { .. }))
    );
}

fn assert_folded(desk: &mut Desk<'_>, source: &str, target: &str) {
    let at = source.find(target).expect("target in source");
    let folded = desk.cx.read(|cx| {
        markdown_live_preview::folded_on_page(desk.editor.read(cx), cx).expect("page drawn")
    });
    assert!(
        folded.iter().any(|range| range.contains(&at)),
        "target starts folded: {folded:?}"
    );
}

async fn formula_arrival(cx: &mut TestAppContext, boxed: bool, closed: bool) {
    let source = if boxed {
        pump().replace(
            "$$H = h + k Q^2 \\tag{1}$$",
            "> [!note] Lift\n> $$H = h + k Q^2 \\tag{1}$$",
        )
    } else {
        pump()
    };
    let source = if closed {
        source.replace("> [!note] Lift", "> [!note]- Lift")
    } else {
        source
    };
    let mut desk = Desk::open(cx, &source, Some(&study())).await;
    if closed {
        assert_folded(&mut desk, &source, "H = h + k Q^2");
    }
    desk.go_to(LINE);
    let line = desk.words(LINE)[0];
    desk.look();
    desk.press("tab");
    desk.wait(600);
    desk.down("enter", false);
    desk.wait(100);
    let there = desk.cx.read(|cx| {
        formulas_on_page(&desk.editor, cx)
            .into_iter()
            .find(|formula| formula.written.contains(r"H = h + k Q^2"))
            .expect("the cited formula is on the page")
    });
    if boxed {
        let boxes = desk.cx.read(|cx| tinted_boxes(&desk.editor, cx));
        assert!(boxes.iter().any(|b| b.bounds.intersects(&there.picture)));
    }
    assert!(there.picture.is_contained_within(&there.seen));
    assert!(desk.is_painted_over(there.picture));
    assert!(desk.words(LINE).is_empty());
    desk.up("space");
    desk.wait(1500);
    assert!(desk.drawn().is_empty(), "it is lit only for a moment");
    desk.press("escape");
    desk.draw();
    let back = desk.words(LINE)[0];
    assert!(
        (back.top() - line.top()).abs() <= px(1.),
        "{back:?} for {line:?}"
    );
    assert!(desk.is_clear());
}

#[gpui::test]
async fn enter_goes_there_and_escape_comes_back(cx: &mut TestAppContext) {
    formula_arrival(cx, false, false).await;
}

#[gpui::test]
async fn arrival_lights_a_formula_in_a_callout(cx: &mut TestAppContext) {
    formula_arrival(cx, true, false).await;
}

#[gpui::test]
async fn arrival_lights_a_formula_in_a_closed_callout(cx: &mut TestAppContext) {
    formula_arrival(cx, true, true).await;
}

async fn text_arrival(cx: &mut TestAppContext, closed: bool) {
    let target = "The track is level.";
    let line = "The carriage stays on the track.";
    let source = format!(
        "> [!note] Track\n> {target}\n\n{}{line}\n\n{}",
        "More about the rails.\n\n".repeat(36),
        "More about the wheels.\n\n".repeat(14)
    );
    let source = if closed {
        source.replace("> [!note] Track", "> [!note]- Track")
    } else {
        source
    };
    let study = json!({"study": 1, "uses": [{"from": target, "at": [{"at": line}]}]});
    let mut desk = Desk::open(cx, &source, Some(&study.to_string())).await;
    if closed {
        assert_folded(&mut desk, &source, target);
    }
    desk.go_to(line);
    let from = desk.words(line)[0];
    desk.look();
    desk.down("enter", false);
    desk.wait(100);
    let seen = desk.cx.read(|cx| page_in_sight(&desk.editor, cx).unwrap());
    let there = desk
        .words(target)
        .into_iter()
        .next()
        .expect("target text is visible");
    let boxes = desk.cx.read(|cx| tinted_boxes(&desk.editor, cx));
    assert!(boxes.iter().any(|b| b.bounds.intersects(&there)));
    assert!(there.is_contained_within(&seen));
    assert!(desk.words(line).is_empty());
    assert!(desk.lit().iter().any(|lit| lit.intersects(&there)));
    assert!(desk.is_painted_over(there));
    desk.up("space");
    desk.wait(1500);
    assert!(desk.lit().is_empty());
    assert!(desk.drawn().is_empty());
    desk.press("escape");
    desk.draw();
    let back = desk.words(line)[0];
    assert!((back.top() - from.top()).abs() <= px(1.));
    assert!(desk.is_clear());
}

#[gpui::test]
async fn arrival_lights_text_in_a_callout(cx: &mut TestAppContext) {
    text_arrival(cx, false).await;
}

#[gpui::test]
async fn arrival_lights_text_in_a_closed_callout(cx: &mut TestAppContext) {
    text_arrival(cx, true).await;
}

#[gpui::test]
async fn in_a_narrow_window_it_stands_at_the_foot_and_not_on_the_line(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &pump(), Some(&study())).await;
    desk.cx.simulate_resize(size(px(520.), px(420.)));
    desk.draw();
    desk.go_to(LINE);
    let line = desk.words(LINE);
    desk.look();
    let card = desk.card().expect("there is room at the foot");
    assert!(card.left() < line[0].left() && card.top() > line[line.len() - 1].bottom());
    assert!(card.bottom() <= px(420.));

    // Where it would lie on the line it stays away, and the words are lit all the same.
    desk.up("space");
    desk.wait(300);
    desk.cx.simulate_resize(size(px(520.), px(150.)));
    desk.draw();
    desk.go_to(LINE);
    desk.look();
    assert_eq!(desk.card(), None);
    assert!(!desk.lit().is_empty());
}

#[gpui::test]
async fn a_line_in_a_callout_leans_on_things_too(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &pump(), Some(&study())).await;
    desk.go_to("The loss grows with the flow (1).");
    desk.look();
    let at = desk.words("(1).")[0];
    assert_eq!(desk.lit()[0].origin, at.origin);
    assert!(desk.card().is_some());
    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());
}

#[gpui::test]
async fn what_is_in_sight_is_lit_where_it_stands(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &pump(), Some(&study())).await;
    desk.go_to("Take $F$ across.");
    desk.look();
    assert_eq!(desk.card(), None);
    let words = desk.words("for steady flow")[0];
    assert_eq!(desk.lit()[0].origin, words.origin);
}

#[gpui::test]
async fn without_uses_a_line_of_text_is_nothing_to_look_at(cx: &mut TestAppContext) {
    let study = r#"{"study": 1, "list": ["F  what the bearings take"]}"#;
    let mut desk = Desk::open(cx, &pump(), Some(study)).await;
    desk.go_to("More about the lift, line 12.");
    let scrolled = desk.scrolled();
    desk.down("space", false);
    assert!(desk.scrolled() > scrolled, "the page turns at once");
}

async fn no_reason_shows_of_what_is_kept(cx: &mut TestAppContext, by: Keeping) {
    let mut desk = Desk::open(cx, &pump(), Some(&study())).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.go_to(LINE);
    desk.look();
    assert!(desk.card().is_some(), "the look is open");
    assert!(!desk.drawn().is_empty());

    desk.keep_from_view(by);
    assert_eq!(desk.card(), None);
    assert!(desk.lit().is_empty());
    assert!(desk.is_clear());
    desk.up("space");
    desk.wait(600);
    desk.go_to(LINE);
    desk.look();
    assert_eq!(desk.card(), None, "and none opens");
    assert!(desk.is_clear());
}

#[gpui::test]
async fn no_reason_shows_during_an_exam(cx: &mut TestAppContext) {
    no_reason_shows_of_what_is_kept(cx, Keeping::Exam).await;
}

#[gpui::test]
async fn no_reason_shows_while_covers_lie(cx: &mut TestAppContext) {
    no_reason_shows_of_what_is_kept(cx, Keeping::Covers).await;
}

#[gpui::test]
async fn one_citation_brings_both_assumptions_and_each_click_goes_to_its_own(
    cx: &mut TestAppContext,
) {
    let line = "By assumptions 2 and 3, the net force is zero.";
    let assumptions = ["The track is level.", "The carriage rolls freely."];
    let source = format!(
        "1. The mass is fixed.\n2. {}\n3. {}\n\n{}{}\n\n{}",
        assumptions[0],
        assumptions[1],
        "More about the rails.\n\n".repeat(36),
        line,
        "More about the wheels.\n\n".repeat(14)
    );
    let entry = |from: &str| json!({"from":from,"at":[{"at":"By assumptions", "by":"assumptions 2 and 3"}]});
    let study = json!({"study":1,"uses":assumptions.map(entry)});
    let mut desk = Desk::open(cx, &source, Some(&study.to_string())).await;
    for (width, keys, chosen) in [
        (1300., false, 1),
        (700., false, 1),
        (1300., true, 1),
        (1300., false, 0),
    ] {
        desk.cx.simulate_resize(size(px(width), px(700.)));
        desk.go_to(line);
        desk.look();
        let places = desk.cx.read(|cx| {
            markdown_live_preview::drawn_beside(
                desk.editor.read(cx),
                markdown_live_preview::LayerOwner::Study,
                cx,
            )
        });
        assert_eq!(places.len(), 2, "{width}: {places:?}");
        assert!(places[0].bottom() <= places[1].top());
        let from = desk.words(line)[0];
        assert!(!places.iter().any(|place| place.intersects(&from)));
        if keys {
            desk.press("tab");
            desk.wait(300);
            desk.press("enter");
        } else {
            let at = places[chosen].center();
            let before = desk.lit();
            desk.drag(at.x, at.y);
            desk.wait(300);
            assert_eq!(desk.lit(), before, "a drag goes nowhere");
            desk.click(at.x, at.y);
        }
        desk.up("space");
        desk.wait(500);
        let seen = desk.cx.read(|cx| page_in_sight(&desk.editor, cx).unwrap());
        let target = desk.words(assumptions[chosen])[0];
        assert!(target.is_contained_within(&seen), "{target:?} in {seen:?}");
        let [lit] = desk
            .lit()
            .try_into()
            .expect("only the chosen assumption is lit");
        assert!(lit.intersects(&target));
        for other in desk.words(assumptions[1 - chosen]) {
            assert!(!lit.intersects(&other));
        }
        desk.press("escape");
        desk.wait(300);
        let back = desk.words(line)[0];
        assert!(
            (back.top() - from.top()).abs() <= px(1.),
            "{back:?} for {from:?}"
        );
    }
}
