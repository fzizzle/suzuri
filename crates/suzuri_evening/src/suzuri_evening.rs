//! Good Night leaves a line and a few words with the place in the note.

mod morning;
mod paper;

#[cfg(test)]
mod tests;

use std::{
    any::TypeId,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use command_palette_hooks::CommandPaletteFilter;
use editor::{Editor, EditorEvent, LeftWords, NoteWork, Spot};
use gpui::{
    App, AppContext as _, Context, DismissEvent, DispatchPhase, Entity, EventEmitter, FocusHandle,
    Focusable, FontStyle, Global, InteractiveElement as _, KeyUpEvent, MouseDownEvent,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, TextStyleRefinement,
    WeakEntity, Window, actions, canvas, div, prelude::FluentBuilder as _,
};
use markdown_live_preview::{
    Cover, CoverOf, LayerOwner, Thing, dismiss_page_layer, evening_line, lay_cover, set_page_layer,
    text_font,
};
use multi_buffer::ToPoint as _;
use workspace::{DismissDecision, ModalView, Workspace};

use paper::{Paper, Scene};

actions!(
    study,
    [
        /// Ends the evening at this line…
        GoodNight,
        /// Shows the words that you left in this note at good night.
        GoodNightWords,
    ]
);

const QUESTION: &str = "What comes next?";
const LAY_DOWN: Duration = Duration::from_millis(740);
const FALL: Duration = Duration::from_millis(950);
const CROSS_FADE: Duration = Duration::from_millis(240);

pub fn init(cx: &mut App) {
    morning::init(cx);
    CommandPaletteFilter::update_global(cx, |filter, _| {
        filter.show_action_types([&TypeId::of::<GoodNight>(), &TypeId::of::<GoodNightWords>()]);
    });
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action_renderer(|div, workspace, _, cx| {
            let Some(note) = note_in_front(workspace, cx) else {
                return div;
            };
            let has_words = note.read(cx).last_left_words(cx).is_some();
            div.on_action(cx.listener(start))
                .when(has_words, |div| div.on_action(cx.listener(show_words)))
        });
    })
    .detach();
}

fn note_in_front(workspace: &Workspace, cx: &App) -> Option<Entity<Editor>> {
    let note = workspace.active_item_as::<Editor>(cx)?;
    let editor = note.read(cx);
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let markdown = buffer.read(cx).language()?.name() == "Markdown";
    (editor.mode().is_full() && markdown).then_some(note)
}

fn start(
    workspace: &mut Workspace,
    _: &GoodNight,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(note) = note_in_front(workspace, cx) else {
        return;
    };
    // It would light a row that the stand covers.
    dismiss_page_layer(&note, LayerOwner::Stand, window, cx);
    let Some(line) = evening_line(&note, cx) else {
        return;
    };
    let workspace_handle = cx.entity();
    workspace.toggle_modal(window, cx, move |window, cx| {
        Evening::new(note, line, workspace_handle, window, cx)
    });
}

fn show_words(
    workspace: &mut Workspace,
    _: &GoodNightWords,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(note) = note_in_front(workspace, cx) else {
        return;
    };
    note.update(cx, |note, cx| morning::call_back(note, window, cx));
}

enum Phase {
    Asking,
    Falling(Instant),
    Dark,
    Returning(Instant),
    Dawn,
}

struct Confirmation {
    previous: NoteWork,
    left: NoteWork,
}

/// What was being written when something else took the place of the question, for when the
/// evening is asked for again in the same note.
struct LeftOpen {
    note: WeakEntity<Editor>,
    words: String,
}

impl Global for LeftOpen {}

/// Opening the same file in another window is not the end of the evening.
#[derive(Default)]
struct Writing(Vec<WeakEntity<Evening>>);

impl Global for Writing {}

fn still_writing(draft: &LeftWords, cx: &App) -> bool {
    cx.try_global::<Writing>().is_some_and(|writing| {
        writing
            .0
            .iter()
            .filter_map(WeakEntity::upgrade)
            .any(|evening| {
                let evening = evening.read(cx);
                matches!(evening.phase, Phase::Asking) && evening.draft.as_ref() == Some(draft)
            })
    })
}

struct Evening {
    note: WeakEntity<Editor>,
    paper: Rc<Paper>,
    input: Entity<Editor>,
    focus: FocusHandle,
    phase: Phase,
    /// Left with Escape, which gives up what was written.
    is_given_up: bool,
    before: Option<Confirmation>,
    draft: Option<LeftWords>,
    /// Words from an evening before, which this one lies over.
    words_before: Option<morning::Resting>,
    words: SharedString,
    wake_key: Option<String>,
    reduce_motion: bool,
    _subscriptions: Vec<Subscription>,
}

impl Evening {
    fn new(
        note: Entity<Editor>,
        line: Thing,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = cx.weak_entity();
        let writing = cx.default_global::<Writing>();
        writing.0.retain(|other| other.upgrade().is_some());
        writing.0.push(this);
        let left_open = cx
            .try_global::<LeftOpen>()
            .is_some_and(|left| left.note == note.downgrade())
            .then(|| cx.remove_global::<LeftOpen>().words);
        let draft = left_open.as_ref().and_then(|words| {
            note.read(cx)
                .note_work(cx)
                .draft
                .filter(|draft| draft.words == words.trim())
        });
        let input = cx.new(|cx| {
            let mut input = Editor::auto_height(1, 3, window, cx);
            input.set_soft_wrap();
            input.set_show_gutter(false, cx);
            input.set_offset_content(false, cx);
            input.set_show_vertical_scrollbar(false, cx);
            input.set_placeholder_text(QUESTION, window, cx);
            if let Some(words) = left_open {
                input.insert(&words, window, cx);
            }
            input
        });
        let words_before = note.update(cx, |note, _| morning::resting(note));
        let room = words_before.as_ref().map(|words| words.room.for_others());
        let paper = Rc::new(Paper::new(&note, line, room.unwrap_or_default()));
        note.update(cx, |note, cx| {
            set_page_layer(note, LayerOwner::Evening, Some(paper.clone()), cx);
            lay_cover(note, CoverOf::GoodNight, Some(Cover::All), window, cx);
        });
        let id = window.window_handle();
        let this = cx.weak_entity();
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |evening, _, event, window, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    evening.keep_draft(window, cx);
                }
            }),
            cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() == id
                    && window.is_window_active()
                    && let Some(this) = this.upgrade()
                {
                    this.update(cx, |evening, cx| evening.key(&event.keystroke, window, cx));
                }
            }),
            cx.subscribe(&note, |evening, note, event, cx| {
                if matches!(
                    event,
                    EditorEvent::BufferEdited | EditorEvent::FileHandleChanged
                ) {
                    evening.settle(cx);
                    match evening.phase {
                        Phase::Dark => {
                            evening.paper.note_edited(&note, cx);
                            cx.notify();
                        }
                        Phase::Asking | Phase::Falling(_) => cx.emit(DismissEvent),
                        Phase::Returning(_) | Phase::Dawn => {}
                    }
                }
            }),
            cx.observe_window_activation(window, |evening, window, cx| {
                if !window.is_window_active() && evening.wake_key.take().is_some() {
                    // A key released in another window never sends us its key-up.
                    evening.settle(cx);
                    cx.notify();
                }
            }),
            cx.subscribe(&workspace, |evening, workspace, event, cx| {
                if matches!(event, workspace::Event::ActiveItemChanged)
                    && workspace
                        .read(cx)
                        .active_item_as::<Editor>(cx)
                        .as_ref()
                        .map(Entity::downgrade)
                        != Some(evening.note.clone())
                {
                    cx.emit(DismissEvent);
                }
            }),
        ];
        Self {
            note: note.downgrade(),
            paper,
            input,
            focus: cx.focus_handle(),
            phase: Phase::Asking,
            is_given_up: false,
            before: None,
            draft,
            words_before,
            words: SharedString::default(),
            wake_key: None,
            reduce_motion: cx.reduce_motion(),
            _subscriptions: subscriptions,
        }
    }

    fn key(&mut self, key: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        self.settle(cx);
        match self.phase {
            Phase::Asking => match key.key.as_str() {
                "escape" => self.give_up(window, cx),
                "enter" => self.confirm(window, cx),
                _ if !self.input.focus_handle(cx).is_focused(window) => {
                    if let Some(text) = &key.key_char {
                        self.input
                            .update(cx, |input, cx| input.insert(text, window, cx));
                    }
                }
                _ => return,
            },
            Phase::Falling(_) => match key.key.as_str() {
                "enter" => {
                    self.phase = Phase::Dark;
                    self.before = None;
                }
                "escape" => self.turn_back(window, cx),
                "backspace" => {
                    self.turn_back(window, cx);
                    self.input.update(cx, |input, cx| {
                        input.backspace(&editor::actions::Backspace, window, cx);
                    });
                }
                _ if key.key_char.is_some() => {
                    self.turn_back(window, cx);
                    if let Some(text) = &key.key_char {
                        self.input
                            .update(cx, |input, cx| input.insert(text, window, cx));
                    }
                }
                _ if key.modifiers.control || key.modifiers.platform || key.modifiers.alt => return,
                _ => {}
            },
            // Such as the one that closes the window.
            Phase::Dark if key.modifiers.control || key.modifiers.platform || key.modifiers.alt => {
                self.wake(None, cx);
                return;
            }
            Phase::Dark => self.wake((!key.is_modifier_key()).then(|| key.key.clone()), cx),
            Phase::Returning(_) if self.wake_key.as_deref() != Some(key.key.as_str()) => {
                self.wake_key = None;
                self.settle(cx);
            }
            Phase::Returning(_) | Phase::Dawn => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.input.read(cx).text(cx).trim().to_owned();
        let Some((note, line)) = self.note.upgrade().zip(self.paper.line()) else {
            cx.emit(DismissEvent);
            return;
        };
        self.paper.settle_line();
        note.update(cx, |note, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let line = Spot::new(line.range.start.to_point(&text), &text);
            let previous = note.note_work(cx);
            note.set_evening_place(Some(line), Some(words.clone()), window, cx);
            self.before = Some(Confirmation {
                previous,
                left: note.note_work(cx),
            });
        });
        self.words = words.into();
        self.phase = Phase::Falling(cx.background_executor().now());
        // The field's caret stops blinking, and input stays away from the note.
        self.focus.focus(window, cx);
    }

    /// The note can close over the question, and with it the window or the app.
    fn keep_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.input.read(cx).text(cx).trim().to_owned();
        let Some((note, line)) = self.note.upgrade().zip(self.paper.line()) else {
            return;
        };
        note.update(cx, |note, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let draft = (!words.is_empty()).then(|| LeftWords {
                at: Spot::new(line.range.start.to_point(&text), &text),
                words,
                left_at: Some(SystemTime::now()),
            });
            if draft.is_some() || note.note_work(cx).draft == self.draft {
                note.set_evening_draft(draft.clone(), window, cx);
            }
            self.draft = draft;
        });
    }

    fn give_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_given_up = true;
        self.note
            .update(cx, |note, cx| {
                if note.note_work(cx).draft == self.draft {
                    note.set_evening_draft(None, window, cx);
                }
            })
            .ok();
        cx.emit(DismissEvent);
    }

    fn turn_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(confirmation) = self.before.take()
            && let Some(note) = self.note.upgrade()
        {
            note.update(cx, |note, cx| {
                // A Good Night or a local edit in another tab may have replaced this one.
                if note.note_work(cx) == confirmation.left {
                    note.set_note_work(confirmation.previous, window, cx);
                }
            });
        }
        self.phase = Phase::Asking;
        self.input.focus_handle(cx).focus(window, cx);
    }

    fn wake(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        self.wake_key = key;
        self.phase = Phase::Returning(cx.background_executor().now());
        cx.notify();
    }

    fn fall_time(&self) -> Duration {
        if self.reduce_motion {
            CROSS_FADE
        } else {
            LAY_DOWN + FALL
        }
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        match self.phase {
            Phase::Falling(start) if now - start >= self.fall_time() => {
                self.before = None;
                self.phase = Phase::Dark;
            }
            // The key that woke the page can still be repeating.
            Phase::Returning(start) if now - start >= CROSS_FADE && self.wake_key.is_none() => {
                self.phase = Phase::Dawn;
                cx.emit(DismissEvent);
            }
            _ => {}
        }
    }

    fn scene(&self, now: Instant) -> Scene {
        let progress = |start, duration: Duration| {
            (now.duration_since(start).as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.)
        };
        match self.phase {
            Phase::Asking => Scene::Ask,
            Phase::Falling(start) if self.reduce_motion => Scene::Wash {
                pen: 1.,
                dusk: progress(start, CROSS_FADE),
                cross_fade: true,
            },
            Phase::Falling(start) => Scene::Wash {
                pen: progress(start, LAY_DOWN),
                dusk: progress(start + LAY_DOWN, FALL),
                cross_fade: false,
            },
            Phase::Dark => Scene::Wash {
                pen: 1.,
                dusk: 1.,
                cross_fade: false,
            },
            Phase::Returning(start) => Scene::Wash {
                pen: 1.,
                dusk: 1. - progress(start, CROSS_FADE),
                cross_fade: true,
            },
            Phase::Dawn => Scene::Wash {
                pen: 1.,
                dusk: 0.,
                cross_fade: true,
            },
        }
    }
}

impl EventEmitter<DismissEvent> for Evening {}

impl Focusable for Evening {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl ModalView for Evening {
    fn on_before_dismiss(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DismissDecision {
        let Some(note) = self.note.upgrade() else {
            return DismissDecision::Dismiss(true);
        };
        let words = self.input.read(cx).text(cx);
        if matches!(self.phase, Phase::Asking) && !self.is_given_up && !words.trim().is_empty() {
            cx.set_global(LeftOpen {
                note: self.note.clone(),
                words,
            });
        }
        note.update(cx, |note, cx| {
            self.paper.stop();
            lay_cover(note, CoverOf::GoodNight, None, window, cx);
            let is_said = !matches!(self.phase, Phase::Asking);
            if is_said
                && !self.words.is_empty()
                && let Some(line) = self.paper.line()
            {
                morning::rest(note, line.range.start, self.paper.room.clone(), window, cx);
                return;
            }
            if !is_said {
                note.show_no_longer::<Self>(cx);
            }
            // What was there before is there again.
            let before = self.words_before.take().filter(|_| !is_said);
            self.paper.room.close(note, cx);
            morning::put_back(note, before, cx);
        });
        DismissDecision::Dismiss(true)
    }
}

impl Render for Evening {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        self.settle(cx);
        let now = cx.background_executor().now();
        let animate = match self.phase {
            Phase::Falling(_) => true,
            Phase::Returning(start) => now - start < CROSS_FADE,
            _ => false,
        };
        if animate {
            window.request_animation_frame();
        }

        let scene = self.scene(now);
        let input = if matches!(scene, Scene::Ask) {
            if let Some(note) = self.note.upgrade() {
                let (font, size) = text_font(&note, cx);
                self.input.update(cx, |input, _| {
                    input.set_text_style_refinement(TextStyleRefinement {
                        font_family: Some(font.family),
                        font_features: Some(font.features),
                        font_fallbacks: font.fallbacks,
                        font_weight: Some(font.weight),
                        font_style: Some(FontStyle::Italic),
                        font_size: Some(size.into()),
                        line_height: Some((size * 1.28).into()),
                        ..Default::default()
                    });
                });
            }
            Some(self.input.clone())
        } else {
            None
        };
        let paper = self.paper.clone();
        let words = self.words.clone();
        let this = cx.weak_entity();
        let evening = this.clone();
        div()
            .track_focus(&self.focus)
            .key_context(match self.phase {
                Phase::Asking => "StudyDraft EveningQuestion",
                _ => "StudyDraft",
            })
            .on_key_up(cx.listener(|evening, event: &KeyUpEvent, _, cx| {
                if evening.wake_key.as_deref() == Some(event.keystroke.key.as_str()) {
                    evening.wake_key = None;
                    evening.settle(cx);
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |_, window, cx| paper.prepaint(scene, words, input, evening, window, cx),
                    move |_, frame, window, cx| {
                        let mut frame = frame;
                        frame.paint(window, cx);
                        if matches!(scene, Scene::Wash { .. }) {
                            window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                                if phase == DispatchPhase::Capture
                                    && let Some(this) = this.upgrade()
                                {
                                    this.update(cx, |evening, cx| {
                                        evening.settle(cx);
                                        match evening.phase {
                                            Phase::Dark => evening.wake(None, cx),
                                            Phase::Returning(_) => {
                                                evening.wake_key = None;
                                                evening.settle(cx);
                                            }
                                            _ => {}
                                        }
                                        cx.stop_propagation();
                                        window.prevent_default();
                                    });
                                }
                            });
                        }
                    },
                )
                .size_0(),
            )
    }
}
