//! A new view takes a sheet of its own. Paper and exams, on the other hand, move together
//! in all views, including ones already open when the reader starts an exam.

use std::{
    any::TypeId,
    ops::Range,
    path::{Path, PathBuf},
};

use crate::{
    LivePreviewAddon,
    covered::{self, NoteCovers, text_is_covered},
    folds::hidden_placeholder,
    is_enabled, page_layer, reading, sheet,
};
use editor::{Editor, EditorEvent, display_map::Concealment};
use gpui::{App, Context, Entity, EntityId, RetainAllImageCache, Subscription, WeakEntity, Window};
use language::Buffer;
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use project::{File, Project, Worktree};
use suzuri_ink::DrawingCache;

#[derive(Default)]
pub(crate) struct OtherViews {
    covered_by: Vec<EntityId>,
    watching_workspace: Option<Subscription>,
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
    /// Keep the exact name for disk access, folding only the key used for comparison.
    pub fn path_key(path: PathBuf, case_sensitive: bool) -> PathBuf {
        if !case_sensitive && let Some(name) = path.to_str() {
            return PathBuf::from(name.to_lowercase());
        }
        path
    }

    pub fn of(editor: &Editor, cx: &App) -> Self {
        Self::of_text(editor.buffer().read(cx).as_singleton(), cx)
    }

    pub(crate) fn of_text(text: Option<Entity<Buffer>>, cx: &App) -> Self {
        let is_link = |text: &Entity<Buffer>| text.read(cx).read_link_target.is_some();
        let is_link = text.as_ref().is_some_and(is_link);
        let mut note = Self::of_open(text, cx);
        note.text = note.text.filter(|_| !is_link);
        note
    }

    /// For as long as the text is open. It goes along when a link in its path leads elsewhere.
    pub(crate) fn of_open(text: Option<Entity<Buffer>>, cx: &App) -> Self {
        Self {
            file: text.as_ref().and_then(|text| file_of(text.read(cx), cx)),
            text: text.as_ref().map(Entity::downgrade),
        }
    }

    pub(crate) fn of_file(file: PathBuf) -> Self {
        Self {
            text: None,
            file: Some(file),
        }
    }

    /// A link identifies the file that supplied the text when this key was made.
    pub fn file(&self, cx: &App) -> Option<PathBuf> {
        match self.text.as_ref().and_then(WeakEntity::upgrade) {
            Some(text) => file_of(text.read(cx), cx),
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

fn file_of(buffer: &Buffer, cx: &App) -> Option<PathBuf> {
    let file = File::from_dyn(buffer.file())?;
    Some(fold_case(file.worktree.read(cx), buffer.file_read(cx)?))
}

/// A closed tab may live on in the history. It no longer has a say in which words the line can
/// find, nor in what is covered.
fn watch_workspace(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(workspace) = editor.workspace() else {
        return;
    };
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if addon.other_views.watching_workspace.is_some() {
        return;
    }
    addon.other_views.watching_workspace =
        Some(
            cx.subscribe_in(&workspace, window, |editor, _, event, _, cx| match event {
                workspace::Event::ItemAdded { item } if item.item_id() == cx.entity_id() => {
                    page_layer::remember_note_editor(cx.weak_entity(), cx);
                    covered::tell(editor, cx);
                }
                workspace::Event::ItemRemoved { item_id } if *item_id == cx.entity_id() => {
                    page_layer::forget_note_editor(&cx.weak_entity(), cx);
                    covered::forget(*item_id, cx);
                }
                _ => {}
            }),
        );
    covered::tell(editor, cx);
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
        watch_workspace(editor, window, cx);
    })
    .detach();
    cx.subscribe_in(&this, window, |editor, _, event, window, cx| {
        if matches!(
            event,
            EditorEvent::BufferEdited | EditorEvent::FileHandleChanged
        ) {
            covered::tell(editor, cx);
            follow(editor, window, cx);
        }
    })
    .detach();
    let id = this.entity_id();
    let here = window.window_handle().window_id();
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        let view = this.downgrade();
        addon
            ._subscriptions
            .push(cx.on_window_closed(move |cx, closed| {
                if here == closed {
                    covered::forget(id, cx);
                    page_layer::forget_note_editor(&view, cx);
                }
            }));
    }
    cx.on_release(move |_, cx| covered::forget(id, cx)).detach();
    follow(editor, window, cx);
}

/// Takes off this page what is covered in the other views of the note.
pub(crate) fn follow(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let this = cx.entity_id();
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    if let Some(note) = covered::older_version_of(editor, cx) {
        let text = editor.buffer().read(cx).snapshot(cx);
        let all = || text.anchor_before(MultiBufferOffset(0))..text.anchor_after(text.len());
        let hidden = covered::is_covered(note, cx).then(all);
        return take_off(editor, hidden.into_iter().collect(), &text, window, cx);
    }
    let note = NoteKey::of(editor, cx);
    // Two windows do not hear of a new name at the same moment. The answers of an exam must not
    // show in between.
    let covered_by = &addon.other_views.covered_by;
    let others = covered::covers_told(cx)
        .filter(|(view, told)| **view != this && told.lent().next().is_some())
        .filter(|(view, told)| {
            note.is_same(&told.note, cx) || told.has_exam() && covered_by.contains(view)
        })
        .collect::<Vec<_>>();
    if others.is_empty() && addon.covers.from_others().is_empty() {
        return;
    }
    let covered_by = others.iter().map(|(view, _)| **view).collect();
    let text = editor.buffer().read(cx).snapshot(cx);
    let mut hidden = Vec::new();
    if !page_layer::ends_the_page(editor) {
        for (_, told) in others {
            hidden.extend(told.lent_to(&text));
        }
    }
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.other_views.covered_by = covered_by;
    take_off(editor, hidden, &text, window, cx);
}

fn take_off(
    editor: &mut Editor,
    hidden: Vec<Range<Anchor>>,
    text: &MultiBufferSnapshot,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let offsets =
        |range: &Range<Anchor>| range.start.to_offset(text).0..range.end.to_offset(text).0;
    let before = addon.covers.from_others().iter().map(offsets);
    if !before.eq(hidden.iter().map(offsets)) {
        covered::borrow(editor, hidden, window, cx);
        sheet::lay_sheet_again(editor, window, cx);
    }
    reading::follow_window(editor, window, cx);
}

/// The path as the worktree knows it, following a link in the name or any of its folders.
pub fn note_path(path: &Path, project: Option<&Entity<Project>>, cx: &App) -> PathBuf {
    match project.and_then(|project| project.read(cx).find_worktree(path, cx)) {
        Some((tree, relative)) => {
            let tree = tree.read(cx);
            fold_case(tree, project::file_behind(tree, &relative))
        }
        None => path.to_owned(),
    }
}

fn fold_case(tree: &Worktree, known: PathBuf) -> PathBuf {
    NoteKey::path_key(
        known,
        tree.as_local()
            .is_none_or(|tree| tree.fs_is_case_sensitive()),
    )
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
    let snapshot = text.snapshot(cx);
    // Each excerpt on its own: a fold does not go over what stands between two of them.
    let mut hidden = text
        .all_buffers_iter()
        .filter(|buffer| text_is_covered(buffer, cx))
        .flat_map(|buffer| snapshot.excerpts_for_buffer(buffer.read(cx).remote_id()))
        .filter_map(|excerpt| snapshot.anchor_range_in_buffer(excerpt.context))
        .map(|range| range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot))
        .filter(|range| !range.is_empty())
        .collect::<Vec<_>>();
    hidden.sort_by_key(|range| range.start);
    let hidden = hidden
        .into_iter()
        .map(|range| snapshot.anchor_before(range.start)..snapshot.anchor_after(range.end))
        .collect::<Vec<_>>();
    let ranges = hidden
        .iter()
        .map(|range| Concealment {
            range: range.clone(),
            placeholder: hidden_placeholder(),
            content_key: 0,
        })
        .collect();
    // Nothing is copied or replaced there either.
    editor.set_covered(hidden, cx);
    struct CoveredExcerpts;
    editor.set_concealments(TypeId::of::<CoveredExcerpts>(), ranges, cx);
}
