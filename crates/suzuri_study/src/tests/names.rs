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

/// Set like a book, where each reason stands beside its formula.
const BESIDE: &str = r"# A beam

It lies on two walls. Each metre of it carries the same.

**Step 1, share the load.** By symmetry each wall pushes back with one half of all that lies on the beam, and no more:

$$
R = \frac{qL}{2}
$$

**Step 2, name the rest.** What is left has a name:

$$
R = m v
$$

**Step 3.** And so it ends:

$$
R = b
$$

That is all there is to it.
";

const FIRST_REASON: &str = "Step 1, share the load.** By symmetry each wall pushes back with one half of all that lies on the beam, and no more:";
const SECOND_REASON: &str = "Step 2, name the rest.** What is left has a name:";

impl Desk<'_> {
    /// How much is to be seen of the letters of a row of text: the least and the most.
    fn seen_of(&mut self, text: Bounds<Pixels>) -> (f32, f32) {
        let mut seen = (1f32, 0f32);
        for across in [0.02, 0.3, 0.6, 0.98] {
            for down in [0.14, 0.3, 0.5, 0.7, 0.86] {
                let at = text.origin + point(text.size.width * across, text.size.height * down);
                let through = self.seen_through(at);
                seen = (seen.0.min(through), seen.1.max(through));
            }
        }
        seen
    }

    async fn write_names(&mut self, names: &str) {
        self.file_system
            .atomic_write(path!("/notes/rod.study").into(), names.to_string())
            .await
            .expect("written");
        self.wait(300);
    }

    fn set_text_size(&mut self, text_size: f32) {
        self.cx.update(|_, cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    let page = settings.markdown_live_preview.get_or_insert_default();
                    page.reading.get_or_insert_default().font_size = Some(text_size);
                });
            });
        });
        self.wait(300);
    }
}

#[gpui::test]
async fn text_beside_a_formula_goes_in_whole_lines(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BESIDE, Some(BEAM_NAMES)).await;
    desk.set_like_a_book(true);
    // With names on both sides, and only under it.
    for names in [
        BEAM_NAMES.to_string(),
        BEAM_NAMES
            .replace("\"q  ", "\"u  ")
            .replace("\"L  ", "\"l  "),
    ] {
        desk.write_names(&names).await;
        for text_size in [16., 19., 24.] {
            desk.set_text_size(text_size);
            let formula = desk.formula(0);
            let rows = desk.words(FIRST_REASON);
            assert!(rows.len() > 2, "{text_size}: {rows:?}");
            let is_beside = |row: &Bounds<Pixels>| row.left() > formula.right();
            assert!(rows.iter().all(is_beside), "{text_size}: {rows:?}");
            desk.look_at(0);
            let named = desk.named_at();
            let (mut gone, mut whole) = (0, 0);
            for row in rows {
                let seen = desk.seen_of(row);
                if seen.1 == 0. {
                    gone += 1;
                } else {
                    whole += 1;
                    assert_eq!(seen.0, seen.1, "{text_size}: {row:?} by {formula:?}");
                    assert!(!named.iter().any(|name| name.intersects(&row)));
                }
            }
            assert!(gone > 0 && whole > 0, "{text_size}: {gone} {whole}");
            desk.look_away();
        }
    }
}

#[gpui::test]
async fn the_line_at_the_height_of_the_row_stays(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BESIDE, Some(BEAM_NAMES)).await;
    desk.set_like_a_book(true);
    let formula = desk.formula(1);
    let row = desk.words(SECOND_REASON)[0];
    assert!(row.left() > formula.right() && (row.center() - formula.center()).y.abs() < px(4.));
    desk.look_at(1);
    assert_eq!(desk.seen_of(row), (1., 1.), "nothing lies on it");
    desk.look_away();
}

#[gpui::test]
async fn the_words_beside_come_back(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BESIDE, Some(BEAM_NAMES)).await;
    desk.set_like_a_book(true);
    let rows = desk.words(FIRST_REASON);
    desk.look_at(0);
    assert!(rows.iter().any(|row| desk.seen_of(*row).1 == 0.));
    desk.look_away();
    assert!(rows.iter().all(|row| desk.seen_of(*row) == (1., 1.)));
}

const CALLOUTS: &str = r"# A beam

It lies on two walls and carries the same load on each metre.

> [!tip] Over it
> The walls share the load. They push back from below, and each of them takes one half of it.

$$
R = \frac{qL}{2}
$$

> [!warning] Under it
> Only while the load is the same on each metre.
>
> So look at the load first.

And here it ends.
";

impl Desk<'_> {
    /// The colour that the last thing has which hides the page at this place.
    fn cover_at(&mut self, at: Point<Pixels>) -> Option<Hsla> {
        let scale = self.cx.update(|window, _| window.scale_factor());
        let at = at.map(|value| value.as_f32() * scale);
        let drawn = self.drawn().into_iter();
        let covers = drawn.filter_map(|stroke| match stroke {
            Stroke::Fill { bounds, color, .. } if color.a == 1. && bounds.contains(&at) => {
                Some(color)
            }
            _ => None,
        });
        covers.last()
    }
}

#[gpui::test]
async fn a_callout_goes_with_its_colour(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, CALLOUTS, Some(BEAM_NAMES)).await;
    let page = desk.cx.read(|cx| cx.theme().colors().editor_background);
    let boxes = desk.boxes();
    let formula = desk.formula(0);
    assert_eq!(boxes.len(), 2);
    assert!(boxes[0].bottom() < formula.top() && formula.bottom() < boxes[1].top());
    desk.look_at(0);
    let names = desk.named_at();
    assert_eq!(above(&names, formula), [false, true, true]);
    for tinted in &boxes {
        assert!(names.iter().any(|name| name.intersects(tinted)));
        for at in [
            tinted.origin + point(px(3.), px(8.)),
            tinted.center(),
            tinted.bottom_right() - point(px(8.), px(3.)),
        ] {
            assert_eq!(desk.cover_at(at), Some(page), "{tinted:?} at {at:?}");
        }
    }
    desk.look_away();
    assert_eq!(desk.boxes(), boxes);
}

/// Rows close to each other, with marks over their signs and strokes under them.
const DOTTED: &str = r"$$
\begin{aligned}
u &= \frac{a}{b} \\
\ddot{u} &= \frac{\dot{\bar{p}}'}{\underline{h}_j} + \hat{y}'' + \dot{\Theta} \\
\dot{w} &= \frac{\bar{c}}{\dot{d}} + \vec{y}
\end{aligned}
$$

And here it ends.
";

const DOTTED_NAMES: &str = r#"{"study": 1, "list": [
    "u  how far it sinks",
    "a  the first part",
    "b  the second part",
    "\\ddot{u}  how fast that changes",
    "\\dot{\\bar{p}}'  the push on it",
    "\\dot{\\Theta}  how fast it turns",
    "\\dot{w}  the last of it",
    "\\bar{c}  the third part",
    "\\dot{d}  what it is shared by"
], "rows": []}"#;

#[gpui::test]
async fn nothing_stays_of_the_rows_that_step_aside(cx: &mut TestAppContext) {
    let filler = "A line before it.\n\n".repeat(6);
    let mut desk = Desk::open(cx, &format!("{filler}{DOTTED}"), Some(DOTTED_NAMES)).await;
    let editor = desk.editor.clone();
    for text_size in [16., 19., 23.] {
        desk.set_text_size(text_size);
        let (drawn, scale) = desk.cx.update(|window, cx| {
            let drawn = formulas_on_page(&editor, cx).remove(0);
            (drawn, window.scale_factor())
        });
        let cut = look::cut(&drawn.source, true, Vec::new()).expect("the formula is cut");
        let cut = Arc::new(cut);
        let rows = desk.rows();
        let signs_of = |row: usize| {
            let side = Side::new(cut.clone(), drawn.picture, rows[row], row, scale);
            let signs = side.signs.iter();
            signs.map(|&sign| ink_of(&side, sign)).collect::<Vec<_>>()
        };
        for row in 0..3 {
            desk.point_at(row);
            desk.look();
            assert!(
                desk.names().is_some(),
                "{text_size} {row} {:?} {} {:?} {:?}",
                desk.step(),
                desk.unknown_held(),
                desk.rows(),
                rows
            );
            let names = desk.named_at();
            let is_named = |is_above: bool| {
                let is_there =
                    |name: &Bounds<Pixels>| (name.center().y < rows[row].center().y) == is_above;
                names.iter().any(is_there)
            };
            for other in (0..3).filter(|&other| other != row && is_named(other < row)) {
                for ink in signs_of(other) {
                    for (across, down) in [(0., 0.), (1., 0.), (0.5, 0.5), (0., 1.), (1., 1.)] {
                        let at =
                            ink.origin + point(ink.size.width * across, ink.size.height * down);
                        let at = at.map(|value| px(value / scale));
                        assert!(
                            desk.cover_at(at).is_some(),
                            "{text_size}: {ink:?} of row {other} is seen beside row {row} at {:?}, {names:?} {:?}",
                            rows[row],
                            desk.drawn()
                                .iter()
                                .filter(|s| matches!(s, Stroke::Fill { .. }))
                                .collect::<Vec<_>>()
                        );
                    }
                }
            }
            desk.look_away();
        }
    }
}
