//! A new view takes a sheet of its own. Paper and exams, on the other hand, move together
//! in all views, including ones already open when the reader starts an exam.

use std::{
    any::TypeId,
    ops::Range,
    path::{Path, PathBuf},
};

use crate::{LivePreviewAddon, folds::hidden_placeholder, is_enabled, page_layer, reading, sheet};
use collections::HashMap;
use editor::{Editor, EditorEvent, display_map::Concealment};
use gpui::{App, Context, Entity, RetainAllImageCache, Subscription, WeakEntity, Window};
use language::Buffer;
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use project::{File, Project, Worktree};
use suzuri_ink::DrawingCache;
use util::rel_path::RelPath;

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
    note: NoteKey,
    ranges: Vec<Range<Anchor>>,
    edits: usize,
    /// Good Night lies on all of the page. What quotes the note stays as it is.
    is_whole: bool,
}

/// Which note it is, whichever name, window or copy of the text it is open in. It can be kept: a
/// closed note is found again by its file.
#[derive(Clone, PartialEq)]
pub struct NoteKey {
    /// A note read through a link is identified by its captured file.
    text: Option<WeakEntity<Buffer>>,
    /// The last one that was known. None as long as the note was never saved.
    file: Option<PathBuf>,
}

impl NoteKey {
    pub fn of(editor: &Editor, cx: &App) -> Self {
        Self::of_text(editor.buffer().read(cx).as_singleton(), cx)
    }

    fn of_text(text: Option<Entity<Buffer>>, cx: &App) -> Self {
        let buffer = text.as_ref().map(|text| text.read(cx));
        let target = buffer.and_then(|buffer| buffer.read_link_target.as_deref());
        Self {
            file: buffer.and_then(|buffer| file_of(buffer, target, cx)),
            text: text
                .as_ref()
                .filter(|_| target.is_none())
                .map(Entity::downgrade),
        }
    }

    /// A link identifies the file that supplied the text when this key was made.
    pub fn file(&self, cx: &App) -> Option<PathBuf> {
        match self.text.as_ref().and_then(WeakEntity::upgrade) {
            Some(text) => file_of(text.read(cx), None, cx),
            None => self.file.clone(),
        }
    }

    pub fn is_same(&self, other: &Self, cx: &App) -> bool {
        self.text.is_some() && self.text == other.text
            || self
                .file(cx)
                .is_some_and(|file| Some(file) == other.file(cx))
    }
}

fn file_of(buffer: &Buffer, target: Option<&Path>, cx: &App) -> Option<PathBuf> {
    let file = File::from_dyn(buffer.file()).filter(|file| file.is_local)?;
    let tree = file.worktree.read(cx);
    let path = target.map_or_else(|| tree.absolutize(&file.path), Path::to_owned);
    Some(fold_case(tree, path))
}

/// A preview or a quoted passage can include anything in the note, even a hidden answer. A preview
/// can keep its source editor alive after its tab closes, so only the covers still in use count.
pub fn note_is_covered(editor: &Editor, cx: &App) -> bool {
    is_covered(&NoteKey::of(editor, cx), cx)
}

pub(crate) fn path_is_covered(path: &Path, project: Option<&Entity<Project>>, cx: &App) -> bool {
    let note = NoteKey {
        text: None,
        file: Some(note_path(path, project, cx)),
    };
    is_covered(&note, cx)
}

fn is_covered(note: &NoteKey, cx: &App) -> bool {
    let covers = cx.try_global::<NoteCovers>().into_iter();
    let mut covers = covers.flat_map(|covers| covers.0.values());
    covers.any(|cover| !cover.is_whole && cover.note.is_same(note, cx))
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
    let is_whole = ranges.is_empty() && !sheet::is_laid(editor);
    if is_whole && !page_layer::is_wholly_off_page(editor) {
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
    let cover = Cover {
        note: NoteKey::of(editor, cx),
        ranges,
        edits: editor.buffer().read(cx).read(cx).edit_count(),
        is_whole,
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
pub fn note_path(path: &Path, project: Option<&Entity<Project>>, cx: &App) -> PathBuf {
    match project.and_then(|project| project.read(cx).find_worktree(path, cx)) {
        Some((tree, relative)) => file_behind(tree.read(cx), &relative, path.to_owned()),
        None => path.to_owned(),
    }
}

/// Reading the worktree keeps file system calls off the drawing thread. A link that leads nowhere
/// any more is a name of its own.
fn file_behind(tree: &Worktree, relative: &RelPath, path: PathBuf) -> PathBuf {
    let known = relative
        .ancestors()
        .find_map(|ancestor| {
            let target = tree.entry_for_path(ancestor)?.canonical_path.as_ref()?;
            let rest = relative.strip_prefix(ancestor).ok()?;
            // `join` with nothing puts a slash at the end, and what is kept goes by the name as text.
            let rest = rest.as_std_path().components();
            Some(target.components().chain(rest).collect())
        })
        .unwrap_or(path);
    fold_case(tree, known)
}

fn fold_case(tree: &Worktree, known: PathBuf) -> PathBuf {
    if tree
        .as_local()
        .is_some_and(|tree| !tree.fs_is_case_sensitive())
        && let Some(name) = known.to_str()
    {
        return PathBuf::from(name.to_lowercase());
    }
    known
}

/// Whether two editors show the same note, see [`NoteKey`].
pub fn is_same_note(editor: &Editor, other: &Editor, cx: &App) -> bool {
    NoteKey::of(editor, cx).is_same(&NoteKey::of(other, cx), cx)
}

/// The pictures and drawings that another view of the same note shows. A new view has them at once:
/// loaded again, they would take their height after the first frame and move the page.
pub(crate) struct Drawn {
    pub(crate) images: Entity<RetainAllImageCache>,
    pub(crate) drawings: Entity<DrawingCache>,
}

impl Drawn {
    /// For an editor that is being made.
    pub(crate) fn elsewhere(editor: &Editor, cx: &mut Context<Editor>) -> Option<Self> {
        let this = cx.entity();
        let view = page_layer::note_editors(cx)
            .into_iter()
            .find(|view| view != &this && is_same_note(editor, view.read(cx), cx))?;
        let addon = view.read(cx).addon::<LivePreviewAddon>()?;
        let images = addon.image_cache.clone();
        let drawings = addon.drawing_cache.clone();
        Some(Self {
            images,
            drawings: DrawingCache::with_those_of(&drawings, cx),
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
        .filter(|buffer| is_covered(&NoteKey::of_text(Some((*buffer).clone()), cx), cx))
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
