use pretty_assertions::assert_eq;

use super::*;

const BALANCE: &str = r"r \left( \cancel{\frac{T}{t}} + \cancel{u \frac{T}{x}} + \cancel{v \frac{T}{y}} + \cancel{w \frac{T}{z}} \right) = \cancel{T_{xx}} + T_{yy} + \cancel{T_{zz}} + \cancel{q} + \cancel{p}";
const SHORT: &str = r"\cancel{c \frac{T}{t}}^{(1)} + \cancel{k T_1} + \cancel{k T_2} = a - b";
/// What is left of the long one.
const REST: &str = "T_{yy} = 0";

fn note() -> String {
    let filler = |what: &str| {
        (0..24)
            .map(|line| format!("More about the {what}, line {line}.\n\n"))
            .collect::<String>()
    };
    format!(
        "# Heat\n\n1. **Steady.** Nothing changes with time, $T_t = 0$.\n2. **Long.** The same all along, $T_x = 0$.\n3. **Still.** So $v = w = 0$.\n4. **High.** $T_z = 0$.\n5. **No source.** $q = 0$.\n6. **No rubbing.** $p = 0$.\n\nA long sentence without any name says why the last of all these terms can be left out here, and it is far too long to stand over it.\n\n{}The whole balance:\n\n$${BALANCE}$$\n\nOnly $T$ is left.\n\n$${REST}$$\n\nIt is over.\n\n{}The short balance:\n\n$${SHORT}$$\n\nIt is short.\n\n{}",
        filler("wall"),
        filler("balance"),
        filler("end"),
    )
}

/// `last` is what the last term of the long row leans on.
fn study(last: &str) -> String {
    study_of(last, SHORT)
}

/// The same with this for the short row.
fn study_of(last: &str, plain: &str) -> String {
    let mut names = [
        "time", "along", "still", "still", "xx", "zz", "source", "rubs",
    ]
    .into_iter();
    let mut marked = String::new();
    for (index, part) in BALANCE.split(r"\cancel{").enumerate() {
        if index == 0 {
            marked.push_str(part);
            continue;
        }
        let mut depth = 1;
        let end = part.find(|sign| {
            match sign {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            depth == 0
        });
        let (term, rest) = part.split_at(end.expect("the brace is closed"));
        let name = names.next().expect("a name for each term");
        marked.push_str(&format!(r"@{name}{{\cancel{{{term}}}}}{}", &rest[1..]));
    }
    let short = plain
        .replace(r"\cancel{k T_1}", r"@out{\cancel{k T_1}}")
        .replace(r"\cancel{k T_2}", r"@out{\cancel{k T_2}}");
    json!({
        "study": 1,
        "rows": [{"row": marked}, {"row": short}],
        "uses": [
            {"from": "**Steady.**", "at": [{"at": "@time"}, {"at": plain, "by": "(1)"}]},
            {"from": "**Long.**", "at": [{"at": "@along"}, {"at": "@xx"}, {"at": plain}]},
            {"from": "**Still.**", "at": [{"at": "@still"}]},
            {"from": "**High.**", "at": [{"at": "@zz"}, {"at": "@out"}]},
            {"from": "**No source.**", "at": [{"at": "@source"}]},
            {"from": last, "at": [{"at": "@rubs"}]},
        ],
    })
    .to_string()
}

impl Desk<'_> {
    fn reasons(&mut self) -> Vec<Bounds<Pixels>> {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).reasons_at.clone())
    }

    /// Has the pointer on the row under these words, which are `down` the page. Returns the row.
    fn at_row_under(&mut self, words: &str, down: f32) -> Bounds<Pixels> {
        self.go_to(words);
        let editor = self.editor.clone();
        for _ in 0..3 {
            self.cx.update(|_, cx| {
                editor.update(cx, |editor, cx| {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let start = snapshot.text().find(words).expect("it is in the note");
                    let start = snapshot.anchor_after(MultiBufferOffset(start));
                    editor.scroll_text_to_window_y(start, px(down), cx);
                });
            });
            self.draw();
        }
        let above = self.words(words)[0];
        let row = self.cx.update(|_, cx| {
            let formulas = formulas_on_page(&editor, cx);
            let mut formulas = formulas.into_iter().map(|formula| formula.picture);
            formulas.find(|row| row.top() > above.top())
        });
        let row = row.expect("the row is under the words");
        self.cx
            .simulate_mouse_move(row.center(), None, Modifiers::none());
        self.draw();
        row
    }

    /// Where the signs in the colour of what is meant are, from top to bottom.
    fn lit_at(&mut self) -> Vec<Pixels> {
        let color = self.lit_color();
        let scale = self.cx.update(|window, _| window.scale_factor());
        let drawn = self.drawn().into_iter();
        let mut lit = drawn
            .filter_map(|stroke| match stroke {
                Stroke::Sign {
                    sprite,
                    color: other,
                    ..
                } => (other == color).then(|| px(sprite.place.center().y / scale)),
                _ => None,
            })
            .collect::<Vec<_>>();
        lit.sort_by(|a, b| a.as_f32().total_cmp(&b.as_f32()));
        lit
    }

    /// Around the signs in the colour of what is meant, piece by piece, from top to bottom.
    fn lit_places(&mut self) -> Vec<Bounds<Pixels>> {
        let color = self.lit_color();
        let scale = self.cx.update(|window, _| window.scale_factor());
        let drawn = self.drawn().into_iter();
        let mut lit = drawn
            .filter_map(|stroke| match stroke {
                Stroke::Sign {
                    sprite, color: is, ..
                } => (is == color).then(|| sprite.place.map(|value| px(value / scale))),
                _ => None,
            })
            .collect::<Vec<_>>();
        lit.sort_by(|a, b| a.top().as_f32().total_cmp(&b.top().as_f32()));
        lit
    }

    /// Where these terms of a formula are on the page, by the LaTeX that it was drawn from.
    fn places_of(
        &self,
        formula: &markdown_live_preview::FormulaOnPage,
        terms: &[&str],
    ) -> Vec<Bounds<Pixels>> {
        let theme = math_render::MathTheme {
            text_color: gpui::black(),
            font_size: 64.,
        };
        let ranges = terms.iter().map(|term| {
            let start = formula.source.find(term).expect("it is drawn");
            start..start + term.len()
        });
        let ranges = ranges.collect::<Vec<_>>();
        let style = math_render::MathStyle::Display;
        let pieces = math_render::cut(&formula.source, style, &theme, &ranges);
        let pieces = pieces.expect("the formula is cut");
        let em = formula.picture.size.width / formula.width_em;
        (0..terms.len())
            .map(|term| {
                let signs = pieces.signs.iter().filter(|sign| sign.mark == Some(term));
                let area = signs
                    .map(|sign| sign.area)
                    .reduce(|all, area| all.union(area))
                    .expect("the term has signs");
                let corner = |x: f32, y: f32| formula.picture.origin + point(em * x, em * y);
                Bounds::from_corners(
                    corner(area.left_em, area.top_em),
                    corner(area.right_em, area.bottom_em),
                )
            })
            .collect()
    }

    /// The formula that follows this row.
    fn formula_after(&mut self, row: Bounds<Pixels>) -> Bounds<Pixels> {
        let editor = self.editor.clone();
        let formulas = self.cx.update(|_, cx| formulas_on_page(&editor, cx));
        let mut below = formulas.into_iter().map(|formula| formula.picture);
        below
            .find(|other| other.top() > row.bottom())
            .expect("a formula follows")
    }

    /// Whether the page is dimmed at the last sign of a formula.
    fn is_dimmed_at_the_end_of(&mut self, formula: Bounds<Pixels>) -> bool {
        let scale = self.cx.update(|window, _| window.scale_factor());
        let end = point(formula.right() - px(4.), formula.center().y);
        let end = end.map(|value| value.as_f32() * scale);
        self.drawn().iter().any(|stroke| match stroke {
            Stroke::Fill { bounds, color, .. } => bounds.contains(&end) && color.a > 0.,
            _ => false,
        })
    }

    /// The hairlines with this many corners.
    fn lines_with(&mut self, corners: usize) -> usize {
        let drawn = self.drawn();
        let lines = drawn.iter().filter(|stroke| match stroke {
            Stroke::Line { points, .. } => points.len() == corners,
            _ => false,
        });
        lines.count()
    }
}

/// The same with a name for the term that is left, in both formulas.
fn study_with_rest() -> String {
    let mut study: serde_json::Value =
        serde_json::from_str(&study("**No rubbing.**")).expect("it was just written");
    let row = study["rows"][0]["row"].as_str().expect("the long row");
    let row = row.replace("T_{yy}", "@rest{T_{yy}}");
    study["rows"][0]["row"] = row.into();
    let rest = json!({"row": REST.replace("T_{yy}", "@rest{T_{yy}}")});
    study["rows"]
        .as_array_mut()
        .expect("the rows")
        .insert(1, rest);
    study.to_string()
}

async fn wide(cx: &mut TestAppContext) -> Desk<'_> {
    wide_with(cx, &study("**No rubbing.**")).await
}

async fn wide_with<'a>(cx: &'a mut TestAppContext, study: &str) -> Desk<'a> {
    let mut desk = Desk::open(cx, &note(), Some(study)).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.draw();
    desk
}

#[gpui::test]
async fn a_struck_row_opens_with_all_its_reasons_at_once(cx: &mut TestAppContext) {
    let mut desk = wide(cx).await;
    let row = desk.at_row_under("The whole balance:", 300.);
    let scrolled = desk.scrolled();
    desk.look();
    // Two terms side by side share theirs. Two that are apart have it each.
    let reasons = desk.reasons();
    assert_eq!(reasons.len(), 7);
    for pair in reasons.windows(2) {
        assert!(pair[0].right() < pair[1].left(), "{pair:?}");
    }
    assert!(reasons.iter().all(|reason| reason.bottom() < row.top()));
    assert_eq!(desk.card(), None);
    assert_eq!(desk.lines_with(4), 1, "one bracket over the two");

    let signs = desk.signs();
    let sideways = |right: bool| {
        signs
            .iter()
            .any(|(offset, _)| offset.y == 0. && offset.x != 0. && (offset.x > 0.) == right)
    };
    assert!(sideways(true) && sideways(false), "it opens to both sides");
    let ink = desk.cx.read(|cx| cx.theme().colors().editor_foreground);
    assert!(signs.iter().any(|(_, color)| *color == ink));
    assert!(signs.iter().any(|(_, color)| *color != ink));

    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());
    assert_eq!(desk.scrolled(), scrolled);
}

#[gpui::test]
async fn it_closes_on_the_way_it_opened(cx: &mut TestAppContext) {
    let mut desk = wide(cx).await;
    desk.at_row_under("The whole balance:", 300.);
    desk.down("space", false);
    desk.wait(200);
    let mut before = 0.;
    let furthest = |desk: &mut Desk| {
        let signs = desk.signs();
        signs
            .iter()
            .fold(0_f32, |all, sign| all.max(sign.0.x.abs()))
    };
    for _ in 0..30 {
        desk.wait(16);
        let now = furthest(&mut desk);
        assert!(now >= before);
        before = now;
    }
    assert!(before > 0.);
    desk.up("space");
    for _ in 0..8 {
        desk.wait(16);
        let now = furthest(&mut desk);
        assert!(now <= before);
        before = now;
    }
    desk.wait(100);
    assert!(desk.is_clear());
}

#[gpui::test]
async fn tab_goes_on_to_what_belongs_to_no_term(cx: &mut TestAppContext) {
    let mut desk = wide(cx).await;
    desk.at_row_under("The short balance:", 300.);
    desk.look();
    assert_eq!(desk.reasons().len(), 2);
    assert_eq!(desk.lines_with(4), 1);
    desk.press("tab");
    desk.wait(600);
    assert_eq!(desk.reasons(), []);
    assert!(desk.card().is_some(), "the thing that all of the row needs");
    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());
}

/// Where the lower ropes end, and the boxes of these terms of the short row on the page with how
/// far each has gone to the side in the look.
fn ropes_and_terms(desk: &mut Desk, terms: &[&str]) -> (Vec<Point<Pixels>>, Vec<Bounds<Pixels>>) {
    let editor = desk.editor.clone();
    let formulas = desk.cx.update(|_, cx| formulas_on_page(&editor, cx));
    let mut formulas = formulas.into_iter();
    let formula = formulas.find(|formula| formula.source.contains(r"\cancelto"));
    let mut places = desk.places_of(&formula.expect("the row is in sight"), terms);
    let scale = desk.cx.update(|window, _| window.scale_factor());
    let drawn = desk.drawn();
    for place in &mut places {
        let moved = drawn.iter().find_map(|stroke| match stroke {
            Stroke::Sign { sprite, offset, .. } => {
                let sign = sprite.place.map(|value| px(value / scale));
                (sign.left() <= place.left() + px(1.)
                    && place.right() <= sign.right() + px(1.)
                    && sign.top() <= place.top() + px(1.)
                    && place.bottom() <= sign.bottom() + px(1.))
                .then(|| px(offset.x / scale))
            }
            _ => None,
        });
        place.origin.x += moved.expect("a part of the row holds the term");
    }
    let ends = drawn.iter().filter_map(|stroke| match stroke {
        Stroke::Line { points, .. } => points.last(),
        _ => None,
    });
    let ends = ends.map(|end| end.map(|value| px(value / scale))).collect();
    (ends, places)
}

#[gpui::test]
async fn reasons_hang_at_the_tips_of_arrows(cx: &mut TestAppContext) {
    let term = r"\cancelto{(1)}{c \frac{T}{t}}";
    let arrows = SHORT.replace(r"\cancel{c \frac{T}{t}}^{(1)}", term);
    let note = note().replace(SHORT, &arrows);
    let study = study_of("**No rubbing.**", &arrows);
    let mut desk = Desk::open(cx, &note, Some(&study)).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.at_row_under("The short balance:", 300.);
    desk.look();
    assert_eq!(desk.reasons().len(), 2);
    assert_eq!(desk.lines_with(4), 1, "one bracket over the other two");
    let (ropes, places) = ropes_and_terms(&mut desk, &["(1)", term]);
    let number = places[0];
    assert!(
        ropes.iter().any(|end| {
            (end.x - number.center().x).abs() < px(2.)
                && end.y < number.top()
                && end.y > number.top() - px(5.)
        }),
        "{ropes:?} {number:?}"
    );
    assert!(places[1].right() < number.left(), "it goes with its term");

    desk.press("tab");
    desk.wait(600);
    assert_eq!(desk.reasons(), []);
    assert!(desk.card().is_some(), "the thing that all of the row needs");
    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());
}

#[gpui::test]
async fn a_reason_in_words_is_no_number(cx: &mut TestAppContext) {
    let (flat, still) = (
        r"\cancelto{\text{cont.}}{a b}",
        r"\cancelto{(3)}{c \frac{d}{e}}^2",
    );
    let row = format!("{flat} + {still} = f");
    let study = json!({
        "study": 1,
        "rows": [{"row": format!("@flat{{{flat}}} + @still{{{still}}} = f")}],
        "uses": [
            {"from": "**Steady.**", "at": [{"at": "@flat"}]},
            {"from": "**Still.**", "at": [{"at": "@still"}]},
        ],
    });
    let note = note().replace(SHORT, &row);
    let mut desk = Desk::open(cx, &note, Some(&study.to_string())).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.at_row_under("The short balance:", 300.);
    desk.look();
    assert_eq!(desk.reasons().len(), 2);
    let terms = [
        r"\text{cont.}",
        flat,
        "(3)",
        r"\cancelto{(3)}{c \frac{d}{e}}",
    ];
    let (ropes, places) = ropes_and_terms(&mut desk, &terms);
    for pair in places.chunks(2) {
        // The arrow is as large as what it goes through.
        let (words, tip) = (pair[0], pair[1].top_right());
        let is_at_the_tip =
            |end: &&Point<Pixels>| (end.x - tip.x).abs() < px(4.) && (end.y - tip.y).abs() < px(3.);
        let rope = ropes.iter().find(is_at_the_tip);
        let rope = rope.unwrap_or_else(|| panic!("{ropes:?} {tip:?}"));
        let air = words.left() - rope.x;
        assert!(air > px(2.), "past the words: {air:?} {rope:?} {tip:?}");
    }
}

#[gpui::test]
async fn the_row_closes_before_what_is_from_elsewhere_comes(cx: &mut TestAppContext) {
    let start = note().find(BALANCE).expect("the note has this row");
    let source = super::elsewhere::source_at(2, start..start + BALANCE.len(), cx);
    let mut desk = wide(cx).await;
    desk.at_row_under("The whole balance:", 300.);
    desk.look();
    assert_eq!(desk.reasons().len(), 7);
    let furthest = |desk: &mut Desk| {
        let signs = desk.signs();
        let furthest = signs
            .iter()
            .fold(0_f32, |all, sign| all.max(sign.0.x.abs()));
        (!signs.is_empty()).then_some(furthest)
    };
    let open = furthest(&mut desk).expect("it is open");
    assert!(open > 0.);
    let mut before = open;

    desk.press("tab");
    assert_eq!(desk.reasons(), []);
    for _ in 0..7 {
        assert_eq!(source.borrow().shown, [], "not while the row is open");
        let now = furthest(&mut desk).expect("it is drawn until it has closed");
        assert!(now <= before);
        before = now;
        desk.wait(16);
    }
    let last = furthest(&mut desk).expect("it is nearly closed");
    assert!(last < open * 0.2, "{last} of {open}");
    desk.wait(16);
    assert_eq!(source.borrow().shown, [Some(0)]);
    assert_eq!(
        furthest(&mut desk),
        None,
        "the row is that of the note again"
    );
    desk.press("tab");
    assert_eq!(source.borrow().shown, [Some(0), Some(1)]);
    desk.up("space");
    desk.wait(1000);
    assert!(desk.is_clear());

    // Let go while it closes, it does not come any more.
    desk.at_row_under("The whole balance:", 300.);
    desk.look();
    desk.press("tab");
    desk.up("space");
    desk.wait(1000);
    assert_eq!(source.borrow().shown, [Some(0), Some(1), None, None]);
    assert!(desk.is_clear());
}

#[gpui::test]
async fn what_is_from_elsewhere_comes_after_all_that_the_row_needs(cx: &mut TestAppContext) {
    let start = note().find(SHORT).expect("the note has this row");
    let source = super::elsewhere::source_at(1, start..start + SHORT.len(), cx);
    let mut desk = wide(cx).await;
    desk.at_row_under("The short balance:", 300.);
    desk.look();
    assert_eq!(desk.reasons().len(), 2);
    desk.press("tab");
    desk.wait(600);
    assert!(desk.card().is_some());
    assert_eq!(source.borrow().shown, []);
    desk.press("tab");
    assert_eq!(source.borrow().shown, [Some(0)]);
    desk.wait(600);
    assert_eq!(desk.card(), None);
}

#[gpui::test]
async fn without_room_above_the_reasons_hang_below(cx: &mut TestAppContext) {
    let mut desk = wide(cx).await;
    let row = desk.at_row_under("The short balance:", 0.);
    desk.look();
    let reasons = desk.reasons();
    assert_eq!(reasons.len(), 2);
    assert!(reasons.iter().all(|reason| reason.top() > row.bottom()));
}

#[gpui::test]
async fn reasons_that_do_not_fit_come_one_at_a_time(cx: &mut TestAppContext) {
    // One is too long, and then the page is too narrow.
    let study = study("A long sentence without");
    let mut desk = Desk::open(cx, &note(), Some(&study)).await;
    desk.cx.simulate_resize(size(px(1300.), px(700.)));
    desk.at_row_under("The whole balance:", 300.);
    desk.look();
    assert_eq!(desk.reasons(), []);
    assert!(desk.card().is_some(), "the first one, as at any line");
    let lit = |desk: &mut Desk| {
        let color = desk.lit_color();
        let drawn = desk.drawn().into_iter();
        let lit = drawn.filter_map(|stroke| match stroke {
            Stroke::Sign {
                sprite,
                color: other,
                ..
            } => (other == color).then_some(sprite.name),
            _ => None,
        });
        lit.collect::<Vec<_>>()
    };
    let first = lit(&mut desk);
    desk.press("tab");
    desk.wait(600);
    assert_eq!(desk.reasons(), []);
    assert!(desk.card().is_some());
    assert_ne!(lit(&mut desk), first, "another term is lit");
    desk.up("space");
    desk.wait(300);

    desk.cx.simulate_resize(size(px(330.), px(700.)));
    desk.at_row_under("The short balance:", 20.);
    desk.cx.simulate_resize(size(px(330.), px(140.)));
    desk.at_row_under("The short balance:", 20.);
    desk.look();
    assert_eq!(desk.reasons(), []);
    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());
}

#[gpui::test]
async fn only_a_reason_under_the_pointer_is_gone_to(cx: &mut TestAppContext) {
    let mut desk = wide(cx).await;
    let row = desk.at_row_under("The whole balance:", 300.);
    desk.look();
    let scrolled = desk.scrolled();
    desk.down("enter", false);
    desk.wait(100);
    assert_eq!((desk.scrolled(), desk.reasons().len()), (scrolled, 7));

    // A click on the row leaves all as it is.
    desk.click(row.center().x, row.center().y);
    assert_eq!(desk.reasons().len(), 7);
    let still = desk.reasons()[2].center();
    desk.click(still.x, still.y);
    desk.up("space");
    desk.wait(100);
    assert!(!desk.words("3. **Still.**").is_empty() || !desk.words("Still.").is_empty());
    assert!(desk.words("The whole balance:").is_empty());
    desk.press("escape");
    desk.wait(300);
    assert!((desk.scrolled() - scrolled).abs() < 1e-3);

    desk.at_row_under("The whole balance:", 300.);
    desk.look();
    let first = desk.reasons()[0].center();
    desk.cx.simulate_mouse_move(first, None, Modifiers::none());
    desk.down("enter", false);
    desk.up("space");
    desk.wait(100);
    assert!(
        desk.words("The whole balance:").is_empty(),
        "Enter goes too"
    );
}

#[gpui::test]
async fn with_less_motion_it_is_there_at_once(cx: &mut TestAppContext) {
    let mut desk = wide(cx).await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(true));
    desk.at_row_under("The whole balance:", 300.);
    desk.down("space", false);
    desk.wait(200);
    let at_once = desk.signs();
    assert!(at_once.iter().any(|(offset, _)| offset.x != 0.));
    desk.wait(1000);
    assert_eq!(desk.signs(), at_once);
    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());
}

async fn no_reason_of_a_struck_row_shows_of_what_is_kept(cx: &mut TestAppContext, by: Keeping) {
    let mut desk = wide(cx).await;
    desk.at_row_under("The whole balance:", 300.);
    desk.look();
    assert_eq!(desk.reasons().len(), 7, "the look is open");
    assert!(!desk.drawn().is_empty());

    desk.keep_from_view(by);
    assert!(desk.reasons().is_empty());
    assert!(desk.is_clear());
    desk.up("space");
    desk.wait(600);
    desk.look();
    assert!(desk.reasons().is_empty(), "and none opens");
    assert!(desk.is_clear());
}

#[gpui::test]
async fn no_reason_of_a_struck_row_shows_during_an_exam(cx: &mut TestAppContext) {
    no_reason_of_a_struck_row_shows_of_what_is_kept(cx, Keeping::Exam).await;
}

#[gpui::test]
async fn no_reason_of_a_struck_row_shows_while_covers_lie(cx: &mut TestAppContext) {
    no_reason_of_a_struck_row_shows_of_what_is_kept(cx, Keeping::Covers).await;
}

/// The page may cut such a row in two. Then its reasons come one at a time, each to its own term.
#[gpui::test]
async fn a_struck_row_that_the_page_has_cut_has_one_reason_at_a_time(cx: &mut TestAppContext) {
    let terms = [r"\cancel{4000 a}", r"\cancel{5 b}"];
    let wide = r"y = 1000 c + 2000 c + 3000 c + \cancel{4000 a} + 100 c = r + 6000 s + \cancel{5 b} + 7000 s + 8000 s";
    let filler = |what: &str| {
        (0..40)
            .map(|line| format!("More about the {what}, line {line}.\n\n"))
            .collect::<String>()
    };
    let note = format!(
        "# Tank\n\n1. **Steady.** Nothing changes with time.\n2. **Closed.** Nothing leaks.\n\n{}What comes in goes out:\n\n$$\nx = y\n$$\n\nPut in all of its parts:\n\n$$\n{wide}\n$$\n\nIt is over.\n\n{}",
        filler("tank"),
        filler("end"),
    );
    let row = wide
        .replace(terms[0], &format!("@time{{{}}}", terms[0]))
        .replace(terms[1], &format!("@leak{{{}}}", terms[1]));
    let study = json!({
        "study": 1,
        "rows": [{"row": row}],
        "uses": [
            {"from": "**Steady.**", "at": [{"at": "@time"}]},
            {"from": "**Closed.**", "at": [{"at": "@leak"}]},
        ],
    });
    let mut desk = Desk::open(cx, &note, Some(&study.to_string())).await;
    desk.cx.simulate_resize(size(px(1300.), px(900.)));
    for is_book in [false, true] {
        desk.set_like_a_book(is_book);
        desk.go_to("Put in all of its parts:");
        desk.wait(300);
        let editor = desk.editor.clone();
        let formula = desk
            .cx
            .update(|_, cx| formulas_on_page(&editor, cx))
            .remove(1);
        assert_eq!(formula.source.contains(r"\\"), is_book);
        desk.point_at_formula(1);
        desk.look();
        if !is_book {
            assert_eq!(desk.reasons().len(), 2);
            desk.up("space");
            desk.wait(300);
            continue;
        }

        let places = desk.places_of(&formula, &terms);
        for term in 0..2 {
            if term > 0 {
                desk.press("tab");
                desk.wait(600);
            }
            assert_eq!(desk.reasons(), []);
            assert!(desk.card().is_some(), "the reason of term {term}");
            assert_eq!(desk.lit_places().len(), 1);
            assert_near(desk.lit_places()[0], places[term]);
        }
        desk.up("space");
        desk.wait(300);
        assert!(desk.is_clear());
    }
}

/// What is left lights up at its own place in a formula that the page has cut.
#[gpui::test]
async fn what_is_left_lights_up_in_a_formula_that_the_page_has_cut(cx: &mut TestAppContext) {
    let wide =
        r"z = 1000 c + 2000 c + 3000 c + 4000 a + 100 c = r + 6000 s + 5000 s + 7000 s + 8000 s";
    let filler = |what: &str| {
        (0..40)
            .map(|line| format!("More about the {what}, line {line}.\n\n"))
            .collect::<String>()
    };
    let note = format!(
        "# Tank\n\n1. **Steady.** Nothing changes with time.\n2. **Closed.** Nothing leaks.\n\n{}What comes in goes out:\n\n$$\nx = \\cancel{{4 a}} + \\cancel{{5 b}} + z\n$$\n\nPut in all of its parts:\n\n$$\n{wide}\n$$\n\nIt is over.\n\n{}",
        filler("tank"),
        filler("end"),
    );
    let study = json!({
        "study": 1,
        "rows": [
            {"row": r"x = @time{\cancel{4 a}} + @leak{\cancel{5 b}} + @rest{z}"},
            {"row": wide.replace("5000 s", "@rest{5000 s}")},
        ],
        "uses": [
            {"from": "**Steady.**", "at": [{"at": "@time"}]},
            {"from": "**Closed.**", "at": [{"at": "@leak"}]},
        ],
    });
    let mut desk = Desk::open(cx, &note, Some(&study.to_string())).await;
    desk.cx.simulate_resize(size(px(1300.), px(900.)));
    for is_book in [false, true] {
        desk.set_like_a_book(is_book);
        desk.at_row_under("What comes in goes out:", 300.);
        let editor = desk.editor.clone();
        let formulas = desk.cx.update(|_, cx| formulas_on_page(&editor, cx));
        let [struck, next] = formulas.as_slice() else {
            panic!("both are in sight");
        };
        assert_eq!(next.source.contains(r"\\"), is_book);
        let here = desk.places_of(struck, &["z"])[0];
        let there = desk.places_of(next, &["5000 s"])[0];
        desk.look();
        desk.wait(1000);
        assert_eq!(desk.reasons().len(), 2);
        let lit = desk.lit_places();
        assert_eq!(lit.len(), 2, "{is_book}: {lit:?}");
        assert_near(lit[0], here);
        assert_near(lit[1], there);
        desk.up("space");
        desk.wait(300);
        assert!(desk.is_clear());
    }
}

fn assert_near(is: Bounds<Pixels>, expected: Bounds<Pixels>) {
    let near = |a: Pixels, b: Pixels| (a - b).abs() < px(3.);
    assert!(
        near(is.left(), expected.left())
            && near(is.right(), expected.right())
            && near(is.top(), expected.top())
            && near(is.bottom(), expected.bottom()),
        "{is:?} {expected:?}"
    );
}

#[gpui::test]
async fn at_last_the_term_that_is_left_lights_up_in_both_formulas(cx: &mut TestAppContext) {
    let mut desk = wide_with(cx, &study_with_rest()).await;
    let row = desk.at_row_under("The whole balance:", 300.);
    let next = desk.formula_after(row);
    desk.down("space", false);
    desk.wait(200);
    // It is as bright as the text all the time, and nothing is lit before the last reason is there.
    desk.wait(400);
    assert_eq!(desk.reasons().len(), 7);
    assert_eq!(desk.lit_at(), []);
    assert!(!desk.is_dimmed_at_the_end_of(next));
    desk.wait(700);
    let [here, there] = desk.lit_at()[..] else {
        panic!("one term in each: {:?}", desk.lit_at());
    };
    assert!(row.top() < here && here < row.bottom());
    assert!(next.top() < there && there < next.bottom());
    assert!(!desk.is_dimmed_at_the_end_of(next));

    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());
}

#[gpui::test]
async fn without_a_name_nothing_lights_up(cx: &mut TestAppContext) {
    let mut desk = wide(cx).await;
    let row = desk.at_row_under("The whole balance:", 300.);
    let next = desk.formula_after(row);
    desk.look();
    desk.wait(700);
    assert_eq!(desk.reasons().len(), 7);
    assert_eq!(desk.lit_at(), []);
    assert!(desk.is_dimmed_at_the_end_of(next));
}

#[gpui::test]
async fn with_less_motion_what_is_left_is_lit_at_once(cx: &mut TestAppContext) {
    let mut desk = wide_with(cx, &study_with_rest()).await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(true));
    desk.at_row_under("The whole balance:", 300.);
    desk.down("space", false);
    // It comes with all of the look, in the short fade of that, and does not wait for the reasons.
    desk.wait(200);
    desk.wait(260);
    let at_once = desk.lit_at();
    assert_eq!(at_once.len(), 2);
    desk.wait(1000);
    assert_eq!(desk.lit_at(), at_once);
    desk.up("space");
    desk.wait(300);
    assert!(desk.is_clear());
}

#[gpui::test]
async fn a_formula_that_is_not_seen_does_not_light_up(cx: &mut TestAppContext) {
    let mut desk = wide_with(cx, &study_with_rest()).await;
    // Below the page.
    let row = desk.at_row_under("The whole balance:", 580.);
    desk.look();
    desk.wait(700);
    assert_eq!(desk.reasons().len(), 7);
    let lit = desk.lit_at();
    assert_eq!(lit.len(), 1);
    assert!(row.top() < lit[0] && lit[0] < row.bottom());
    desk.up("space");
    desk.wait(300);

    // Under the reasons, which hang below.
    let row = desk.at_row_under("The whole balance:", 0.);
    desk.look();
    desk.wait(700);
    assert!(
        desk.reasons()
            .iter()
            .all(|reason| reason.top() > row.bottom())
    );
    let lit = desk.lit_at();
    assert_eq!(lit.len(), 1);
    assert!(row.top() < lit[0] && lit[0] < row.bottom());
}

async fn what_is_left_is_not_lit_of_what_is_kept(cx: &mut TestAppContext, by: Keeping) {
    let mut desk = wide_with(cx, &study_with_rest()).await;
    desk.at_row_under("The whole balance:", 300.);
    desk.look();
    desk.wait(700);
    assert_eq!(desk.lit_at().len(), 2, "lit in both formulas");

    desk.keep_from_view(by);
    assert_eq!(desk.lit_at(), []);
    assert!(desk.is_clear());
    desk.up("space");
    desk.wait(600);
    desk.look();
    desk.wait(1300);
    assert_eq!(desk.lit_at(), [], "and it does not light again");
}

#[gpui::test]
async fn what_is_left_is_not_lit_during_an_exam(cx: &mut TestAppContext) {
    what_is_left_is_not_lit_of_what_is_kept(cx, Keeping::Exam).await;
}

#[gpui::test]
async fn what_is_left_is_not_lit_while_covers_lie(cx: &mut TestAppContext) {
    what_is_left_is_not_lit_of_what_is_kept(cx, Keeping::Covers).await;
}
