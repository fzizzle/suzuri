//! What the keys and the mouse do on a page: they move it, select in it and fold it, and change
//! nothing in it but the tick of a task.

use std::{
    cell::Cell,
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use editor::{Editor, EditorEvent, SelectionEffects, actions as keys};
use gpui::{
    Action, App, ClipboardItem, Context, Entity, Focusable as _, Pixels, Subscription, WeakEntity,
    Window,
};
use multi_buffer::{Anchor, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use text::{Point, Selection};
use zed_actions::{
    buffer_search,
    editor::{MoveDown, MoveUp},
};

use super::{chosen_row, copied, edge, is_reading, journey, place};
use crate::{
    LivePreviewAddon,
    callout_block::{note_editor, range_in_note},
    frames_page, page_layer, pdf_page, sheet,
};

const LINES_PER_KEY: f64 = 3.;
/// The page has gone two thirds of the way after this time, and all of it after about four times.
const GLIDE_TIME: Duration = Duration::from_millis(45);
pub(super) const FIRST_FRAME: Duration = Duration::from_millis(16);
/// In lines. Less than this is not seen.
const LAST_STEP: f64 = 0.04;

/// A movement under way.
pub(super) struct Glide {
    /// In lines, down the page.
    remaining: f64,
    target: Rc<Cell<Option<f64>>>,
    last_frame: Instant,
}

/// Listens before anything else does, so call it before other actions of a note are registered.
pub(crate) fn register(
    editor: &mut Editor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Vec<Subscription> {
    let this = cx.entity();
    let mut subscriptions = vec![
        on_page_if::<keys::Tab>(editor, cx, |editor, window, cx| {
            chosen_row::begin(editor, true, window, cx)
        }),
        on_page_if::<keys::Backtab>(editor, cx, |editor, window, cx| {
            chosen_row::begin(editor, false, window, cx)
        }),
        on_page::<MoveUp>(editor, cx, |editor, window, cx| {
            if !chosen_row::step(editor, false, window, cx) {
                glide(editor, -LINES_PER_KEY, window, cx);
            }
        }),
        on_page::<MoveDown>(editor, cx, |editor, window, cx| {
            if !sheet::uncover_next(editor, window, cx)
                && !chosen_row::step(editor, true, window, cx)
            {
                glide(editor, LINES_PER_KEY, window, cx);
            }
        }),
        on_page::<keys::MovePageUp>(editor, cx, |editor, window, cx| {
            journey::turn_page(editor, false, window, cx)
        }),
        on_page::<keys::MovePageDown>(editor, cx, |editor, window, cx| {
            journey::turn_page(editor, true, window, cx)
        }),
        on_page::<keys::MoveToBeginningOfLine>(editor, cx, go_to_start),
        on_page::<keys::MoveToBeginning>(editor, cx, go_to_start),
        on_page::<keys::MoveToEndOfLine>(editor, cx, go_to_end),
        on_page::<keys::MoveToEnd>(editor, cx, go_to_end),
        cx.subscribe_in(
            &this,
            window,
            |editor, _, event: &EditorEvent, window, cx| {
                // One selection on the page, as in any text.
                if matches!(event, EditorEvent::SelectionsChanged { .. })
                    && is_reading(editor)
                    && editor.has_pending_selection()
                {
                    deselect_bodies(editor, None, window, cx);
                }
                if matches!(event, EditorEvent::SelectionsChanged { .. }) {
                    let cursor = editor.selections.newest_anchor().head();
                    journey::uncover(editor, cursor..cursor, cx);
                }
            },
        ),
    ];

    // These would change the note, or move a cursor that nobody sees and the page after it.
    subscriptions.extend([
        on_page::<keys::Paste>(editor, cx, crate::field_source::explain_read_only),
        on_page::<keys::Cut>(editor, cx, crate::field_source::explain_read_only),
        on_page::<keys::Backspace>(editor, cx, crate::field_source::explain_read_only),
        on_page::<keys::Delete>(editor, cx, crate::field_source::explain_read_only),
        on_page::<keys::MoveLeft>(editor, cx, |editor, window, cx| {
            pdf_page::turn_page_in_sight(editor, false, window, cx)
        }),
        on_page::<keys::MoveRight>(editor, cx, |editor, window, cx| {
            pdf_page::turn_page_in_sight(editor, true, window, cx)
        }),
        on_page::<keys::MoveToPreviousWordStart>(editor, cx, |_, _, _| {}),
        on_page::<keys::MoveToNextWordEnd>(editor, cx, |_, _, _| {}),
        on_page::<keys::MoveToStartOfParagraph>(editor, cx, |_, _, _| {}),
        on_page::<keys::MoveToEndOfParagraph>(editor, cx, |_, _, _| {}),
        without_selection::<keys::SelectUp>(editor, cx),
        without_selection::<keys::SelectDown>(editor, cx),
        without_selection::<keys::SelectLeft>(editor, cx),
        without_selection::<keys::SelectRight>(editor, cx),
        without_selection::<keys::SelectToPreviousWordStart>(editor, cx),
        without_selection::<keys::SelectToNextWordEnd>(editor, cx),
        without_selection::<keys::SelectPageUp>(editor, cx),
        without_selection::<keys::SelectPageDown>(editor, cx),
    ]);

    // With nothing selected the editor would copy the line of the cursor.
    subscriptions.push(on_page_if::<keys::Copy>(editor, cx, |editor, _, cx| {
        // In line mode the editor copies the complete lines, marks and all.
        if editor.selections.line_mode() {
            return false;
        }
        if has_selection(editor) {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let (text, is_mended) = copied::selected_source(editor, &snapshot, cx);
            if is_mended {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            return is_mended;
        }
        if let Some(text) = selected_text(editor, cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        true
    }));
    // The menu of the keyboard is about the line of the cursor.
    subscriptions.push(on_page_if::<keys::OpenContextMenu>(
        editor,
        cx,
        |editor, window, cx| {
            place::settle_cursor(editor, place::Wanted::Anything, window, cx);
            false
        },
    ));
    // The search starts from the cursor.
    subscriptions.push(on_page_if::<buffer_search::Deploy>(
        editor,
        cx,
        |editor, window, cx| {
            place::settle_cursor(editor, place::Wanted::Anything, window, cx);
            false
        },
    ));
    subscriptions
}

fn on_page<A: Action>(
    editor: &mut Editor,
    cx: &Context<Editor>,
    act: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) -> Subscription {
    on_page_if::<A>(editor, cx, move |editor, window, cx| {
        // A click into the text of a widget gives that the keys.
        if !editor.is_focused(window) {
            take_keys(editor, window, cx);
        }
        act(editor, window, cx);
        true
    })
}

fn without_selection<A: Action>(editor: &mut Editor, cx: &Context<Editor>) -> Subscription {
    on_page_if::<A>(editor, cx, |editor, _, _| !has_selection(editor))
}

/// `act` says whether that was all. Otherwise the editor does what it always does.
fn on_page_if<A: Action>(
    editor: &mut Editor,
    cx: &Context<Editor>,
    act: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) -> bool + 'static,
) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<A>(move |_, window, cx| {
        let is_done = weak_editor
            .update(cx, |editor, cx| {
                is_reading(editor) && act(editor, window, cx)
            })
            .unwrap_or(false);
        if !is_done {
            cx.propagate();
        }
    })
}

fn has_selection(editor: &Editor) -> bool {
    editor
        .selections
        .disjoint_anchors()
        .iter()
        .chain(editor.selections.pending_anchor())
        .any(|selection| selection.start != selection.end)
}

/// How far the page is scrolled, in lines.
pub(super) fn scrolled(editor: &Editor, cx: &mut Context<Editor>) -> f64 {
    let row = editor.scroll_position(cx).y;
    editor.display_snapshot(cx).visual_y_for_row(row)
}

/// How far it can be scrolled by the keys: until its last line stands at the bottom, or on what
/// is drawn there over the page.
fn end_of_page(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) -> f64 {
    let covered = page_layer::covered_foot(editor) / place::line_height(editor, window, cx);
    let visible = editor.visible_line_count().unwrap_or_default() - f64::from(covered);
    let map = editor.display_snapshot(cx);
    let row = map.max_scroll_row(visible, 0.);
    map.visual_y_for_row(row.max(0.))
}

/// Returns whether the page moved.
pub(super) fn scroll_by_lines(
    editor: &mut Editor,
    lines: f64,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let from = scrolled(editor, cx);
    // The wheel can have gone further.
    let end = end_of_page(editor, window, cx).max(from);
    let to = (from + lines).clamp(0., end);
    if to == from {
        return false;
    }
    scroll_to_line(editor, to, window, cx);
    true
}

/// Has the page begin so many lines down, also where the keys do not go.
pub(super) fn scroll_to_line(
    editor: &mut Editor,
    line: f64,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let mut position = editor.scroll_position(cx);
    position.y = editor.display_snapshot(cx).row_for_visual_y(line);
    editor.set_scroll_position(position, window, cx);
}

fn glide(editor: &mut Editor, lines: f64, window: &mut Window, cx: &mut Context<Editor>) {
    let now = cx.background_executor().now();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.reading.movements += 1;
    addon.reading.edge.travel.halt();
    let is_moving = addon.reading.glide.is_some();
    let glide = addon.reading.glide.get_or_insert(Glide {
        remaining: 0.,
        target: Rc::default(),
        last_frame: now.checked_sub(FIRST_FRAME).unwrap_or(now),
    });
    let turns_back = glide.remaining * lines < 0.;
    glide.remaining = if turns_back { 0. } else { glide.remaining } + lines;
    if !is_moving {
        let target = glide.target.clone();
        let at = editor.selections.newest_anchor().head();
        edge::end_movement(editor, cx);
        editor.hold_measured::<Glide>(at, cx, move |editor, page, _| {
            target.take().or_else(|| {
                editor
                    .addon::<LivePreviewAddon>()?
                    .reading
                    .glide
                    .as_ref()
                    .map(|_| page.scrolled)
            })
        });
        glide_on(editor, window, cx);
    }
}

/// Glides by so many lines from where the page is now, wherever it was gliding to.
pub(super) fn glide_only(
    editor: &mut Editor,
    lines: f64,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    end_glide(editor);
    glide(editor, lines, window, cx);
}

/// Has the page rest where it is now.
pub(super) fn end_glide(editor: &mut Editor) {
    if let Some(glide) = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|addon| addon.reading.glide.as_mut())
    {
        glide.remaining = 0.;
    }
}

fn glide_on(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let now = cx.background_executor().now();
    let Some(addon) = editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| addon.reading.on)
    else {
        return;
    };
    let Some(glide) = &mut addon.reading.glide else {
        return;
    };
    let elapsed = now.saturating_duration_since(glide.last_frame);
    glide.last_frame = now;
    let left = (-elapsed.as_secs_f64() / GLIDE_TIME.as_secs_f64()).exp();
    let mut lines = glide.remaining * (1. - left);
    if (glide.remaining - lines).abs() < LAST_STEP {
        lines = glide.remaining;
    }
    glide.remaining -= lines;
    let is_there = glide.remaining == 0.;
    let target = glide.target.clone();
    let from = target.get().unwrap_or_else(|| scrolled(editor, cx));
    let end = end_of_page(editor, window, cx).max(from);
    let to = (from + lines).clamp(0., end);
    let is_stuck = to == from && lines != 0.;
    if !is_stuck {
        target.set(Some(to));
        cx.notify();
        edge::show(editor, window, cx);
    }
    if is_there || is_stuck {
        halt(editor);
        edge::hide_after(editor, edge::STAYS, window, cx);
    } else {
        cx.on_next_frame(window, glide_on);
    }
}

/// Before something else than the arrows moves the page.
pub(super) fn stop(editor: &mut Editor) {
    chosen_row::moved_otherwise(editor);
    halt(editor);
}

fn halt(editor: &mut Editor) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.reading.movements += 1;
        addon.reading.glide = None;
        addon.reading.edge.travel.halt();
    }
}

/// Moves the note down at once, so that what was over its top by `distance` begins there.
pub(crate) fn go_back_by(
    editor: &mut Editor,
    distance: Pixels,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    stop(editor);
    edge::end_movement(editor, cx);
    let lines = distance / place::line_height(editor, window, cx);
    scroll_by_lines(editor, -f64::from(lines), window, cx);
}

fn go_to_start(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    stop(editor);
    edge::end_movement(editor, cx);
    scroll_by_lines(editor, f64::NEG_INFINITY, window, cx);
}

fn go_to_end(editor: &mut Editor, _window: &mut Window, cx: &mut Context<Editor>) {
    stop(editor);
    edge::end_movement(editor, cx);
    // A layer opened later has not asked to scroll the page again.
    let foot = page_layer::covered_foot(editor);
    editor.hold_measured::<Glide>(multi_buffer::Anchor::Max, cx, move |_, page, _| {
        let visible = page.lines(page.bounds.size.height - foot);
        let end = page.map.max_scroll_row(visible, 0.);
        Some(page.map.visual_y_for_row(end.max(0.)))
    });
}

/// The editors that draw what is in the widgets of `editor`, as far as they were drawn.
fn bodies(editor: &Editor) -> Vec<Entity<Editor>> {
    editor
        .addon::<LivePreviewAddon>()
        .into_iter()
        .flat_map(|addon| &addon.callout_bodies)
        .filter_map(|body| body.state.lock().editor.clone())
        .collect()
}

/// Whether there is anything on the page to copy.
pub(crate) fn has_selected_text(editor: &Editor, cx: &mut App) -> bool {
    has_selection(editor) || selected_text(editor, cx).is_some()
}

/// What is selected on a page, also in a callout or a quote, whose text has a selection of its
/// own. `None` with nothing selected, and while the note is written.
pub fn selected_on_page(editor: &Editor, cx: &mut App) -> Option<Range<Point>> {
    if !is_reading(editor) {
        return None;
    }
    let map = editor.display_snapshot(cx);
    if has_selection(editor) {
        let range = editor.selections.newest::<Point>(&map).range();
        return (!is_whole_widget(editor, &range, map.buffer_snapshot())).then_some(range);
    }
    bodies(editor).into_iter().find_map(|body| {
        body.update(cx, |body, cx| {
            let range = selected_on_page(body, cx)?;
            // The text of an embedded note is in no place of this one.
            let parent = body
                .addon::<LivePreviewAddon>()?
                .callout
                .as_ref()
                .filter(|parent| parent.edits_parent())?;
            let snapshot = map.buffer_snapshot();
            Some(parent.position(range.start, snapshot)..parent.position(range.end, snapshot))
        })
    })
}

/// What a search on a page starts with. That is also a word in a callout that was found before,
/// where the note's own selection takes in all of the callout once it is resolved on the page.
pub(crate) fn selected_for_search(editor: &Editor, cx: &mut App) -> Option<Range<Point>> {
    if !has_selection(editor) {
        return selected_on_page(editor, cx);
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let selection = editor.selections.newest_anchor();
    let selected = selection.start.to_point(&snapshot)..selection.end.to_point(&snapshot);
    (!is_whole_widget(editor, &selected, &snapshot)).then_some(selected)
}

/// Whether the student has selected something that they can see, or has several cursors. The
/// editor's own answer takes a cursor inside a drawn widget for a selection of all of it.
pub(crate) fn is_selecting(editor: &Editor, cx: &mut App) -> bool {
    if editor.selections.count() > 1 {
        return true;
    }
    if !has_selection(editor) || !is_reading(editor) {
        return has_selection(editor);
    }
    let map = editor.display_snapshot(cx);
    let range = editor.selections.newest::<Point>(&map).range();
    !is_whole_widget(editor, &range, map.buffer_snapshot())
}

/// A click on a formula selects all of its source, which is not on the page. What a layer keeps off
/// the page beside it is selected with it.
fn is_whole_widget(editor: &Editor, range: &Range<Point>, snapshot: &MultiBufferSnapshot) -> bool {
    let off_page = page_layer::OffPage::new(editor, snapshot);
    let is_off_page = |range: Range<Point>| {
        range.start <= range.end && {
            let range = range.start.to_offset(snapshot).0..range.end.to_offset(snapshot).0;
            off_page.has_all(&range)
        }
    };
    editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        addon.applied_blocks.iter().any(|block| {
            !block.below
                && is_off_page(range.start..block.range.start.to_point(snapshot))
                && is_off_page(block.range.end.to_point(snapshot)..range.end)
        })
    })
}

/// The source of what is selected in a callout, a quote or an embedded note.
fn selected_text(editor: &Editor, cx: &mut App) -> Option<String> {
    bodies(editor).into_iter().find_map(|body| {
        body.update(cx, |body, cx| {
            if !has_selection(body) {
                return selected_text(body, cx);
            }
            // A selection that ends where a drawn formula begins has nothing of the formula.
            let snapshot = body.buffer().read(cx).snapshot(cx);
            Some(copied::selected_source(body, &snapshot, cx).0)
        })
    })
}

fn deselect_bodies(
    editor: &Editor,
    except: Option<&Entity<Editor>>,
    window: &mut Window,
    cx: &mut App,
) {
    for body in bodies(editor) {
        let is_kept = except == Some(&body);
        body.update(cx, |body, cx| {
            if !is_kept && has_selection(body) {
                let head = body.selections.newest_anchor().head();
                put_cursor(body, head, window, cx);
            }
            deselect_bodies(body, except, window, cx);
        });
    }
}

/// Before the note is written again, where a selection in a callout would be a mark on what is not
/// selected. Quietly: a body that says its cursor has moved while the note is written opens there.
pub(super) fn forget_selected_in_bodies(editor: &Editor, cx: &mut App) {
    for body in bodies(editor) {
        body.update(cx, |body, cx| {
            if has_selection(body) {
                let map = body.display_snapshot(cx);
                let head = body.selections.newest_anchor().head();
                body.selections.change_with(&map, |selections| {
                    selections.select_ranges([head..head]);
                });
                cx.notify();
            }
            forget_selected_in_bodies(body, cx);
        });
    }
}

/// Runs when something is selected in the body of a widget that is being read. The keys stay with
/// the note, whose cursor follows without being seen, and it is the only selection on the page.
pub(crate) fn body_selected(body: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    if !body.read(cx).has_pending_selection() {
        return;
    }
    let head = body.read(cx).selections.newest_anchor().head();
    let (note, range) = range_in_note(&body.downgrade(), head..head, cx);
    note.update(cx, |note, cx| {
        deselect_bodies(note, Some(body), window, cx);
        put_cursor(note, range.start, window, cx);
        take_keys(note, window, cx);
    })
    .ok();
}

/// Gives back kept selections as they were, from tail to head. `select_anchors` widens a cursor in a
/// closed box, a formula, a table or a folded part to the whole block; in a folded part the next
/// letter then took words away. See [`put_cursor`].
pub fn give_selections_back(
    editor: &mut Editor,
    kept: &[Selection<Anchor>],
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
        selections.select_ranges(
            kept.iter()
                .map(|selection| selection.tail()..selection.head()),
        );
    });
}

/// By its offset, since anchors in the source of a widget would select all of it.
pub(crate) fn put_cursor(
    editor: &mut Editor,
    position: Anchor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let effects = SelectionEffects::no_scroll().nav_history(false);
    editor.change_selections(effects, window, cx, |selections| {
        selections.select_ranges([position..position]);
    });
}

/// Puts away what was being edited or selected with the mouse, before the note is read.
pub(super) fn finish_editing(editor: &mut Editor, cx: &mut Context<Editor>) -> Option<()> {
    crate::field_source::leave(editor, crate::field_source::Exit::Command, cx)?;
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.selected_image = None;
        addon.source_revealed = None;
    }
    Some(())
}

/// Gives the note the keys, whatever in it had them.
pub(super) fn take_keys(note: &Editor, window: &mut Window, cx: &mut Context<Editor>) {
    frames_page::leave_focused(note, window, cx);
    window.focus(&note.focus_handle(cx), cx);
}

/// Moves on from a widget that had the keys, up or down the page, or stays there without
/// `onward`. Returns whether `note` is read. The widget itself has to know that it was left.
pub(crate) fn leave_widget(
    note: &mut Editor,
    onward: Option<bool>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if !is_reading(note) {
        return false;
    }
    window.focus(&note.focus_handle(cx), cx);
    if let Some(onward) = onward {
        let lines = if onward {
            LINES_PER_KEY
        } else {
            -LINES_PER_KEY
        };
        glide(note, lines, window, cx);
    }
    true
}

/// A press on a widget that would open its source, had the note not been read.
pub(crate) fn press_widget(editor: &WeakEntity<Editor>, window: &mut Window, cx: &mut App) {
    note_editor(editor, cx)
        .update(cx, |note, cx| {
            deselect_bodies(note, None, window, cx);
            take_keys(note, window, cx);
        })
        .ok();
}
