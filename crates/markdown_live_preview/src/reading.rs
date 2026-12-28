//! Reading mode: the notes of a window as finished pages, without source and without a cursor.
//!
//! The mode belongs to the window. Every note keeps its own copy of the state, which [`refresh`]
//! brings up to date in each `recompute`, so that asking [`is_reading`] needs neither the window
//! nor another entity. The body of a callout is told by the note it is drawn in.

mod arrival;
mod behaviour;
pub(crate) mod book;
pub(crate) mod callout;
mod chosen_row;
mod copied;
mod edge;
mod journey;
mod kept;
mod light;
mod links;
pub(crate) mod marks;
pub mod measures;
mod names;
pub(crate) mod page;
mod place;
mod screens;
mod search;
mod settling;
mod stays;
pub(crate) mod table;
mod writing_pages;

use std::{any::TypeId, cell::Cell, path::Path, rc::Rc};

use collections::HashSet;
use editor::Editor;
use gpui::{
    App, Context, CursorStyle, DispatchPhase, Focusable as _, Global, InteractiveElement as _,
    KeyContext, SharedString, Subscription, WeakEntity, Window, WindowId, actions,
    prelude::FluentBuilder as _,
};
use multi_buffer::Anchor;

use crate::{
    LivePreviewAddon, callout_block::set_callout_parent, column,
    note_style::MarkdownLivePreviewSettings, page_layer, recompute,
};
use settings::Settings as _;
use workspace::Workspace;

pub use arrival::arrive;
pub(crate) use arrival::{after_layout, arrive_with};
pub use behaviour::selected_on_page;
pub(crate) use behaviour::{
    body_selected, go_back_by, has_selected_text, is_selecting, leave_widget, press_widget,
    put_cursor, register as register_keys, selected_for_search,
};
pub use callout::callout_fill;
pub use chosen_row::{
    MeantBy, RowMeant, choose_row, chosen_row, default_study_row, let_go_of_row, row_for_study,
    row_meant, was_pressed_when_chosen,
};
pub(crate) use chosen_row::{follow_sheet, register as register_row};
pub(crate) use edge::{covered, draw as draw_edge, forget_screens, register as register_edge};
#[cfg(test)]
pub(crate) use edge::{name_line_shares, test_names};
#[cfg(test)]
pub(crate) use journey::covers_lines;
pub(crate) use journey::turned_page;
pub use journey::{is_page_on_its_way, uncover};
pub(crate) use links::{jump_to, link_at, link_in_text, link_text};
pub use place::{WayBack, show_text};
pub(crate) use place::{
    first_text_on_screen, hold_page, line_height, screen_y, scroll_by, settle_opened_place,
};
#[cfg(test)]
pub(crate) use screens::{TestScreen, test_screens};
pub(crate) use search::{marked, marked_title, marks_result, redraw as mark_matches, show_result};

pub(crate) fn init(cx: &mut App) {
    chosen_row::init(cx);
    kept::init(cx);
    cx.observe_new(|workspace: &mut Workspace, _, _| register_beside_a_note(workspace))
        .detach();
}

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
    /// Whether the steps of a derivation stand on one axis, with their reasons beside them.
    pub set_like_a_book: bool,
}

impl Default for ReadingSettings {
    fn default() -> Self {
        Self {
            font_family: None,
            font_size: 16.0,
            line_height: 1.5,
            column_width: 43.75,
            set_like_a_book: true,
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
            set_like_a_book: content.set_like_a_book.unwrap_or(defaults.set_like_a_book),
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

/// Whether `editor` shows a note that is being read, or was only just opened and will be, before
/// it is drawn as a page.
fn is_or_will_be_read(editor: &Editor, window: &Window, cx: &App) -> bool {
    editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        let is_opening = addon.callout.is_none() && addon.markers.is_none();
        addon.reading.on || is_opening && is_window_reading(window.window_handle().window_id(), cx)
    })
}

/// What a note knows of reading mode.
#[derive(Default)]
pub(crate) struct NoteReading {
    /// `None` for the body of a callout or an excerpt.
    window: Option<WindowId>,
    pub(crate) on: bool,
    /// Whether the note was opened empty in a window that reads. There is nothing to read in it, so
    /// it is there to be written. `None` until there is a note.
    opened_to_write: Option<bool>,
    /// Where the cursor was when the note began to be read.
    written_at: Option<Anchor>,
    glide: Option<behaviour::Glide>,
    /// Counts what moved the page, so that none of it goes on once something else does.
    movements: usize,
    /// What the page is being held at while its formulas are typeset, and the movement that is.
    held: Option<(usize, place::Place)>,
    arrival: Option<arrival::Arrival>,
    opening: Option<place::Opening>,
    top_inside: Option<stays::TopInside>,
    matches: search::Matches,
    page: page::PageState,
    pub(crate) book: book::Book,
    edge: edge::Edge,
    turned_pages: writing_pages::TurnedPages,
    pub(crate) chosen_row: chosen_row::ChosenRow,
}

impl NoteReading {
    pub(crate) fn new(window: Option<&Window>) -> Self {
        Self {
            window: window.map(|window| window.window_handle().window_id()),
            ..Self::default()
        }
    }
}

/// [`is_reading`] for the editor of a widget.
pub(crate) fn is_read(editor: &WeakEntity<Editor>, cx: &App) -> bool {
    editor
        .upgrade()
        .is_some_and(|editor| is_reading(editor.read(cx)))
}

/// The pointer over a widget that opens its source with a click, which it does not on a page.
pub(crate) fn widget_cursor(editor: &WeakEntity<Editor>, cx: &App) -> CursorStyle {
    if is_read(editor, cx) {
        CursorStyle::Arrow
    } else {
        CursorStyle::PointingHand
    }
}

/// The switch also works from beside a note, as from a chat about it.
fn register_beside_a_note(workspace: &mut Workspace) {
    workspace.register_action_renderer(|div, workspace, _, cx| {
        let note = workspace.active_item(cx);
        let note = note
            .and_then(|item| item.act_as::<Editor>(cx))
            .filter(|editor| {
                let addon = editor.read(cx).addon::<LivePreviewAddon>();
                addon.is_some_and(is_note)
            });
        div.when_some(note, |div, note| {
            div.on_action(move |_: &ToggleReadingMode, window, cx| {
                note.update(cx, |editor, cx| toggle(editor, window, cx));
            })
        })
    });
}

/// Whether the window in front shows its notes as pages, for the menu.
pub fn is_active_window_reading(cx: &App) -> bool {
    cx.active_window()
        .is_some_and(|window| is_window_reading(window.window_id(), cx))
}

/// Calls `changed` whenever [`is_active_window_reading`] may say something else than before.
pub fn on_active_window_changed(cx: &mut App, changed: impl Fn(&mut App) + 'static) {
    let was_reading = Cell::new(false);
    let look: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
        let is_reading = is_active_window_reading(cx);
        if was_reading.replace(is_reading) != is_reading {
            changed(cx);
        }
    });
    cx.observe_global::<ReadingWindows>({
        let look = look.clone();
        move |cx| look(cx)
    })
    .detach();
    cx.observe_new::<Workspace>(move |_, window, cx| {
        let Some(window) = window else {
            return;
        };
        let look = look.clone();
        cx.observe_window_activation(window, move |_, _, cx| {
            let look = look.clone();
            cx.defer(move |cx| look(cx));
        })
        .detach();
    })
    .detach();
}

/// The keys that turn the page of a note that is written.
pub(crate) fn register_page_keys(
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> [Subscription; 2] {
    writing_pages::register(editor, cx)
}

/// Makes a note follow its window.
pub(crate) fn register(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> [Subscription; 7] {
    let this = cx.entity();
    let weak_editor = cx.weak_entity();
    let clicked_editor = cx.weak_entity();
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
            if editor.focus_handle(cx).contains_focused(window, cx) {
                follow(editor, window, cx);
                return;
            }
            // The notes in other tabs follow one by one, so that nobody waits for them.
            cx.spawn_in(window, async move |editor, cx| {
                editor
                    .update_in(cx, |editor, window, cx| {
                        if is_behind(editor, cx) {
                            follow(editor, window, cx);
                        }
                    })
                    .ok();
            })
            .detach();
        }),
        cx.observe_in(&this, window, |editor, _, window, cx| {
            show_name_of_empty(editor, window, cx);
            search::follow(editor, window, cx)
        }),
        edge::listen_to_scrolling(editor, cx),
        cx.subscribe(&this, |editor, _, event: &editor::EditorEvent, cx| {
            if matches!(event, editor::EditorEvent::ScrollPositionChanged { .. }) {
                arrival::page_scrolled(editor, cx);
            }
        }),
        // While writing, the size is asked for wherever something is drawn.
        theme_settings::observe_buffer_font_size_adjustment(cx, |editor, cx| {
            column::refresh(editor, cx);
            if is_reading(editor) {
                page::set_text(editor, cx);
            }
        }),
        editor.register_action_renderer(move |editor, window, _| {
            if !search::marks_result(editor) {
                return;
            }
            let clicked_editor = clicked_editor.clone();
            crate::let_go::on_a_click_in_window(
                clicked_editor.entity_id(),
                window,
                |_, _, _| Some(((), false)),
                move |(), _, _, cx| {
                    clicked_editor.update(cx, search::forget_result).ok();
                },
            );
        }),
        // The Document menu greys the entry out where no listener is found.
        editor.register_action_renderer(move |editor, window, _| {
            if !editor.addon::<LivePreviewAddon>().is_some_and(is_note) {
                return;
            }
            let weak_editor = weak_editor.clone();
            window.on_action(
                TypeId::of::<ToggleReadingMode>(),
                move |_, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        weak_editor
                            .update(cx, |editor, cx| toggle(editor, window, cx))
                            .ok();
                    }
                },
            );
        }),
    ]
}

/// Turns the window of a note to reading, for what needs a page, and goes to a place on it itself.
pub fn read(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if is_reading(editor) {
        return;
    }
    toggle(editor, window, cx);
    // The place where the note was written is not held on to.
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.reading.movements += 1;
    }
}

/// Draws a note the way its window has it now, if a layer kept it from that until here. See
/// [`crate::PageLayer::keeps_reading`].
pub fn follow_window(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if is_behind(editor, cx) {
        follow(editor, window, cx);
    }
}

/// Switches the window of a note between reading and writing.
fn toggle(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    // The other columns must not turn to reading if this one cannot.
    if crate::cells::leave_note_field(editor, window, cx).is_none() {
        return;
    }
    let Some(addon) = editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| is_note(addon))
    else {
        return;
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
    follow(editor, window, cx);
    kept::keep(window, cx);
}

/// Draws the note the way its window has it now, with the text where it was on the screen.
fn follow(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let focus_handle = editor.focus_handle(cx);
    let is_in_use = focus_handle.contains_focused(window, cx);
    let place = place::Place::take(editor, window, cx);
    if is_reading(editor) {
        place::settle_cursor(editor, place::Wanted::Paragraph, window, cx);
        place::leave_widget(editor, window, cx);
        behaviour::forget_selected_in_bodies(editor, cx);
    } else {
        if behaviour::finish_editing(editor, cx).is_none() {
            return;
        }
        let head = editor.selections.newest_anchor().head();
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.reading.written_at = Some(head);
        }
    }
    if is_in_use && !focus_handle.is_focused(window) {
        // What had the keys may not be there any more, as an editor in the cell of a table.
        behaviour::take_keys(editor, window, cx);
    }
    recompute(editor, cx);
    if let Some(place) = place.clone() {
        place.restore(editor, window, cx);
    }
    if is_in_use {
        place::keep(place, editor, window, cx);
    }
}

/// Whether the addon's editor shows a whole note. A cell of a notebook does not, and neither does a
/// field to write in, as a chat's message: it is outside the project, and a page would lock it.
pub(crate) fn is_note(addon: &LivePreviewAddon) -> bool {
    let is_whole = addon.callout.is_none() && !addon.reveal_requires_focus;
    addon.markers.is_some() && is_whole && addon.in_project
}

/// Whether the window `addon`'s note is in is reading.
fn follows_reading(addon: &LivePreviewAddon, cx: &App) -> bool {
    addon
        .reading
        .window
        .is_some_and(|window| is_window_reading(window, cx))
}

fn should_read(addon: &LivePreviewAddon, cx: &App) -> bool {
    if addon.reading.window.is_none() {
        return addon.callout.as_ref().is_none_or(|parent| parent.reading);
    }
    is_note(addon)
        && (page_layer::keeps_reading(addon)
            || addon.reading.opened_to_write != Some(true) && follows_reading(addon, cx))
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

/// An empty note has its name where the first line will be, until the first letter.
fn show_name_of_empty(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let buffer = editor.buffer().read(cx);
    if !buffer.read(cx).is_empty() || !editor.addon::<LivePreviewAddon>().is_some_and(is_note) {
        return;
    }
    let file = buffer
        .as_singleton()
        .and_then(|buffer| buffer.read(cx).file().cloned());
    let Some(file) = file else {
        return;
    };
    let name = Path::new(file.file_name(cx)).with_extension("");
    let name = name.to_string_lossy();
    if editor.placeholder_text(cx).as_deref() != Some(&*name) {
        editor.set_placeholder_text(&name, window, cx);
    }
}

/// Before a command that works at the cursor. On a page nobody sees where that was left.
pub(crate) fn settle_cursor(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if is_reading(editor) {
        place::settle_cursor(editor, place::Wanted::Anything, window, cx);
    }
}

/// Runs when `editor` starts or stops being read, before its page is drawn anew. What happens once
/// on such a change goes here; what is drawn differently asks [`is_reading`].
fn changed(editor: &mut Editor, reading: bool, cx: &mut Context<Editor>) {
    crate::keys::set(
        editor,
        if reading {
            crate::keys::KeysAt::Nowhere
        } else {
            crate::keys::KeysAt::Note
        },
        cx,
    );

    editor.page_changed(cx);
    if !reading {
        search::forget_result(editor, cx);
    }
    page::changed(editor, reading, cx);
    edge::changed(editor, cx);
    chosen_row::changed(editor, cx);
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
