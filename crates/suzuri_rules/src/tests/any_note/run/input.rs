//! Input, given in the order of the app. There, what an input asks to do before the next frame is
//! done before that frame is drawn. A test's GPUI draws first, a frame that no person sees, and
//! what is asked for it then reads another layout than in the app.

use std::{cell::Cell, rc::Rc};

use gpui::{
    Action, App, InputEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, Point, Subscription, Window,
};
use language::BufferEvent;

use super::World;

impl World {
    /// Every input goes through here.
    fn input(&mut self, give: impl FnOnce(&mut Window, &mut App)) {
        self.desk.cx.update(|window, cx| {
            give(window, cx);
            before_the_draw(window, cx, 8);
        });
        self.desk.cx.run_until_parked();
    }

    pub(super) fn keystroke(&mut self, keystroke: Keystroke) {
        self.input(|window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
    }

    pub(super) fn press(&mut self, key: &'static str) {
        self.keystroke(Keystroke::parse(key).expect("a key"));
    }

    pub(super) fn action(&mut self, action: impl Action) {
        self.input(|window, cx| window.dispatch_action(action.boxed_clone(), cx));
    }

    pub(super) fn mouse(&mut self, event: impl InputEvent) {
        self.input(|window, cx| {
            window.dispatch_event(event.to_platform_input(), cx);
        });
    }

    pub(super) fn click(&mut self, position: Point<Pixels>) {
        self.button(position, true);
        self.button(position, false);
    }

    /// The left button goes down or comes up.
    pub(super) fn button(&mut self, position: Point<Pixels>, is_down: bool) {
        let button = MouseButton::Left;
        let modifiers = Modifiers::default();
        if is_down {
            self.mouse(MouseDownEvent {
                position,
                modifiers,
                button,
                click_count: 1,
                first_mouse: false,
            });
        } else {
            self.mouse(MouseUpEvent {
                position,
                modifiers,
                button,
                click_count: 1,
            });
        }
    }

    /// A new column, a note opened again and what another program wrote arrive by a task, and
    /// GPUI draws at its end too. While these are held, the first of them to arrive is drawn in
    /// the app's order. It counts only once: a later run would take the callbacks of the frame
    /// after.
    pub(super) fn follow_arrival(&mut self) -> [Subscription; 2] {
        let workspace = self.desk.workspace.clone();
        let editor = self.desk.editor.clone();
        let has_arrived = Rc::new(Cell::new(false));
        let arrives = move |window: &mut Window, cx: &mut App| {
            if !has_arrived.replace(true) {
                before_the_draw(window, cx, 8);
            }
        };
        self.desk.cx.update(|window, cx| {
            let buffer = editor.read(cx).buffer().read(cx).as_singleton();
            let buffer = buffer.expect("one note");
            let column = arrives.clone();
            [
                window.subscribe(&workspace, cx, move |_, event, window, cx| {
                    if matches!(
                        event,
                        workspace::Event::PaneAdded(_) | workspace::Event::ItemAdded { .. }
                    ) {
                        column(window, cx);
                    }
                }),
                window.subscribe(&buffer, cx, move |_, event, window, cx| {
                    if matches!(event, BufferEvent::Edited { .. } | BufferEvent::Reloaded) {
                        arrives(window, cx);
                    }
                }),
            ]
        })
    }
}

/// Runs the next-frame callbacks behind all the effects that are queued by then, and so before
/// GPUI draws: each round waits behind what the one before set off.
fn before_the_draw(window: &mut Window, cx: &mut App, rounds: u8) {
    if rounds == 0 {
        window.simulate_next_frame(cx);
        return;
    }
    window.defer(cx, move |window, cx| {
        before_the_draw(window, cx, rounds - 1)
    });
}
