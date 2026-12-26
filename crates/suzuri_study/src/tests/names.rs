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
    /// The pieces of the hairlines that are drawn, in pixels of the screen. The pieces of one
    /// line come one after the other.
    fn pieces_of_hairlines(&mut self) -> Vec<(Vec<Point<f32>>, Hsla)> {
        let drawn = self.drawn().into_iter();
        let lines = drawn.filter_map(|stroke| match stroke {
            Stroke::Line { points, color } => Some((points, color)),
            _ => None,
        });
        lines.collect()
    }

    /// The hairlines as if they went on behind the lines of text that they go across.
    fn hairlines(&mut self) -> Vec<(Vec<Point<f32>>, Hsla)> {
        let mut lines: Vec<(Vec<Point<f32>>, Hsla)> = Vec::new();
        for (points, color) in self.pieces_of_hairlines() {
            match lines.last_mut() {
                Some((line, of_line)) if *of_line == color => line.extend(points),
                _ => lines.push((points, color)),
            }
        }
        lines
    }

    /// No hairline runs through these letters, and each has a piece at its sign and one at its
    /// name, which stand over each other. Gives back how many lines go across letters.
    fn assert_no_line_is_in_letters(&mut self, letters: &[Bounds<f32>], said: &str) -> usize {
        let unit = self.unit();
        let scale = self.cx.update(|window, _| window.scale_factor());
        let on_screen = |name: Bounds<Pixels>| name.map(|value| value.as_f32() * scale);
        let names = self.named_at().into_iter().map(on_screen);
        let names = names.collect::<Vec<_>>();
        let long = |line: &[Point<f32>]| {
            let long = |ends: &[Point<f32>]| (ends[1].x - ends[0].x).hypot(ends[1].y - ends[0].y);
            line.windows(2).map(long).sum::<f32>()
        };
        let is_in = |line: &[Point<f32>], text: &Bounds<f32>| {
            line.windows(2).any(|ends| {
                let steps = 1 + long(ends) as usize;
                let at = |step: usize| ends[0] + (ends[1] - ends[0]) * (step as f32 / steps as f32);
                (0..=steps).any(|step| text.contains(&at(step)))
            })
        };
        let pieces = self.pieces_of_hairlines();
        for (piece, _) in &pieces {
            for text in letters {
                assert!(!is_in(piece, text), "{said}: {piece:?} is in {text:?}");
            }
        }
        for name in &names {
            let is_at_it = |(piece, _): &&(Vec<Point<f32>>, Hsla)| {
                piece.last().is_some_and(|end| {
                    let away = (name.top() - end.y).max(end.y - name.bottom());
                    (name.left()..name.right()).contains(&end.x) && away < 7. * unit
                })
            };
            let piece = pieces.iter().find(is_at_it);
            let seen = piece.map(|(piece, _)| long(piece));
            assert!(
                seen.is_some_and(|long| long >= 3.5 * unit),
                "{said}: {seen:?} of a line is to be seen at {name:?}: {pieces:?}"
            );
        }
        let lines = self.hairlines();
        assert_eq!(lines.len(), names.len(), "{said}");
        let is_cut =
            |(line, _): &&(Vec<Point<f32>>, Hsla)| letters.iter().any(|text| is_in(line, text));
        lines.iter().filter(is_cut).count()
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
    pub(super) fn look_at(&mut self, formula: usize) {
        self.point_at_formula(formula);
        self.look();
    }

    pub(super) fn look_away(&mut self) {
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
async fn pointing_inside_a_quantity_finds_the_mark_on_that_sign(cx: &mut TestAppContext) {
    let note = r"$$
\abs*{\vb*{x}} + \vb a*b = y
$$

$$
\SI{3e5}{\square m} = y
$$

$$
\numrange{3e2}{5e7} = y
$$";
    let file = r#"{"study":1,"list":["x  offset","a  first","b  second","y  result","@start  first digit","m  metre"],"rows":[
        {"row":"\\SI{@start{3}e5}{\\square m} = y"},
        {"row":"\\numrange{@start{3}e2}{5e7} = y"}
    ]}"#;
    let mut desk = Desk::open(cx, note, Some(file)).await;
    let mut seen = Vec::new();
    for (formula, sign) in [(0, "x"), (0, "a*"), (1, "3"), (1, "m}"), (2, "3")] {
        desk.look_at(formula);
        let editor = desk.editor.clone();
        let drawn = desk
            .cx
            .update(|_, cx| formulas_on_page(&editor, cx).remove(formula));
        let at = drawn.source.find(sign).expect("sign in the formula");
        let place = math_render::sign_places(&drawn.source, math_render::MathStyle::Display)
            .expect("drawn")
            .into_iter()
            .find(|p| p.source == (at..at + 1))
            .expect("sign drawn");
        let size = math_render::render_to_svg(
            &drawn.source,
            math_render::MathStyle::Display,
            &math_render::MathTheme::default(),
        )
        .expect("drawn");
        let scale = drawn.picture.size.width / size.width_em;
        let point = drawn.picture.origin
            + point(
                scale * ((place.left_em + place.right_em) / 2.),
                scale * ((place.top_em + place.bottom_em) / 2.),
            );
        desk.cx.simulate_mouse_move(point, None, Modifiers::none());
        desk.draw();
        desk.wait(250);
        seen.push(desk.names());
        desk.look_away();
    }
    assert_eq!(
        seen,
        [
            Some((0, Some(0), 4)),
            Some((0, Some(1), 4)),
            Some((1, Some(0), 3)),
            Some((1, Some(1), 3)),
            Some((2, Some(0), 2))
        ]
    );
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
    pub(super) fn seen_of(&mut self, text: Bounds<Pixels>) -> (f32, f32) {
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

    /// Where the rows of a formula with several are.
    fn formula_rows(&mut self, formula: usize) -> Vec<Bounds<Pixels>> {
        let editor = self.editor.clone();
        let drawn = self
            .cx
            .update(|_, cx| formulas_on_page(&editor, cx).remove(formula));
        let em = drawn.picture.size.width / drawn.width_em;
        let rows = drawn.rows.iter().map(|row| {
            let at = |x: Pixels, em_down: f32| point(x, drawn.picture.top() + em * em_down);
            Bounds::from_corners(
                at(drawn.picture.left(), row.top_em),
                at(drawn.picture.right(), row.bottom_em),
            )
        });
        rows.collect()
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

/// Names that need more room than the reason leaves them.
const LONG_NAMES: &str = r#"{"study": 1, "list": [
    "R  what each of the walls gives back to the beam from below, also at night  value: $6$ kN",
    "q  what every single metre of the beam has to carry all day  value: $3$ kN/m",
    "L  how far it is from the middle of one wall to the middle of the other  value: $4$ m"
], "rows": []}"#;

const MANY_NAMES: &str = r#"{"study": 1, "list": [
    "R  push of each wall",
    "q  load on each metre",
    "L  from wall to wall",
    "k  how stiff the wall is",
    "s  how far it sinks",
    "t  how long it lies there",
    "u  what the snow adds in winter"
], "rows": []}"#;

#[gpui::test]
async fn a_reason_beside_a_formula_stays_whole(cx: &mut TestAppContext) {
    let only_under = BEAM_NAMES
        .replace("\"q  ", "\"u  ")
        .replace("\"L  ", "\"l  ");
    let few = [BEAM_NAMES, &only_under, LONG_NAMES];
    let (stays, _) = whole_or_gone(BESIDE, &few, cx).await;
    assert!(stays > 4, "{stays}");
}

/// The names stand in two lines before it has to go.
#[gpui::test]
async fn a_reason_beside_many_names_stays(cx: &mut TestAppContext) {
    let many = BESIDE.replace(r"R = \frac{qL}{2}", r"R = \frac{q L}{k} + \frac{s t}{u}");
    let (stays, goes) = whole_or_gone(&many, &[MANY_NAMES], cx).await;
    assert!(stays > 4 && goes == 0, "{stays} {goes}");
}

#[gpui::test]
async fn a_long_reason_stays_when_the_names_move_past_it(cx: &mut TestAppContext) {
    let more = BESIDE.replace(
        r"R = \frac{qL}{2}",
        r"R = \frac{q L}{k} + \frac{s t}{u} + a b c d e f",
    );
    let names = MANY_NAMES.replace(
        "\"R  push",
        r#""a  the first one", "b  the second one", "c  the third one", "d  the fourth one",
    "e  the fifth one", "f  the last one", "R  push"#,
    );
    let (stays, goes) = whole_or_gone(&more, &[&names], cx).await;
    assert!(stays > 0 && goes == 0, "{stays} {goes}");
}

/// How often the first reason of a note is left alone by the names, and how often it steps aside.
async fn whole_or_gone(note: &str, names: &[&str], cx: &mut TestAppContext) -> (usize, usize) {
    let mut desk = Desk::open(cx, note, Some(names[0])).await;
    desk.set_like_a_book(true);
    let (mut stays, mut goes) = (0, 0);
    for width in [1252., 900., 760., 640.] {
        desk.cx.simulate_resize(size(px(width), px(1300.)));
        for names in names {
            desk.write_names(names).await;
            for text_size in [16., 19., 24.] {
                desk.set_text_size(text_size);
                let formula = desk.formula(0);
                let rows = desk.words(FIRST_REASON);
                let is_beside = rows.iter().all(|row| row.left() > formula.right());
                desk.look_at(0);
                let named = desk.named_at();
                assert!(!named.is_empty());
                let looked_at = desk.names().map(|(formula, ..)| formula);
                assert_eq!(looked_at, Some(0), "{width} {text_size}");
                let seen = rows
                    .iter()
                    .map(|row| desk.seen_of(*row))
                    .collect::<Vec<_>>();
                let said = format!("{width} {text_size}: {rows:?} {seen:?} by {formula:?}");
                assert!(
                    seen.iter().all(|one| *one == (seen[0].0, seen[0].0)),
                    "{said}"
                );
                if is_beside {
                    assert!([0., 1.].contains(&seen[0].0), "{said}");
                    if seen[0].0 == 1. {
                        stays += 1;
                        let is_free =
                            |name: &Bounds<Pixels>| !rows.iter().any(|row| row.intersects(name));
                        assert!(named.iter().all(is_free), "{said} {named:?}");
                    } else {
                        goes += 1;
                    }
                }
                desk.look_away();
                assert!(rows.iter().all(|row| desk.seen_of(*row) == (1., 1.)));
            }
        }
    }
    (stays, goes)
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
        let mut covers = drawn.filter_map(|stroke| match stroke {
            Stroke::Fill { bounds, color, .. } if color.a == 1. && bounds.contains(&at) => {
                Some(color)
            }
            _ => None,
        });
        covers.next_back()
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

/// The tips of its triangles come close to the signs over them.
const PEAKED: &str = r"$$
\begin{aligned}
\frac{1}{r} \frac{\partial (r u_r)}{\partial r} &= -\frac{\Delta u}{L} \\
\frac{\partial (r u_r)}{\partial r} &= -\frac{\Delta u}{L} r \\
r u_r &= -\frac{\Delta u}{2 L} r^2 + f(z)
\end{aligned}
$$

And here it ends.
";

const PEAKED_NAMES: &str = r#"{"study": 1, "list": [
    "r  how far from the axis",
    "u_r  how fast it goes there",
    "\\Delta u  what it gains on its way",
    "L  how long the pipe is"
], "rows": []}"#;

#[gpui::test]
async fn the_dots_of_other_rows_stay_in_sight(cx: &mut TestAppContext) {
    other_rows_stay(DOTTED, DOTTED_NAMES, cx).await;
}

#[gpui::test]
async fn the_tips_of_other_rows_stay_in_sight(cx: &mut TestAppContext) {
    other_rows_stay(PEAKED, PEAKED_NAMES, cx).await;
}

async fn other_rows_stay(note: &str, names: &str, cx: &mut TestAppContext) {
    let filler = "A line before it.\n\n".repeat(6);
    let mut desk = Desk::open(cx, &format!("{filler}{note}"), Some(names)).await;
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
            let inks = signs.map(|&sign| ink_of(&side, sign));
            let height = rows[row].map(|value| value.as_f32() * scale);
            inks.filter(|ink| (height.top()..height.bottom()).contains(&ink.center().y))
                .collect::<Vec<_>>()
        };
        for row in 0..3 {
            desk.point_at(row);
            desk.look();
            assert!(desk.names().is_some(), "{text_size} {row}");
            let names = desk.named_at();
            assert!(!names.is_empty());
            for other in (0..3).filter(|&other| other != row) {
                assert!(
                    !names.iter().any(|name| name.intersects(&rows[other])),
                    "{text_size}: names of row {row} lie on row {other}"
                );
                let mut covered = Vec::new();
                for ink in signs_of(other) {
                    for (across, down) in [(0., 0.), (1., 0.), (0.5, 0.5), (0., 1.), (1., 1.)] {
                        let at =
                            ink.origin + point(ink.size.width * across, ink.size.height * down);
                        let at = at.map(|value| px(value / scale));
                        covered.push(desk.cover_at(at).is_some());
                    }
                }
                assert!(
                    covered.iter().all(|one| !*one),
                    "{text_size}: part of row {other} is hidden beside row {row}"
                );
            }
            desk.look_away();
        }
    }
}

impl Desk<'_> {
    /// The line beside the chosen row, in the frame that is on the screen.
    fn line_beside(&mut self, row: usize) -> Option<Bounds<Pixels>> {
        let row = self.rows()[row];
        self.cx.update(|window, _| {
            let scale = window.scale_factor();
            let quads = window.painted_quads().into_iter();
            let places = quads.map(|quad| quad.bounds.map(|value| px(value.0 / scale)));
            places
                .filter(|place| place.size.width == px(2.) && place.right() <= row.left())
                .find(|place| (place.center() - row.center()).y.abs() < px(1.))
        })
    }

    /// How far the names and their hairlines stay from the line, if both are on the page.
    fn from_line_to_names(&mut self, row: usize) -> Option<f32> {
        let line = self.line_beside(row)?;
        self.names()?;
        let scale = self.cx.update(|window, _| window.scale_factor());
        let mut places = self.named_at();
        for (points, _) in self.pieces_of_hairlines() {
            places.extend(points.windows(2).map(|ends| {
                let ends = [ends[0], ends[1]].map(|at| at.map(|value| px(value / scale)));
                let corner = |of: fn(Pixels, Pixels) -> Pixels| {
                    point(of(ends[0].x, ends[1].x), of(ends[0].y, ends[1].y))
                };
                Bounds::from_corners(corner(Pixels::min), corner(Pixels::max))
            }));
        }
        let apart = places.iter().map(|place| {
            let across = (line.left() - place.right()).max(place.left() - line.right());
            let down = (line.top() - place.bottom()).max(place.top() - line.bottom());
            across.max(down).as_f32()
        });
        apart.min_by(f32::total_cmp)
    }
}

#[gpui::test]
async fn the_line_beside_a_chosen_row_touches_no_name(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, DOTTED, Some(DOTTED_NAMES)).await;
    for width in [1252., 640.] {
        desk.cx.simulate_resize(size(px(width), px(1300.)));
        desk.wait(1000);
        for row in 0..3 {
            desk.choose(row);
            assert!(desk.line_beside(row).is_some());
            let mut times_both = 0;
            for key in ["space", "tab", ""] {
                match key {
                    "space" => desk.down(key, false),
                    "tab" => desk.press(key),
                    _ => desk.up("space"),
                }
                for _ in 0..20 {
                    desk.wait(20);
                    if let Some(apart) = desk.from_line_to_names(row) {
                        times_both += 1;
                        assert!(apart >= 6., "{width} {row} {key}: {apart}");
                    }
                }
                let is_open = desk.names().is_some();
                assert_eq!(is_open, !key.is_empty());
                assert_eq!(desk.line_beside(row).is_some(), !is_open);
            }
            assert!(times_both > 0, "one fades while the other comes");
        }
    }
}

/// A page with all kinds of things above and below a row in its middle.
const LONG_PAGE: &str = r"# A beam

It lies on two walls and carries the same load on each metre.

> [!tip] Far above
> The walls share the load, and each of them takes one half of it.

A line that stands between the boxes, far from all names.

> [!tip] Right above
> They push back from below.
>
> So look at the load first.

$$
R = \frac{qL}{2}
$$

A first paragraph below, which is long enough to be written on two lines of the page, or on three of them where the window is narrow.

$$
\begin{aligned}
c &= d \\
e &= f \\
g &= h
\end{aligned}
$$

> [!warning] Below
> Only while the load is the same on each metre.

| one | two |
|-----|-----|
| three | four |

The last line of the page.
";

#[gpui::test]
async fn the_page_stays_where_no_name_comes(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, LONG_PAGE, Some(BEAM_NAMES)).await;
    for (width, text_size) in [(1252., 16.), (1252., 19.), (640., 19.)] {
        desk.cx.simulate_resize(size(px(width), px(1500.)));
        desk.set_text_size(text_size);
        let boxes = desk.boxes();
        assert_eq!(boxes.len(), 3);
        let mut lines = [
            "It lies on two walls and carries the same load on each metre.",
            "The walls share the load, and each of them takes one half of it.",
            "A line that stands between the boxes, far from all names.",
            "They push back from below.",
            "So look at the load first.",
            "A first paragraph below, which is long enough to be written on two lines of the page, or on three of them where the window is narrow.",
            "Only while the load is the same on each metre.",
            "The last line of the page.",
        ]
        .into_iter()
        .flat_map(|line| desk.words(line))
        .collect::<Vec<_>>();
        lines.extend(desk.formula_rows(1));
        desk.look_at(0);
        let row = desk.formula(0);
        let names = desk.named_at();
        assert_eq!(above(&names, row), [false, true, true]);
        let end = |is_above: bool| {
            let here = names
                .iter()
                .filter(|name| (name.center().y < row.center().y) == is_above);
            if is_above {
                here.map(|name| name.top()).reduce(Pixels::min)
            } else {
                here.map(|name| name.bottom()).reduce(Pixels::max)
            }
            .expect("there are names on both sides")
        };
        let (top, bottom) = (end(true), end(false));
        let letters_of = |line: Bounds<Pixels>| {
            crate::names::letters_of(line.map(|value| value.as_f32())).map(px)
        };
        let is_among = |line: &Bounds<Pixels>| {
            let letters = letters_of(*line);
            letters.bottom() > top && letters.top() < bottom
        };
        let mut dimmed = [0, 0];
        for line in lines {
            let seen = desk.seen_of(line);
            let said = format!("{width} {text_size}: {line:?} {seen:?}, names {top:?}..{bottom:?}");
            assert_eq!(seen.0, seen.1, "a line is whole or gone: {said}");
            if is_among(&line) {
                assert_eq!(seen.0, 0., "{said}");
            }
            if seen.0 > 0. {
                let letters = letters_of(line);
                let away = (top - letters.bottom()).max(letters.top() - bottom);
                assert!(away > px(1.5), "it is clear of the names: {said}");
                assert!(seen.0 < 0.6, "it is dimmed: {said}");
                dimmed[usize::from(line.top() > row.top())] += 1;
            }
        }
        // Above there are the first two paragraphs and the box between them, below the last line,
        // the box and at least one row.
        assert!(
            dimmed[0] >= 3 && dimmed[1] >= 3,
            "{width} {text_size}: {dimmed:?}"
        );
        // A box is there with its words or not at all.
        let page = desk.cx.read(|cx| cx.theme().colors().editor_background);
        for tinted in boxes {
            let air = px(2. * desk.unit() / 2.);
            let is_gone = tinted.bottom() > top - air && tinted.top() < bottom + air;
            for at in [
                tinted.origin + point(px(3.), px(8.)),
                tinted.center(),
                tinted.bottom_right() - point(px(8.), px(3.)),
            ] {
                let cover = desk.cover_at(at);
                assert_eq!(
                    cover == Some(page),
                    is_gone,
                    "{width}: {tinted:?} {cover:?}"
                );
            }
        }
        desk.look_away();
    }
}

/// Two steps with words on one line and on several, and a numbered one with its words over it.
pub(super) const CUT: &str = r"# A beam

**Step 1, share the load.** By symmetry each wall pushes back with one half of all that lies on it:

$$
R = \frac{qL}{2}
$$

**Step 2, cut it at $x$.** Take moments about the cut, and count what sags as positive:

$$
M = \frac{q L}{k} + \frac{s t}{u}
$$

**Step 3, insert $R$.** What sags counts as positive:

$$
M = \frac{q x}{2} (L - x) \tag{1}
$$

---

## What comes next

And here it ends.
";

const CUT_WORDS: [&str; 3] = [
    "Step 1, share the load.** By symmetry each wall pushes back with one half of all that lies on it:",
    "Step 2, cut it at $x$.** Take moments about the cut, and count what sags as positive:",
    "Step 3, insert $R$.** What sags counts as positive:",
];

pub(super) const CUT_NAMES: &str = r#"{"study": 1, "list": [
    "R  push of each wall",
    "M  bending moment",
    "x  distance from the left wall",
    "q  load on each metre  value: $3$ kN/m",
    "L  span between the walls  value: $4$ m",
    "k  how stiff the wall is",
    "s  how far it sinks",
    "t  how long it lies there",
    "u  what the snow adds in winter"
], "rows": []}"#;

/// Of each sentence there is all or nothing, and no name and no line lies on one that is there.
#[gpui::test]
async fn a_sentence_goes_or_stays_as_a_whole(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, CUT, Some(CUT_NAMES)).await;
    desk.set_like_a_book(true);
    let (mut stays, mut goes) = (0, 0);
    for width in [1252., 900., 700., 560.] {
        for formula in 0..3 {
            for is_at_the_foot in [false, true] {
                desk.cx.simulate_resize(size(px(width), px(1300.)));
                desk.wait(300);
                if is_at_the_foot {
                    let height = desk.formula(formula).bottom() + px(24.);
                    desk.cx.simulate_resize(size(px(width), height));
                    desk.wait(300);
                }
                let scale = desk.cx.update(|window, _| window.scale_factor());
                desk.look_at(formula);
                let names = desk.named_at();
                assert!(!names.is_empty());
                let lines = desk.hairlines();
                let lit = desk.lit();
                for (step, words) in CUT_WORDS.iter().enumerate() {
                    let rows = desk.words(words);
                    let said = format!("{width} {formula} {is_at_the_foot}, step {step}");
                    let seen = rows.iter().map(|row| desk.seen_of(*row));
                    let seen = seen.collect::<Vec<_>>();
                    let Some(first) = seen.first().copied() else {
                        continue;
                    };
                    assert!(
                        seen.iter().all(|one| *one == (first.0, first.0)),
                        "{said}: {seen:?}"
                    );
                    if first.0 == 0. {
                        let over = |row: &Bounds<Pixels>| lit.iter().any(|lit| lit.intersects(row));
                        assert!(!rows.iter().any(over), "{said}: it is lit where it is gone");
                        assert_eq!(step, formula, "{said}: a neighbouring reason is gone");
                        goes += 1;
                        continue;
                    }
                    stays += usize::from(step == formula);
                    for row in &rows {
                        let letters = row.map(|value| value.as_f32() * scale);
                        let letters = crate::names::letters_of(letters);
                        assert!(!names.iter().any(|name| name.intersects(row)), "{said}");
                        for (line, _) in &lines {
                            assert!(!line.iter().any(|at| letters.contains(at)), "{said}");
                        }
                    }
                }
                desk.look_away();
            }
        }
    }
    assert!(stays > 20, "{stays} {goes}");
}

/// The other steps stay dimmed, with their words and numbers.
#[gpui::test]
async fn names_leave_the_other_steps_in_sight(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, CUT, Some(CUT_NAMES)).await;
    desk.set_like_a_book(true);
    desk.cx.simulate_resize(size(px(1252.), px(1300.)));
    desk.wait(300);
    let rows = CUT_WORDS.map(|words| desk.words(words));
    let formulas = [0, 1, 2].map(|formula| desk.formula(formula));
    assert!(rows[0][0].left() > formulas[0].right() && rows[1][0].left() > formulas[1].right());

    desk.look_at(0);
    for row in rows[1].iter().chain(&rows[2]).chain(&formulas[1..]) {
        let seen = desk.seen_of(*row);
        assert!(0. < seen.0 && seen.1 < 0.6, "it is dimmed: {seen:?}");
    }
    desk.look_away();

    // Its number, which stands far from the formula, stays too.
    desk.look_at(1);
    let names = desk.named_at();
    assert!(names.iter().all(|name| !name.intersects(&formulas[2])));
    let editor = desk.editor.clone();
    let (edge, things) = desk.cx.update(|window, cx| {
        let column = markdown_live_preview::drawn_column(&editor, window, cx);
        let things = markdown_live_preview::things_on_page(&editor, cx);
        (column.map(|column| column.left + column.width), things)
    });
    let edge = edge.expect("the page is drawn");
    assert!(edge > formulas[2].right() + px(100.));
    let number = point(edge - px(8.), formulas[2].center().y);
    assert_eq!(desk.cover_at(number), None);
    // So does a line across the page.
    let rule = things
        .into_iter()
        .find(|(thing, _)| thing.kind == markdown_live_preview::ThingKind::Other);
    let (_, rule) = rule.expect("it is told");
    let covered = [0.02, 0.5, 0.98].map(|share| {
        let at = point(rule.left() + rule.size.width * share, rule.center().y);
        desk.cover_at(at).is_some()
    });
    assert_eq!(covered, [covered[0]; 3]);
    desk.look_away();
}

/// Two parts with steps, each with its words before its formula.
const PARTS: &str = r"# A beam

It lies on two walls.

## 1. The walls

**Step 1, share the load.** Each wall takes one half:

$$
R = \frac{q L}{2}
$$

**Step 2, cut it.** Take moments about the cut:

$$
M = \frac{q x}{2}
$$

## 2. The bent shape

**Step 1, add it up twice.** What is left are two unknown numbers:

$$
E I w = \frac{q}{24} x^4 - \frac{q L}{12} x^3 + C x + D
$$

**Step 2, use the walls.** Nothing moves there:

$$
D = 0
$$

And here it ends.
";

const PARTS_WORDS: [&str; 4] = [
    "Step 1, share the load.** Each wall takes one half:",
    "Step 2, cut it.** Take moments about the cut:",
    "Step 1, add it up twice.** What is left are two unknown numbers:",
    "Step 2, use the walls.** Nothing moves there:",
];

const PARTS_NAMES: &str = r#"{"study": 1, "list": [
    "R  push of each wall",
    "M  bending moment",
    "x  distance from the left wall",
    "q  load on each metre  value: $3$ kN/m",
    "L  span between the walls  value: $4$ m",
    "E  how stiff the wood is  value: $11$ GPa",
    "I  how much the shape resists",
    "w  how far it sinks",
    "C  the first unknown number, fixed by the wall on the right",
    "D  the second unknown number, fixed by the wall on the left"
], "rows": []}"#;

/// Each row keeps its words, and a heading that no name lies on stays.
#[gpui::test]
async fn a_row_and_its_reason_go_together(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, PARTS, Some(PARTS_NAMES)).await;
    let (mut together, mut headings) = (0, 0);
    for is_book in [false, true] {
        desk.set_like_a_book(is_book);
        for width in [1252., 900., 700.] {
            desk.cx.simulate_resize(size(px(width), px(1300.)));
            desk.wait(300);
            let reasons = PARTS_WORDS.map(|words| desk.words(words));
            let rows = [0, 1, 2, 3].map(|formula| desk.formula(formula));
            let titles = ["1. The walls", "2. The bent shape"].map(|title| desk.words(title));
            let air = px(6.5 * desk.unit() / desk.cx.update(|window, _| window.scale_factor()));
            for looked_at in 0..4 {
                desk.look_at(looked_at);
                let names = desk.named_at();
                assert!(!names.is_empty());
                // The hairlines as far as they run across the page.
                let scale = desk.cx.update(|window, _| window.scale_factor());
                let lines = desk.hairlines();
                let along = lines.iter().flat_map(|(line, _)| line.windows(2));
                let along = along
                    .filter(|ends| (ends[0].x - ends[1].x).abs() > (ends[0].y - ends[1].y).abs())
                    .map(|ends| {
                        let (left, right) = (ends[0].x.min(ends[1].x), ends[0].x.max(ends[1].x));
                        let at = |x: f32, y: f32| point(px(x / scale), px(y / scale));
                        Bounds::from_corners(at(left, ends[0].y), at(right, ends[1].y))
                    });
                let names = names.into_iter().chain(along).collect::<Vec<_>>();
                let under_a_name = |places: &[Bounds<Pixels>]| {
                    let near = |name: &Bounds<Pixels>| {
                        let name = name.dilate(air);
                        places.iter().any(|place| place.intersects(&name))
                    };
                    names.iter().any(near)
                };
                let said = format!("{is_book} {width}, look at {looked_at}");
                for step in 0..4 {
                    let words = reasons[step].iter().map(|row| desk.seen_of(*row).0);
                    let words = words.collect::<Vec<_>>();
                    if step == looked_at {
                        assert!(words.iter().all(|seen| *seen > 0.), "{said}: {words:?}");
                        continue;
                    }
                    let row = desk.seen_of(rows[step]).0;
                    assert!(
                        words.iter().all(|seen| (*seen > 0.) == (row > 0.)),
                        "{said}: row {step} {row}, its words {words:?}"
                    );
                    assert!(row > 0., "{said}: row {step} is gone");
                    together += 1;
                }
                for title in &titles {
                    if !title.is_empty() && !under_a_name(title) {
                        for row in title {
                            let seen = desk.seen_of(*row);
                            assert!(seen.0 > 0., "{said}: {title:?} {names:?}");
                        }
                        headings += 1;
                    }
                }
                desk.look_away();
            }
        }
    }
    assert!(together > 4 && headings > 20, "{together} {headings}");
}

/// The heading is between the row and the names over it, and only their hairlines go across it.
#[gpui::test]
async fn a_heading_that_no_name_lies_on_stays(cx: &mut TestAppContext) {
    let note = BESIDE.replace("**Step 1", "## The push\n\n**Step 1");
    let mut desk = Desk::open(cx, &note, Some(BEAM_NAMES)).await;
    desk.set_like_a_book(true);
    let mut crossed = 0;
    for text_size in [16., 19., 24.] {
        desk.set_text_size(text_size);
        let heading = desk.words("The push")[0];
        let formula = desk.formula(0);
        desk.look_at(0);
        let names = desk.named_at();
        assert_eq!(above(&names, formula), [false, true, true]);
        let scale = desk.cx.update(|window, _| window.scale_factor());
        let letters = crate::names::letters_of(heading.map(|value| value.as_f32() * scale));
        let is_on_it = |name: &Bounds<Pixels>| {
            let name = name.map(|value| value.as_f32() * scale);
            name.dilate(2.5 * text_size / 19. * scale)
                .intersects(&letters)
        };
        let seen = desk.seen_of(heading);
        let said = format!("{text_size}: {names:?} {heading:?} {seen:?}");
        assert_eq!(seen.0, seen.1, "{said}");
        if !names.iter().any(is_on_it) {
            assert!(0. < seen.0 && seen.0 < 0.6, "it is dimmed: {said}");
            assert!(desk.assert_no_line_is_in_letters(&[letters], &said) > 0);
            crossed += 1;
        }
        desk.look_away();
    }
    assert!(crossed > 1, "{crossed}");
}

/// The hairlines stop before a line of text that stays between a row and its names, and go on
/// after it.
#[gpui::test]
async fn no_hairline_runs_through_a_word(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, PARTS, Some(PARTS_NAMES)).await;
    let texts = [
        &PARTS_WORDS[..],
        &[
            "1. The walls",
            "2. The bent shape",
            "It lies on two walls.",
            "And here it ends.",
        ],
    ]
    .concat();
    let mut crossed = 0;
    for is_book in [false, true] {
        desk.set_like_a_book(is_book);
        for (width, text_sizes) in [(1252., [19., 24.]), (700., [16., 19.])] {
            for text_size in text_sizes {
                desk.cx.simulate_resize(size(px(width), px(1500.)));
                desk.set_text_size(text_size);
                let scale = desk.cx.update(|window, _| window.scale_factor());
                let rows = texts.iter().flat_map(|text| desk.words(text));
                let rows = rows.collect::<Vec<_>>();
                for looked_at in 0..4 {
                    desk.look_at(looked_at);
                    let mut left = rows.clone();
                    left.retain(|row| desk.seen_of(*row).0 > 0.);
                    let letters = left.into_iter().map(|row| {
                        crate::names::letters_of(row.map(|value| value.as_f32() * scale))
                    });
                    let letters = letters.collect::<Vec<_>>();
                    let said = format!("{is_book} {width} {text_size}, look at {looked_at}");
                    crossed += desk.assert_no_line_is_in_letters(&letters, &said);
                    desk.look_away();
                }
            }
        }
    }
    assert!(crossed > 20, "{crossed}");
}

/// Where the room above is too low for names with their values under them, they stand there in one
/// line, and no hairline has to squeeze past the fraction.
#[gpui::test]
async fn near_the_top_names_stand_above_in_one_line(cx: &mut TestAppContext) {
    // Leave room under the fraction before the next step.
    let note = CUT.replace("# A beam", "## A beam").replace(
        "**Step 2",
        "More on the load.\n\nFurther along the beam.\n\n**Step 2",
    );
    let mut desk = Desk::open(cx, &note, Some(CUT_NAMES)).await;
    desk.set_like_a_book(true);
    desk.cx.simulate_resize(size(px(1252.), px(1300.)));
    desk.wait(300);
    let formula = desk.formula(0);
    desk.look_at(0);
    let names = desk.named_at();
    assert_eq!(above(&names, formula), [false, true, true]);
    let height = names[0].size.height.min(names[1].size.height);
    assert!(height < px(26.), "{names:?}");
    assert_eq!(names[1].size.height, names[2].size.height);
    assert!(names.iter().all(|name| name.top() > px(0.)));
    assert_eq!(desk.hairlines().len(), 3);
    desk.assert_lines_are_clear(0, "in one line");
    desk.look_away();
    // Further down there is room for the values under the words.
    desk.look_at(2);
    let names = desk.named_at();
    assert!(names.iter().any(|name| name.size.height > px(40.)));
    desk.look_away();
}

#[gpui::test]
async fn shortening_the_window_while_space_is_down_keeps_names_in_sight(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, BEAM, Some(BEAM_NAMES)).await;
    desk.cx.simulate_resize(size(px(700.), px(1200.)));
    desk.wait(300);
    let formula = desk.formula(1);
    desk.look_at(1);
    let names = desk.named_at();
    assert!(names.iter().any(|name| name.top() > formula.bottom()));
    let foot = formula.bottom() + px(42.);
    desk.cx.simulate_resize(size(px(700.), foot));
    desk.wait(300);
    assert_eq!(desk.names().map(|(at, ..)| at), Some(1));
    let names = desk.named_at();
    assert_eq!(names.len(), 3);
    assert!(
        names
            .iter()
            .all(|name| name.top() >= px(0.) && name.bottom() <= foot),
        "{foot:?}: {names:?}"
    );
    desk.assert_lines_are_clear(1, "after resizing");
    desk.look_away();
}

#[gpui::test]
async fn names_go_with_the_page_even_when_space_is_pressed_again(cx: &mut TestAppContext) {
    let text = format!("{BEAM}{}", "The rest of the board.\n\n".repeat(1500));
    let mut desk = Desk::open(cx, &text, Some(BEAM_NAMES)).await;
    let note = desk.note();
    let editor = desk.editor.clone();
    desk.point_at_formula(0);
    desk.down("space", false);
    desk.wait(200);
    desk.wait(220);
    assert!(desk.names().is_some());
    desk.up("space");
    desk.wait(55);
    desk.down("space", false);
    desk.wait(700);
    assert_eq!(desk.named_at().len(), 3);
    desk.assert_lines_are_clear(0, "opened again");
    desk.cx.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_scroll_position(point(0., 2.), window, cx);
        });
    });
    desk.wait(300);
    assert!(desk.scrolled() > 0.);
    assert!(desk.cx.read(|cx| note.read(cx).holds_nothing()));
    desk.look_away();
    desk.look_at(0);
    assert!(desk.names().is_some());
    desk.cx.update(|_, cx| {
        editor.update(cx, |editor, cx| {
            editor.buffer().update(cx, |buffer, cx| {
                buffer.edit(
                    [(MultiBufferOffset(0)..MultiBufferOffset(0), "More.\n\n")],
                    None,
                    cx,
                )
            })
        })
    });
    desk.wait(300);
    assert!(desk.cx.read(|cx| note.read(cx).holds_nothing()));
    desk.look_away();
}

#[gpui::test]
async fn a_sign_in_a_term_means_the_term_even_if_it_was_seen_before(cx: &mut TestAppContext) {
    let text = "$$\nx + y = x z\n$$\n";
    let names = r#"{"study":1,"list":["x  length","y  width","z  height","@area  area"],
        "rows":[{"row":"x + y = @area{x z}"}]}"#;
    let mut desk = Desk::open(cx, text, Some(names)).await;
    desk.look_at(0);
    let mut signs = desk.inks(0);
    signs.sort_by(|a, b| a.left().total_cmp(&b.left()));
    assert_eq!(signs.len(), 6);
    let scale = desk.cx.update(|window, _| window.scale_factor());
    for (index, lit) in [(0, 0), (4, 2), (5, 2)] {
        let at = signs[index].center().map(|value| px(value / scale));
        desk.cx.simulate_mouse_move(at, None, Modifiers::none());
        desk.draw();
        desk.wait(500);
        assert_eq!(desk.names(), Some((0, Some(lit), 3)), "sign {index}");
        if index == 4 {
            let lines = desk.hairlines();
            assert_eq!(lines.len(), 2);
            assert!(lines.iter().all(|(line, _)| line[0].x > signs[3].right()));
        }
    }
    desk.look_away();
}

/// With the term lit, the line for its last sign must get past the first one.
#[gpui::test]
async fn the_lines_of_a_term_stay_apart_when_its_last_sign_also_stands_alone(
    cx: &mut TestAppContext,
) {
    let text = "$$\nx + y = z x\n$$\n";
    let names = r#"{"study":1,"list":["x  length","y  width","z  height","@area  area"],
        "rows":[{"row":"x + y = @area{z x}"}]}"#;
    let mut desk = Desk::open(cx, text, Some(names)).await;
    desk.look_at(0);
    desk.assert_lines_are_clear(0, "before Tab");
    for _ in 0..3 {
        desk.press("tab");
        desk.wait(600);
    }
    assert_eq!(desk.names(), Some((0, Some(2), 3)));
    assert_eq!(desk.hairlines().len(), 2);
    desk.assert_lines_are_clear(0, "inside a term");
    desk.look_away();
}

/// A single name cannot share a line with its value if that line runs off the page.
#[gpui::test]
async fn a_wide_name_at_the_top_has_room_for_its_words(cx: &mut TestAppContext) {
    let note = "## A cut\n\nThe wall holds up the board:\n\n$$\nR = \\frac{q}{2}\n$$\n";
    let names = r#"{"study":1,"list":["R  reaction",
        "q  load on the board between the two supports including the weight of the board itself and everything that lies on it  value: $3$ kN"],"rows":[]}"#;
    let mut desk = Desk::open(cx, note, Some(names)).await;
    desk.set_like_a_book(true);
    desk.cx.simulate_resize(size(px(700.), px(900.)));
    desk.wait(300);
    desk.look_at(0);
    let labels = desk.named_at();
    assert_eq!(labels.len(), 2);
    assert!(labels[1].size.height > px(40.), "{labels:?}");
    assert!(labels[1].bottom() < px(900.));
    desk.look_away();
}

/// A label may have only a second line beside a link to a figure.
#[gpui::test]
async fn a_short_line_above_the_formula_never_drops_the_only_words(cx: &mut TestAppContext) {
    let note = "## A cut\n\nThe wall holds up the board:\n\n$$\nR = \\frac{q}{2}\n$$\n";
    let names = r#"{"study":1,"list":["R  reaction",
        "q  fig: board  sub: the weight of the board and the two loads that it carries all the way from one end to the other, between the two supports at the walls"],"rows":[]}"#;
    let mut desk = Desk::open(cx, note, Some(names)).await;
    desk.set_like_a_book(true);
    desk.cx.simulate_resize(size(px(700.), px(900.)));
    desk.wait(300);
    desk.look_at(0);
    let labels = desk.named_at();
    assert_eq!(labels.len(), 2);
    assert!(
        labels[1].size.height > px(12.) && labels[1].size.width > px(20.),
        "{labels:?}"
    );
    desk.look_away();
}

#[gpui::test]
async fn many_names_use_both_sides_when_neither_alone_is_deep_enough(cx: &mut TestAppContext) {
    let text = "# A board\n\nOne corner.\n\nA second corner.\n\nThe left side.\n\nThe right side.\n\nThe last side.\n\n$$\na+b+c+d+e+f=g+h+i+j+k+l\n$$\n";
    let list = ('a'..='l')
        .map(|letter| {
            format!(
                "{letter}  distance to the far end of this side  sub: from the corner  value: $4$ m"
            )
        })
        .collect::<Vec<_>>();
    let names = serde_json::json!({"study":1,"list":list,"rows":[]}).to_string();
    let mut desk = Desk::open(cx, text, Some(&names)).await;
    for width in [700., 2200.] {
        desk.cx.simulate_resize(size(px(width), px(1200.)));
        desk.wait(300);
        let formula = desk.formula(0);
        let foot = formula.bottom() + px(238.);
        desk.cx.simulate_resize(size(px(width), foot));
        desk.wait(300);
        desk.look_at(0);
        let labels = desk.named_at();
        assert_eq!(labels.len(), 12);
        above(&labels, formula);
        for name in &labels {
            assert!(
                name.top() >= px(0.) && name.bottom() <= foot,
                "{width} {formula:?} {foot:?}: {name:?}"
            );
            assert!(name.left() >= px(0.) && name.right() <= px(width));
        }
        desk.assert_lines_are_clear(0, "many names");
        desk.look_away();
    }
}

#[gpui::test]
async fn lines_clear_the_signs_in_a_list_and_a_box(cx: &mut TestAppContext) {
    let text = r"# Places

Along one edge.

1. The distances at the first corner.

   $$
   R = \sqrt{q L} + h^2
   $$

2. Along the other edge.

> [!note] Two sides
> $$
> \begin{pmatrix} R & q \\ L & h \end{pmatrix}
> $$
> The points at each end of the edge are known.

Done.
";
    let mut desk = Desk::open(cx, text, Some(BEAM_NAMES)).await;
    for width in [700., 2200.] {
        desk.cx.simulate_resize(size(px(width), px(1000.)));
        desk.wait(300);
        for formula in 0..2 {
            desk.look_at(formula);
            let labels = desk.named_at();
            assert_eq!(labels.len(), 4, "{width} {formula}");
            above(&labels, desk.formula(formula));
            desk.assert_lines_are_clear(formula, &format!("{width} {formula}"));
            desk.look_away();
        }
    }
}

/// Two products can name the same signs in opposite orders.
#[gpui::test]
async fn a_second_term_can_repeat_the_same_signs_in_reverse(cx: &mut TestAppContext) {
    let text = "$$\nx z = z x\n$$\n";
    let names = r#"{"study":1,"list":["x  length","z  height","@left  first area","@right  second area"],
        "rows":[{"row":"@left{x z} = @right{z x}"}]}"#;
    let mut desk = Desk::open(cx, text, Some(names)).await;
    desk.look_at(0);
    for term in 0..2 {
        desk.press("tab");
        desk.wait(600);
        assert_eq!(desk.names(), Some((0, Some(term), 2)));
        assert_eq!(desk.named_at().len(), 2);
        let lines = desk.hairlines();
        assert!(!lines.is_empty());
        if term == 0 {
            assert_eq!(lines.len(), 2);
        }
        let scale = desk.cx.update(|window, _| window.scale_factor());
        let middle = desk.formula(0).center().x.as_f32() * scale;
        assert!(
            lines
                .iter()
                .all(|(line, _)| (line[0].x < middle) == (term == 0))
        );
        desk.assert_lines_are_clear(0, "a repeated pair");
    }
    desk.look_away();
}

/// The line of a name that is left fades, also where the lines of the next one cross it.
#[gpui::test]
async fn a_line_that_is_left_fades_behind_the_next_ones(cx: &mut TestAppContext) {
    let text = "$$\nx z + y = z x\n$$\n";
    let names = r#"{"study":1,"list":["x  length","z  height","y  what is left","@left  first area","@right  second area"],
        "rows":[{"row":"@left{x z} + y = @right{z x}"}]}"#;
    let mut desk = Desk::open(cx, text, Some(names)).await;
    desk.look_at(0);
    desk.press("tab");
    desk.press("tab");
    desk.wait(600);
    let left = desk.hairlines();
    assert_eq!(left.len(), 1, "only the line of y");
    desk.press("tab");
    desk.wait(40);
    let turning = desk.hairlines();
    desk.wait(600);
    let next = desk.hairlines();
    assert!(!next.is_empty() && next.iter().all(|(line, _)| *line != left[0].0));
    let shown = |line: &Vec<Point<f32>>| {
        let found = turning.iter().find(|(other, _)| other == line);
        found.map(|(_, color)| color.a)
    };
    assert!(shown(&left[0].0).is_some_and(|share| 0. < share && share < 1.));
    for (line, _) in &next {
        assert!(shown(line).is_some(), "it is there from the start");
    }
    desk.look_away();
}

/// Where a sign stands more than once, the line that fades is the one that was there.
#[gpui::test]
async fn a_line_fades_from_the_place_where_it_was(cx: &mut TestAppContext) {
    let text = "$$\nx z = z x + y\n$$\n";
    let names = r#"{"study":1,"list":["x  length","z  height","y  what is left","@left  first area","@right  second area"],
        "rows":[{"row":"@left{x z} = @right{z x} + y"}]}"#;
    let mut desk = Desk::open(cx, text, Some(names)).await;
    desk.look_at(0);
    desk.press("tab");
    desk.press("tab");
    desk.wait(600);
    let left = desk.hairlines();
    desk.press("tab");
    desk.wait(40);
    let turning = desk.hairlines();
    desk.wait(600);
    let next = desk.hairlines();
    assert!(
        next.len() == 1 && next[0].0 != left[0].0,
        "only the line of y"
    );
    let known = |line: &Vec<Point<f32>>| left.iter().chain(&next).any(|(other, _)| other == line);
    assert!(turning.len() > 1 && turning.iter().all(|(line, _)| known(line)));
    desk.look_away();
}

/// A value stands directly under its own name, however long the names beside it are.
#[gpui::test]
async fn a_value_stands_under_its_own_name(cx: &mut TestAppContext) {
    let text = "# A board\n\nOne corner.\n\nA second corner.\n\nThe left side.\n\nThe right side.\n\n$$\na + b\n$$\n\nAnd on.\n\n$$\na + c\n$$\n\nAnd on.\n\n$$\n\\frac{a b}{2}\n$$\n\nAnd on.\n\n$$\n\\frac{a c}{2}\n$$\n";
    let names = r#"{"study":1,"list":["a  length  value: $4$ m","b  distance from the left corner to the far end of the longest side of the board","c  height  value: $2$ m"],"rows":[]}"#;
    let mut desk = Desk::open(cx, text, Some(names)).await;
    for (beside_long, beside_short, is_above) in [(0, 1, false), (2, 3, true)] {
        let heights = [beside_long, beside_short].map(|formula| {
            desk.look_at(formula);
            let labels = desk.named_at();
            assert_eq!(labels.len(), 2);
            let middle = desk.formula(formula).center().y;
            assert!(
                labels
                    .iter()
                    .all(|label| (label.center().y < middle) == is_above)
            );
            desk.look_away();
            (labels[0].size.height, labels[1].size.height)
        });
        let [(short, long), (alone, _)] = heights;
        assert!(long > alone, "the name beside it is longer: {heights:?}");
        assert!((short - alone).abs() < px(1.), "{heights:?}");
    }
}

#[gpui::test]
async fn the_work_on_both_sides_of_a_row_stays_when_its_signs_are_named(cx: &mut TestAppContext) {
    let source = r"**Step 1.** Measure the span:

$$L = 9$$

**Step 2.** Count the turns:

$$n = 2$$

**Step 3.** Find the support force:

$$R = \frac{q L}{2}$$

**Step 4.** Check the force:

$$R = 36$$

**Result.** The part fits.
";
    let mut desk = Desk::open(cx, source, Some(BEAM_NAMES)).await;
    desk.set_like_a_book(true);
    for width in [1280., 700.] {
        desk.cx.simulate_resize(size(px(width), px(900.)));
        desk.wait(300);
        let mut work = [0, 1, 3].map(|i| desk.formula(i)).to_vec();
        for words in [
            "Measure the span:",
            "Count the turns:",
            "Check the force:",
            "The part fits.",
        ] {
            work.extend(desk.words(words));
        }
        desk.look_at(2);
        for key in ["", "tab"] {
            if !key.is_empty() {
                desk.press(key);
                desk.wait(500);
            }
            let labels = desk.named_at();
            assert_eq!(labels.len(), 3);
            above(&labels, desk.formula(2));
            for place in &work {
                assert!(desk.seen_of(*place).0 > 0., "{width}: missing {place:?}");
                assert!(
                    labels.iter().all(|label| !place.intersects(label)),
                    "{width}: {labels:?} on {place:?}"
                );
            }
        }
        desk.look_away();
    }
}

#[gpui::test]
async fn a_full_page_keeps_every_step_even_in_a_short_window(cx: &mut TestAppContext) {
    let source = format!("{CUT}\n{}", "$$R = qL$$\n\n".repeat(12));
    let mut desk = Desk::open(cx, &source, Some(CUT_NAMES)).await;
    desk.set_like_a_book(true);
    for width in [700., 1252.] {
        desk.cx.simulate_resize(size(px(width), px(500.)));
        desk.wait(300);
        let work = [0, 1, 2].map(|i| desk.formula(i));
        for step in 0..2 {
            desk.look_at(step);
            let count = desk.names().expect("names are open").2;
            let mut colours = Vec::new();
            for turn in 0..=count {
                let names = desk.named_at();
                assert!(!names.is_empty(), "{width} {step}: no names");
                above(&names, work[step]);
                for name in &names {
                    assert!(
                        name.top() >= px(0.) && name.bottom() <= px(500.),
                        "{width} {step} {name:?}"
                    );
                }
                for (other, row) in work.iter().enumerate() {
                    if other != step {
                        assert!(
                            desk.seen_of(*row).0 > 0.,
                            "{width}, looking at {step}, lost {other}"
                        );
                        assert!(
                            !names.iter().any(|name| name.intersects(row)),
                            "{width} {step} {names:?} on {row:?}"
                        );
                    }
                }
                if turn > 0 && names.len() == 1 {
                    let note = desk.note();
                    let colour = desk.cx.read(|cx| note.read(cx).named_in[0]);
                    assert!(!colours.contains(&colour));
                    colours.push(colour);
                }
                if turn < count {
                    desk.press("tab");
                    desk.wait(500);
                }
            }
            if width == 700. && step == 1 {
                assert_eq!(colours.len(), count, "all the names use one place");
            }
            desk.look_away();
        }
    }
}

#[gpui::test]
async fn space_names_the_variables_of_an_ordinary_or_partial_derivative(cx: &mut TestAppContext) {
    let source = r"$$\frac{\partial H}{\partial s}$$

$$\frac{d^2 H}{ds^2}$$

$$dH/ds$$";
    let study = json!({"study":1,"list":["H  enthalpy", "s  entropy", "d  diameter"]});
    let mut desk = Desk::open(cx, source, Some(&study.to_string())).await;
    for formula in 0..3 {
        desk.look_at(formula);
        assert_eq!(desk.names(), Some((formula, None, 2)));
        assert_eq!(desk.named_at().len(), 2);
        desk.look_away();
    }
}
