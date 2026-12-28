//! SUZURI: what it takes to show a page, counted for tests and only built for them. A page that ends
//! where it was can still have been laid out many times to get there, or have been moved late.
//!
//! The one who gives the input says when it is given and when the first frame after it begins. A move
//! of the page after that, outside of a layout, comes from a callback or a timer.

use std::{cell::RefCell, mem};

use collections::{HashMap, HashSet};
use gpui::EntityId;

/// Of one editor, since they were last taken.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageCounts {
    pub frames: usize,
    /// Of all the frames, with the layouts that Zed itself starts again.
    pub layouts: usize,
    pub most_layouts_in_a_frame: usize,
    /// How often a widget turned out in a layout to have another height than the page was laid out for.
    pub new_heights: usize,
    /// How often the page was moved from a callback, a timer or `Addon::after_layout`.
    pub late_moves: usize,
}

#[derive(Default)]
struct Counting {
    counts: HashMap<EntityId, PageCounts>,
    has_first_frame_begun: bool,
    /// The frames that are being laid out, each inside the one before, with their layouts so far.
    frames: Vec<(EntityId, usize)>,
    is_after_layout: bool,
    /// These editors were asked late to scroll in their next layout.
    asked_late: HashSet<EntityId>,
}

impl Counting {
    fn is_late(&self) -> bool {
        self.is_after_layout || (self.has_first_frame_begun && self.frames.is_empty())
    }

    fn of(&mut self, editor: EntityId) -> &mut PageCounts {
        self.counts.entry(editor).or_default()
    }
}

thread_local! {
    // Each test has a thread of its own, and a global of the app would tell those who watch it.
    static COUNTING: RefCell<Counting> = RefCell::default();
}

pub fn input_begins() {
    COUNTING.with_borrow_mut(|counting| counting.has_first_frame_begun = false);
}

pub fn first_frame_begins() {
    COUNTING.with_borrow_mut(|counting| counting.has_first_frame_begun = true);
}

/// Counting begins again with nothing.
pub fn take() -> HashMap<EntityId, PageCounts> {
    COUNTING.with_borrow_mut(|counting| mem::take(&mut counting.counts))
}

/// For as long as an editor is laid out for one frame.
pub(crate) struct Frame;

pub(crate) fn frame(editor: EntityId) -> Frame {
    COUNTING.with_borrow_mut(|counting| counting.frames.push((editor, 0)));
    Frame
}

impl Drop for Frame {
    fn drop(&mut self) {
        COUNTING.with_borrow_mut(|counting| {
            let Some((editor, layouts)) = counting.frames.pop() else {
                return;
            };
            counting.asked_late.remove(&editor);
            let counts = counting.of(editor);
            counts.frames += 1;
            counts.layouts += layouts;
            counts.most_layouts_in_a_frame = counts.most_layouts_in_a_frame.max(layouts);
        });
    }
}

pub(crate) fn laid_out() {
    COUNTING.with_borrow_mut(|counting| {
        if let Some((_, layouts)) = counting.frames.last_mut() {
            *layouts += 1;
        }
    });
}

/// While the overlay or `Addon::after_layout` sees the finished page.
pub(crate) struct AfterLayout(bool);

pub(crate) fn after_layout() -> AfterLayout {
    COUNTING
        .with_borrow_mut(|counting| AfterLayout(mem::replace(&mut counting.is_after_layout, true)))
}

impl Drop for AfterLayout {
    fn drop(&mut self) {
        COUNTING.with_borrow_mut(|counting| counting.is_after_layout = self.0);
    }
}

pub(crate) fn new_heights(editor: EntityId, widgets: usize) {
    COUNTING.with_borrow_mut(|counting| counting.of(editor).new_heights += widgets);
}

pub(crate) fn asked_to_scroll(editor: EntityId) {
    COUNTING.with_borrow_mut(|counting| {
        if counting.is_late() {
            counting.asked_late.insert(editor);
        }
    });
}

pub(crate) fn moved(editor: EntityId) {
    COUNTING.with_borrow_mut(|counting| {
        if counting.is_late() || counting.asked_late.contains(&editor) {
            counting.of(editor).late_moves += 1;
        }
    });
}
