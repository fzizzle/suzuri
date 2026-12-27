//! A new view takes a sheet of its own. Paper and exams, on the other hand, move together
//! in all views, including ones already open when the reader starts an exam.

use std::{
    any::TypeId,
    ops::Range,
    path::{Path, PathBuf},
};

use crate::{
    LivePreviewAddon, diagram_tab, folds::hidden_placeholder, is_enabled, page_layer, reading,
    sheet,
};
use collections::HashMap;
use editor::{Editor, EditorEvent, display_map::Concealment};
use gpui::{App, Context, Entity, RetainAllImageCache, Subscription, WeakEntity, Window};
use language::Buffer;
use markdown::Markdown;
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use project::Project;
use suzuri_ink::DrawingCache;

#[derive(Default)]
pub(crate) struct OtherViews {
    hidden: Vec<Range<Anchor>>,
    covered_by: Vec<WeakEntity<Editor>>,
    watching_workspace: Option<Subscription>,
}

/// Only the covers a view laid itself. A borrowed cover must never be passed back to its owner.
#[derive(Default)]
pub struct NoteCovers(HashMap<WeakEntity<Editor>, Cover>);

impl gpui::Global for NoteCovers {}

#[derive(PartialEq)]
struct Cover {
    buffer: gpui::EntityId,
    ranges: Vec<Range<Anchor>>,
    edits: usize,
    path: Option<PathBuf>,
}

/// A preview or a quoted passage can include anything in the note, even a hidden answer.
pub fn note_is_covered(editor: &Editor, cx: &App) -> bool {
    // A preview can keep its source editor alive after its tab closes.
    // Only the covers still in use count.
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return false;
    };
    buffer_is_covered(&buffer, editor.project(), cx)
}

fn buffer_is_covered(buffer: &Entity<Buffer>, project: Option<&Entity<Project>>, cx: &App) -> bool {
    let Some(covers) = cx
        .try_global::<NoteCovers>()
        .filter(|covers| !covers.0.is_empty())
    else {
        return false;
    };
    if covers
        .0
        .values()
        .any(|cover| cover.buffer == buffer.entity_id())
    {
        return true;
    }
    let file = buffer.read(cx).file().and_then(|file| file.as_local());
    file.is_some_and(|file| path_is_covered(&file.abs_path(cx), project, cx))
}

pub(crate) fn path_is_covered(path: &Path, project: Option<&Entity<Project>>, cx: &App) -> bool {
    let Some(covers) = cx
        .try_global::<NoteCovers>()
        .filter(|covers| !covers.0.is_empty())
    else {
        return false;
    };
    let path = note_path(path, project, cx);
    covers
        .0
        .values()
        .any(|cover| cover.path.as_ref() == Some(&path))
}

impl OtherViews {
    pub(crate) fn hidden(&self) -> &[Range<Anchor>] {
        &self.hidden
    }

    pub(crate) fn keep_something_off(&self) -> bool {
        !self.hidden.is_empty()
    }
}

fn forget(view: &WeakEntity<Editor>, cx: &mut App) {
    if cx
        .try_global::<NoteCovers>()
        .is_some_and(|covers| covers.0.contains_key(view))
    {
        cx.global_mut::<NoteCovers>().0.remove(view);
    }
}

/// A clock tick, a scroll or a blinking cursor says nothing new about a cover. Only tell the
/// other views when the cover, its text or the note it belongs to has changed.
fn tell_others(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let this = cx.weak_entity();
    let ranges = page_layer::ranges_kept_by_layers(editor);
    if ranges.is_empty() && !sheet::is_laid(editor) {
        forget(&this, cx);
        return;
    }
    if let Some(workspace) = editor.workspace() {
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
            && addon.other_views.watching_workspace.is_none()
        {
            addon.other_views.watching_workspace = Some(cx.subscribe_in(
                &workspace,
                window,
                |editor, _, event, window, cx| {
                    match event {
                        workspace::Event::ItemAdded { item }
                            if item.item_id() == cx.entity_id() =>
                        {
                            page_layer::remember_note_editor(cx.weak_entity(), cx);
                            tell_others(editor, window, cx);
                        }
                        workspace::Event::ItemRemoved { item_id } if *item_id == cx.entity_id() => {
                            // A closed tab may live on in the history. It no longer
                            // has a say in which words the line can find.
                            page_layer::forget_note_editor(&cx.weak_entity(), cx);
                            forget(&cx.weak_entity(), cx);
                        }
                        _ => {}
                    }
                },
            ));
        }
        if workspace.read(cx).pane_for(&cx.entity()).is_none() {
            forget(&this, cx);
            return;
        }
    }
    let Some(buffer) = editor.buffer().read(cx).as_singleton() else {
        return;
    };
    let cover = Cover {
        buffer: buffer.entity_id(),
        ranges,
        edits: editor.buffer().read(cx).read(cx).edit_count(),
        path: path(editor, cx),
    };
    if cx
        .try_global::<NoteCovers>()
        .and_then(|covers| covers.0.get(&this))
        != Some(&cover)
    {
        cx.default_global::<NoteCovers>().0.insert(this, cover);
    }
}

pub(crate) fn take_covers(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if !editor.buffer().read(cx).is_singleton() {
        cx.observe_global::<NoteCovers>(cover_excerpts).detach();
        cx.subscribe(editor.buffer(), |editor, _, event, cx| {
            if matches!(
                event,
                multi_buffer::Event::BufferRangesUpdated { .. }
                    | multi_buffer::Event::BuffersRemoved { .. }
                    | multi_buffer::Event::FileHandleChanged(_)
                    | multi_buffer::Event::DiffHunksToggled
            ) {
                cover_excerpts(editor, cx);
            }
        })
        .detach();
        cover_excerpts(editor, cx);
        return;
    }
    let this = cx.entity();
    let views = page_layer::note_editors(cx)
        .into_iter()
        .filter(|view| {
            view != &this && is_same_note(editor, view.read(cx), cx) && is_open(view, cx)
        })
        .collect::<Vec<_>>();
    if sheet::lay_like_in(editor, &views, window, cx)
        && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
        && addon.enabled_override.is_none()
        && !is_enabled(addon, cx)
    {
        addon.enabled_override = Some(true);
    }

    cx.observe_global_in::<NoteCovers>(window, follow).detach();
    cx.observe_in(&this, window, |editor, _, window, cx| {
        tell_others(editor, window, cx);
    })
    .detach();
    cx.subscribe_in(&this, window, |editor, _, event, window, cx| {
        if matches!(
            event,
            EditorEvent::BufferEdited | EditorEvent::FileHandleChanged
        ) {
            tell_others(editor, window, cx);
            follow(editor, window, cx);
        }
    })
    .detach();
    let weak = this.downgrade();
    let here = window.window_handle().window_id();
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        let view = weak.clone();
        addon
            ._subscriptions
            .push(cx.on_window_closed(move |cx, closed| {
                if here == closed {
                    forget(&view, cx);
                    page_layer::forget_note_editor(&view, cx);
                }
            }));
    }
    cx.on_release(move |_, cx| forget(&weak, cx)).detach();
    follow(editor, window, cx);
}

fn follow(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(covers) = cx.try_global::<NoteCovers>() else {
        return;
    };
    let this = cx.entity_id();
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    // Two windows do not hear of a new name at the same moment. The answers of an exam must not
    // show in between.
    let covered_by = &addon.other_views.covered_by;
    let others = covers
        .0
        .iter()
        .filter(|(view, cover)| view.entity_id() != this && !cover.ranges.is_empty())
        .filter_map(|(view, cover)| Some((view.upgrade()?, cover)))
        .filter(|(view, _)| {
            let other = view.read(cx);
            is_same_note(editor, other, cx)
                || page_layer::ends_the_page(other) && covered_by.contains(&view.downgrade())
        })
        .collect::<Vec<_>>();
    if others.is_empty() && !addon.other_views.keep_something_off() {
        return;
    }
    let covered_by = others.iter().map(|(view, _)| view.downgrade()).collect();
    let text = editor.buffer().read(cx).snapshot(cx);
    let mut hidden = Vec::new();
    if !page_layer::ends_the_page(editor) {
        for (view, cover) in others {
            let view = view.read(cx);
            let theirs = view.buffer().read(cx).snapshot(cx);
            let ranges = cover
                .ranges
                .iter()
                .map(|range| range.start.to_offset(&theirs).0..range.end.to_offset(&theirs).0)
                .filter(|range| !range.is_empty());
            if editor.buffer().read(cx).as_singleton() == view.buffer().read(cx).as_singleton() {
                hidden.extend(ranges);
            } else {
                let (old, new) = (theirs.text(), text.text());
                if old == new {
                    hidden.extend(ranges);
                } else if let Some(first) = ranges.map(|range| range.start).min() {
                    // One window has unsaved changes. Nothing that may be covered shows.
                    let (from, _) = sheet::boundary_in(&old, first, None, &new);
                    hidden.push(from..text.len().0);
                }
            }
        }
    }
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.other_views.covered_by = covered_by;
    let offsets =
        |range: &Range<Anchor>| range.start.to_offset(&text).0..range.end.to_offset(&text).0;
    if !addon
        .other_views
        .hidden
        .iter()
        .map(offsets)
        .eq(hidden.iter().cloned())
    {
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
    reading::follow_window(editor, window, cx);
}

/// The path as the worktree knows it, following a link in the name or any of its folders.
/// Reading the worktree keeps file system calls off the drawing thread.
pub fn note_path(path: &Path, project: Option<&Entity<Project>>, cx: &App) -> PathBuf {
    let Some((tree, relative)) =
        project.and_then(|project| project.read(cx).find_worktree(path, cx))
    else {
        return path.to_owned();
    };
    let tree = tree.read(cx);
    let known = relative
        .ancestors()
        .find_map(|ancestor| {
            let target = tree.entry_for_path(ancestor)?.canonical_path.as_ref()?;
            let rest = relative.strip_prefix(ancestor).ok()?;
            Some(target.join(rest.as_std_path()))
        })
        .unwrap_or_else(|| path.to_owned());
    if tree
        .as_local()
        .is_some_and(|tree| !tree.fs_is_case_sensitive())
        && let Some(name) = known.to_str()
    {
        return PathBuf::from(name.to_lowercase());
    }
    known
}

fn path(editor: &Editor, cx: &App) -> Option<PathBuf> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
    Some(note_path(&path, editor.project(), cx))
}

fn is_same_note(editor: &Editor, other: &Editor, cx: &App) -> bool {
    let buffer = |editor: &Editor| editor.buffer().read(cx).as_singleton();
    buffer(editor) == buffer(other)
        || path(editor, cx).is_some_and(|own| Some(own) == path(other, cx))
}

/// The pictures and diagrams that another view of the same note shows. A new view has them at once:
/// loaded again, they would take their height after the first frame and move the page.
pub(crate) struct Drawn {
    pub(crate) images: Entity<RetainAllImageCache>,
    pub(crate) drawings: Entity<DrawingCache>,
    /// The diagrams are in these, by their source.
    pub(crate) blocks: HashMap<String, Entity<Markdown>>,
}

impl Drawn {
    /// For an editor that is being made.
    pub(crate) fn elsewhere(editor: &Editor, cx: &mut Context<Editor>) -> Option<Self> {
        let this = cx.entity();
        let view = page_layer::note_editors(cx)
            .into_iter()
            .find(|view| view != &this && is_same_note(editor, view.read(cx), cx))?;
        let addon = view.read(cx).addon::<LivePreviewAddon>()?;
        let blocks = addon.markdown_blocks.values();
        let blocks = blocks
            .filter(|(source, _, _)| diagram_tab::mermaid_diagram_source(source).is_some())
            .map(|(source, block, _)| (source.clone(), block.clone()))
            .collect();
        let images = addon.image_cache.clone();
        let drawings = addon.drawing_cache.clone();
        Some(Self {
            images,
            drawings: DrawingCache::with_those_of(&drawings, cx),
            blocks,
        })
    }
}

fn is_open(view: &Entity<Editor>, cx: &App) -> bool {
    view.read(cx)
        .workspace()
        .is_some_and(|workspace| workspace.read(cx).pane_for(view).is_some())
}

/// A list of results can quote several notes and can gain excerpts as a search goes on.
/// Leave the other notes visible. An excerpt of a covered one can be the answer itself.
fn cover_excerpts(editor: &mut Editor, cx: &mut Context<Editor>) {
    if !cx.has_global::<NoteCovers>() {
        return;
    }
    let text = editor.buffer().read(cx);
    let snapshot = text.read(cx);
    let mut hidden = text
        .all_buffers_iter()
        .filter(|buffer| buffer_is_covered(buffer, editor.project(), cx))
        .filter_map(|buffer| snapshot.range_for_buffer(buffer.read(cx).remote_id()))
        .filter(|range| !range.is_empty())
        .collect::<Vec<_>>();
    hidden.sort_by_key(|range| range.start);
    let ranges = hidden
        .into_iter()
        .map(|range| Concealment {
            range: snapshot.anchor_before(range.start)..snapshot.anchor_after(range.end),
            placeholder: hidden_placeholder(),
            content_key: 0,
        })
        .collect();
    drop(snapshot);
    struct CoveredExcerpts;
    editor.set_concealments(TypeId::of::<CoveredExcerpts>(), ranges, cx);
}
