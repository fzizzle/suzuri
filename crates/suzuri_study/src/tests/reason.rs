use pretty_assertions::assert_eq;

use super::*;

impl Desk<'_> {
    /// Where the reason is said once more.
    pub(super) fn reason(&mut self) -> Option<Bounds<Pixels>> {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).reason_at)
    }

    /// How much of the page is left to be seen at a place of the window.
    pub(super) fn seen_through(&mut self, at: Point<Pixels>) -> f32 {
        let scale = self.cx.update(|window, _| window.scale_factor());
        let at = at.map(|value| value.as_f32() * scale);
        let drawn = self.drawn().into_iter();
        let over = drawn.filter_map(|stroke| match stroke {
            Stroke::Fill { bounds, color, .. } if bounds.contains(&at) => Some(1. - color.a),
            _ => None,
        });
        over.product()
    }
}

const ROWS: &str = "$$\n\\begin{aligned}\nu + a &= b \\\\\nu &= b - a\n\\end{aligned}\n$$";

/// The two rows, and the reason for the second one somewhere below them.
fn study_of_rows() -> String {
    json!({"study": 1, "rows": [
        {"row": r"\begin{aligned} @1{u} + @2{a} &= @3{b}"},
        {"row": r"@1{u} &= @3{b} - @2{a} \end{aligned}", "why": "take $a$ across.", "under": 2},
    ]})
    .to_string()
}

async fn it_lights_up_in(note: &str, cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, &long(note), Some(&study_of_rows())).await;
    for width in [1100., 560.] {
        desk.cx.simulate_resize(size(px(width), px(700.)));
        desk.wait(300);
        desk.point_at(1);
        let letters = ["Take", "across"].map(|word| desk.words(word)[0]);
        let formula = desk.words("$a$   across")[0];
        let formula = point(formula.left() + px(4.), formula.center().y);
        desk.down("space", false);
        desk.wait(180);
        desk.wait(400);
        assert_eq!(desk.lit(), [], "not before the row above stands");
        assert!(desk.seen_through(formula) < 0.6);
        desk.wait(1500);
        assert_eq!(desk.step(), Some(0));
        assert_eq!(desk.reason(), None, "it is not said twice");
        assert_eq!(desk.lit(), letters, "{width}");
        assert_eq!(desk.seen_through(formula), 1.);
        desk.up("space");
        desk.wait(400);
        assert!(desk.is_clear());
    }
}

#[gpui::test]
async fn a_reason_lights_up_where_it_stands(cx: &mut TestAppContext) {
    let note = format!("# Rod\n\n{ROWS}\n\nHere Take $a$   across, to the right.\n");
    it_lights_up_in(&note, cx).await;
}

#[gpui::test]
async fn a_reason_lights_up_in_a_box(cx: &mut TestAppContext) {
    let rows = ROWS.replace('\n', "\n> ");
    let note =
        format!("# Rod\n\n> [!note] Box\n> {rows}\n>\n> Here Take $a$   across, to the right.\n");
    it_lights_up_in(&note, cx).await;
}

#[gpui::test]
async fn a_reason_out_of_sight_cuts_no_line_in_half(cx: &mut TestAppContext) {
    let line = |number: usize| {
        format!(
            "Line {number} goes on from one side of the page to the other side, and it does so in more than one row."
        )
    };
    let text = (0..30)
        .map(|number| line(number) + "\n\n")
        .collect::<String>();
    let note = format!(
        "{text}{ROWS}\n\n{}Now take $a$ across.\n",
        text.replace("Line", "Row")
    );
    let mut desk = Desk::open(cx, &note, Some(&study_of_rows())).await;
    for width in [1300., 560., 480.] {
        desk.cx.simulate_resize(size(px(width), px(700.)));
        desk.go_to("Line 27");
        desk.wait(300);
        desk.point_at(1);
        let rows = (24..30)
            .map(line)
            .chain((0..8).map(|number| line(number).replace("Line", "Row")))
            .flat_map(|line| desk.words(&line))
            .collect::<Vec<_>>();
        desk.look();
        desk.wait(1500);
        assert_eq!(desk.lit(), []);
        let reason = desk.reason().expect("it is said once more");
        if width == 1300. {
            assert!(rows.iter().all(|row| row.right() < reason.left()));
        }
        let mut hidden = 0;
        for row in rows {
            let across = [0.02, 0.3, 0.6, 0.98].map(|share| row.left() + row.size.width * share);
            let seen = across
                .iter()
                .flat_map(|&x| [0.2, 0.5, 0.8].map(|y| point(x, row.top() + row.size.height * y)))
                .map(|at| desk.seen_through(at) > 0.)
                .collect::<Vec<_>>();
            assert!(seen.iter().all(|one| *one == seen[0]), "{width} {row:?}");
            hidden += usize::from(!seen[0]);
            assert!(
                !row.intersects(&reason) || !seen[0],
                "nothing is under the words"
            );
        }
        assert_eq!(hidden > 0, width < 1300.);
        desk.up("space");
        desk.wait(400);
    }
}

async fn a_wide_row_stays_in(tag: &str, cx: &mut TestAppContext) {
    let wide = "q = 1000 k + 2000 k + 3000 k + 4000 k + 5000 k + 6000 k + 7000 s";
    let note = format!("# Tank\n\n$$\n{wide}\n$$\n\nTake them together.\n\n$$\nq = s{tag}\n$$\n");
    let study = json!({"study": 1, "rows": [
        {"row": wide.replace("q", "@1{q}").replace("7000 s", "@2{7000 s}")},
        {"row": format!("@1{{q}} = @2{{s}}{tag}"), "why": "Take them together"},
    ]});
    let mut desk = Desk::open(cx, &long(&note), Some(&study.to_string())).await;
    desk.cx.simulate_resize(size(px(560.), px(700.)));
    desk.wait(300);
    desk.point_at_formula(1);
    desk.down("space", false);
    desk.wait(180);
    let scale = desk.cx.update(|window, _| window.scale_factor());
    let mut widest = 0.;
    for _ in 0..40 {
        desk.wait(50);
        for stroke in desk.drawn() {
            let Stroke::Sign { sprite, offset, .. } = stroke else {
                continue;
            };
            let left = (sprite.place.left() + offset.x) / scale;
            let right = (sprite.place.right() + offset.x) / scale;
            assert!(left >= 0. && right <= 560., "{left} {right}");
            widest = f32::max(widest, right - left);
        }
    }
    assert!(widest > 300., "the wide row was there: {widest}");
    assert_eq!(desk.step(), Some(0));
    desk.up("space");
    desk.wait(400);
}

#[gpui::test]
async fn a_wide_row_stays_in_a_narrow_window(cx: &mut TestAppContext) {
    a_wide_row_stays_in("", cx).await;
}

#[gpui::test]
async fn a_wide_row_keeps_clear_of_a_number(cx: &mut TestAppContext) {
    a_wide_row_stays_in(r" \tag{3}", cx).await;
}

/// Beside a formula the lines of a reason stand in, and what lights up is only their letters.
#[gpui::test]
async fn a_reason_beside_a_formula_leaves_that_alone(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, TANK, Some(TANK_STUDY)).await;
    desk.cx.simulate_resize(size(px(1000.), px(700.)));
    desk.set_like_a_book(true);
    desk.wait(300);
    let formula = desk.formula(1);
    desk.point_at_formula(1);
    desk.look();
    desk.wait(1500);
    let lit = desk.lit();
    assert!(lit.len() > 1, "the reason has two lines: {lit:?}");
    for words in &lit {
        assert!(words.left() > formula.right(), "{words:?} {formula:?}");
    }
    assert_eq!(desk.reason(), None);
}

/// Neither a reason that lights up in the text nor the signs of a cut formula are seen of a note
/// that is partly kept from the reader.
async fn no_reason_lights_up_of_what_is_kept(cx: &mut TestAppContext, by: Keeping) {
    let mut desk = Desk::open(cx, &long(TANK), Some(TANK_STUDY)).await;
    desk.cx.simulate_resize(size(px(1000.), px(700.)));
    desk.wait(300);
    desk.point_at_formula(1);
    desk.look();
    desk.wait(1500);
    assert!(!desk.lit().is_empty(), "it is lit");
    assert!(!desk.drawn().is_empty());

    desk.keep_from_view(by);
    assert_eq!(desk.lit(), []);
    assert_eq!(desk.reason(), None);
    assert!(desk.is_clear());
    desk.up("space");
    desk.wait(600);
    desk.point_at_formula(1);
    desk.look();
    desk.wait(1500);
    assert_eq!(desk.lit(), [], "and none does");
    assert!(desk.is_clear());
}

#[gpui::test]
async fn no_reason_lights_up_during_an_exam(cx: &mut TestAppContext) {
    no_reason_lights_up_of_what_is_kept(cx, Keeping::Exam).await;
}

#[gpui::test]
async fn no_reason_lights_up_while_covers_lie(cx: &mut TestAppContext) {
    no_reason_lights_up_of_what_is_kept(cx, Keeping::Covers).await;
}

#[gpui::test]
async fn study_keys_do_not_show_a_reason_or_name_from_under_the_sheet(cx: &mut TestAppContext) {
    let source = format!("{ROWS}\n\nTake $a$ across.\n\nHere $a$ is the upper allowance.\n");
    let mut list: serde_json::Value = serde_json::from_str(&study_of_rows()).expect("the list");
    list["list"] = json!(["a  upper allowance"]);
    let mut desk = Desk::open(cx, &long(&source), Some(&list.to_string())).await;
    let editor = desk.editor.clone();
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    desk.up("space");
    desk.wait(500);
    editor.update_in(desk.cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let edge = snapshot.anchor_before(MultiBufferOffset(ROWS.len()));
        lay_sheet(editor, edge, window, cx);
    });
    desk.wait(500);
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), None);
    assert!(desk.named_at().is_empty());
    assert!(desk.reason().is_none());
    let note = desk.note();
    assert!(note.read_with(desk.cx, |note, _| note.says_under_sheet()));
    desk.up("space");
    desk.wait(500);
    editor.update_in(desk.cx, |editor, window, cx| lift_sheet(editor, window, cx));
    desk.wait(500);
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
}
