//! A note can be open in more than one view, and a new view of it shows all of it. What another
//! view covers is covered there as well, whichever way the new one came to be: a split, a copied
//! tab, the file opened once more, or another window.
//!
//! A sheet is laid on the new view too, and is its own from then on. What an exam or paper keeps
//! from the reader moves, so the new view goes with it for as long as the other one is open.

use editor::MultiBufferOffset;
use multi_buffer::MultiBufferSnapshot;

use super::*;

/// The views that were there before this one and covered something then, and what of it is off
/// this page now.
#[derive(Default)]
pub(crate) struct OtherViews {
    followed: Vec<WeakEntity<Editor>>,
    hidden: Vec<Range<Anchor>>,
    /// Whether the note has been a page to read. Only somebody who asks for it has it to write.
    was_read: bool,
    _subscriptions: Vec<Subscription>,
}

impl OtherViews {
    pub(crate) fn hidden(&self) -> &[Range<Anchor>] {
        &self.hidden
    }

    pub(crate) fn keep_something_off(&self) -> bool {
        !self.hidden.is_empty()
    }
}

/// Covers in a view that was only just made what is covered in the others.
pub(crate) fn take_covers(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let this = cx.entity_id();
    let views = page_layer::note_editors(cx)
        .into_iter()
        .filter(|view| view.entity_id() != this)
        .filter(|view| is_same_note(editor, view.read(cx), cx) && is_open(view, cx))
        .collect::<Vec<_>>();
    let is_sheet_taken = sheet::lay_like_in(editor, &views, window, cx);
    let followed = views
        .into_iter()
        .filter(|view| !page_layer::ranges_kept_by_layers(view.read(cx)).is_empty())
        .collect::<Vec<_>>();
    if !is_sheet_taken && followed.is_empty() {
        return;
    }
    let this = cx.entity();
    let mut subscriptions = Vec::new();
    for view in &followed {
        subscriptions.push(cx.observe_in(view, window, |editor, _, window, cx| {
            follow(editor, window, cx)
        }));
        subscriptions.push(
            cx.observe_release_in(view, window, |editor, _, window, cx| {
                follow(editor, window, cx)
            }),
        );
        if let Some(workspace) = view.read(cx).workspace() {
            subscriptions.push(cx.subscribe_in(
                &workspace,
                window,
                |editor, _, event, window, cx| {
                    if matches!(
                        event,
                        workspace::Event::ItemAdded { .. } | workspace::Event::ItemRemoved { .. }
                    ) {
                        follow(editor, window, cx);
                    }
                },
            ));
        }
    }
    if !followed.is_empty() {
        subscriptions.push(cx.observe_in(&this, window, |editor, _, window, cx| {
            follow(editor, window, cx)
        }));
    }
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        // Source would show what is covered.
        if addon.enabled_override.is_none() && !is_enabled(addon, cx) {
            addon.enabled_override = Some(true);
        }
        addon.other_views = OtherViews {
            followed: followed.iter().map(|view| view.downgrade()).collect(),
            _subscriptions: subscriptions,
            ..OtherViews::default()
        };
    }
    follow(editor, window, cx);
}

/// Keeps off the page what the other views keep from the reader now.
fn follow(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let text = editor.buffer().read(cx).snapshot(cx);
    let hidden = if shows_all(editor, cx) {
        Vec::new()
    } else {
        covered_in_others(editor, &text, cx)
    };
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let offsets =
        |range: &Range<Anchor>| range.start.to_offset(&text).0..range.end.to_offset(&text).0;
    let is_changed = !addon
        .other_views
        .hidden
        .iter()
        .map(offsets)
        .eq(hidden.iter().cloned());
    if is_changed {
        addon.other_views.hidden = hidden
            .into_iter()
            .map(|range| {
                text.anchor_before(MultiBufferOffset(range.start))
                    ..text.anchor_after(MultiBufferOffset(range.end))
            })
            .collect();
        page_layer::off_page_changed(editor, window, cx);
        sheet::lay_sheet_again(editor, window, cx);
    }
    keep_to_reading(editor, window, cx);
}

/// Whether nothing is taken over: the note is not drawn as a page, or has an exam of its own that
/// says what stands on it.
fn shows_all(editor: &Editor, cx: &App) -> bool {
    let was_read = editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.other_views.was_read);
    !is_live_preview_enabled(editor, cx)
        || was_read && !reading::is_reading(editor)
        || page_layer::ends_the_page(editor)
}

/// What is typed into a page could take along what is off it, so it is there to be read.
fn keep_to_reading(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>().filter(|addon| {
        reading::is_note(addon)
            && !addon.other_views.was_read
            && !addon.other_views.hidden.is_empty()
    }) else {
        return;
    };
    addon.other_views.was_read = true;
    reading::read(editor, window, cx);
}

/// In offsets of `text`, which is what `editor` shows.
fn covered_in_others(editor: &Editor, text: &MultiBufferSnapshot, cx: &App) -> Vec<Range<usize>> {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return Vec::new();
    };
    let views = addon.other_views.followed.iter();
    let views = views.filter_map(|view| view.upgrade());
    let mut covered = Vec::new();
    for view in views.filter(|view| is_open(view, cx)) {
        let view = view.read(cx);
        let theirs = view.buffer().read(cx).snapshot(cx);
        let ranges = page_layer::ranges_kept_by_layers(view)
            .into_iter()
            .map(|range| range.start.to_offset(&theirs).0..range.end.to_offset(&theirs).0)
            .filter(|range| !range.is_empty());
        if is_same_text(editor, view, &theirs, text, cx) {
            covered.extend(ranges);
        } else if let Some(first) = ranges.map(|range| range.start).min() {
            // Changed in one window and not saved yet. Nothing that may be covered shows.
            let (from, _) = sheet::boundary_in(&theirs.text(), first, None, &text.text());
            covered.push(from..text.len().0);
        }
    }
    covered
}

fn is_same_text(
    editor: &Editor,
    other: &Editor,
    theirs: &MultiBufferSnapshot,
    text: &MultiBufferSnapshot,
    cx: &App,
) -> bool {
    let buffer = |editor: &Editor| editor.buffer().read(cx).as_singleton();
    buffer(editor) == buffer(other) || theirs.text() == text.text()
}

/// Another window can have the same file as a text of its own.
fn is_same_note(editor: &Editor, other: &Editor, cx: &App) -> bool {
    let buffer = |editor: &Editor| editor.buffer().read(cx).as_singleton();
    let Some((own, theirs)) = buffer(editor).zip(buffer(other)) else {
        return false;
    };
    let path = |buffer: &Entity<Buffer>| {
        let file = buffer.read(cx).file()?.as_local()?;
        Some(file.abs_path(cx))
    };
    own == theirs || path(&own).is_some_and(|own| Some(own) == path(&theirs))
}

/// One that was closed, by itself or with its window, can live on.
fn is_open(view: &Entity<Editor>, cx: &App) -> bool {
    view.read(cx)
        .workspace()
        .is_some_and(|workspace| workspace.read(cx).pane_for(view).is_some())
}
