use std::{cell::RefCell, ops::Range, rc::Rc};

use editor::TextOverlayContext;
use gpui::{AnyElement, App, IntoElement as _, Window, div};
use pretty_assertions::assert_eq;

use super::*;
use crate::{Elsewhere, look_elsewhere};

/// Has something for one line of a note, and writes down what it is asked.
#[derive(Default)]
pub(super) struct Source {
    line: Range<usize>,
    ready: usize,
    revision: usize,
    prepared: Vec<Option<usize>>,
    /// None when it was told to go.
    pub(super) shown: Vec<Option<usize>>,
    scrolled: Vec<f32>,
    draws: usize,
    drops: usize,
}

struct Other(Rc<RefCell<Source>>);

const LASTS: Duration = Duration::from_millis(400);

impl Elsewhere for Other {
    fn revision(&self, _: &App) -> usize {
        self.0.borrow().revision
    }

    fn line_near(&self, _: Pixels, _: Pixels, _: &App) -> Option<Range<usize>> {
        Some(self.0.borrow().line.clone())
    }

    fn prepare(&self, line: Option<usize>, _: &mut Window, _: &mut App) {
        self.0.borrow_mut().prepared.push(line);
    }

    fn hold(&self, _: usize, _: &mut App) -> usize {
        self.0.borrow().ready
    }

    fn show(&self, thing: Option<usize>, _: &mut App) -> Duration {
        self.0.borrow_mut().shown.push(thing);
        LASTS
    }

    fn drop_all(&self, _: &mut App) {
        self.0.borrow_mut().drops += 1;
    }

    fn scroll(&self, direction: f32, _: &mut App) {
        self.0.borrow_mut().scrolled.push(direction);
    }

    fn bounds(&self, _: &App) -> Option<Bounds<Pixels>> {
        Some(Bounds::new(
            point(px(300.), px(200.)),
            size(px(400.), px(30.)),
        ))
    }

    fn draw(&self, _: &TextOverlayContext, _: &mut Window, _: &mut App) -> Option<AnyElement> {
        self.0.borrow_mut().draws += 1;
        Some(div().into_any_element())
    }

    fn is_at(&self, position: Point<Pixels>) -> bool {
        position.x > px(800.)
    }

    fn go(&self, _: &mut Window, _: &mut App) -> Option<Range<usize>> {
        self.0.borrow_mut().shown.push(Some(99));
        None
    }
}

fn source(ready: usize, begins: &str, cx: &mut TestAppContext) -> Rc<RefCell<Source>> {
    let start = NOTE.find(begins).expect("the note has this line");
    source_at(ready, start..start + begins.len(), cx)
}

pub(super) fn source_at(
    ready: usize,
    line: Range<usize>,
    cx: &mut TestAppContext,
) -> Rc<RefCell<Source>> {
    let source = Rc::new(RefCell::new(Source {
        line,
        ready,
        ..Source::default()
    }));
    let other = source.clone();
    cx.update(|cx| look_elsewhere(cx, move |_, _| Some(Rc::new(Other(other.clone())))));
    source
}

#[gpui::test]
async fn what_is_from_elsewhere_comes_with_the_key_and_goes_in_its_own_time(
    cx: &mut TestAppContext,
) {
    let source = source(2, "The first line.", cx);
    let mut desk = Desk::open(cx, &long(NOTE), None).await;
    // Once for the page to come to rest.
    desk.wait(200);
    desk.wait(200);
    let start = source.borrow().line.start;
    assert_eq!(source.borrow().prepared, [Some(start)], "before any key");
    desk.wait(500);
    assert_eq!(source.borrow().prepared.len(), 1, "and only once");
    // More is known of the note now.
    source.borrow_mut().revision += 1;
    desk.wait(200);
    desk.wait(200);
    assert_eq!(source.borrow().prepared.len(), 2);
    assert_eq!(source.borrow().shown, []);

    desk.down("space", false);
    desk.wait(200);
    assert_eq!(source.borrow().shown, [Some(0)]);
    desk.wait(1000);
    // The next one, and round again.
    desk.press("tab");
    desk.press("tab");
    assert_eq!(source.borrow().shown, [Some(0), Some(1), Some(0)]);
    // The arrows are for the thing, and the page stays.
    desk.press("down");
    desk.press("up");
    assert_eq!(source.borrow().scrolled, [1., -1.]);
    assert_eq!(desk.scrolled(), 0.);

    desk.up("space");
    assert_eq!(source.borrow().shown.last(), Some(&None));
    desk.wait(300);
    let draws = source.borrow().draws;
    desk.wait(50);
    assert!(source.borrow().draws > draws, "it is still on its way out");
    desk.wait(200);
    let draws = source.borrow().draws;
    desk.wait(50);
    assert_eq!(source.borrow().draws, draws, "now it is gone");
    assert_eq!(desk.scrolled(), 0.);
    desk.press("down");
    assert_eq!(
        source.borrow().scrolled.len(),
        2,
        "the arrows are free again"
    );
}

#[gpui::test]
async fn where_nothing_is_ready_the_key_does_what_it_did(cx: &mut TestAppContext) {
    let source = source(0, "The first line.", cx);
    let mut desk = Desk::open(cx, &long(NOTE), None).await;
    desk.wait(200);
    desk.down("space", false);
    assert!(desk.scrolled() > 0., "the page turns at once");
    desk.wait(500);
    assert_eq!(source.borrow().shown, []);
}

#[gpui::test]
async fn what_the_note_says_itself_comes_first(cx: &mut TestAppContext) {
    let source = source(2, "$$", cx);
    let mut desk = Desk::open(cx, &long(NOTE), Some(STUDY)).await;
    desk.point_at(1);
    desk.look();
    assert_eq!(desk.step(), Some(0));
    assert_eq!(source.borrow().shown, []);
    for _ in 0..4 {
        desk.press("tab");
        desk.wait(1000);
        if !source.borrow().shown.is_empty() {
            break;
        }
    }
    assert_eq!(source.borrow().shown, [Some(0)]);
    assert_eq!(desk.step(), None);
    // Away and back while it goes.
    desk.up("space");
    desk.wait(100);
    desk.down("space", false);
    assert_eq!(source.borrow().shown, [Some(0), None, Some(0)]);
}

#[gpui::test]
async fn it_comes_to_the_chosen_row_if_that_needs_it(cx: &mut TestAppContext) {
    let source = source(1, "u + a &= b", cx);
    let start = source.borrow().line.start;
    let mut desk = Desk::open(cx, &long(NOTE), None).await;
    desk.wait(200);
    desk.choose(0);
    desk.wait(200);
    let count = source.borrow().prepared.len();
    assert_eq!(source.borrow().prepared.last(), Some(&Some(start)));
    // The pointer decides nothing now.
    desk.point_at(2);
    desk.wait(200);
    desk.wait(200);
    assert_eq!(source.borrow().prepared.len(), count);
    desk.press("down");
    desk.wait(200);
    desk.wait(200);
    assert_eq!(source.borrow().prepared.last(), Some(&None));

    // It is for the row above, so nothing comes to this one.
    desk.look();
    assert_eq!((source.borrow().shown.len(), desk.unknown_held()), (0, 1));
    desk.up("space");
    desk.press("up");
    desk.look();
    assert_eq!(source.borrow().shown, [Some(0)]);
    assert_eq!((desk.scrolled(), desk.unknown_held()), (0., 1));
}

#[gpui::test]
async fn a_click_goes_to_the_thing_or_sends_it_away(cx: &mut TestAppContext) {
    let source = source(1, "The first line.", cx);
    let mut desk = Desk::open(cx, &long(NOTE), None).await;
    desk.wait(200);
    desk.look();
    desk.drag(px(400.), px(300.));
    desk.drag(px(900.), px(300.));
    assert_eq!(source.borrow().shown, [Some(0)], "a drag does nothing");
    desk.click(px(400.), px(300.));
    assert_eq!(source.borrow().shown, [Some(0), None]);
    desk.up("space");
    desk.wait(1000);
    desk.look();
    desk.click(px(900.), px(300.));
    assert_eq!(source.borrow().shown.last(), Some(&Some(99)));
    desk.up("space");
    desk.wait(1000);
    desk.look();
    desk.press("enter");
    assert_eq!(source.borrow().shown.last(), Some(&Some(99)));
}

async fn nothing_comes_from_elsewhere_of_what_is_kept(cx: &mut TestAppContext, by: Keeping) {
    let source = source(1, "The first line.", cx);
    let mut desk = Desk::open(cx, &long(NOTE), None).await;
    desk.wait(200);
    desk.look();
    assert_eq!(source.borrow().shown, [Some(0)]);

    desk.keep_from_view(by);
    assert!(source.borrow().drops > 0, "what is there goes");
    let draws = source.borrow().draws;
    desk.wait(300);
    assert_eq!(source.borrow().draws, draws, "and is not drawn again");
    desk.up("space");
    desk.wait(600);

    let scrolled = desk.scrolled();
    desk.down("space", false);
    desk.wait(600);
    assert_eq!(source.borrow().shown, [Some(0)], "nothing comes");
    assert!(desk.scrolled() > scrolled, "the key turns the page");
}

#[gpui::test]
async fn nothing_comes_from_elsewhere_during_an_exam(cx: &mut TestAppContext) {
    nothing_comes_from_elsewhere_of_what_is_kept(cx, Keeping::Exam).await;
}

#[gpui::test]
async fn nothing_comes_from_elsewhere_while_covers_lie(cx: &mut TestAppContext) {
    nothing_comes_from_elsewhere_of_what_is_kept(cx, Keeping::Covers).await;
}
