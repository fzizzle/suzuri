//! SUZURI: A press on something that is drawn in place of text and knows which place in that text
//! it stands for, such as a sign of a typeset formula. The editor by itself only finds the start of
//! all the text the drawing replaces.

use gpui::{Context, Pixels, Point, Window, px};
use multi_buffer::Anchor;

use crate::{Editor, SelectMode, SelectionEffects};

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

impl Editor {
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
        self.put_pending_cursor(place, window, cx);
    }

    /// Whether the mouse has stayed where it was pressed with an aim, so that nothing is selected
    /// yet. Once it has not, the selection starts where it would without the aim.
    pub(crate) fn is_still_aimed(
        &mut self,
        mouse: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
