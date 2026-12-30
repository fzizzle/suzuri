//! What is new on a page is read and typeset in the background. A frame that does not wait for it
//! shows the source first and moves the page when the rest is there, so each frame waits a little.
//! All that is new in it shares that time, however much there is.

use std::time::Duration;

use gpui::{App, Global};

/// Past this the frame is shown as it is, and the page changes once the rest is done.
pub(crate) const PER_FRAME: Duration = Duration::from_millis(10);

/// How long the text in a new box is waited for. That goes by the real clock, and a test may not
/// turn out otherwise on a busy computer.
const FOR_A_BOX: Duration = if cfg!(any(test, feature = "test-support")) {
    Duration::from_secs(10)
} else {
    PER_FRAME
};

/// `None` for not at all.
pub(crate) fn for_a_box(_cx: &App) -> Option<Duration> {
    #[cfg(any(test, feature = "test-support"))]
    if _cx.has_global::<BoxesComeLate>() {
        return None;
    }
    Some(FOR_A_BOX)
}

#[cfg(any(test, feature = "test-support"))]
struct BoxesComeLate;

#[cfg(any(test, feature = "test-support"))]
impl Global for BoxesComeLate {}

/// From now on the text in a new box is read only after the frame that has it, as on a busy
/// computer.
#[cfg(any(test, feature = "test-support"))]
pub fn have_boxes_come_late(cx: &mut App) {
    cx.set_global(BoxesComeLate);
}

/// How long this frame has waited so far.
#[derive(Default)]
struct Waited(Option<Duration>);

impl Global for Waited {}

/// Has `act` wait for something no longer than it is told.
pub(crate) fn wait<R>(cx: &mut App, act: impl FnOnce(Duration, &mut App) -> R) -> R {
    let waited = match cx.default_global::<Waited>().0 {
        Some(waited) => waited,
        None => {
            // After the frame, or the change that is drawn in the next one.
            cx.defer(|cx| cx.default_global::<Waited>().0 = None);
            Duration::ZERO
        }
    };
    let before = cx.background_executor().now();
    let result = act(PER_FRAME.saturating_sub(waited), cx);
    let now = cx.background_executor().now();
    let waited = waited + now.saturating_duration_since(before);
    cx.default_global::<Waited>().0 = Some(waited);
    result
}

#[cfg(test)]
#[gpui::test]
fn the_whole_page_shares_one_wait(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        wait(cx, |left, cx| {
            assert_eq!(left, PER_FRAME);
            cx.background_executor().advance_clock(PER_FRAME / 2);
        });
        wait(cx, |left, cx| {
            assert_eq!(left, PER_FRAME / 2);
            cx.background_executor().advance_clock(PER_FRAME);
        });
        wait(cx, |left, _| assert_eq!(left, Duration::ZERO));
    });
    cx.update(|cx| wait(cx, |left, _| assert_eq!(left, PER_FRAME)));
}
