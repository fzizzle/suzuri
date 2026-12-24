//! SUZURI: A press on something that is drawn in place of text and knows which place in that text
//! it stands for, such as a sign of a typeset formula. The editor by itself only finds the start of
//! all the text the drawing replaces.

use gpui::{Context, Pixels, Point, Window, px};
use multi_buffer::Anchor;
use text::Bias;

use crate::{DisplayPoint, Editor, SelectMode, SelectionEffects, display_map::ToDisplayPoint as _};

/// How far the mouse goes before an aimed press becomes the selecting of text. The press shows the
/// text in place of the drawing, so other text is under the mouse at once, and a hand that is not
/// quite still would select up to that.
const STILL_DISTANCE: Pixels = px(5.);

pub(crate) struct AimedPress {
    at: Point<Pixels>,
    place: Anchor,
    /// Where the press put the cursor by itself. That is where dragging selects from.
    unaimed: Option<Anchor>,
}

/// What the first press of a double click was on.
pub(crate) struct FirstPress {
    at: Point<Pixels>,
    place: Anchor,
    /// Of the text then, since a place in text that was put in anew means nothing.
    edit_count: usize,
    /// Whether other text was under the mouse at a press after it.
    has_moved: bool,
}

impl Editor {
    /// Where a press at `at` belongs that is the `click_count`th at one place. The first of them
    /// can show marks, such as the stars around a bold word, which put other text under the mouse.
    /// Those after it are about what the first was on.
    pub(crate) fn place_of_press(
        &mut self,
        at: Point<Pixels>,
        click_count: usize,
        position: DisplayPoint,
        cx: &mut Context<Self>,
    ) -> DisplayPoint {
        let map = self.display_snapshot(cx);
        if click_count > 1 {
            let first = self.first_press.as_mut().filter(|first| {
                (at - first.at).magnitude() < f64::from(STILL_DISTANCE)
                    && first.edit_count == map.buffer_snapshot().edit_count()
            });
            let Some(first) = first else {
                return position;
            };
            let place = first.place.to_display_point(&map);
            first.has_moved = place != position;
            return place;
        }
        let place = map
            .buffer_snapshot()
            .anchor_after(position.to_offset(&map, Bias::Left));
        self.remember_first_press(at, place, cx);
        position
    }

    /// Remembers a first press at `at` that the editor does not hear of, as one on a drawing that
    /// shows the text under it. A second press at the same place is about `place`, not about the
    /// text that is under the mouse by then.
    pub fn remember_first_press(
        &mut self,
        at: Point<Pixels>,
        place: Anchor,
        cx: &mut Context<Self>,
    ) {
        self.first_press = Some(FirstPress {
            at,
            place,
            edit_count: self.display_snapshot(cx).buffer_snapshot().edit_count(),
            has_moved: false,
        });
    }

    /// Whether the first press that this editor heard of was at `at`, and nothing has been
    /// written since. Of two changes of the selection, only one that follows a press is a click.
    pub fn is_first_press_at(&self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let edit_count = self.display_snapshot(cx).buffer_snapshot().edit_count();
        self.first_press.as_ref().is_some_and(|first| {
            (at - first.at).magnitude() < f64::from(STILL_DISTANCE)
                && first.edit_count == edit_count
        })
    }

    /// Says where a press at `at` puts the cursor. What is drawn calls it when it is pressed, which
    /// is before the editor hears of the press.
    pub fn aim_press(&mut self, at: Point<Pixels>, place: Anchor) {
        self.aimed_press = Some(AimedPress {
            at,
            place,
            unaimed: None,
        });
    }

    /// Where the button went down for the press that is aimed, and what it is aimed at. `None` once
    /// the mouse has selected text with it.
    pub fn aimed_press(&self) -> Option<(Point<Pixels>, Anchor)> {
        self.aimed_press.as_ref().map(|aim| (aim.at, aim.place))
    }

    /// Where a press at `at` was aimed that puts no cursor down, as one that opens a menu.
    pub fn take_aimed_place(&mut self, at: Point<Pixels>) -> Option<Anchor> {
        let aim = self.aimed_press.take()?;
        (aim.at == at).then_some(aim.place)
    }

    /// Moves the cursor that a press at `at` has just put down to where the press was aimed.
    pub(crate) fn follow_aim(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unaimed = self
            .selections
            .pending_anchor()
            .map(|selection| selection.start);
        let Some(aim) = self
            .aimed_press
            .as_mut()
            .filter(|aim| aim.at == at && unaimed.is_some())
        else {
            self.aimed_press = None;
            return;
        };
        aim.unaimed = unaimed;
        let place = aim.place;
        // What the next press of a double click is about.
        if let Some(first) = &mut self.first_press {
            first.place = place;
        }
        self.put_pending_cursor(place, window, cx);
    }

    /// Whether the mouse has stayed where it was pressed with an aim, or where a word was double
    /// clicked that is not under it any more, so that nothing else is selected yet. Once it has
    /// not, the selection starts where it would without the aim.
    pub(crate) fn is_still_aimed(
        &mut self,
        mouse: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(first) = self.first_press.as_mut().filter(|first| first.has_moved) {
            first.has_moved = (mouse - first.at).magnitude() < f64::from(STILL_DISTANCE);
            return first.has_moved;
        }
        let Some(AimedPress {
            at,
            unaimed: Some(unaimed),
            ..
        }) = self.aimed_press
        else {
            return false;
        };
        if (mouse - at).magnitude() < f64::from(STILL_DISTANCE) {
            return true;
        }
        self.aimed_press = None;
        if self.has_pending_selection() {
            self.put_pending_cursor(unaimed, window, cx);
        }
        false
    }

    /// Ends an aimed press, before the editor ends the selection that was begun with it. That goes
    /// by what is drawn, and would move a cursor inside a drawing to the start of it. Returns
    /// whether the cursor is where the press was aimed.
    pub(crate) fn settle_aim(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(AimedPress {
            place,
            unaimed: Some(_),
            ..
        }) = self.aimed_press.take()
        else {
            return false;
        };
        let is_at_place = self
            .selections
            .pending_anchor()
            .is_some_and(|selection| selection.start == place && selection.end == place);
        if is_at_place {
            self.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([place..place]);
            });
        }
        is_at_place
    }

    fn put_pending_cursor(&mut self, place: Anchor, window: &mut Window, cx: &mut Context<Self>) {
        self.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.set_pending_anchor_range(place..place, SelectMode::Character);
        });
    }
}
