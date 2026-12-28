//! Talking with Claude about the note that is open: the commands, the keys and
//! what is drawn on the page.

pub mod apply;
pub mod covers;
pub mod drafts;
pub mod follow;
pub mod gather;
pub mod line;
pub mod question_field;
pub mod sentences;
pub mod shift;
pub mod strip_keys;
pub mod talking;
pub mod timings;
pub mod view;
pub mod words;

#[cfg(test)]
mod tests;

use std::{rc::Rc, sync::Arc};

use command_palette_hooks::CommandPaletteFilter;
use editor::Editor;
use fs::Fs;
use gpui::{
    App, AppContext as _, Context, Div, Entity, Global, InteractiveElement as _, PromptLevel,
    Subscription, Window, actions, prelude::FluentBuilder as _,
};
use markdown_live_preview::is_live_preview_enabled;
use project::DisableAiSettings;
use settings::{RegisterSetting, Settings, SettingsStore, update_settings_file};
use workspace::Workspace;

use sentences::Condition;
use shift::ShiftWatch;
use suzuri_voice::{partner::ModelChoice, talk::Notice};
use talking::{Outside, Talking};

pub use view::{StartedBy, TalkView, UserRequest};

actions!(
    voice,
    [
        /// Starts talking with Claude about this note, or ends the talk.
        ToggleTalking,
        /// Asks Claude about this note in writing.
        WriteQuestion,
        /// Has answers written instead of spoken, or spoken again.
        ToggleQuiet,
        /// Stops the sentence that is being spoken. The talk goes on.
        StopSpeaking,
        /// Deletes every stored talk.
        DeleteAllTalks,
    ]
);

const NAMESPACE: &str = "voice";
const MARKDOWN: &str = "Markdown";

/// Settings for talking about a note.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct VoiceSettings {
    /// Read with `ModelChoice::parse`.
    pub model: String,
    pub quiet: bool,
    pub shift_twice: bool,
}

impl Settings for VoiceSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        let content = content.voice.clone().unwrap_or_default();
        Self {
            model: content.model.unwrap_or_else(|| "auto".into()),
            quiet: content.quiet.unwrap_or(false),
            shift_twice: content.shift_twice.unwrap_or(true),
        }
    }
}

struct Voice {
    view: Entity<TalkView>,
    talking: Option<Entity<Talking>>,
    /// What was last acted on, `None` before the first time.
    is_enabled: Option<bool>,
    shift: Option<(ShiftWatch, Subscription)>,
}

impl Global for Voice {}

/// Whether there is a voice at all: with AI switched off there is none.
pub fn is_enabled(cx: &App) -> bool {
    !DisableAiSettings::get_global(cx).disable_ai
}

/// Call it after live preview and the command list are set up.
pub fn init(cx: &mut App) {
    init_page(cx);
    run_talks(Rc::new(talking::System), cx);
}

/// All but what runs the talks, for which a test can stand in.
fn init_page(cx: &mut App) {
    let view = cx.new(|_| TalkView::default());
    cx.set_global(Voice {
        view,
        talking: None,
        is_enabled: None,
        shift: None,
    });
    follow_settings(cx);
    cx.observe_global::<SettingsStore>(follow_settings).detach();
    cx.observe_new(|workspace: &mut Workspace, _window, _cx| {
        workspace.register_action_renderer(offer_commands);
    })
    .detach();
}

fn run_talks(outside: Rc<dyn Outside>, cx: &mut App) {
    if let Some(view) = talk_view(cx) {
        let talking = cx.new(|cx| Talking::new(outside, view, cx));
        cx.global_mut::<Voice>().talking = Some(talking);
    }
}

pub(crate) fn talk_view(cx: &App) -> Option<Entity<TalkView>> {
    cx.try_global::<Voice>().map(|voice| voice.view.clone())
}

fn follow_settings(cx: &mut App) {
    let Some(view) = talk_view(cx) else {
        return;
    };
    let is_enabled = is_enabled(cx);
    let waiting = view.read(cx).waiting.clone();
    for view in std::iter::once(view).chain(waiting) {
        let note = view.read(cx).note();
        if !is_enabled || note.is_some_and(|note| is_kept_from_ai(&note, cx)) {
            view.update(cx, |view, cx| view.close(cx));
        }
    }
    if cx.global::<Voice>().is_enabled == Some(is_enabled) {
        return;
    }
    let shift = is_enabled.then(|| {
        let watch = ShiftWatch::default();
        let keys = watch.intercept_keys(cx);
        (watch, keys)
    });
    let voice = cx.global_mut::<Voice>();
    voice.is_enabled = Some(is_enabled);
    voice.shift = shift;
    CommandPaletteFilter::update_global(cx, |filter, _| {
        if is_enabled {
            filter.show_namespace(NAMESPACE);
        } else {
            filter.hide_namespace(NAMESPACE);
        }
    });
    cx.refresh_windows();
}

/// Whether the project a note belongs to has AI switched off.
fn is_kept_from_ai(note: &Entity<Editor>, cx: &App) -> bool {
    let buffer = note.read(cx).buffer().read(cx).as_singleton();
    DisableAiSettings::is_ai_disabled_for_buffer(buffer.as_ref(), cx)
}

/// The note in front, if it can be talked about. Runs on every render, so it
/// looks at nothing that grows with the note.
pub(crate) fn note_in_front(workspace: &Workspace, cx: &App) -> Option<Entity<Editor>> {
    let note = workspace.active_item_as::<Editor>(cx)?;
    can_be_talked_about(&note, cx).then_some(note)
}

fn can_be_talked_about(note: &Entity<Editor>, cx: &App) -> bool {
    let editor = note.read(cx);
    let buffer = editor.buffer().read(cx).as_singleton();
    let language = buffer.and_then(|buffer| buffer.read(cx).language().cloned());
    language.is_some_and(|language| language.name() == MARKDOWN)
        && is_live_preview_enabled(editor, cx)
        && !is_kept_from_ai(note, cx)
}

/// The note in front, or the one of the talk beside something else.
fn note_to_write_about(workspace: &Workspace, cx: &App) -> Option<Entity<Editor>> {
    note_in_front(workspace, cx).or_else(|| {
        let view = talk_view(cx)?;
        let view = view.read(cx);
        let note = view.note().filter(|_| view.is_talking())?;
        let is_in_view = workspace.panes().iter().any(|pane| {
            let item = pane.read(cx).active_item();
            item.is_some_and(|item| item.item_id() == note.entity_id())
        });
        is_in_view.then_some(note)
    })
}

/// Each command only while it can do something, so that its menu item is grey
/// otherwise.
fn offer_commands(
    div: Div,
    workspace: &Workspace,
    _window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Div {
    let Some(voice) = cx.try_global::<Voice>().filter(|_| is_enabled(cx)) else {
        return div;
    };
    let div = match &voice.shift {
        Some((watch, _)) => watch.watch_window(div),
        None => div,
    };
    let has_note = note_in_front(workspace, cx).is_some();
    let can_write = note_to_write_about(workspace, cx).is_some();
    let view = voice.view.read(cx);
    let (is_talking, is_speaking) = (view.is_talking(), view.is_speaking());
    div.on_action(
        cx.listener(|_, _: &DeleteAllTalks, window, cx| ask_to_delete_all_talks(window, cx)),
    )
    .when(has_note || is_talking, |div| {
        div.on_action(cx.listener(|workspace, _: &ToggleTalking, _window, cx| {
            let note = note_in_front(workspace, cx);
            update_talk_view(cx, |view, cx| {
                view.toggle(note, cx);
            });
        }))
        .on_action(
            cx.listener(|workspace, _: &ToggleQuiet, window, cx| {
                toggle_quiet(workspace, window, cx)
            }),
        )
    })
    .when(can_write, |div| {
        div.on_action(cx.listener(|workspace, _: &WriteQuestion, window, cx| {
            if let Some(note) = note_to_write_about(workspace, cx) {
                question_field::open(note, workspace, window, cx);
            }
        }))
    })
    .when(is_speaking, |div| {
        div.on_action(cx.listener(|_, _: &StopSpeaking, _window, cx| {
            update_talk_view(cx, |_, cx| cx.emit(UserRequest::StopSpeech));
        }))
    })
}

fn update_talk_view(cx: &mut App, update: impl FnOnce(&mut TalkView, &mut Context<TalkView>)) {
    if let Some(view) = talk_view(cx) {
        view.update(cx, update);
    }
}

fn toggle_quiet(workspace: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let talking = cx
        .try_global::<Voice>()
        .and_then(|voice| voice.talking.as_ref());
    // A talk can have begun otherwise than the settings say.
    let is_quiet = talking.and_then(|talking| talking.read(cx).is_quiet());
    let quiet = !is_quiet.unwrap_or(VoiceSettings::get_global(cx).quiet);
    remember_quiet(quiet, workspace.app_state().fs.clone(), cx);
    let note = note_in_front(workspace, cx);
    update_talk_view(cx, |view, cx| {
        if view.is_talking() {
            cx.emit(UserRequest::Quiet(quiet));
        } else if view.has_room_for_news()
            && let Some(note) = note
        {
            if view.note().as_ref() != Some(&note) {
                view.attach(&note, window, cx);
            }
            let model = ModelChoice::parse(&VoiceSettings::get_global(cx).model);
            let now = if quiet {
                Notice::Quiet
            } else {
                Notice::Speaking
            };
            let notice = sentences::notice(&Condition::Talk(now), &model);
            view.show_notice(Some(notice), cx);
        }
    });
}

fn remember_quiet(quiet: bool, fs: Arc<dyn Fs>, cx: &App) {
    update_settings_file(fs, cx, move |content, _| {
        content.voice.get_or_insert_default().quiet = Some(quiet);
    });
}

fn ask_to_delete_all_talks(window: &mut Window, cx: &mut Context<Workspace>) {
    let answer = window.prompt(
        PromptLevel::Warning,
        sentences::DELETE_ALL_QUESTION,
        Some(sentences::DELETE_ALL_DETAIL),
        &sentences::DELETE_ALL_ANSWERS,
        cx,
    );
    cx.spawn(async move |_, cx| {
        if answer.await == Ok(0) {
            cx.update(delete_all_talks);
        }
    })
    .detach();
}

fn delete_all_talks(cx: &mut App) {
    let talking = cx
        .try_global::<Voice>()
        .and_then(|voice| voice.talking.clone());
    if let Some(talking) = talking {
        talking.update(cx, |talking, cx| talking.delete_all_talks(cx));
    }
}
