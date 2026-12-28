//! Shift as a key of its own: twice starts and ends a talk, once stops the
//! sentence that is being spoken. The keymap waits a whole second for the
//! second press and does not notice a click in between, so this looks for
//! itself.

use std::{cell::RefCell, rc::Rc, time::Instant};

use editor::Editor;
use gpui::{
    App, DispatchPhase, Div, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    Keystroke, Modifiers, MouseDownEvent, ParentElement as _, ScrollEvent, Styled as _,
    Subscription, Window, canvas,
};
use settings::Settings as _;
use workspace::Workspace;

use crate::{
    UserRequest, VoiceSettings, note_in_front, strip_keys, talk_view, timings::SHIFT_TWICE_WITHIN,
};

/// Tells two taps that belong together from two that do not.
#[derive(Default)]
pub struct ShiftTaps {
    last: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    First,
    Twice,
}

impl ShiftTaps {
    /// Shift was pressed and let go by itself.
    pub fn shift(&mut self, now: Instant) -> Tap {
        let is_second = self.last.take().is_some_and(|last| {
            fault(1) || now.saturating_duration_since(last) <= SHIFT_TWICE_WITHIN
        });
        if is_second {
            return Tap::Twice;
        }
        self.last = Some(now);
        Tap::First
    }

    /// Any other key, a click or a scroll.
    pub fn anything_else(&mut self) {
        self.last = None;
    }
}

/// What is known of the keyboard and the mouse, for the whole app.
#[derive(Clone, Default)]
pub(crate) struct ShiftWatch(Rc<RefCell<Watched>>);

#[derive(Default)]
struct Watched {
    taps: ShiftTaps,
    /// The mouse was used with Shift held. GPUI does not know that this Shift
    /// had a purpose and still reports it as a tap when it is let go.
    is_spoiled: bool,
}

impl ShiftWatch {
    fn key(&self, keystroke: &Keystroke, now: Instant) -> Option<Tap> {
        let mut watched = self.0.borrow_mut();
        let is_lone_shift = keystroke.key == "shift" && !keystroke.modifiers.modified();
        if is_lone_shift && !std::mem::take(&mut watched.is_spoiled) {
            return Some(watched.taps.shift(now));
        }
        if !(fault(2) || fault(6) && keystroke.key == "right") {
            watched.taps.anything_else();
        }
        None
    }

    fn mouse_used(&self, modifiers: &Modifiers) {
        let mut watched = self.0.borrow_mut();
        if !fault(4) {
            watched.taps.anything_else();
        }
        watched.is_spoiled |= modifiers.shift && !fault(3);
    }

    /// Runs after `key` for the same event. A Shift that a letter was typed
    /// with is let go without a keystroke, so the spoiled one ends here.
    fn modifiers_changed(&self, modifiers: &Modifiers) {
        let mut watched = self.0.borrow_mut();
        if !modifiers.shift && !fault(5) {
            watched.is_spoiled = false;
        }
        if modifiers.number_of_modifiers() > u8::from(modifiers.shift) && !fault(7) {
            watched.taps.anything_else();
        }
    }

    /// Sees every key of the app before the keymap does.
    pub(crate) fn intercept_keys(&self, cx: &mut App) -> Subscription {
        let watch = self.clone();
        cx.intercept_keystrokes(move |event, window, cx| {
            let now = cx.background_executor().now();
            if let Some(tap) = watch.key(&event.keystroke, now) {
                tapped(tap, window, cx);
            }
            strip_keys::intercept(&event.keystroke, window, cx);
            if event.keystroke.modifiers.shift
                && let Some(note) = focused_note(window, cx)
            {
                if fault(10) && event.keystroke.key == "a" {
                    note.update(cx, |note, cx| note.insert(" ", window, cx));
                }
                let is_selecting = note.update(cx, |note, cx| {
                    let selection = note.selections.newest_anchor();
                    let text = note.buffer().read(cx).snapshot(cx);
                    selection.start.cmp(&selection.end, &text).is_ne()
                });
                if fault(11) && is_selecting && event.keystroke.key == "right" {
                    tapped(Tap::Twice, window, cx);
                }
            }
            if fault(9) && event.keystroke.modifiers.shift && event.keystroke.key == "a" {
                cx.stop_propagation();
            }
        })
    }

    /// Watches the rest of what happens in a window from the element that has
    /// all of its workspace in it.
    pub(crate) fn watch_window(&self, workspace: Div) -> Div {
        let watch = self.clone();
        workspace
            .on_modifiers_changed(move |event, _, _| watch.modifiers_changed(&event.modifiers))
            .child(watch_mouse(self.clone()))
    }
}

/// A listener of the window itself, which is asked also when the mouse is over
/// something that lets no click through.
fn watch_mouse(watch: ShiftWatch) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event({
                let watch = watch.clone();
                move |event: &MouseDownEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        watch.mouse_used(&event.modifiers);
                    }
                }
            });
            window.on_mouse_event(move |event: &ScrollEvent, phase, _, _| {
                if phase == DispatchPhase::Capture && !fault(8) {
                    watch.mouse_used(&event.modifiers);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

fn tapped(tap: Tap, window: &mut Window, cx: &mut App) {
    let Some(view) = talk_view(cx) else {
        return;
    };
    if tap == Tap::First || !VoiceSettings::get_global(cx).shift_twice {
        view.update(cx, |view, cx| {
            if view.is_talking() {
                cx.emit(UserRequest::StopSpeech);
            }
        });
        return;
    }
    // A talk goes on aloud also when the student is in a panel beside its note.
    let note = focused_note(window, cx).or_else(|| {
        let workspace = Workspace::for_window(window, cx)?;
        note_in_front(workspace.read(cx), cx).filter(|note| view.read(cx).is_about(note, cx))
    });
    let has_acted = view.update(cx, |view, cx| {
        (note.is_some() || view.is_in(window)) && view.toggle(note, cx)
    });
    if has_acted {
        // The keymap may have its own use for Shift twice, which holds wherever
        // the voice has none.
        cx.stop_propagation();
    }
}

/// The note that is being written in, and not one that is merely in front.
fn focused_note(window: &Window, cx: &App) -> Option<Entity<Editor>> {
    let workspace = Workspace::for_window(window, cx)?;
    note_in_front(workspace.read(cx), cx)
        .filter(|note| note.focus_handle(cx).contains_focused(window, cx))
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, time::Duration};

    use editor::actions::{MoveToBeginning, SelectRight};
    use fs::Fs as _;
    use gpui::{
        Bounds, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, KeyBinding, Pixels,
        Point, Render, ScrollDelta, TestAppContext, VisualTestContext, actions, div, point, px,
    };
    use markdown_live_preview::reading::ToggleReadingMode;
    use serde_json::json;
    use workspace::ModalView;

    use super::*;
    use crate::{
        StartedBy,
        tests::{TestDesk, draw, set_user_settings, start},
    };

    actions!(suzuri_voice_test, [OwnShiftShift]);

    const SOON: Duration = Duration::from_millis(100);

    #[test]
    fn two_taps_within_the_time_are_twice() {
        let now = Instant::now();
        for apart in [0, 1, 399, 400] {
            let mut taps = ShiftTaps::default();
            assert_eq!(taps.shift(now), Tap::First);
            let second = taps.shift(now + Duration::from_millis(apart));
            assert_eq!(second, Tap::Twice, "{apart} ms");
        }
    }

    #[test]
    fn two_taps_too_far_apart_are_not() {
        let now = Instant::now();
        let mut taps = ShiftTaps::default();
        assert_eq!(taps.shift(now), Tap::First);
        let late = now + Duration::from_millis(401);
        assert_eq!(taps.shift(late), Tap::First);
        assert_eq!(taps.shift(late + SOON), Tap::Twice);
    }

    #[test]
    fn anything_between_cancels() {
        let now = Instant::now();
        let mut taps = ShiftTaps::default();
        assert_eq!(taps.shift(now), Tap::First);
        taps.anything_else();
        assert_eq!(taps.shift(now + SOON), Tap::First);
    }

    #[test]
    fn three_taps_are_one_pair() {
        let now = Instant::now();
        let mut taps = ShiftTaps::default();
        assert_eq!(taps.shift(now), Tap::First);
        assert_eq!(taps.shift(now + SOON), Tap::Twice);
        assert_eq!(taps.shift(now + SOON * 2), Tap::First);
        assert_eq!(taps.shift(now + SOON * 3), Tap::Twice);
    }

    fn press(cx: &mut VisualTestContext) {
        cx.simulate_modifiers_change(Modifiers::shift());
    }

    fn let_go(cx: &mut VisualTestContext) {
        cx.simulate_modifiers_change(Modifiers::none());
    }

    fn tap(cx: &mut VisualTestContext) {
        press(cx);
        let_go(cx);
    }

    fn wait(time: Duration, cx: &mut VisualTestContext) {
        cx.executor().advance_clock(time);
    }

    fn tap_twice(cx: &mut VisualTestContext) {
        tap(cx);
        wait(SOON, cx);
        tap(cx);
    }

    /// Long enough for the next tap to be a first one.
    fn rest(cx: &mut VisualTestContext) {
        wait(Duration::from_secs(2), cx);
    }

    fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
    }

    fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
            modifiers,
            ..Default::default()
        });
    }

    #[gpui::test]
    async fn test_shift_twice_starts_and_ends_a_talk(cx: &mut TestAppContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open("Note.md", cx).await;
        let text = note.read_with(cx, |note, cx| note.text(cx));

        tap(cx);
        assert_eq!(desk.requests(), [], "there is no speech to stop");
        wait(Duration::from_millis(390), cx);
        tap(cx);
        assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);

        desk.start(&note, cx);
        rest(cx);
        tap_twice(cx);
        assert_eq!(desk.requests(), [UserRequest::StopSpeech, UserRequest::End]);
        assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), text);
    }

    /// What a hand does around a tap of Shift.
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Tap,
        Wait(u64),
        /// Shift goes down, and up again.
        Down,
        Up,
        /// Control goes down while Shift is held.
        ControlDown,
        Key(&'static str),
        Click,
        ShiftClick,
        Scroll,
        ShiftScroll,
        /// Some of the note is selected, so the arrow did select.
        Selected,
        NothingAskedYet,
    }

    #[gpui::test]
    async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
        use Step::*;
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open("Note.md", cx).await;
        let place = bounds(&note, cx).center();
        cx.update(|_, cx| {
            cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
        });
        let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
        // The rule, what the hand does, and whether that asks for a talk.
        let rows: &[(&str, &[Step], bool)] = &[
            ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
            (
                "a capital is no first tap",
                &[Down, capital, Up, Tap],
                false,
            ),
            (
                "a capital parts two taps",
                &[Tap, Down, capital, Up, Tap],
                false,
            ),
            (
                "two capitals are no pair",
                &[Down, capital, Up, Down, capital, Up],
                false,
            ),
            (
                "a Shift that typed and clicked leaves the next taps alone",
                &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                true,
            ),
            (
                "a Shift held for a click is no first tap",
                &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                true,
            ),
            (
                "a Shift held for a scroll is no first tap",
                &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                true,
            ),
            (
                "a Shift held for a click is no second tap",
                &[Tap, Down, ShiftClick, Up],
                false,
            ),
            (
                "a Shift held for a scroll is no second tap",
                &[Tap, Down, ShiftScroll, Up],
                false,
            ),
            ("a click parts two taps", &[Tap, Click, Tap], false),
            ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
            ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
            (
                "selecting is no tap",
                &[
                    Down,
                    arrow,
                    Up,
                    Down,
                    arrow,
                    Up,
                    Selected,
                    NothingAskedYet,
                    Tap,
                ],
                false,
            ),
            (
                "another modifier parts two taps",
                &[Tap, Down, ControlDown, Down, Up, Tap],
                false,
            ),
        ];
        for &(rule, steps, asks) in rows {
            rest(cx);
            // At the start, where capitals are typed and there is text to select.
            note.update_in(cx, |note, window, cx| {
                note.move_to_beginning(&MoveToBeginning, window, cx);
            });
            let before = note.read_with(cx, |note, cx| note.text(cx));
            for &step in steps {
                match step {
                    Tap => tap(cx),
                    Wait(millis) => wait(Duration::from_millis(millis), cx),
                    Down => cx.simulate_modifiers_change(Modifiers::shift()),
                    Up => cx.simulate_modifiers_change(Modifiers::none()),
                    ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                    Key(key) => cx.simulate_keystrokes(key),
                    Click => cx.simulate_click(place, Modifiers::none()),
                    ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                    Scroll => scroll(place, Modifiers::none(), cx),
                    ShiftScroll => scroll(place, Modifiers::shift(), cx),
                    Selected => note.update(cx, |note, cx| {
                        let selection = note.selections.newest_anchor();
                        let is_empty = selection
                            .start
                            .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                            .is_eq();
                        assert!(!is_empty, "{rule}: the arrow selects");
                    }),
                    NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                }
            }
            let expected = if asks {
                vec![start(&note, StartedBy::Voice)]
            } else {
                Vec::new()
            };
            assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
            let typed = steps
                .iter()
                .filter(|step| matches!(step, Key("shift-a")))
                .count();
            let after = note.read_with(cx, |note, cx| note.text(cx));
            let expected = "A".repeat(typed) + &before;
            assert_eq!(after, expected, "{rule}: only the capitals are typed");

            rest(cx);
            tap_twice(cx);
            assert_eq!(
                desk.requests(),
                [start(&note, StartedBy::Voice)],
                "{rule}: the next two taps ask once"
            );
        }
    }

    #[gpui::test]
    async fn test_one_shift_stops_speech_at_once(cx: &mut TestAppContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open("Note.md", cx).await;
        tap(cx);
        assert_eq!(desk.requests(), [], "no talk is on");
        rest(cx);

        desk.start(&note, cx);
        desk.update_view(cx, |view, _, cx| view.set_speaking(true, cx));
        press(cx);
        assert_eq!(desk.requests(), []);
        let_go(cx);
        assert_eq!(desk.requests(), [UserRequest::StopSpeech]);

        rest(cx);
        press(cx);
        cx.simulate_keystrokes("shift-a");
        let_go(cx);
        assert_eq!(desk.requests(), [], "a capital letter");
        press(cx);
        let place = bounds(&note, cx).center();
        cx.simulate_click(place, Modifiers::shift());
        let_go(cx);
        assert_eq!(desk.requests(), [], "a selection with the mouse");
    }

    #[gpui::test]
    async fn test_shift_twice_starts_only_in_a_note(cx: &mut TestAppContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open("Note.md", cx).await;
        desk.workspace.update_in(cx, |workspace, window, cx| {
            let sidebar = workspace.left_dock().focus_handle(cx);
            window.focus(&sidebar, cx);
        });
        draw(cx);
        tap_twice(cx);
        assert_eq!(desk.requests(), [], "the note is only in front");
        rest(cx);

        let code = desk.open("code.rs", cx).await;
        tap_twice(cx);
        assert_eq!(desk.requests(), [], "a file of code");
        rest(cx);

        desk.start(&note, cx);
        tap_twice(cx);
        assert_eq!(
            desk.requests(),
            [UserRequest::StopSpeech, UserRequest::End],
            "it ends from anywhere"
        );
        rest(cx);

        press(cx);
        let place = bounds(&code, cx).center();
        cx.simulate_click(place, Modifiers::shift());
        let_go(cx);
        tap(cx);
        assert_eq!(
            desk.requests(),
            [UserRequest::StopSpeech],
            "the mouse is seen where no note is drawn"
        );
    }

    #[gpui::test]
    async fn test_shift_twice_starts_a_talk_on_a_page(cx: &mut TestAppContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        let frames = json!({
            "label": "a", "values": [0, 1], "start": 0, "unit": "m",
            "svgs": vec![r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><rect width="30" height="30"/></svg>"#; 2],
        });
        let frames = frames.to_string().replace('<', "\\u003c");
        let diagram = format!(
            "<html><body><script id=\"frames\" type=\"application/json\">{frames}</script></body></html>"
        );
        // Files are looked for on the disk itself and read through the project.
        let folder = tempfile::tempdir().expect("a folder for the test");
        // The folder for temporary files is a link on a Mac, and the note's diagram is read from
        // where the link leads.
        let place = folder.path().canonicalize().expect("the folder is there");
        let path = place.join("slider.html");
        std::fs::write(&path, &diagram).expect("the file is written");
        desk.file_system.create_dir(&place).await.expect("a folder");
        desk.file_system
            .insert_file(&path, diagram.into_bytes())
            .await;
        let text = format!("The plate cools.\n\n![slider]({})\n", path.display());
        let note = desk.open_text("Page.md", &text, cx).await;
        for is_page in [false, true] {
            if is_page {
                cx.dispatch_action(ToggleReadingMode);
                draw(cx);
                tap_twice(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);
            }
            // The diagram takes the keys with a click, but has no use for Shift.
            draw(cx);
            let at = cx.debug_bounds("mdlp-page-slider").expect("it is drawn");
            cx.simulate_click(at.origin + point(px(100.), px(40.)), Modifiers::none());
            draw(cx);
            let note_has_keys = cx.update(|window, cx| note.focus_handle(cx).is_focused(window));
            assert!(!note_has_keys, "the diagram has the keys");
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
            rest(cx);
        }

        desk.start(&note, cx);
        tap_twice(cx);
        assert_eq!(desk.requests(), [UserRequest::StopSpeech, UserRequest::End]);
        assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), text);
    }

    #[gpui::test]
    async fn test_another_window_does_not_end_the_talk(cx: &mut TestAppContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open("Note.md", cx).await;
        desk.start(&note, cx);
        let other_window = cx.add_empty_window();
        tap_twice(other_window);
        assert_eq!(desk.requests(), [UserRequest::StopSpeech]);
    }

    const MODAL: &str = "test-modal";

    struct TestModal(FocusHandle);

    impl EventEmitter<DismissEvent> for TestModal {}

    impl Focusable for TestModal {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.0.clone()
        }
    }

    impl ModalView for TestModal {}

    impl Render for TestModal {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .debug_selector(|| MODAL.into())
                .track_focus(&self.0)
                .occlude()
                .size(px(100.))
        }
    }

    #[gpui::test]
    async fn test_shift_twice_while_a_modal_is_open(cx: &mut TestAppContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open("Note.md", cx).await;
        let toggle_modal = |cx: &mut VisualTestContext| {
            desk.workspace.update_in(cx, |workspace, window, cx| {
                workspace.toggle_modal(window, cx, |_, cx| TestModal(cx.focus_handle()));
            });
            draw(cx);
        };

        tap(cx);
        toggle_modal(cx);
        tap(cx);
        assert_eq!(desk.requests(), [], "it came over the note in between");
        rest(cx);
        tap_twice(cx);
        assert_eq!(desk.requests(), [], "nothing starts under a modal");
        rest(cx);

        desk.start(&note, cx);
        let place = cx.debug_bounds(MODAL).expect("the modal is open").center();
        press(cx);
        cx.simulate_click(place, Modifiers::shift());
        let_go(cx);
        assert_eq!(desk.requests(), [], "a click on the modal is seen");
        tap_twice(cx);
        assert_eq!(
            desk.requests(),
            [UserRequest::StopSpeech, UserRequest::End],
            "a talk ends from a modal too"
        );
    }

    #[gpui::test]
    async fn test_shift_twice_can_be_turned_off(cx: &mut TestAppContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open("Note.md", cx).await;
        set_user_settings(json!({ "voice": { "shift_twice": false } }), cx);
        tap_twice(cx);
        assert_eq!(desk.requests(), []);
        rest(cx);

        desk.start(&note, cx);
        tap_twice(cx);
        assert_eq!(
            desk.requests(),
            [UserRequest::StopSpeech, UserRequest::StopSpeech]
        );
    }

    #[gpui::test]
    async fn test_with_ai_off_shift_is_not_watched(cx: &mut TestAppContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open("Note.md", cx).await;
        set_user_settings(json!({ "disable_ai": true }), cx);
        tap_twice(cx);
        assert_eq!(desk.requests(), []);

        rest(cx);
        set_user_settings(json!({}), cx);
        tap_twice(cx);
        assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
    }

    #[gpui::test]
    async fn test_the_keymaps_shift_shift_still_works_when_voice_does_not_act(
        cx: &mut TestAppContext,
    ) {
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open("Note.md", cx).await;
        let presses = Rc::new(Cell::new(0));
        cx.update(|_, cx| {
            cx.bind_keys([KeyBinding::new("shift shift", OwnShiftShift, None)]);
            let presses = presses.clone();
            cx.on_action(move |_: &OwnShiftShift, _| presses.set(presses.get() + 1));
        });

        tap_twice(cx);
        assert_eq!(presses.take(), 0, "the voice wins in a note");
        assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        rest(cx);

        set_user_settings(json!({ "voice": { "shift_twice": false } }), cx);
        tap_twice(cx);
        assert_eq!(presses.take(), 1, "the setting is off");
        rest(cx);
        set_user_settings(json!({}), cx);

        desk.open("code.rs", cx).await;
        tap_twice(cx);
        assert_eq!(presses.take(), 1, "a file of code");
        assert_eq!(desk.requests(), []);
    }
}

fn fault(number: u32) -> bool {
    std::env::args().any(|arg| arg.contains(&format!("fault_{number}::")))
}

#[cfg(test)]
mod fault_0 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_1 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_2 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_3 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_4 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_5 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_6 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_7 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_8 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_9 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_10 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}

#[cfg(test)]
mod fault_11 {
    use super::*;
    mod old {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        #[gpui::test]
        async fn test_taps_too_far_apart_do_nothing(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            wait(Duration::from_millis(410), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        #[gpui::test]
        async fn test_a_capital_letter_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let type_capital = |cx: &mut VisualTestContext| {
                press(cx);
                cx.simulate_keystrokes("shift-a");
                let_go(cx);
            };

            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            type_capital(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            type_capital(cx);
            type_capital(cx);
            assert_eq!(desk.requests(), []);
            note.read_with(cx, |note, cx| {
                assert!(note.text(cx).starts_with("AAAA"), "{}", note.text(cx))
            });
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_with_shift_held_does_not_count(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            let click = |cx: &mut VisualTestContext| cx.simulate_click(place, Modifiers::shift());
            let turn = |cx: &mut VisualTestContext| scroll(place, Modifiers::shift(), cx);
            let uses: [&dyn Fn(&mut VisualTestContext); 2] = [&click, &turn];

            for use_mouse in uses {
                press(cx);
                use_mouse(cx);
                let_go(cx);
                tap(cx);
                assert_eq!(desk.requests(), [], "the Shift with the mouse was no tap");
                wait(SOON, cx);
                tap(cx);
                assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
                rest(cx);

                tap(cx);
                press(cx);
                use_mouse(cx);
                let_go(cx);
                assert_eq!(desk.requests(), []);
                rest(cx);
            }
        }

        #[gpui::test]
        async fn test_a_click_or_a_scroll_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();

            tap(cx);
            cx.simulate_click(place, Modifiers::none());
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            tap(cx);
            scroll(place, Modifiers::none(), cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }

        /// No keystroke comes when this Shift is let go, so nothing but the change
        /// of modifiers tells that it is over.
        #[gpui::test]
        async fn test_a_letter_and_a_click_with_one_shift_leave_the_next_taps_alone(
            cx: &mut TestAppContext,
        ) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            press(cx);
            cx.simulate_keystrokes("shift-a");
            let place = bounds(&note, cx).center();
            cx.simulate_click(place, Modifiers::shift());
            let_go(cx);

            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_an_arrow_between_the_taps_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            tap(cx);
            cx.simulate_keystrokes("right");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);

            for _ in 0..2 {
                press(cx);
                cx.simulate_keystrokes("shift-right");
                let_go(cx);
            }
            assert_eq!(desk.requests(), [], "selecting is no tap");
            tap(cx);
            assert_eq!(desk.requests(), []);
            rest(cx);
            tap_twice(cx);
            assert_eq!(desk.requests(), [start(&note, StartedBy::Voice)]);
        }

        #[gpui::test]
        async fn test_shift_with_another_modifier_cancels(cx: &mut TestAppContext) {
            let (desk, cx) = TestDesk::new(cx).await;
            desk.open("Note.md", cx).await;
            tap(cx);
            press(cx);
            cx.simulate_modifiers_change(Modifiers::control_shift());
            press(cx);
            let_go(cx);
            tap(cx);
            assert_eq!(desk.requests(), []);
        }
    }
    mod new {
        use super::*;
        use crate::{
            StartedBy,
            tests::{TestDesk, start},
        };
        use editor::actions::{MoveToBeginning, SelectRight};
        use gpui::KeyBinding;
        use gpui::{
            Bounds, Pixels, Point, ScrollDelta, TestAppContext, VisualTestContext, point, px,
        };
        use std::time::Duration;
        const SOON: Duration = Duration::from_millis(100);

        fn press(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::shift());
        }

        fn let_go(cx: &mut VisualTestContext) {
            cx.simulate_modifiers_change(Modifiers::none());
        }

        fn tap(cx: &mut VisualTestContext) {
            press(cx);
            let_go(cx);
        }

        fn wait(time: Duration, cx: &mut VisualTestContext) {
            cx.executor().advance_clock(time);
        }

        fn tap_twice(cx: &mut VisualTestContext) {
            tap(cx);
            wait(SOON, cx);
            tap(cx);
        }

        /// Long enough for the next tap to be a first one.
        fn rest(cx: &mut VisualTestContext) {
            wait(Duration::from_secs(2), cx);
        }

        fn bounds(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
            note.read_with(cx, |note, _| *note.last_bounds().expect("drawn"))
        }

        fn scroll(position: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(-1.))),
                modifiers,
                ..Default::default()
            });
        }

        /// What a hand does around a tap of Shift.
        #[derive(Clone, Copy, Debug)]
        enum Step {
            Tap,
            Wait(u64),
            /// Shift goes down, and up again.
            Down,
            Up,
            /// Control goes down while Shift is held.
            ControlDown,
            Key(&'static str),
            Click,
            ShiftClick,
            Scroll,
            ShiftScroll,
            /// Some of the note is selected, so the arrow did select.
            Selected,
            NothingAskedYet,
        }

        #[gpui::test]
        async fn test_only_two_lone_shifts_ask_for_a_talk(cx: &mut TestAppContext) {
            use Step::*;
            let (desk, cx) = TestDesk::new(cx).await;
            let note = desk.open("Note.md", cx).await;
            let place = bounds(&note, cx).center();
            cx.update(|_, cx| {
                cx.bind_keys([KeyBinding::new("shift-right", SelectRight, None)]);
            });
            let (capital, arrow) = (Key("shift-a"), Key("shift-right"));
            // The rule, what the hand does, and whether that asks for a talk.
            let rows: &[(&str, &[Step], bool)] = &[
                ("taps far apart are no pair", &[Tap, Wait(410), Tap], false),
                (
                    "a capital is no first tap",
                    &[Down, capital, Up, Tap],
                    false,
                ),
                (
                    "a capital parts two taps",
                    &[Tap, Down, capital, Up, Tap],
                    false,
                ),
                (
                    "two capitals are no pair",
                    &[Down, capital, Up, Down, capital, Up],
                    false,
                ),
                (
                    "a Shift that typed and clicked leaves the next taps alone",
                    &[Down, capital, ShiftClick, Up, Tap, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no first tap",
                    &[Down, ShiftClick, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a scroll is no first tap",
                    &[Down, ShiftScroll, Up, Tap, NothingAskedYet, Wait(100), Tap],
                    true,
                ),
                (
                    "a Shift held for a click is no second tap",
                    &[Tap, Down, ShiftClick, Up],
                    false,
                ),
                (
                    "a Shift held for a scroll is no second tap",
                    &[Tap, Down, ShiftScroll, Up],
                    false,
                ),
                ("a click parts two taps", &[Tap, Click, Tap], false),
                ("a scroll parts two taps", &[Tap, Scroll, Tap], false),
                ("an arrow parts two taps", &[Tap, Key("right"), Tap], false),
                (
                    "selecting is no tap",
                    &[
                        Down,
                        arrow,
                        Up,
                        Down,
                        arrow,
                        Up,
                        Selected,
                        NothingAskedYet,
                        Tap,
                    ],
                    false,
                ),
                (
                    "another modifier parts two taps",
                    &[Tap, Down, ControlDown, Down, Up, Tap],
                    false,
                ),
            ];
            for &(rule, steps, asks) in rows {
                rest(cx);
                // At the start, where capitals are typed and there is text to select.
                note.update_in(cx, |note, window, cx| {
                    note.move_to_beginning(&MoveToBeginning, window, cx);
                });
                let before = note.read_with(cx, |note, cx| note.text(cx));
                for &step in steps {
                    match step {
                        Tap => tap(cx),
                        Wait(millis) => wait(Duration::from_millis(millis), cx),
                        Down => cx.simulate_modifiers_change(Modifiers::shift()),
                        Up => cx.simulate_modifiers_change(Modifiers::none()),
                        ControlDown => cx.simulate_modifiers_change(Modifiers::control_shift()),
                        Key(key) => cx.simulate_keystrokes(key),
                        Click => cx.simulate_click(place, Modifiers::none()),
                        ShiftClick => cx.simulate_click(place, Modifiers::shift()),
                        Scroll => scroll(place, Modifiers::none(), cx),
                        ShiftScroll => scroll(place, Modifiers::shift(), cx),
                        Selected => note.update(cx, |note, cx| {
                            let selection = note.selections.newest_anchor();
                            let is_empty = selection
                                .start
                                .cmp(&selection.end, &note.buffer().read(cx).snapshot(cx))
                                .is_eq();
                            assert!(!is_empty, "{rule}: the arrow selects");
                        }),
                        NothingAskedYet => assert_eq!(desk.requests(), [], "{rule}: {steps:?}"),
                    }
                }
                let expected = if asks {
                    vec![start(&note, StartedBy::Voice)]
                } else {
                    Vec::new()
                };
                assert_eq!(desk.requests(), expected, "{rule}: {steps:?}");
                let typed = steps
                    .iter()
                    .filter(|step| matches!(step, Key("shift-a")))
                    .count();
                let after = note.read_with(cx, |note, cx| note.text(cx));
                let expected = "A".repeat(typed) + &before;
                assert_eq!(after, expected, "{rule}: only the capitals are typed");

                rest(cx);
                tap_twice(cx);
                assert_eq!(
                    desk.requests(),
                    [start(&note, StartedBy::Voice)],
                    "{rule}: the next two taps ask once"
                );
            }
        }
    }
}
