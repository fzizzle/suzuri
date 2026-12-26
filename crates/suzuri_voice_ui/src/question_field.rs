//! The field at the foot of the page that a question is written in.

use editor::{Editor, EditorEvent, actions::MoveToEnd};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, FontStyle, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Render, SharedString, Styled as _, Subscription, TextStyleRefinement, WeakEntity,
    Window, canvas, div,
};
use markdown_live_preview::{TextColumn, text_font};
use settings::SettingsStore;
use ui::ActiveTheme as _;
use util::ResultExt as _;
use workspace::{ModalView, Workspace};

use crate::{
    TalkView, is_enabled, is_kept_from_ai,
    sentences::WRITE_YOUR_QUESTION,
    talk_view,
    words::{ABOVE_CONTENT, BELOW_CONTENT, RULE, RULE_OVERHANG, SAID_LINE, SAID_SIZE, background},
};

pub(crate) const FIELD: &str = "suzuri-voice-question-field";

/// Where the field stands in the window.
#[derive(Clone, Copy)]
pub(crate) struct FieldPlace {
    /// As wide as the text area.
    bounds: Bounds<Pixels>,
    column: TextColumn,
}

/// Keeps the room that the field is drawn in, in the layer of the note.
pub(crate) fn make_room(
    column: TextColumn,
    view: WeakEntity<TalkView>,
    window: &Window,
) -> AnyElement {
    canvas(
        move |bounds, _, cx| {
            view.update(cx, |view, _| {
                view.field_is_at(FieldPlace { bounds, column })
            })
            .log_err();
        },
        |_, _, _, _| {},
    )
    .flex_none()
    .w_full()
    .h(height(window))
    .into_any_element()
}

pub(crate) fn height(window: &Window) -> Pixels {
    let font_size = window.text_style().font_size.to_pixels(window.rem_size());
    RULE + ABOVE_CONTENT + font_size * SAID_LINE + BELOW_CONTENT
}

/// Opens the field for a question about `note`, or closes the one that is open.
pub(crate) fn open(
    note: Entity<Editor>,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if let Some(view) = talk_view(cx) {
        workspace.toggle_modal(window, cx, |window, cx| {
            QuestionField::new(note, view, window, cx)
        });
    }
}

/// A modal rather than a part of the note's editor, where keys the field has no
/// use for, such as Tab, would go on to the note and change it.
pub(crate) struct QuestionField {
    note: Entity<Editor>,
    view: Entity<TalkView>,
    input: Entity<Editor>,
    _subscriptions: [Subscription; 4],
}

impl QuestionField {
    fn new(
        note: Entity<Editor>,
        view: Entity<TalkView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = view.update(cx, |view, cx| {
            view.open_field(&note, cx);
            view.draft(&note, cx)
        });
        let input = cx.new(|cx| {
            let mut input = Editor::single_line(window, cx);
            input.set_placeholder_text(WRITE_YOUR_QUESTION, window, cx);
            input.set_text(draft, window, cx);
            input.move_to_end(&MoveToEnd, window, cx);
            input
        });
        // A click beside the field closes it without a word to it.
        let subscriptions = [
            cx.subscribe(&input, |this, input, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    let draft = input.read(cx).text(cx);
                    this.view
                        .update(cx, |view, cx| view.keep_draft(&this.note, draft, cx));
                }
            }),
            // There is one field in the whole app, and it can be opened anew in
            // another window. This one would keep the keyboard without being drawn.
            cx.observe_in(&view, window, |this, view, window, cx| {
                if !view.read(cx).is_written_on(&this.note) {
                    cx.emit(DismissEvent);
                }
                // A question that got no answer comes back.
                let draft = view.read(cx).draft(&this.note, cx);
                if !draft.is_empty() && this.input.read(cx).is_empty(cx) {
                    this.input.update(cx, |input, cx| {
                        input.set_text(draft, window, cx);
                        input.move_to_end(&MoveToEnd, window, cx);
                    });
                }
            }),
            cx.observe_global::<SettingsStore>(|this, cx| {
                if !is_enabled(cx) || is_kept_from_ai(&this.note, cx) {
                    cx.emit(DismissEvent);
                }
            }),
            cx.on_release(|this, cx| {
                this.view
                    .update(cx, |view, cx| view.close_field(&this.note, cx));
            }),
        ];
        Self {
            note,
            view,
            input,
            _subscriptions: subscriptions,
        }
    }

    fn confirm(&mut self, _: &menu::Confirm, _: &mut Window, cx: &mut Context<Self>) {
        let question = self.input.read(cx).text(cx).trim().to_string();
        if question.is_empty() {
            return;
        }
        self.view.update(cx, |view, cx| {
            view.write(&self.note, SharedString::from(question), cx)
        });
        cx.emit(DismissEvent);
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn draw(this: &Entity<Self>, place: FieldPlace, window: &mut Window, cx: &App) -> AnyElement {
        let FieldPlace { bounds, column } = place;
        let overhang = RULE_OVERHANG.min(column.left);
        div()
            .occlude()
            .on_action(window.listener_for(this, Self::confirm))
            .on_action(window.listener_for(this, Self::cancel))
            .w(bounds.size.width)
            .h(bounds.size.height)
            .pl(column.left - overhang)
            .bg(background(cx))
            .child(
                div()
                    .debug_selector(|| FIELD.into())
                    .key_context("StudyDraft")
                    .w(column.width + overhang)
                    .h_full()
                    .pl(overhang)
                    .pt(ABOVE_CONTENT)
                    .border_t(RULE)
                    .border_color(cx.theme().colors().border_variant)
                    .child(this.read(cx).input.clone()),
            )
            .into_any_element()
    }
}

impl EventEmitter<DismissEvent> for QuestionField {}

impl ModalView for QuestionField {}

impl Focusable for QuestionField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for QuestionField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (font, font_size) = text_font(&self.note, cx);
        self.input.update(cx, |input, _| {
            input.set_text_style_refinement(TextStyleRefinement {
                font_family: Some(font.family),
                font_features: Some(font.features),
                font_fallbacks: font.fallbacks,
                font_weight: Some(font.weight),
                font_style: Some(FontStyle::Italic),
                font_size: Some((font_size * SAID_SIZE).into()),
                line_height: Some((font_size * SAID_LINE).into()),
                ..TextStyleRefinement::default()
            });
        });
        let this = cx.entity();
        // The note is laid out before what is over it, so only from there on is
        // the place that of this frame.
        canvas(
            move |_, window, cx| {
                let place = this.read(cx).view.read(cx).place_of_field()?;
                let mut field = Self::draw(&this, place, window, cx);
                let room = place.bounds.size.into();
                field.prepaint_as_root(place.bounds.origin, room, window, cx);
                Some(field)
            },
            |_, field, window, cx| {
                if let Some(mut field) = field {
                    field.paint(window, cx);
                }
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui::{Modifiers, TestAppContext, VisualTestContext, point, px, size};
    use pretty_assertions::assert_eq;
    use project::Project;
    use suzuri_voice::partner::ModelChoice;
    use workspace::{MultiWorkspace, OpenOptions};

    use super::*;
    use crate::{
        StartedBy, UserRequest, WriteQuestion,
        line::LineLook,
        sentences::{Condition, notice},
        tests::{TestDesk, draw, hide_gutter, set_user_settings, start},
        view::PAGE,
        words::{NOTICE, STRIP, Words},
    };

    const NOTE: &str = "The load bends the beam.\n";

    /// A note with the cursor in it, and the keys the app has.
    async fn desk(cx: &mut TestAppContext) -> (TestDesk, Entity<Editor>, &mut VisualTestContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        cx.update(|_, cx| {
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            );
            cx.bind_keys(keys.expect("the keymap is read"));
        });
        let note = desk.open_text("Made up.md", NOTE, cx).await;
        (desk, note, cx)
    }

    fn open_field(cx: &mut VisualTestContext) {
        cx.dispatch_action(WriteQuestion);
        draw(cx);
        assert!(cx.debug_bounds(FIELD).is_some(), "the field is open");
    }

    fn press(keys: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(keys);
        draw(cx);
    }

    fn text_in_field(desk: &TestDesk, cx: &mut VisualTestContext) -> Option<String> {
        desk.workspace.read_with(cx, |workspace, cx| {
            let field = workspace.active_modal::<QuestionField>(cx)?;
            Some(field.read(cx).input.read(cx).text(cx))
        })
    }

    fn note_text(note: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
        note.read_with(cx, |note, cx| note.text(cx))
    }

    fn write(question: &str) -> UserRequest {
        UserRequest::Write(question.to_string().into())
    }

    #[gpui::test]
    async fn study_keys_keep_the_written_question(cx: &mut TestAppContext) {
        let (desk, note, cx) = desk(cx).await;
        desk.start(&note, cx);
        open_field(cx);
        press("a b", cx);
        for system in ["linux", "windows", "macos"] {
            cx.update(|_, cx| {
                let path = format!("keymaps/default-{system}.json");
                let keys = settings::KeymapFile::load_asset_allow_partial_failure(&path, cx)
                    .expect("the shipped keys");
                cx.clear_key_bindings();
                cx.bind_keys(keys);
            });
            let keys = if system == "macos" {
                "cmd-e cmd-n cmd-w ctrl-tab f9 cmd-p"
            } else {
                "ctrl-e ctrl-n ctrl-w ctrl-tab f9 ctrl-p"
            };
            press(keys, cx);
            assert_eq!(text_in_field(&desk, cx).as_deref(), Some("ab"), "{system}");
            assert_eq!(desk.requests(), []);
        }
    }

    #[gpui::test]
    async fn test_enter_sends_the_question_and_closes(cx: &mut TestAppContext) {
        let (desk, note, cx) = desk(cx).await;
        desk.start(&note, cx);
        open_field(cx);
        cx.simulate_input(" Why is it zero? ");
        assert_eq!(desk.requests(), []);
        press("enter", cx);
        assert_eq!(desk.requests(), [write("Why is it zero?")]);
        assert_eq!(text_in_field(&desk, cx), None);
        assert_eq!(cx.debug_bounds(FIELD), None);
        assert_eq!(note_text(&note, cx), NOTE);
    }

    #[gpui::test]
    async fn test_an_empty_question_is_not_sent(cx: &mut TestAppContext) {
        let (desk, _, cx) = desk(cx).await;
        open_field(cx);
        press("enter", cx);
        cx.simulate_input("  ");
        press("enter", cx);
        assert_eq!(desk.requests(), []);
        assert!(cx.debug_bounds(FIELD).is_some());
    }

    #[gpui::test]
    async fn test_escape_keeps_the_draft(cx: &mut TestAppContext) {
        let (desk, _, cx) = desk(cx).await;
        open_field(cx);
        cx.simulate_input("Why is");
        press("escape", cx);
        assert_eq!(cx.debug_bounds(FIELD), None);
        assert_eq!(desk.requests(), []);

        open_field(cx);
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some("Why is"));
        cx.simulate_input(" it");
        // A click beside it closes it too.
        cx.simulate_click(point(px(300.), px(120.)), Modifiers::none());
        draw(cx);
        assert_eq!(cx.debug_bounds(FIELD), None);

        open_field(cx);
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some("Why is it"));
        press("enter", cx);
        open_field(cx);
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some(""));
    }

    #[gpui::test]
    async fn test_a_draft_stays_with_its_note(cx: &mut TestAppContext) {
        let (desk, _, cx) = desk(cx).await;
        open_field(cx);
        cx.simulate_input("Why is it zero");
        press("escape", cx);

        desk.open_text("Another.md", "The plate cools.\n", cx).await;
        open_field(cx);
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some(""));
        cx.simulate_input("How fast");
        press("escape", cx);

        // What is sent about one leaves the other as it is.
        desk.open("Made up.md", cx).await;
        open_field(cx);
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some("Why is it zero"));
        press("enter", cx);
        open_field(cx);
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some(""));
        press("escape", cx);
        desk.open("Another.md", cx).await;
        open_field(cx);
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some("How fast"));
    }

    #[gpui::test]
    async fn test_typing_does_not_change_the_note(cx: &mut TestAppContext) {
        let (desk, note, cx) = desk(cx).await;
        open_field(cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into()));
        cx.simulate_input("ab");
        press(
            "tab shift-tab backspace delete up down secondary-v secondary-z",
            cx,
        );
        press("secondary-a secondary-x backspace delete enter", cx);
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some(""));
        assert_eq!(note_text(&note, cx), NOTE);
        assert_eq!(desk.requests(), []);
    }

    #[gpui::test]
    async fn test_a_click_in_the_field_leaves_it_open(cx: &mut TestAppContext) {
        let (desk, note, cx) = desk(cx).await;
        open_field(cx);
        cx.simulate_input("Why");
        let field = cx.debug_bounds(FIELD).expect("it is open");
        for place in [field.center(), field.bottom_right() - point(px(2.), px(2.))] {
            cx.simulate_click(place, Modifiers::none());
            draw(cx);
            assert_eq!(text_in_field(&desk, cx).as_deref(), Some("Why"));
        }
        cx.simulate_input("?");
        assert_eq!(note_text(&note, cx), NOTE);
    }

    #[gpui::test]
    async fn test_the_field_stands_at_the_foot_of_the_text(cx: &mut TestAppContext) {
        let (desk, note, cx) = desk(cx).await;
        for width in [1200., 700.] {
            cx.simulate_resize(size(px(width), px(800.)));
            draw(cx);
            let drawn = note.read_with(cx, |note, _| note.drawn_text().expect("drawn"));
            let first_row = drawn.row_bounds(editor::display_map::DisplayRow(0));
            open_field(cx);
            let field = cx.debug_bounds(FIELD).expect("it is open");
            assert!((field.bottom() - drawn.bounds().bottom()).abs() < px(0.1));
            let overhang = drawn.text_left() - field.left();
            assert!(overhang >= px(0.) && overhang <= RULE_OVERHANG);
            assert!(field.right() <= drawn.bounds().right());
            let after = note.read_with(cx, |note, _| {
                let drawn = note.drawn_text().expect("drawn");
                drawn.row_bounds(editor::display_map::DisplayRow(0))
            });
            assert_eq!(after, first_row, "nothing moves");
            press("escape", cx);
        }

        // It stands below the words, which stay in view.
        desk.start(&note, cx);
        let words = Words {
            stays: true,
            sentence: vec![markdown_live_preview::TextPart::Text("It bends.".into())],
            ..Words::default()
        };
        desk.update_view(cx, |view, _, cx| view.show_words(words, cx));
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        open_field(cx);
        let field = cx.debug_bounds(FIELD).expect("it is open");
        let strip = cx.debug_bounds(STRIP).expect("the words are there");
        assert!((strip.bottom() - field.top()).abs() < px(0.1));
        cx.simulate_resize(size(px(900.), px(600.)));
        draw(cx);
        let field = cx.debug_bounds(FIELD).expect("it is open");
        let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn").bounds());
        assert!((field.bottom() - page.bottom()).abs() < px(0.1));
        press("escape", cx);
        let strip = cx.debug_bounds(STRIP).expect("the words are there");
        assert!((strip.bottom() - page.bottom()).abs() < px(0.1));
    }

    #[gpui::test]
    async fn test_the_field_stands_in_the_column_of_a_note(cx: &mut TestAppContext) {
        let (_desk, note, cx) = desk(cx).await;
        cx.simulate_resize(size(px(1400.), px(800.)));
        hide_gutter(cx);
        open_field(cx);
        let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn"));
        assert!(page.text_left() > page.bounds().left() + px(100.));
        let field = cx.debug_bounds(FIELD).expect("it is open");
        assert!((page.text_left() - field.left() - RULE_OVERHANG).abs() < px(1.));
        let left = page.text_left() - page.bounds().left();
        let right = page.bounds().right() - field.right();
        assert!((left - right).abs() < px(1.), "{left} and {right}");
    }

    #[gpui::test]
    async fn test_writing_from_off_starts_a_talk_without_a_microphone(cx: &mut TestAppContext) {
        let (desk, note, cx) = desk(cx).await;
        open_field(cx);
        assert_eq!(cx.debug_bounds(PAGE), None, "there is no talk yet");
        assert_eq!(desk.requests(), []);
        cx.simulate_input("Why?");
        press("enter", cx);
        assert_eq!(
            desk.requests(),
            [start(&note, StartedBy::Writing), write("Why?")]
        );
    }

    #[gpui::test]
    async fn test_nothing_is_left_after_the_field(cx: &mut TestAppContext) {
        let (desk, note, cx) = desk(cx).await;
        let has_layer = |cx: &mut VisualTestContext| {
            desk.view
                .read_with(cx, |view, _| view.place_of_field().is_some())
        };
        open_field(cx);
        assert!(has_layer(cx));
        // The talk that is started while the field closes keeps its layer.
        cx.simulate_input("Why?");
        press("enter", cx);
        desk.start(&note, cx);
        assert!(!has_layer(cx));
        assert!(cx.debug_bounds(PAGE).is_some());

        // The talk that ends under the open field leaves it where it is.
        open_field(cx);
        desk.update_view(cx, |view, _, cx| view.close(cx));
        assert_eq!(cx.debug_bounds(PAGE), None);
        assert!(cx.debug_bounds(FIELD).is_some());
        assert_eq!(desk.requests(), [UserRequest::End]);
        press("escape", cx);
        assert_eq!(cx.debug_bounds(FIELD), None);
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
            assert_eq!(window.simulate_next_frame(cx), 0);
        });
    }

    #[gpui::test]
    async fn test_a_field_in_another_window_takes_the_place_of_this_one(cx: &mut TestAppContext) {
        let (desk, note, cx) = desk(cx).await;
        let folder = Path::new(util::path!("/notes"));
        let project = Project::test(desk.file_system.clone(), [folder], cx).await;
        project.read_with(cx, |project, _| {
            project.languages().add(language::markdown_lang())
        });
        let (root, other_window) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let other_window = &mut other_window.clone();
        let workspace = root.read_with(other_window, |root, _| root.workspace().clone());
        workspace
            .update_in(other_window, |workspace, window, cx| {
                let path = folder.join("Made up.md");
                workspace.open_abs_path(path, OpenOptions::default(), window, cx)
            })
            .await
            .expect("the file opens");
        draw(other_window);

        open_field(cx);
        cx.simulate_input("Why");
        open_field(other_window);
        draw(cx);
        assert_eq!(text_in_field(&desk, cx), None);
        assert_eq!(cx.debug_bounds(FIELD), None);
        let is_focused = cx.update(|window, cx| note.focus_handle(cx).is_focused(window));
        assert!(is_focused, "the keyboard is in the note again");

        other_window.simulate_input(" is it?");
        press("enter", other_window);
        assert_eq!(other_window.debug_bounds(FIELD), None);
        assert!(desk.requests().contains(&write("Why is it?")));
        open_field(cx);
        cx.simulate_input("And");
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some("And"));
    }

    #[gpui::test]
    async fn test_turning_ai_off_closes_the_field(cx: &mut TestAppContext) {
        let (desk, _, cx) = desk(cx).await;
        open_field(cx);
        cx.simulate_input("Why?");
        set_user_settings(serde_json::json!({ "disable_ai": true }), cx);
        assert_eq!(cx.debug_bounds(FIELD), None);
        press("enter", cx);
        assert_eq!(desk.requests(), []);
    }

    #[gpui::test]
    async fn test_the_keyboard_goes_back_to_the_note(cx: &mut TestAppContext) {
        let (_desk, note, cx) = desk(cx).await;
        for key in ["escape", "enter"] {
            open_field(cx);
            cx.simulate_input("Why?");
            press(key, cx);
            let is_focused = cx.update(|window, cx| note.focus_handle(cx).is_focused(window));
            assert!(is_focused, "after {key}");
        }
    }

    #[gpui::test]
    async fn test_shift_twice_in_the_field_does_not_type_or_lose_the_draft(
        cx: &mut TestAppContext,
    ) {
        let (desk, note, cx) = desk(cx).await;
        let tap_twice = |cx: &mut VisualTestContext| {
            for _ in 0..2 {
                cx.simulate_modifiers_change(Modifiers::shift());
                cx.simulate_modifiers_change(Modifiers::none());
            }
            draw(cx);
        };
        open_field(cx);
        cx.simulate_input("Why");
        tap_twice(cx);
        assert_eq!(desk.requests(), [], "nothing starts under the field");
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some("Why"));
        press("escape", cx);

        desk.start(&note, cx);
        open_field(cx);
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        tap_twice(cx);
        assert_eq!(desk.requests(), [UserRequest::StopSpeech, UserRequest::End]);
        assert_eq!(text_in_field(&desk, cx).as_deref(), Some("Why"));
        assert_eq!(note_text(&note, cx), NOTE);
    }

    #[gpui::test]
    async fn test_write_instead_opens_the_field(cx: &mut TestAppContext) {
        let (desk, note, cx) = desk(cx).await;
        desk.start(&note, cx);
        desk.update_view(cx, |view, _, cx| {
            view.set_look(Some(LineLook::CannotHear), cx);
            let condition = Condition::Talk(suzuri_voice::talk::Notice::NoMicrophone);
            view.show_notice(Some(notice(&condition, &ModelChoice::ClaudeByLength)), cx);
        });
        let place = cx.debug_bounds("Write instead").expect("it is offered");
        cx.simulate_click(place.center(), Modifiers::none());
        draw(cx);
        assert!(cx.debug_bounds(FIELD).is_some());
        assert!(cx.debug_bounds(NOTICE).is_some());
        assert_eq!(desk.requests(), []);
        press("escape", cx);
        let is_focused = cx.update(|window, cx| note.focus_handle(cx).is_focused(window));
        assert!(is_focused);
    }
}
