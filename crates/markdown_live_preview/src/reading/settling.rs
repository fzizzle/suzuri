//! Where a page that was moved by hand comes to rest when it is let go. All in pixels, down the
//! page.

/// What the page may come to: the scroll position for it, and from how far it is caught.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Catch {
    pub(super) y: f64,
    pub(super) reach: f64,
}

/// Of a chapter, by its name. What else the page falls open at gets a reach of its own beside
/// these two.
pub(super) const CHAPTER_REACH: f64 = 190.;
pub(super) const SCREEN_REACH: f64 = 60.;
/// A movement of this length is meant to lead somewhere, and may also come back a little.
const LONG_WAY: f64 = 320.;
/// Closer than this, the page is there.
const THERE: f64 = 2.;

/// How the page was moved until it was let go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Movement {
    pub(super) from: f64,
    pub(super) to: f64,
    /// The furthest it was from where it began.
    pub(super) furthest: f64,
    /// Below zero up the page, above zero down, and zero when it was put there.
    pub(super) direction: f64,
}

impl Movement {
    fn furthest(&self) -> f64 {
        self.furthest.max((self.to - self.from).abs())
    }
}

/// Which of `catches` the page comes to. After a small movement only what lies ahead counts, so
/// that the page never goes back to the place that is being left.
pub(super) fn caught(movement: Movement, catches: &[Catch]) -> Option<usize> {
    let furthest = movement.furthest();
    let is_long = furthest >= LONG_WAY;
    let mut best: Option<(usize, f64)> = None;
    for (index, catch) in catches.iter().enumerate() {
        let distance = (catch.y - movement.to).abs();
        let reach = catch.reach.min(catch.reach * 0.3 + furthest * 0.45);
        if distance >= reach.max(THERE) {
            continue;
        }
        let is_behind = (catch.y - movement.to) * movement.direction < 0.;
        let is_new = (catch.y - movement.from) * movement.direction > 4.;
        if distance >= THERE && !is_long && is_behind && !is_new {
            continue;
        }
        let nearness = distance / catch.reach;
        if best.is_none_or(|(_, nearest)| nearness < nearest) {
            best = Some((index, nearness));
        }
    }
    best.map(|(index, _)| index)
}

/// A figure that is mostly in the window comes in whole, if the page was on the way to it. `whole`
/// is the scroll position that shows all of it, coming from above and coming from below.
pub(super) fn comes_in_whole(movement: Movement, whole: [f64; 2]) -> Option<f64> {
    let y = whole[usize::from(movement.direction < 0.)];
    let ahead = (y - movement.to) * movement.direction;
    (ahead > 0. && ahead < (40. + movement.furthest() * 0.45).min(150.)).then_some(y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATCHES: [Catch; 3] = [
        Catch {
            y: 1000.,
            reach: CHAPTER_REACH,
        },
        Catch {
            y: 1000.,
            reach: SCREEN_REACH,
        },
        Catch {
            y: 1500.,
            reach: SCREEN_REACH,
        },
    ];

    fn moved(from: f64, to: f64) -> Movement {
        Movement {
            from,
            to,
            furthest: 0.,
            direction: (to - from).signum(),
        }
    }

    #[test]
    fn a_name_nearby_catches_the_page() {
        assert_eq!(caught(moved(500., 900.), &CATCHES), Some(0));
        assert_eq!(caught(moved(500., 1100.), &CATCHES), Some(0), "a long way");
        assert_eq!(caught(moved(500., 700.), &CATCHES), None, "too far");
        // A screen without a name is only met from close by.
        assert_eq!(caught(moved(1100., 1450.), &CATCHES), Some(2));
        assert_eq!(caught(moved(1100., 1400.), &CATCHES), None);
    }

    #[test]
    fn a_small_movement_only_leads_ahead() {
        assert_eq!(caught(moved(1000., 1040.), &CATCHES), None);
        assert_eq!(caught(moved(1000., 960.), &CATCHES), None);
        assert_eq!(caught(moved(940., 970.), &CATCHES), Some(0));
        // It was passed a little, coming from the other side of it.
        assert_eq!(caught(moved(900., 1010.), &CATCHES), Some(0));
        assert_eq!(
            caught(moved(1001., 1000.), &CATCHES),
            Some(0),
            "it is there"
        );
    }

    #[test]
    fn a_figure_comes_in_whole_on_the_way_to_it() {
        let whole = [1200., 1300.];
        assert_eq!(comes_in_whole(moved(1000., 1150.), whole), Some(1200.));
        assert_eq!(comes_in_whole(moved(1000., 1050.), whole), None);
        assert_eq!(comes_in_whole(moved(1000., 1250.), whole), None);
        assert_eq!(comes_in_whole(moved(1500., 1350.), whole), Some(1300.));
    }
}
