//! The strip at the foot of the page by keyboard: F6 goes to it, arrows and Tab
//! choose what can be done, Enter does it and Escape goes back. In a long written
//! answer the arrows scroll.

use editor::Editor;
use gpui::{AnyWindowHandle, App, Context, Entity, FocusHandle, Keystroke, Subscription, Window};
use workspace::FocusNextPart;

use crate::{TalkView, talk_view};

/// One handle for each thing that can be done, by its place, or one for a written
/// answer. The strip has the keyboard while one of them has the focus.
#[derive(Default)]
pub(crate) struct StripKeys {
    handles: Vec<FocusHandle>,
}

impl StripKeys {
    pub(crate) fn chosen(&self, window: &Window) -> Option<usize> {
        self.handles
            .iter()
            .position(|handle| handle.is_focused(window))
    }

    pub(crate) fn handle(&self, index: usize) -> Option<&FocusHandle> {
        self.handles.get(index)
    }

    pub(crate) fn focused(&self, window: &Window) -> Option<&FocusHandle> {
        self.handle(self.chosen(window)?)
    }

    pub(crate) fn choose(&mut self, index: usize, window: &mut Window, cx: &mut App) {
        while self.handles.len() <= index {
            self.handles.push(cx.focus_handle());
        }
        if let Some(handle) = self.handles.get(index) {
            window.focus(handle, cx);
        }
    }

    /// The pane goes back to what had the focus in the note last, and must not
    /// find a strip there that may be gone. So no handle outlives its use.
    pub(crate) fn forget_unused(&mut self, window: &Window) {
        if self.chosen(window).is_none() {
            self.handles.clear();
        }
    }

    /// When only the first few can still be chosen, the last of them gets the
    /// focus of the others, and with none `outside` gets it.
    pub(crate) fn keep_within(
        &self,
        count: usize,
        outside: FocusHandle,
        window: AnyWindowHandle,
        cx: &mut App,
    ) {
        let Some(gone) = self.handles.get(count..).filter(|gone| !gone.is_empty()) else {
            return;
        };
        let gone = gone.to_vec();
        let last = count.checked_sub(1).and_then(|last| self.handles.get(last));
        let target = last.cloned().unwrap_or(outside);
        // This can come from a window that is being updated.
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    if gone.iter().any(|handle| handle.is_focused(window)) {
                        window.focus(&target, cx);
                    }
                })
                // Without the window there is no focus either.
                .ok();
        });
    }
}

/// Makes F6 in the note go to the strip while there is something to do on it.
pub(crate) fn register(note: &Entity<Editor>, cx: &mut Context<TalkView>) -> Subscription {
    let view = cx.weak_entity();
    note.update(cx, |note, _| {
        note.register_action::<FocusNextPart>(move |_, window, cx| {
            let is_on_strip = view.update(cx, |view, cx| view.focus_strip(window, cx));
            if !is_on_strip.unwrap_or_default() {
                cx.propagate();
            }
        })
    })
}

/// The strip lies inside the note, which would get every key that the strip has
/// no use for. So none goes on, but for those that lead to another part.
pub(crate) fn intercept(keystroke: &Keystroke, window: &mut Window, cx: &mut App) {
    let Some(view) = talk_view(cx) else {
        return;
    };
    if view.read(cx).chosen_action(window).is_none()
        || keystroke.is_modifier_key()
        || keystroke.key == "f6"
    {
        return;
    }
    cx.stop_propagation();
    let modifiers = &keystroke.modifiers;
    if keystroke.key == "c" && *modifiers == gpui::Modifiers::secondary_key(cx) {
        view.update(cx, |view, cx| {
            view.press(crate::sentences::NoticeAction::Copy, window, cx)
        });
        return;
    }
    if modifiers.number_of_modifiers() > u8::from(modifiers.shift) {
        return;
    }
    view.update(cx, |view, cx| {
        if !modifiers.shift && view.scroll_strip(&keystroke.key, window, cx) {
            return;
        }
        match (keystroke.key.as_str(), modifiers.shift) {
            ("right" | "down" | "tab", false) => view.choose_next_action(true, window, cx),
            ("left" | "up", false) | ("tab", true) => view.choose_next_action(false, window, cx),
            ("enter" | "space", false) => view.press_chosen(window, cx),
            ("escape", false) => view.give_keyboard_back(cx),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::{Focusable as _, Modifiers, TestAppContext, VisualTestContext};
    use pretty_assertions::assert_eq;
    use suzuri_voice::{partner::ModelChoice, talk::Notice};

    use super::*;
    use crate::{
        UserRequest,
        question_field::FIELD,
        sentences::{Condition, notice},
        tests::{TestDesk, draw},
        timings::WORDS_LEAVE,
        words::{NOTICE, SENTENCE, SENTENCE_TEXT, STRIP, Words},
    };

    const NOTE: &str = "The load bends the beam.\n";

    /// A talk about a note with the cursor in it, and the keys the app has.
    async fn talk(cx: &mut TestAppContext) -> (TestDesk, Entity<Editor>, &mut VisualTestContext) {
        talk_about(NOTE, cx).await
    }

    async fn talk_about<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (TestDesk, Entity<Editor>, &'a mut VisualTestContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        cx.update(|_, cx| {
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            );
            cx.bind_keys(keys.expect("the keymap is read"));
        });
        let note = desk.open_text("Made up.md", text, cx).await;
        desk.start(&note, cx);
        (desk, note, cx)
    }

    fn tell(condition: Condition, desk: &TestDesk, cx: &mut VisualTestContext) {
        let notice = notice(&condition, &ModelChoice::ClaudeByLength);
        desk.update_view(cx, |view, _, cx| view.show_notice(Some(notice), cx));
    }

    fn files_missing() -> Condition {
        Condition::SpeechFilesMissing {
            bytes: 460_000_000,
            to: "Claude".into(),
        }
    }

    fn press(keys: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(keys);
        draw(cx);
    }

    fn chosen(desk: &TestDesk, cx: &mut VisualTestContext) -> Option<usize> {
        cx.update(|window, cx| desk.view.read(cx).chosen_action(window))
    }

    fn is_in_note(note: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| note.focus_handle(cx).is_focused(window))
    }

    fn show_words(desk: &TestDesk, cx: &mut VisualTestContext) {
        let words = |cut| Words {
            sentence: vec![markdown_live_preview::TextPart::Text("It bends.".into())],
            cut,
            ..Words::default()
        };
        desk.update_view(cx, |view, _, cx| view.show_words(words(false), cx));
    }

    fn wait(time: Duration, cx: &mut VisualTestContext) {
        cx.executor().advance_clock(time);
        draw(cx);
    }

    #[gpui::test]
    async fn test_f6_goes_to_the_strip_and_on(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        press("f6", cx);
        let next_part = cx.update(|window, cx| window.focused(cx));
        assert!(!is_in_note(&note, cx));
        cx.update(|window, cx| window.focus(&note.focus_handle(cx), cx));

        tell(files_missing(), &desk, cx);
        assert!(
            is_in_note(&note, cx),
            "nothing takes the keyboard by itself"
        );
        press("f6", cx);
        assert_eq!(chosen(&desk, cx), Some(0));
        press("f6", cx);
        assert_eq!(chosen(&desk, cx), None);
        assert!(cx.update(|window, cx| window.focused(cx)) == next_part);
        assert!(cx.debug_bounds(NOTICE).is_some());

        desk.workspace.update_in(cx, |workspace, window, cx| {
            let pane = workspace.active_pane().focus_handle(cx);
            window.focus(&pane, cx);
        });
        draw(cx);
        assert!(is_in_note(&note, cx), "coming back is not to the strip");
    }

    #[gpui::test]
    async fn test_f6_passes_by_when_there_is_nothing_to_do(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        let next_part = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.focus(&note.focus_handle(cx), cx));
            draw(cx);
            press("f6", cx);
            assert!(!is_in_note(&note, cx));
            cx.update(|window, cx| window.focused(cx))
        };
        let without = next_part(cx);
        let offline = Notice::Offline { asks_later: true };
        tell(Condition::Talk(offline), &desk, cx);
        assert!(next_part(cx) == without, "a notice with nothing to do");
        show_words(&desk, cx);
        assert!(next_part(cx) == without, "words");
        desk.update_view(cx, |view, _, cx| view.close(cx));
        assert!(next_part(cx) == without, "no talk");
    }

    #[gpui::test]
    async fn test_a_long_answer_is_scrolled_by_keyboard(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        let answer = Words {
            sentence: vec![markdown_live_preview::TextPart::Text(
                "The load bends the beam and the beam resists. "
                    .repeat(40)
                    .into(),
            )],
            stays: true,
            ..Words::default()
        };
        desk.update_view(cx, |view, _, cx| view.show_words(answer.clone(), cx));
        wait(Duration::from_millis(160), cx);
        let top = |cx: &mut VisualTestContext| {
            let text = cx.debug_bounds(SENTENCE_TEXT);
            text.expect("the answer is shown").top()
        };
        let shown = cx.debug_bounds(SENTENCE).expect("it is shown").size.height;
        let start = top(cx);
        press("f6", cx);
        assert!(!is_in_note(&note, cx));
        press("down", cx);
        let row = start - top(cx);
        assert!(row > gpui::px(10.), "{row}");
        press("up up", cx);
        assert_eq!(top(cx), start);
        press("pagedown", cx);
        assert!(start - top(cx) > row * 2.);
        let seen_twice = shown - (start - top(cx));
        assert!(seen_twice > row - gpui::px(1.), "the last row was faded");
        press("pagedown pagedown pagedown pagedown pagedown", cx);
        let end = top(cx);
        press("down", cx);
        assert_eq!(top(cx), end);
        press("pageup", cx);
        let read_to = top(cx);
        assert!(read_to > end);
        press("escape", cx);
        assert!(is_in_note(&note, cx));
        assert!(cx.debug_bounds(STRIP).is_some());

        // Something that was not for Claude has stood in its place.
        show_words(&desk, cx);
        desk.update_view(cx, |view, _, cx| view.show_words(answer, cx));
        wait(Duration::from_millis(160), cx);
        assert_eq!(top(cx), read_to);
        assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), NOTE);
    }

    #[gpui::test]
    async fn test_keys_on_the_strip_do_not_move_a_page(cx: &mut TestAppContext) {
        let text = format!("{NOTE}\n").repeat(80);
        let (desk, note, cx) = talk_about(&text, cx).await;
        cx.dispatch_action(markdown_live_preview::reading::ToggleReadingMode);
        draw(cx);
        let answer = Words {
            sentence: vec![markdown_live_preview::TextPart::Text(
                "The load bends the beam and the beam resists. "
                    .repeat(40)
                    .into(),
            )],
            stays: true,
            ..Words::default()
        };
        desk.update_view(cx, |view, _, cx| view.show_words(answer, cx));
        wait(Duration::from_millis(160), cx);
        let answer_top = |cx: &mut VisualTestContext| {
            let text = cx.debug_bounds(SENTENCE_TEXT);
            text.expect("the answer is shown").top()
        };
        let page_top = |cx: &mut VisualTestContext| {
            wait(Duration::from_secs(1), cx);
            note.update(cx, |note, cx| note.scroll_position(cx)).y
        };
        let start = answer_top(cx);
        press("f6 down pagedown", cx);
        let read_to = answer_top(cx);
        assert!(read_to < start);
        assert_eq!(page_top(cx), 0.);
        press("escape", cx);
        assert!(is_in_note(&note, cx));
        press("pagedown", cx);
        assert!(page_top(cx) > 0.);
        assert_eq!(answer_top(cx), read_to);
        press("escape", cx);
        wait(WORDS_LEAVE, cx);
        assert_eq!(cx.debug_bounds(STRIP), None);
        assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), text);
    }

    #[gpui::test]
    async fn test_arrows_and_tab_choose_an_action(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        tell(files_missing(), &desk, cx);
        press("f6", cx);
        for (key, place) in [
            ("right", 1),
            ("right", 0),
            ("left", 1),
            ("up", 0),
            ("down", 1),
            ("tab", 0),
            ("tab", 1),
            ("shift-tab", 0),
        ] {
            press(key, cx);
            assert_eq!(chosen(&desk, cx), Some(place), "after {key}");
        }
        assert_eq!(desk.requests(), []);
    }

    #[gpui::test]
    async fn test_enter_and_space_press_it(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        for (keys, request) in [
            ("f6 enter", UserRequest::Download),
            ("f6 right space", UserRequest::End),
        ] {
            tell(files_missing(), &desk, cx);
            press(keys, cx);
            assert_eq!(desk.requests(), [request]);
            assert!(is_in_note(&note, cx));
        }
        tell(Condition::Talk(Notice::SignIn), &desk, cx);
        press("f6 enter", cx);
        assert_eq!(desk.requests(), [UserRequest::SignIn]);
        assert_eq!(chosen(&desk, cx), Some(0), "it is still asked for");
        assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), NOTE);
    }

    #[gpui::test]
    async fn test_escape_on_the_strip_goes_back_to_the_note(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        tell(files_missing(), &desk, cx);
        press("f6 escape", cx);
        assert!(is_in_note(&note, cx));
        assert!(cx.debug_bounds(NOTICE).is_some());
        assert_eq!(desk.requests(), []);
    }

    #[gpui::test]
    async fn test_keys_on_the_strip_never_change_the_note(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        cx.simulate_input("!");
        let text = note.read_with(cx, |note, cx| note.text(cx));
        tell(files_missing(), &desk, cx);
        press("f6", cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
        cx.simulate_input("ab");
        press(
            "backspace delete tab shift-a secondary-v secondary-x secondary-z ctrl-backspace alt-up secondary-enter",
            cx,
        );
        press("shift-enter shift-delete home f7 ctrl-shift-k", cx);
        assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), text);
        assert_eq!(chosen(&desk, cx), Some(1), "Tab went on");
        assert_eq!(desk.requests(), []);

        press("escape a", cx);
        assert_ne!(note.read_with(cx, |note, cx| note.text(cx)), text);
    }

    #[gpui::test]
    async fn test_escape_in_the_note_closes_the_words_and_stops_speech_but_not_the_talk(
        cx: &mut TestAppContext,
    ) {
        let (desk, _, cx) = talk(cx).await;
        show_words(&desk, cx);
        desk.update_view(cx, |view, _, cx| view.set_speaking(true, cx));
        press("escape", cx);
        assert_eq!(desk.requests(), [UserRequest::StopSpeech]);
        // The talk says where the sentence was cut.
        let cut = Words {
            sentence: vec![markdown_live_preview::TextPart::Text("It".into())],
            cut: true,
            ..Words::default()
        };
        desk.update_view(cx, |view, _, cx| {
            view.show_words(cut.clone(), cx);
            view.words_finished(cx);
            view.set_speaking(false, cx);
        });
        wait(Duration::from_millis(220), cx);
        assert_eq!(cx.debug_bounds(STRIP), None);
        assert!(desk.view.read_with(cx, |view, _| view.is_talking()));

        press("escape", cx);
        assert_eq!(desk.requests(), [], "there is nothing to put away");
        show_words(&desk, cx);
        assert!(cx.debug_bounds(STRIP).is_some());
        press("escape", cx);
        assert_eq!(desk.requests(), [], "nothing was spoken");
        wait(Duration::from_millis(220), cx);
        assert_eq!(cx.debug_bounds(STRIP), None);
    }

    #[gpui::test]
    async fn test_a_download_put_away_comes_back_when_it_fails(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        let downloading = |done| Condition::Downloading { done, total: 460 };
        tell(downloading(10), &desk, cx);
        press("escape", cx);
        tell(downloading(11), &desk, cx);
        wait(Duration::from_millis(220), cx);
        tell(downloading(12), &desk, cx);
        assert_eq!(cx.debug_bounds(NOTICE), None);
        assert_eq!(desk.requests(), [], "it goes on");
        let failed = suzuri_voice::helper::files::DownloadProblem::Offline;
        tell(Condition::DownloadFailed(failed), &desk, cx);
        assert!(cx.debug_bounds(NOTICE).is_some());

        let place = cx.debug_bounds("Download").expect("it is offered").center();
        cx.simulate_click(place, Modifiers::none());
        tell(downloading(12), &desk, cx);
        assert!(cx.debug_bounds("Stop").is_some(), "it was asked for anew");
    }

    #[gpui::test]
    async fn test_a_written_answer_put_away_stays_away(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        let written = |sentence: &str, stays| Words {
            sentence: vec![markdown_live_preview::TextPart::Text(
                sentence.to_string().into(),
            )],
            stays,
            ..Words::default()
        };
        let show = |words: Words, cx: &mut VisualTestContext| {
            desk.update_view(cx, |view, _, cx| view.show_words(words, cx));
        };
        let answer = written("It bends.", true);
        show(answer.clone(), cx);
        press("escape", cx);
        wait(Duration::from_millis(220), cx);

        // The talk shows it again after the student was elsewhere.
        desk.update_view(cx, |view, _, cx| view.clear_words(cx));
        show(Words::default(), cx);
        show(answer.clone(), cx);
        assert_eq!(cx.debug_bounds(STRIP), None);

        // Or in the place of a notice, which is not true any more.
        for condition in [Notice::NoSoundArriving, Notice::Quiet] {
            tell(Condition::Talk(condition), &desk, cx);
            assert!(cx.debug_bounds(NOTICE).is_some());
            show(answer.clone(), cx);
            wait(Duration::from_millis(220), cx);
            assert_eq!(cx.debug_bounds(NOTICE), None);
            assert_eq!(cx.debug_bounds(STRIP), None);
        }

        // The download goes on, whatever became of the answer.
        let downloading = Condition::Downloading {
            done: 10,
            total: 460,
        };
        tell(downloading, &desk, cx);
        show(answer.clone(), cx);
        wait(Duration::from_millis(220), cx);
        assert!(cx.debug_bounds(NOTICE).is_some());

        // The same can be the answer to another question.
        show(written("Why?", false), cx);
        assert!(cx.debug_bounds(STRIP).is_some());
        show(answer, cx);
        wait(Duration::from_secs(20), cx);
        assert!(cx.debug_bounds(STRIP).is_some());
    }

    #[gpui::test]
    async fn test_the_strip_gives_the_keyboard_back_when_it_leaves(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        type Change = fn(&mut TalkView, &mut Context<TalkView>);
        let changes: [(&str, Change); 4] = [
            ("the notice goes", |view, cx| view.show_notice(None, cx)),
            ("there is nothing to do", |view, cx| {
                let condition = Condition::Talk(Notice::Offline { asks_later: true });
                view.show_notice(Some(notice(&condition, &ModelChoice::ClaudeByLength)), cx)
            }),
            ("words come", |view, cx| {
                let words = Words {
                    formulas: vec!["x".into()],
                    ..Words::default()
                };
                view.show_words(words, cx)
            }),
            ("the talk ends", |view, cx| view.close(cx)),
        ];
        for (name, change) in changes {
            tell(files_missing(), &desk, cx);
            press("f6 right", cx);
            assert_eq!(chosen(&desk, cx), Some(1));
            desk.update_view(cx, |view, _, cx| change(view, cx));
            assert!(is_in_note(&note, cx), "{name}");
        }

        // It keeps the keyboard when something else can be done.
        desk.start(&note, cx);
        tell(files_missing(), &desk, cx);
        press("f6 right", cx);
        let condition = Condition::Talk(Notice::NoMicrophone);
        tell(condition, &desk, cx);
        assert_eq!(chosen(&desk, cx), Some(0));
    }

    #[gpui::test]
    async fn test_actions_can_be_clicked(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        tell(Condition::Talk(Notice::SignIn), &desk, cx);
        let place = cx.debug_bounds("Sign in").expect("it is offered").center();
        cx.simulate_click(place, Modifiers::none());
        draw(cx);
        assert_eq!(desk.requests(), [UserRequest::SignIn]);
        assert!(is_in_note(&note, cx), "a click leaves the keyboard there");
        press("f6", cx);
        cx.simulate_click(place, Modifiers::none());
        draw(cx);
        assert_eq!(desk.requests(), [UserRequest::SignIn]);
    }

    #[gpui::test]
    async fn test_write_instead_from_the_strip_ends_in_the_note(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        tell(Condition::Talk(Notice::NoMicrophone), &desk, cx);
        press("f6 enter", cx);
        assert!(cx.debug_bounds(FIELD).is_some());
        press("escape", cx);
        assert_eq!(cx.debug_bounds(FIELD), None);
        assert!(is_in_note(&note, cx));
    }
}
