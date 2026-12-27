//! Input, given in the order of the app. There, what an input asks to do before the next frame is
//! done before that frame is drawn, and the frame is on the screen before anything that was put off
//! while it was drawn. A test's GPUI draws first, and again after what was put off, so that a frame
//! that is mended at once would never be seen here, though a person sees it.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    Action, App, Entity, InputEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, Subscription, Window,
};
use language::BufferEvent;
use workspace::Workspace;

use editor::page_counts;

use super::{Drawn, World, on_screen, shown};

/// What an input sets off can itself put something off, and that again. No chain in the app is as
/// long as this, and GPUI draws only when nothing is waiting.
const ROUNDS: u8 = 8;

/// The frames that were drawn as the app does, with how long that took.
pub(super) type Frames = Rc<RefCell<Vec<(Duration, Drawn)>>>;

/// Draws the next frame as the app does.
#[derive(Clone)]
struct Screen {
    workspace: Entity<Workspace>,
    note: std::path::PathBuf,
    frames: Frames,
}

impl Screen {
    fn next_frame(self, window: &mut Window, cx: &mut App) {
        behind_all(ROUNDS, window, cx, move |window, cx| {
            page_counts::first_frame_begins();
            window.simulate_next_frame(cx);
            behind_all(ROUNDS, window, cx, move |window, cx| {
                let started = Instant::now();
                window.draw(cx).clear(cx);
                let taken = started.elapsed();
                let editor = shown(&self.workspace, &self.note, cx);
                let drawn = editor.and_then(|editor| on_screen(&editor, cx));
                let drawn = drawn.map(|drawn| (taken, drawn));
                self.frames.borrow_mut().extend(drawn);
            });
        });
    }
}

/// Does it once all that is waiting by then is done, but before GPUI draws.
fn behind_all(
    rounds: u8,
    window: &mut Window,
    cx: &mut App,
    act: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    window.defer(cx, move |window, cx| {
        if rounds == 0 {
            act(window, cx);
        } else {
            behind_all(rounds - 1, window, cx, act);
        }
    });
}

impl World {
    fn screen(&self) -> Screen {
        Screen {
            workspace: self.desk.workspace.clone(),
            note: self.folder.join("note.md"),
            frames: self.frames.clone(),
        }
    }

    /// Every input goes through here.
    fn input(&mut self, give: impl FnOnce(&mut Window, &mut App)) {
        let screen = self.screen();
        page_counts::input_begins();
        self.watched.begin_input();
        self.desk.cx.update(|window, cx| {
            give(window, cx);
            screen.next_frame(window, cx);
        });
        self.desk.cx.run_until_parked();
        self.keep_frames();
    }

    /// Has each frame since the last input compared with the next one of the same text and the same
    /// match of a search, up to what is on the screen.
    pub(super) fn keep_frames(&mut self) {
        let frames = self.frames.take();
        for (taken, drawn) in &frames {
            self.watched.on_first_frame(*taken);
            self.watched.keep(Some(drawn));
        }
        let mut next = self.now();
        self.watched.keep(next.as_ref());
        for (_, drawn) in frames.into_iter().rev() {
            if let Some(then) = next.take_if(|next| next.editor == drawn.editor)
                && then.edits == drawn.edits
                && then.found == drawn.found
            {
                self.pairs.push((drawn.clone(), then));
            }
            next = Some(drawn);
        }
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
        page_counts::input_begins();
        self.watched.begin_input();
        let workspace = self.desk.workspace.clone();
        let editor = self.desk.editor.clone();
        let screen = Rc::new(RefCell::new(Some(self.screen())));
        let arrives = move |window: &mut Window, cx: &mut App| {
            if let Some(screen) = screen.take() {
                screen.next_frame(window, cx);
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
