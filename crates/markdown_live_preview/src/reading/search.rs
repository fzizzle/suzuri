//! What the search found, on a page. The editor marks text it draws itself. Formulas, links drawn
//! as their label, tables, code and the text of callouts are drawn by others, and get their mark
//! from here.
//!
//! What a list of results has led to gets the same marks, until the next key or click.

use std::{ops::Range, sync::Arc};

use editor::{Editor, HighlightKey, RangeColors};
use gpui::{
    AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Subscription,
};
use gpui::{WeakEntity, Window, div};
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use text::Point;
use theme::ActiveTheme as _;

use super::{is_or_will_be_read, is_reading, place};
use crate::{
    LivePreviewAddon,
    callout_block::{BodyMapping, unfold_callouts_around},
};

const FOUND: HighlightKey = HighlightKey::BufferSearchHighlights;
/// What is drawn in place of its source.
const FOUND_IN_WIDGETS: HighlightKey = HighlightKey::MarkdownLivePreview(198);
/// What a list of results has led to.
const RESULT: HighlightKey = HighlightKey::MarkdownLivePreview(199);

#[derive(Default)]
pub(super) struct Matches {
    /// Those the page is marked for.
    drawn: Option<Arc<[Range<Anchor>]>>,
    /// The selection the page was last looked at with, by its number, since going to a match that
    /// is selected already selects it anew, and the editor scrolls to it by itself.
    selection: Option<(usize, Range<Anchor>)>,
    /// What a list of results has led to, until there is a page to show it on.
    result: Option<Range<Anchor>>,
    /// Waits for the next key while a result is marked.
    next_key: Option<Subscription>,
}

/// Goes to what a list of results has led to and marks it, since nobody sees the cursor of a page.
pub(crate) fn show_result(
    editor: &mut Editor,
    found: Range<Anchor>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if !is_or_will_be_read(editor, window, cx) {
        return;
    }
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.reading.matches.result = Some(found);
        cx.notify();
    }
}

fn go_to_result(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(found) = editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| addon.reading.on)
        .and_then(|addon| addon.reading.matches.result.take())
    else {
        return;
    };
    forget_result(editor, cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    // A result can be a place without a text of its own.
    if !offsets(&found, &snapshot).is_empty() {
        let window_id = window.window_handle().window_id();
        let next_key = cx.observe_keystrokes(move |editor, event, window, cx| {
            // Shift by itself starts a talk, which can be about what was found.
            if window.window_handle().window_id() == window_id && !event.keystroke.is_modifier_key()
            {
                forget_result(editor, cx);
            }
        });
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.reading.matches.next_key = Some(next_key);
        }
        editor.highlight_background(
            RESULT,
            std::slice::from_ref(&found),
            |_, theme| theme.colors().search_match_background,
            cx,
        );
    }
    let row = found.start.to_point(&snapshot).row;
    unfold_callouts_around(editor, row, false, window, cx);
    place::bring_into_view(editor, found.start, window, cx);
}

pub(crate) fn marks_result(editor: &Editor) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.reading.matches.next_key.is_some())
}

pub(super) fn forget_result(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.reading.matches.result = None;
    if addon.reading.matches.next_key.take().is_some() {
        editor.clear_background_highlights(RESULT, cx);
    }
}

/// Runs whenever the note changes in any way, so it has to be quick to see that nothing did.
pub(super) fn follow(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    go_to_result(editor, window, cx);
    let found = found(editor).map(|(_, ranges)| ranges.clone());
    let newest = editor.selections.newest_anchor();
    let (newest_id, newest) = (newest.id, newest.range());
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let matches = &mut addon.reading.matches;
    let is_drawn = match (&matches.drawn, &found) {
        (Some(drawn), Some(found)) => Arc::ptr_eq(drawn, found),
        (None, None) => true,
        _ => false,
    };
    matches.drawn = found.clone();
    let Some(found) = found else {
        matches.selection = None;
        if !is_drawn {
            draw(editor, cx);
        }
        return;
    };
    let selection = Some((newest_id, newest.clone()));
    let is_new = matches.selection != selection;
    matches.selection = selection;
    if !is_drawn {
        draw(editor, cx);
    }
    if !is_new {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let selected = offsets(&newest, &snapshot);
    if selected.is_empty()
        || !found
            .iter()
            .any(|range| offsets(range, &snapshot) == selected)
    {
        return;
    }
    // The match the reader went to.
    let row = newest.start.to_point(&snapshot).row;
    unfold_callouts_around(editor, row, false, window, cx);
    place::bring_into_view(editor, newest.start, window, cx);
}

/// Marks the page anew after its widgets were made anew.
pub(crate) fn redraw(editor: &mut Editor, cx: &mut Context<Editor>) {
    if found(editor).is_some() {
        draw(editor, cx);
    }
}

fn found(editor: &Editor) -> Option<&RangeColors> {
    if !is_reading(editor) {
        return None;
    }
    [RESULT, FOUND]
        .into_iter()
        .filter_map(|key| editor.background_highlight(key))
        .find(|(_, ranges)| !ranges.is_empty())
}

fn offsets(range: &Range<Anchor>, snapshot: &MultiBufferSnapshot) -> Range<usize> {
    range.start.to_offset(snapshot).0..range.end.to_offset(snapshot).0
}

fn draw(editor: &mut Editor, cx: &mut Context<Editor>) {
    let found = found(editor).cloned();
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let matches = found
        .iter()
        .flat_map(|(_, ranges)| ranges.iter())
        .map(|range| offsets(range, &snapshot))
        .collect::<Vec<_>>();
    let within = |range: &Range<usize>| {
        let first = matches.partition_point(|found| found.end <= range.start);
        let end = matches.partition_point(|found| found.start < range.end);
        first..end.max(first)
    };
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };

    let mut widgets = addon
        .concealments
        .iter()
        // The marks of the source, which show nothing.
        .filter(|widget| widget.placeholder.collapsed_text.as_deref() != Some(""))
        .filter_map(|widget| {
            let first = within(&offsets(&widget.range, &snapshot)).next()?;
            Some((widget.range.clone(), first))
        })
        .collect::<Vec<_>>();
    widgets.sort_by(|(left, _), (right, _)| left.start.cmp(&right.start, &snapshot));

    let code = addon
        .applied_blocks
        .iter()
        .filter(|block| !block.below)
        .filter_map(|block| {
            let range = offsets(&block.range, &snapshot);
            let (_, markdown, _) = addon.markdown_blocks.get(&(range.start, range.end))?;
            let marks = within(&range)
                .map(|index| {
                    let place = |offset: usize| {
                        let offset = offset.clamp(range.start, range.end) - range.start;
                        index_after_dedent(&block.source, block.indent_columns, offset)
                    };
                    (
                        index,
                        place(matches[index].start)..place(matches[index].end),
                    )
                })
                .collect::<Vec<_>>();
            Some((markdown.clone(), marks))
        })
        .collect::<Vec<_>>();

    let bodies = addon
        .callout_bodies
        .iter()
        .filter_map(|body| {
            let state = body.state.lock();
            let parent = &state.parent;
            if matches!(parent.mapping, BodyMapping::Embed) {
                return None;
            }
            let editor = state.editor.clone()?;
            let marks = within(&offsets(&parent.range, &snapshot))
                .filter_map(|index| {
                    let place = |offset: usize| {
                        let offset = multi_buffer::MultiBufferOffset(offset);
                        place::position_in(parent, offset.to_point(&snapshot), &snapshot)
                    };
                    Some((
                        index,
                        place(matches[index].start)?..place(matches[index].end)?,
                    ))
                })
                .collect::<Vec<_>>();
            Some((editor, marks))
        })
        .collect::<Vec<_>>();

    highlight(editor, FOUND_IN_WIDGETS, widgets, &found, cx);
    let theme = cx.theme().clone();
    let is_active = |index: &usize| {
        found.as_ref().is_some_and(|(color, _)| {
            color(index, &theme) == theme.colors().search_active_match_background
        })
    };
    for (markdown, marks) in code {
        markdown.update(cx, |markdown, cx| {
            if marks.is_empty() {
                markdown.clear_search_highlights(cx);
            } else {
                let active = marks.iter().position(|(index, _)| is_active(index));
                let marks = marks.into_iter().map(|(_, mark)| mark).collect();
                markdown.set_search_highlights(marks, active, cx);
            }
        });
    }
    for (body, marks) in bodies {
        body.update(cx, |body, cx| {
            let snapshot = body.buffer().read(cx).snapshot(cx);
            let marks = marks
                .into_iter()
                .map(|(index, mark)| {
                    let clip = |point| snapshot.clip_point(point, text::Bias::Left);
                    let start = snapshot.anchor_after(clip(mark.start));
                    (start..snapshot.anchor_before(clip(mark.end)), index)
                })
                .collect();
            highlight(body, FOUND, marks, &found, cx);
            draw(body, cx);
        });
    }
}

/// Marks each range the way the match with its index is marked.
fn highlight(
    editor: &mut Editor,
    key: HighlightKey,
    marks: Vec<(Range<Anchor>, usize)>,
    found: &Option<RangeColors>,
    cx: &mut Context<Editor>,
) {
    let Some((color, _)) = found.clone().filter(|_| !marks.is_empty()) else {
        editor.clear_background_highlights(key, cx);
        return;
    };
    let (ranges, indices): (Vec<_>, Vec<_>) = marks.into_iter().unzip();
    editor.highlight_background(
        key,
        &ranges,
        move |index, theme| color(indices.get(*index).unwrap_or(index), theme),
        cx,
    );
}

/// The place of byte `index` of `source` once every line has lost `columns` of its indentation.
fn index_after_dedent(source: &str, columns: u32, index: usize) -> usize {
    let mut line_start = 0;
    let mut dedented = 0;
    for line in source.split_inclusive('\n') {
        let stripped = crate::markdown_block::indent_bytes(line, columns);
        if index < line_start + line.len() {
            return dedented + (index - line_start).saturating_sub(stripped);
        }
        line_start += line.len();
        dedented += line.len() - stripped;
    }
    dedented
}

/// `element` with a mark behind it if something was found in the source it draws.
pub(crate) fn marked(
    element: AnyElement,
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    cx: &App,
) -> AnyElement {
    match mark_of(editor, range, cx) {
        Some(color) => div()
            .debug_selector(|| "mdlp-found".into())
            .min_w_0()
            .bg(color)
            .child(element)
            .into_any_element(),
        None => element,
    }
}

/// [`marked`] for an element that draws only the first line of `range`.
pub(crate) fn marked_title(
    element: AnyElement,
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    cx: &App,
) -> AnyElement {
    let is_searched = editor
        .upgrade()
        .is_some_and(|editor| found(editor.read(cx)).is_some());
    if !is_searched {
        return element;
    }
    let Some(editor_entity) = editor.upgrade() else {
        return element;
    };
    let snapshot = editor_entity.read(cx).buffer().read(cx).snapshot(cx);
    let row = range.start.to_point(&snapshot).row;
    let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
    marked(
        element,
        editor,
        &(range.start..snapshot.anchor_after(end)),
        cx,
    )
}

fn mark_of(editor: &WeakEntity<Editor>, range: &Range<Anchor>, cx: &App) -> Option<Hsla> {
    let editor = editor.upgrade()?;
    let editor = editor.read(cx);
    let (color, matches) = found(editor)?;
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let range = offsets(range, &snapshot);
    let first = matches.partition_point(|found| found.end.to_offset(&snapshot).0 <= range.start);
    let active = cx.theme().colors().search_active_match_background;
    let mut mark = None;
    for (index, found) in matches.iter().enumerate().skip(first) {
        if found.start.to_offset(&snapshot).0 >= range.end {
            break;
        }
        let color = color(&index, cx.theme());
        if color == active {
            return Some(color);
        }
        mark.get_or_insert(color);
    }
    mark
}
