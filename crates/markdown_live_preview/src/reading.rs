//! Reading mode: the notes of a window as finished pages, without source and without a cursor.
//!
//! The mode belongs to the window. Every note keeps its own copy of the state, which [`refresh`]
//! brings up to date in each `recompute`, so that asking [`is_reading`] needs neither the window
//! nor another entity. The body of a callout is told by the note it is drawn in.

pub(crate) mod callout;
pub(crate) mod marks;
pub mod measures;
pub(crate) mod page;
pub(crate) mod table;

use collections::HashSet;
use editor::Editor;
use gpui::{
    App, Context, Global, KeyContext, SharedString, Subscription, Window, WindowId, actions,
};

use crate::{LivePreviewAddon, MarkdownLivePreviewSettings, recompute, set_callout_parent};
use settings::Settings as _;

actions!(
    markdown,
    [
        /// Shows the notes of this window as finished pages to read, or goes back to writing.
        ToggleReadingMode
    ]
);

/// In the key context of a note with live preview.
const NOTE_CONTEXT: &str = "markdown_live_preview";
/// In the key context of a note being read.
const READING_CONTEXT: &str = "markdown_reading";

#[derive(Clone, Debug, PartialEq)]
pub struct ReadingSettings {
    /// The interface's font when unset.
    pub font_family: Option<SharedString>,
    pub font_size: f32,
    /// As a multiple of the font size.
    pub line_height: f32,
    /// As a multiple of the font size.
    pub column_width: f32,
}

impl Default for ReadingSettings {
    fn default() -> Self {
        Self {
            font_family: None,
            font_size: 16.0,
            line_height: 1.5,
            column_width: 43.75,
        }
    }
}

impl ReadingSettings {
    pub(crate) fn new(content: Option<settings::MarkdownReadingSettingsContent>) -> Self {
        let defaults = Self::default();
        let Some(content) = content else {
            return defaults;
        };
        let positive = |value: Option<f32>, default: f32| {
            value
                .filter(|value| value.is_finite() && *value > 0.0)
                .unwrap_or(default)
        };
        Self {
            font_family: content
                .font_family
                .map(|family| SharedString::from(family.0.to_string())),
            font_size: positive(content.font_size, defaults.font_size),
            line_height: positive(content.line_height, defaults.line_height),
            column_width: positive(content.column_width, defaults.column_width),
        }
    }
}

/// The windows in reading mode. A change is told to everything that observes this global.
#[derive(Default)]
pub struct ReadingWindows(HashSet<WindowId>);

impl Global for ReadingWindows {}

/// Whether the notes of `window` are being read.
pub fn is_window_reading(window: WindowId, cx: &App) -> bool {
    cx.try_global::<ReadingWindows>()
        .is_some_and(|windows| windows.0.contains(&window))
}

/// Whether `editor` shows a note, or a part of one, that is being read.
pub fn is_reading(editor: &Editor) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.reading.on)
}

/// What a note knows of reading mode.
#[derive(Default)]
pub(crate) struct NoteReading {
    /// `None` for the body of a callout.
    window: Option<WindowId>,
    pub(crate) on: bool,
    /// Whether the note was opened empty in a window that reads. There is nothing to read in it, so
    /// it is there to be written. `None` until there is a note.
    opened_to_write: Option<bool>,
    page: page::PageState,
}

impl NoteReading {
    pub(crate) fn new(window: Option<&Window>) -> Self {
        Self {
            window: window.map(|window| window.window_handle().window_id()),
            ..Self::default()
        }
    }
}

/// Makes a note follow its window.
pub(crate) fn register(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> [Subscription; 2] {
    let weak_editor = cx.weak_entity();
    [
        cx.observe_global_in::<ReadingWindows>(window, |editor, window, cx| {
            if !is_window_reading(window.window_handle().window_id(), cx)
                && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
            {
                addon.reading.opened_to_write = Some(false);
            }
            if !is_behind(editor, cx) {
                return;
            }
            if editor.is_focused(window) {
                recompute(editor, cx);
                return;
            }
            // The notes in other tabs follow one by one, so that nobody waits for them.
            cx.spawn(async move |editor, cx| {
                editor
                    .update(cx, |editor, cx| {
                        if is_behind(editor, cx) {
                            recompute(editor, cx);
                        }
                    })
                    .ok();
            })
            .detach();
        }),
        editor.register_action::<ToggleReadingMode>(move |_, window, cx| {
            let toggled = weak_editor
                .update(cx, |editor, cx| toggle(editor, window, cx))
                .unwrap_or(false);
            if !toggled {
                cx.propagate();
            }
        }),
    ]
}

/// Switches the window of a note between reading and writing. Returns whether `editor` is a note.
fn toggle(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let Some(addon) = editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| is_note(addon))
    else {
        return false;
    };
    let read = !addon.reading.on;
    addon.reading.opened_to_write = Some(false);
    let id = window.window_handle().window_id();
    if is_window_reading(id, cx) != read {
        let windows = &mut cx.default_global::<ReadingWindows>().0;
        if read {
            windows.insert(id);
        } else {
            windows.remove(&id);
        }
    }
    // The note at hand first. The others hear of it when this update is over.
    recompute(editor, cx);
    true
}

/// Whether the addon's editor shows a whole note. A cell of a notebook does not.
fn is_note(addon: &LivePreviewAddon) -> bool {
    addon.markers.is_some() && addon.callout.is_none() && !addon.reveal_requires_focus
}

/// Whether the window `addon`'s note is in is reading.
fn follows_reading(addon: &LivePreviewAddon, cx: &App) -> bool {
    addon
        .reading
        .window
        .is_some_and(|window| is_window_reading(window, cx))
}

fn should_read(addon: &LivePreviewAddon, cx: &App) -> bool {
    if let Some(parent) = &addon.callout {
        return parent.reading;
    }
    is_note(addon) && addon.reading.opened_to_write != Some(true) && follows_reading(addon, cx)
}

fn is_behind(editor: &Editor, cx: &App) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.reading.on != should_read(addon, cx))
}

/// Brings the note's copy of the state up to date. `recompute` calls this once it knows whether
/// there is a note, and before it draws anything.
pub(crate) fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) {
    let is_empty = editor.buffer().read(cx).read(cx).is_empty();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if is_note(addon) && addon.reading.opened_to_write.is_none() {
        addon.reading.opened_to_write = Some(is_empty && follows_reading(addon, cx));
    }
    let read = should_read(addon, cx);
    if addon.reading.on != read {
        addon.reading.on = read;
        changed(editor, read, cx);
    }
}

/// Runs when `editor` starts or stops being read, before its page is drawn anew. What happens once
/// on such a change goes here; what is drawn differently asks [`is_reading`].
fn changed(editor: &mut Editor, reading: bool, cx: &mut Context<Editor>) {
    editor.set_show_local_cursors(!reading, cx);
    page::changed(editor, reading, cx);
    tell_bodies(editor, reading, cx);
}

/// Passes the state on to the callouts, quotes and embedded notes on the page, whose blocks stay
/// as they are.
fn tell_bodies(editor: &mut Editor, reading: bool, cx: &mut Context<Editor>) {
    let bodies = editor
        .addon::<LivePreviewAddon>()
        .map(|addon| addon.callout_bodies.clone())
        .unwrap_or_default();
    for body in bodies {
        let (body, parent) = {
            let mut state = body.state.lock();
            state.parent.reading = reading;
            (state.editor.clone(), state.parent.clone())
        };
        if let Some(body) = body {
            body.update(cx, |body, cx| set_callout_parent(body, parent, cx));
        }
    }
}

/// For the keymap.
pub(crate) fn extend_key_context(addon: &LivePreviewAddon, context: &mut KeyContext) {
    if is_note(addon) {
        context.add(NOTE_CONTEXT);
        if addon.reading.on {
            context.add(READING_CONTEXT);
        }
    }
}

pub(crate) fn settings(cx: &App) -> &ReadingSettings {
    &MarkdownLivePreviewSettings::get_global(cx).reading
}
