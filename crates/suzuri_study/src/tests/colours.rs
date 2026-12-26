use pretty_assertions::{assert_eq, assert_ne};

use super::*;
use crate::names::colours::{DARK, LIGHT, contrast, on, places, places_behind};
use gpui::rgb;

/// `v` stands in both formulas, in the second one after signs that the first does not have.
const TWICE: &str = r"# Twice

It goes on and on.

$$
s = v t
$$

It is stopped.

$$
E = \frac{m v^2}{2}
$$
";

const TWICE_NAMES: &str = r#"{"study": 1, "list": [
    "s  how far it goes",
    "m  its mass  value: $2$ kg",
    "v  its speed  sub: on the road  value: $3$ m/s",
    "t  how long it takes",
    "E  what the brakes take up"
], "rows": []}"#;

impl Desk<'_> {
    /// The signs of a row with their colours, and none of a figure.
    fn coloured_signs(&mut self) -> Vec<(Bounds<f32>, Hsla)> {
        let drawn = self.drawn().into_iter();
        let signs = drawn.filter_map(|stroke| match stroke {
            Stroke::Sign { sprite, color, .. } if !sprite.name.starts_with("study-figure:") => {
                Some((sprite.place, color))
            }
            _ => None,
        });
        signs.collect()
    }

    /// The colours of what the names mean, in the order of the row.
    pub(super) fn named_in(&mut self) -> Vec<Hsla> {
        let note = self.note();
        self.cx.read(|cx| note.read(cx).named_in.clone())
    }

    /// The colour of each hairline. One that passes a line of text is drawn in two pieces, which
    /// stand one above the other.
    fn line_colors(&mut self) -> Vec<Hsla> {
        let mut colors = Vec::new();
        let mut before = None;
        for stroke in self.drawn() {
            let Stroke::Line { points, color } = stroke else {
                continue;
            };
            let (first, last) = (points[0], points[points.len() - 1]);
            let goes_on = before.is_some_and(|(x, its_color): (f32, Hsla)| {
                (x - first.x).abs() < 0.5 && its_color == color
            });
            if !goes_on {
                colors.push(color);
            }
            before = Some((last.x, color));
        }
        colors
    }

    fn page(&mut self) -> (Hsla, Hsla) {
        self.cx.read(|cx| {
            let colors = cx.theme().colors();
            (colors.editor_background, colors.editor_foreground)
        })
    }
}

#[test]
fn every_colour_can_be_read() {
    for paper in [0x0b0c0f, 0x2b2c3d, 0xffffff, 0xf4ecd8, 0x4a4a55, 0x9a9a9a] {
        let ground = Hsla::from(rgb(paper));
        for place in 0..8 {
            let colour = on(place, ground);
            let said = format!("{place} on {paper:06x}: {colour:?}");
            assert!(contrast(colour.full, ground) >= 4.5, "{said}");
            assert!(contrast(colour.quieter, ground) >= 3., "{said}");
            // On the pages that people have, the eight are as they were chosen.
            let chosen = match paper {
                0x0b0c0f | 0x2b2c3d => DARK[place],
                0xffffff | 0xf4ecd8 => LIGHT[place],
                _ => continue,
            };
            assert_eq!(colour.full, Hsla::from(rgb(chosen)), "{said}");
        }
    }
}

#[test]
fn two_signs_of_a_row_never_share_a_colour() {
    assert_eq!(places(&[3, 0, 7]), [3, 0, 7], "each has its own");
    // The one further down the list gives way, wherever it stands in the row.
    assert_eq!(places(&[1, 9]), [1, 2]);
    assert_eq!(places(&[9, 1]), [2, 1]);
    // And not to a colour that another sign of the row has by itself.
    assert_eq!(places(&[1, 9, 2]), [1, 3, 2]);
    assert_eq!(places(&[7, 15]), [7, 0]);
    let mut eight = places(&[0, 8, 16, 24, 32, 40, 48, 56]);
    eight.sort();
    assert_eq!(eight, (0..8).collect::<Vec<_>>());

    for entries in [
        (0..10).collect::<Vec<_>>(),
        vec![0, 8, 1, 9, 2, 10, 3, 11, 4, 12],
        vec![0, 8, 16, 24, 32, 40, 48, 56, 64, 72],
        vec![72, 0, 64, 8, 56, 16, 48, 24, 40, 32],
    ] {
        let places = places(&entries);
        assert_eq!(places.len(), 10);
        assert!(places.windows(2).all(|two| two[0] != two[1]), "{places:?}");
    }
}

#[test]
fn what_the_agent_named_takes_what_is_left() {
    let from_ten = |entry: usize| entry >= 10;
    assert_eq!(places_behind(&[1, 9, 2], from_ten), places(&[1, 9, 2]));
    // 17 would have the colour that 9 moved to.
    assert_eq!(places_behind(&[10, 1, 9, 17], from_ten), [3, 1, 2, 4]);
    for entries in [
        (0..14).collect::<Vec<_>>(),
        vec![13, 0, 12, 8, 11, 1, 10, 9, 2, 3, 4, 5, 6, 7],
    ] {
        let all = places_behind(&entries, from_ten);
        let own = entries.iter().copied().filter(|entry| *entry < 10);
        let own = own.collect::<Vec<_>>();
        let kept = entries.iter().zip(&all).filter(|(entry, _)| **entry < 10);
        let kept = kept.map(|(_, place)| *place).collect::<Vec<_>>();
        assert_eq!(kept, places(&own), "the others are as without them");
        assert_eq!(all.len(), 14);
    }
}

#[gpui::test]
async fn a_sign_keeps_its_colour_through_the_note(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, TWICE, Some(TWICE_NAMES)).await;
    let mut seen = Vec::new();
    for formula in 0..2 {
        desk.point_at_formula(formula);
        desk.look();
        seen.push(desk.named_in());
        desk.up("space");
        desk.wait(300);
    }
    // `s`, `v`, `t` and `E`, `m`, `v`.
    assert_eq!((seen[0].len(), seen[1].len()), (3, 3));
    assert_eq!(seen[0][1], seen[1][2]);
    assert_ne!(seen[0][1], seen[1][1]);
}

#[gpui::test]
async fn a_sign_its_line_and_its_meaning_have_one_colour(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, TWICE, Some(TWICE_NAMES)).await;
    let (paper, ink) = desk.page();
    desk.point_at_formula(1);
    desk.look();
    // `E`, `m` and `v`: their lines in the list are 4, 1 and 2.
    let expected = [4, 1, 2].map(|place| on(place, paper).full);
    assert_eq!(desk.named_in(), expected);
    assert_eq!(desk.line_colors(), expected);
    let mut signs = desk.coloured_signs();
    signs.sort_by(|a, b| a.0.center().x.total_cmp(&b.0.center().x));
    let in_colour = signs.iter().filter(|(_, color)| *color != ink);
    assert_eq!(
        in_colour.map(|(_, color)| *color).collect::<Vec<_>>(),
        expected
    );
    // The equals sign, the bar, the 2 under it and the power are in one picture.
    assert_eq!(signs.len(), 4);
}

#[gpui::test]
async fn the_one_that_is_meant_stands_out(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, FALLING, Some(FALLING_NAMES)).await;
    let (_, ink) = desk.page();
    desk.point_at_formula(0);
    desk.look();
    let whole = |desk: &mut Desk| {
        let signs = desk.coloured_signs().into_iter();
        let (whole, others): (Vec<_>, Vec<_>) = signs.partition(|(_, color)| color.a > 0.999);
        assert!(
            others
                .iter()
                .all(|(_, color)| (color.a - 0.6).abs() < 0.001),
            "{others:?}"
        );
        (whole, others.len())
    };
    let (all, others) = whole(&mut desk);
    assert_eq!(others, 0, "nothing is meant");
    for thing in 0..3 {
        desk.press("tab");
        desk.wait(600);
        let (meant, others) = whole(&mut desk);
        assert_eq!((meant.len(), others), (1, all.len() - 1), "{thing}");
        assert_ne!(meant[0].1, ink);
        assert_eq!(desk.line_colors(), [meant[0].1]);
    }
    // The four signs of the term, and what has no name in it: the half and the power.
    desk.press("tab");
    desk.wait(600);
    let (meant, _) = whole(&mut desk);
    assert_eq!(meant.len(), 5, "{meant:?}");
    assert_eq!(
        meant.iter().filter(|(_, color)| *color == ink).count(),
        1,
        "{meant:?}"
    );
    assert_eq!(desk.line_colors().len(), 4);
}

#[gpui::test]
async fn after_a_move_the_colours_come_in_softly(cx: &mut TestAppContext) {
    let study = STUDY.replace(
        r#""rows""#,
        r#""list": ["u  the unknown", "c  a factor"], "rows""#,
    );
    for is_still in [false, true] {
        let mut desk = Desk::open(cx, NOTE, Some(&study)).await;
        desk.cx.update(|_, cx| cx.set_reduce_motion(is_still));
        desk.point_at(1);
        desk.look();
        let of_the_names = |desk: &mut Desk| {
            let (_, ink) = desk.page();
            let accent = desk.lit_color();
            let is_own = |color: &Hsla| {
                let color = color.alpha(1.);
                color != ink && color != accent
            };
            let signs = desk.coloured_signs().into_iter();
            signs
                .map(|(_, color)| color)
                .filter(is_own)
                .collect::<Vec<_>>()
        };
        assert_eq!(of_the_names(&mut desk), [], "none while the move is shown");
        desk.press("tab");
        desk.wait(50);
        let early = of_the_names(&mut desk);
        assert!(!early.is_empty(), "they are on their way");
        assert!(early.iter().all(|color| color.a < 0.9), "{early:?}");
        desk.wait(1000);
        let late = of_the_names(&mut desk);
        assert!(late.iter().any(|color| color.a > 0.999), "{late:?}");
        desk.up("space");
        desk.wait(300);
        cx.executor().run_until_parked();
    }
}

#[gpui::test]
async fn the_colours_come_and_go_with_the_names(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, TWICE, Some(TWICE_NAMES)).await;
    let (paper, ink) = desk.page();
    for is_still in [false, true] {
        desk.cx.update(|_, cx| cx.set_reduce_motion(is_still));
        desk.point_at_formula(0);
        assert!(desk.drawn().is_empty(), "none before the names");
        desk.down("space", false);
        desk.wait(200);
        // From the first frame the signs are whole; only their colour is not there yet.
        let full = [0, 2, 3].map(|place| on(place, paper).full);
        let first = desk.coloured_signs();
        assert_eq!(first.len(), 4);
        assert!(
            first
                .iter()
                .all(|(_, color)| color.a == 1. && contrast(*color, ink) < 1.05),
            "{is_still}: {first:?}"
        );
        desk.wait(80);
        let half = desk.coloured_signs();
        let is_between = |color: &Hsla| *color != ink && !full.contains(color) && color.a == 1.;
        assert_eq!(
            half.iter().filter(|(_, color)| is_between(color)).count(),
            3
        );
        desk.wait(1500);
        let late = desk.coloured_signs();
        assert_eq!(
            late.iter()
                .filter(|(_, color)| full.contains(color))
                .count(),
            3
        );

        // On the way out they turn to the ink of the page and stay whole, so that the row does
        // not flicker.
        desk.press("tab");
        desk.wait(600);
        desk.up("space");
        desk.wait(60);
        let leaving = desk.coloured_signs();
        assert!(!leaving.is_empty());
        // One is meant, and the others come back from where they stood aside.
        assert!(
            leaving.iter().all(|(_, color)| color.a > 0.7),
            "{leaving:?}"
        );
        assert!(
            leaving.iter().all(|(_, color)| !full.contains(color)),
            "{leaving:?}"
        );
        desk.wait(300);
        assert!(desk.drawn().is_empty());
    }
}
