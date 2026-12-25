use pretty_assertions::assert_eq;

use super::*;
use crate::names::ways::{APART, are_apart, ink_of};

/// Fractions, whose upper signs are shut in from below. There is room over each of them.
const BEAM: &str = r"# A beam

It lies on two walls and carries the same load on each metre.

The walls share that load.

They push back from below.

$$
R = \frac{qL}{2}
$$

It bends less the higher it is.

It does so with the third power.

$$
I = \frac{b h^3}{12}
$$

Something else stands here.

And this stands under it.

$$
a = \frac{e}{\frac{c}{d}}
$$

There is a last one.

It stands in a box of its own.

> [!note] In a box
> $$
> S = \frac{M}{W}
> $$
";

const BEAM_NAMES: &str = r#"{"study": 1, "list": [
    "R  push of each wall",
    "q  load on each metre  value: $3$ kN/m",
    "L  from wall to wall  value: $4$ m",
    "I  how much it resists bending",
    "b  how wide it is",
    "h  how high it is",
    "a  the whole of it",
    "e  what is shared out",
    "c  the first part",
    "d  the second part",
    "S  what pulls at its lower side",
    "M  what bends it the most, half way between the walls  value: $6$ kNm",
    "W  how much its shape resists"
], "rows": []}"#;

impl Desk<'_> {
    /// The hairlines that are drawn, in pixels of the screen.
    fn hairlines(&mut self) -> Vec<(Vec<Point<f32>>, Hsla)> {
        let drawn = self.drawn().into_iter();
        let lines = drawn.filter_map(|stroke| match stroke {
            Stroke::Line { points, color } => Some((points, color)),
            _ => None,
        });
        lines.collect()
    }

    /// The ink of the signs of a formula, as the page has it.
    fn inks(&mut self, formula: usize) -> Vec<Bounds<f32>> {
        let editor = self.editor.clone();
        let (drawn, scale) = self.cx.update(|window, cx| {
            let drawn = formulas_on_page(&editor, cx).remove(formula);
            (drawn, window.scale_factor())
        });
        let cut = look::cut(&drawn.source, true, Vec::new()).expect("the formula is cut");
        let side = Side::new(Arc::new(cut), drawn.picture, drawn.picture, 0, scale);
        let signs = side.signs.iter();
        signs.map(|&sign| ink_of(&side, sign)).collect()
    }

    /// See [`crate::names::ways`].
    fn unit(&mut self) -> f32 {
        let editor = self.editor.clone();
        self.cx.update(|window, cx| {
            let (_, size) = markdown_live_preview::text_font(&editor, cx);
            size.as_f32() * window.scale_factor() / 19.
        })
    }

    /// Looks at the names of a formula until they have all come.
    fn look_at(&mut self, formula: usize) {
        self.point_at_formula(formula);
        self.look();
    }

    fn look_away(&mut self) {
        self.up("space");
        self.wait(300);
        assert!(self.drawn().is_empty());
    }

    /// The hairlines of a formula touch no sign and no other line.
    fn assert_lines_are_clear(&mut self, formula: usize, said: &str) {
        let unit = self.unit();
        let inks = self.inks(formula);
        let lines = self.hairlines();
        for (index, (line, _)) in lines.iter().enumerate() {
            let goes_back = |at: &[Point<f32>]| {
                (at[1].y - at[0].y) * (at[2].y - at[1].y) < -0.001
                    || (at[1].x - at[0].x) * (at[2].x - at[1].x) < -0.001
            };
            assert!(
                !line.windows(3).any(goes_back),
                "{said}: {line:?} goes back"
            );
            for ink in &inks {
                let corners = [
                    ink.origin,
                    ink.top_right(),
                    ink.bottom_right(),
                    ink.bottom_left(),
                    ink.origin,
                ];
                assert!(
                    are_apart(line, &corners, 0.9 * unit)
                        && !line.iter().any(|at| ink.contains(at)),
                    "{said}: {line:?} touches the sign at {ink:?}"
                );
            }
            for (other, _) in &lines[index + 1..] {
                assert!(
                    are_apart(line, other, (APART - 1.) * unit),
                    "{said}: {line:?} touches {other:?}"
                );
            }
        }
    }
}

/// Which of the names stand over a formula. All stand clear of it and of each other.
fn above(names: &[Bounds<Pixels>], formula: Bounds<Pixels>) -> Vec<bool> {
    for (index, name) in names.iter().enumerate() {
        assert!(!name.intersects(&formula), "{name:?} lies on {formula:?}");
        for other in &names[index + 1..] {
            assert!(!name.intersects(other), "{name:?} lies on {other:?}");
        }
    }
    let is_above = |name: &Bounds<Pixels>| name.bottom() < formula.top();
    names.iter().map(is_above).collect()
}

#[gpui::test]
async fn names_of_a_numerator_stand_above_and_the_others_below(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BEAM, Some(BEAM_NAMES)).await;
    for (formula, expected) in [
        (0, vec![false, true, true]),
        (1, vec![false, true, true]),
        // `e` over the whole fraction, and `c`, that is shut in on both sides, goes round.
        (2, vec![false, true, false, false]),
    ] {
        desk.look_at(formula);
        let names = desk.named_at();
        assert_eq!(above(&names, desk.formula(formula)), expected, "{formula}");
        assert_eq!(desk.hairlines().len(), names.len(), "{formula}");
        desk.assert_lines_are_clear(formula, "at rest");
        desk.look_away();
    }
}

#[gpui::test]
async fn without_room_above_all_names_stand_below(cx: &mut TestAppContext) {
    let note = "$$\nR = \\frac{qL}{2}\n$$\n\n$$\nI = \\frac{b h^3}{12}\n$$\n";
    let mut desk = Desk::open(cx, note, Some(BEAM_NAMES)).await;
    let formula = desk.formula(0);
    assert!(formula.top() < px(100.), "{formula:?}");
    desk.look_at(0);
    let names = desk.named_at();
    assert_eq!(above(&names, formula), [false; 3]);
    assert_eq!(desk.hairlines().len(), 3);
    desk.assert_lines_are_clear(0, "at the top");
}

#[gpui::test]
async fn no_two_hairlines_of_a_row_touch(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BEAM, Some(BEAM_NAMES)).await;
    for is_still in [false, true] {
        desk.cx.update(|_, cx| cx.set_reduce_motion(is_still));
        for width in [1100., 560.] {
            desk.cx.simulate_resize(size(px(width), px(1300.)));
            desk.wait(300);
            for formula in 0..4 {
                desk.look_at(formula);
                let count = desk.named_at().len();
                assert_eq!(desk.hairlines().len(), count, "{width} {formula}");
                desk.assert_lines_are_clear(formula, &format!("{width} {formula}"));
                desk.look_away();
            }
        }
    }
}

#[gpui::test]
async fn lines_do_not_cross_when_a_sign_stands_twice(cx: &mut TestAppContext) {
    let names = r#"{"study": 1, "list": ["x  a first", "y  a second", "z  a third"], "rows": []}"#;
    // In the second one the line of `x` goes to where it stands last, past that of `y`.
    for row in [r"x y = \frac{x}{2} + z", r"\frac{x}{2} + y = x + z"] {
        let mut desk = Desk::open(cx, &format!("$$\n{row}\n$$\n"), Some(names)).await;
        desk.look_at(0);
        assert_eq!(desk.hairlines().len(), 3, "{row}");
        desk.assert_lines_are_clear(0, row);
        let mut lines = desk.hairlines();
        lines.sort_by(|a, b| a.0[0].x.total_cmp(&b.0[0].x));
        let end = |line: &Vec<Point<f32>>| line.last().map(|end| end.x);
        assert!(
            lines.is_sorted_by(|a, b| end(&a.0) < end(&b.0)),
            "{row}: {lines:?}"
        );
        desk.look_away();
        // `x` has a line to each place that can be reached from the side of its name.
        desk.look_at(0);
        desk.press("tab");
        desk.wait(600);
        assert_eq!(desk.hairlines().len(), 1);
        desk.assert_lines_are_clear(0, row);
        desk.look_away();
        cx.executor().run_until_parked();
    }
}

#[gpui::test]
async fn a_box_grows_up_and_down_for_its_names(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BEAM, Some(BEAM_NAMES)).await;
    desk.cx.simulate_resize(size(px(1100.), px(1300.)));
    desk.wait(300);
    let tinted = desk.boxes()[0];
    let formula = desk.formula(3);
    desk.look_at(3);
    let names = desk.named_at();
    assert_eq!(above(&names, formula), [false, true, false]);
    let grounds = desk.grounds();
    let (over, under): (Vec<Bounds<Pixels>>, Vec<Bounds<Pixels>>) = grounds
        .iter()
        .copied()
        .partition(|ground| ground.center().y < formula.center().y);
    let ([over], [under]) = (over.as_slice(), under.as_slice()) else {
        panic!("one over the row and one under it: {grounds:?}");
    };
    assert!(
        over.top() < names[1].top() && over.top() < tinted.top(),
        "{over:?} {names:?} {tinted:?}"
    );
    assert!(under.bottom() > names[0].bottom().max(names[2].bottom()));
    for ground in [over, under] {
        assert!((ground.left() - tinted.left()).abs() < px(1.));
        assert!((ground.right() - tinted.right()).abs() < px(1.));
    }
    desk.look_away();
}

#[gpui::test]
async fn tab_goes_from_left_to_right_over_both_sides(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BEAM, Some(BEAM_NAMES)).await;
    desk.look_at(0);
    let names = desk.named_at();
    let mut feet = Vec::new();
    for thing in 0..3 {
        desk.press("tab");
        desk.wait(600);
        assert_eq!(desk.names(), Some((0, Some(thing), 3)));
        let lines = desk.hairlines();
        assert_eq!(lines.len(), 1, "only the line of the one that is meant");
        // It goes to its own name.
        let end = lines[0].0.last().expect("an end").x;
        let scale = desk.cx.update(|window, _| window.scale_factor());
        assert!((end / scale - names[thing].center().x.as_f32()).abs() < 5.);
        feet.push(lines[0].0[0].x);
    }
    assert!(feet.is_sorted_by(|a, b| a < b), "{feet:?}");
}
