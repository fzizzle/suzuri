//! What of a note the student keeps covered now. [`lay_cover`] is the only way to say so, and whoever
//! shows a note's words asks here.
//!
//! A reader with a view gets what that view shows. A reader without one gets only what every open
//! view shows.

use std::{ops::Range, path::Path};

use crate::{
    LivePreviewAddon,
    other_views::{NoteKey, note_path},
    page_layer, sheet,
};
use collections::{HashMap, HashSet};
use editor::Editor;
use gpui::{App, Context, Entity, EntityId, Window};
use language::{Buffer, BufferSnapshot};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use project::{Project, project_search::LeftOut, study_file_for};

/// What covers a note. One of each lies on a view at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverOf {
    /// It lies on its own view only. The other covers reach every view of the note.
    Sheet,
    Exam,
    /// "Cover this step".
    Paper,
    GoodNight,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cover {
    Parts {
        off_page: Vec<Range<Anchor>>,
        /// These keep their place on the page, and who covers them draws over it.
        drawn_over: Vec<Range<Anchor>>,
    },
    /// The whole window, whatever is on it. What quotes the note elsewhere stays as it is.
    All,
}

impl Cover {
    /// `None` when nothing is covered.
    pub fn parts(off_page: Vec<Range<Anchor>>, drawn_over: Vec<Range<Anchor>>) -> Option<Self> {
        (!off_page.is_empty() || !drawn_over.is_empty()).then_some(Self::Parts {
            off_page,
            drawn_over,
        })
    }

    fn off_page(&self) -> &[Range<Anchor>] {
        match self {
            Self::Parts { off_page, .. } => off_page,
            Self::All => &[],
        }
    }

    fn ranges(&self) -> impl Iterator<Item = &Range<Anchor>> {
        let drawn_over = match self {
            Self::Parts { drawn_over, .. } => drawn_over.as_slice(),
            Self::All => &[],
        };
        self.off_page().iter().chain(drawn_over)
    }
}

/// What is covered in one view.
#[derive(Default)]
pub(crate) struct Covers {
    laid: Vec<(CoverOf, Cover)>,
    /// Off the page here because another view of the note covers it.
    from_others: Vec<Range<Anchor>>,
}

impl Covers {
    pub(crate) fn off_page(&self) -> impl Iterator<Item = &Range<Anchor>> {
        let laid = self.laid.iter().flat_map(|(_, cover)| cover.off_page());
        laid.chain(&self.from_others)
    }

    pub(crate) fn from_others(&self) -> &[Range<Anchor>] {
        &self.from_others
    }

    fn ranges(&self) -> impl Iterator<Item = &Range<Anchor>> {
        self.besides_sheet()
            .chain(self.laid_by(CoverOf::Sheet).flat_map(Cover::ranges))
    }

    fn besides_sheet(&self) -> impl Iterator<Item = &Range<Anchor>> {
        let others = self.laid.iter().filter(|(by, _)| *by != CoverOf::Sheet);
        let others = others.flat_map(|(_, cover)| cover.ranges());
        others.chain(&self.from_others)
    }

    fn laid_by(&self, by: CoverOf) -> impl Iterator<Item = &Cover> {
        let laid = self.laid.iter().filter(move |(other, _)| *other == by);
        laid.map(|(_, cover)| cover)
    }
}

fn covers(editor: &Editor) -> Option<&Covers> {
    Some(&editor.addon::<LivePreviewAddon>()?.covers)
}

/// Lays a cover on the note in place of the one that `by` had, or lifts it with `None`. The text,
/// its folds and what is saved stay as they are. A sheet is put aside when another cover takes
/// something off the page. See [`crate::lay_sheet_again`].
pub fn lay_cover(
    editor: &mut Editor,
    by: CoverOf,
    cover: Option<Cover>,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    let off_page = |editor: &Editor| -> Vec<_> {
        let covers = covers(editor).into_iter();
        covers.flat_map(Covers::off_page).cloned().collect()
    };
    let before = off_page(editor);
    if !put(editor, by, cover, cx) {
        return;
    }
    if off_page(editor) != before {
        page_layer::off_page_changed(editor, window, cx);
    }
    cx.notify();
}

/// [`lay_cover`] without drawing the page anew. Returns whether that changed something.
pub(crate) fn put(
    editor: &mut Editor,
    by: CoverOf,
    cover: Option<Cover>,
    cx: &mut Context<Editor>,
) -> bool {
    // What draws the body of a callout is not a note.
    let Some(addon) = editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| addon.callout.is_none())
    else {
        return false;
    };
    let laid = &mut addon.covers.laid;
    if laid.iter().find(|(other, _)| *other == by).map(|it| &it.1) == cover.as_ref() {
        return false;
    }
    laid.retain(|(other, _)| *other != by);
    laid.extend(cover.map(|cover| (by, cover)));
    limit_editor(editor, cx);
    // Whoever lays a cover can be in the middle of an update of the workspace.
    let this = cx.weak_entity();
    cx.defer(move |cx| {
        this.update(cx, |editor, cx| tell(editor, cx)).ok();
    });
    true
}

/// What other views of the note cover, which is off this page too.
pub(crate) fn borrow(
    editor: &mut Editor,
    ranges: Vec<Range<Anchor>>,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.covers.from_others = ranges;
    }
    limit_editor(editor, cx);
    page_layer::off_page_changed(editor, window, cx);
}

/// What the editor does itself, such as copying, keeps to its own list.
fn limit_editor(editor: &mut Editor, cx: &mut Context<Editor>) {
    let ranges = covers(editor).into_iter().flat_map(Covers::ranges);
    let ranges = ranges.cloned().collect();
    editor.set_covered(ranges, cx);
}

/// What each open view covers itself. A borrowed cover must never be passed back to its owner. No
/// editor is needed to read it, so it can be asked while one is in an update.
#[derive(Default)]
pub struct NoteCovers(HashMap<EntityId, Told>);

impl gpui::Global for NoteCovers {}

pub(crate) struct Told {
    pub(crate) note: NoteKey,
    laid: Vec<(CoverOf, Cover)>,
    /// The text that the covers lie on.
    pub(crate) text: MultiBufferSnapshot,
}

impl Told {
    /// What is covered in the other views too.
    pub(crate) fn lent(&self) -> impl Iterator<Item = &Range<Anchor>> {
        let lent = self.laid.iter().filter(|(by, _)| *by != CoverOf::Sheet);
        lent.flat_map(|(_, cover)| cover.ranges())
    }

    /// The same in the text of another view.
    pub(crate) fn lent_to(&self, text: &MultiBufferSnapshot) -> Vec<Range<Anchor>> {
        let is_same_buffer = |other: &BufferSnapshot| {
            let buffer = text.as_singleton();
            buffer.is_some_and(|buffer| buffer.remote_id() == other.remote_id())
        };
        if self.text.as_singleton().is_some_and(is_same_buffer) {
            let here = |anchor| {
                let (anchor, _) = self.text.anchor_to_buffer_anchor(anchor)?;
                text.anchor_in_buffer(anchor)
            };
            let ranges = self.lent();
            let ranges = ranges.filter_map(|range| Some(here(range.start)?..here(range.end)?));
            return ranges
                .filter(|range| range.start.cmp(&range.end, text).is_lt())
                .collect();
        }
        let offsets = |range: &Range<Anchor>| {
            range.start.to_offset(&self.text).0..range.end.to_offset(&self.text).0
        };
        let ranges = self.lent().map(offsets).filter(|range| !range.is_empty());
        let mut ranges = ranges.collect::<Vec<_>>();
        let (old, new) = (self.text.text(), text.text());
        if old != new && !ranges.is_empty() {
            // An older version, or a window with unsaved changes.
            ranges = carried(&old, &ranges, &new);
        }
        let ranges = ranges.into_iter().map(|range| {
            text.anchor_before(MultiBufferOffset(range.start))
                ..text.anchor_after(MultiBufferOffset(range.end))
        });
        ranges.collect()
    }

    pub(crate) fn has_exam(&self) -> bool {
        self.laid.iter().any(|(by, _)| *by == CoverOf::Exam)
    }
}

/// The lines of `new` that stand for what is covered in `old`. A line that is in both is known by
/// its words, wherever it stands now. What was changed beside a covered line is covered too.
pub(crate) fn carried(old: &str, covered: &[Range<usize>], new: &str) -> Vec<Range<usize>> {
    let row_of = |at: usize| old[..at].matches('\n').count();
    let rows = covered
        .iter()
        .map(|range| row_of(range.start)..row_of(range.end - 1) + 1)
        .collect::<Vec<_>>();
    let was_covered = |row: usize| rows.iter().any(|rows| rows.contains(&row));
    let (mut hidden, mut shown) = (HashSet::default(), HashSet::default());
    for (row, line) in old.split('\n').enumerate() {
        let lines = if was_covered(row) {
            &mut hidden
        } else {
            &mut shown
        };
        lines.insert(line.trim());
    }

    let edits = language::line_diff(&format!("{old}\n"), &format!("{new}\n"));
    let is_covered = |row: usize| {
        let mut moved = 0;
        for (was, is) in &edits {
            let (was, is) = (
                was.start as usize..was.end as usize,
                is.start as usize..is.end as usize,
            );
            if is.contains(&row) {
                return (was.start.saturating_sub(1)..was.end + 1).any(was_covered);
            }
            if is.start > row {
                break;
            }
            moved = is.end as isize - was.end as isize;
        }
        was_covered((row as isize - moved) as usize)
    };
    let mut from = 0;
    let mut ranges = Vec::<Range<usize>>::new();
    for (row, line) in new.split('\n').enumerate() {
        let to = (from + line.len() + 1).min(new.len());
        let words = line.trim();
        let was_hidden = hidden.contains(words);
        let is_known = sheet::is_telling(words) && was_hidden != shown.contains(words);
        let hides = if is_known {
            was_hidden
        } else {
            is_covered(row)
        };
        if hides {
            match ranges.last_mut().filter(|last| last.end == from) {
                Some(last) => last.end = to,
                None => ranges.push(from..to),
            }
        }
        from = to;
    }
    ranges
}

/// Tells the other views and all that reads the note without one. Call it when the text or the name
/// of the note has changed. A cover that is laid tells of itself.
pub(crate) fn tell(editor: &Editor, cx: &mut Context<Editor>) {
    let this = cx.entity_id();
    let is_closed = editor
        .workspace()
        .is_some_and(|workspace| workspace.read(cx).pane_for(&cx.entity()).is_none());
    let laid = covers(editor).map_or(&[][..], |covers| &covers.laid);
    if laid.is_empty() || is_closed {
        return forget(this, cx);
    }
    let note = NoteKey::of(editor, cx);
    let text = editor.buffer().read(cx).snapshot(cx);
    let is_told = covers_told(cx).any(|(view, told)| {
        *view == this
            && told.laid == laid
            && told.note == note
            && told.text.edit_count() == text.edit_count()
    });
    if !is_told {
        let laid = laid.to_vec();
        let told = Told { note, laid, text };
        cx.default_global::<NoteCovers>().0.insert(this, told);
    }
}

/// A closed view has no say any more, also when something still holds its editor.
pub(crate) fn forget(view: EntityId, cx: &mut App) {
    if covers_told(cx).any(|(other, _)| *other == view) {
        cx.global_mut::<NoteCovers>().0.remove(&view);
    }
}

pub(crate) fn covers_told(cx: &App) -> impl Iterator<Item = (&EntityId, &Told)> {
    let covers = cx.try_global::<NoteCovers>();
    covers.into_iter().flat_map(|covers| covers.0.iter())
}

/// A preview or a quoted passage can include anything in the note, even a hidden answer.
pub fn note_is_covered(editor: &Editor, cx: &App) -> bool {
    is_covered(&note_of(editor, cx), cx)
}

/// The note whose covers `editor` takes over. For an older version that is the note itself.
pub(crate) fn note_of(editor: &Editor, cx: &App) -> NoteKey {
    let addon = editor.addon::<LivePreviewAddon>();
    match addon.and_then(|addon| addon.version_of.as_deref()) {
        Some(note) => NoteKey::of_file(note_path(note, editor.project(), cx)),
        None => NoteKey::of(editor, cx),
    }
}

pub(crate) fn path_is_covered(path: &Path, project: Option<&Entity<Project>>, cx: &App) -> bool {
    is_covered(&NoteKey::of_file(note_path(path, project, cx)), cx)
}

pub(crate) fn is_covered(note: &NoteKey, cx: &App) -> bool {
    covered_notes(cx).any(|told| told.note.is_same(note, cx))
}

/// Good Night covers a window and no note.
fn covered_notes(cx: &App) -> impl Iterator<Item = &Told> {
    let told = covers_told(cx).map(|(_, told)| told);
    told.filter(|told| {
        let mut ranges = told.laid.iter().flat_map(|(_, cover)| cover.ranges());
        ranges.next().is_some()
    })
}

/// Whether `text` is of a covered note, or is the list of names beside one, which has its words.
pub fn text_is_covered(text: &Entity<Buffer>, cx: &App) -> bool {
    let text = NoteKey::of_text(Some(text.clone()), cx);
    let file = text.file(cx);
    covered_notes(cx).any(|told| {
        let names = || study_file_for(&told.note.file(cx)?);
        told.note.is_same(&text, cx) || file.is_some() && names() == file
    })
}

/// The search in all files knows no covers. It asks this.
pub(crate) fn init(cx: &mut App) {
    cx.set_global(LeftOut {
        contains: text_is_covered,
        count: |project, cx| {
            let project = project.read(cx);
            let mut notes = Vec::<&NoteKey>::new();
            for told in covered_notes(cx) {
                let text = told.text.as_singleton().map(|text| text.remote_id());
                let is_here = text.is_some_and(|it| project.buffer_for_id(it, cx).is_some())
                    || told
                        .note
                        .file(cx)
                        .is_some_and(|file| project.find_worktree(&file, cx).is_some());
                if is_here && !notes.iter().any(|note| note.is_same(&told.note, cx)) {
                    notes.push(&told.note);
                }
            }
            notes.len()
        },
    });
}

/// Whether something else than its sheet keeps a part of the note from the reader in this view.
pub fn is_partly_off_page(editor: &Editor) -> bool {
    covers(editor).is_some_and(|covers| {
        !covers.from_others.is_empty() || covers.laid.iter().any(|(by, _)| *by != CoverOf::Sheet)
    })
}

/// Whether the page is dark, as after Good Night.
pub fn is_wholly_off_page(editor: &Editor) -> bool {
    covers(editor).is_some_and(|covers| covers.laid.iter().any(|(_, cover)| *cover == Cover::All))
}

/// Which parts of the note something else than its sheet keeps from the reader in this view. For
/// the sheet see [`crate::covered_from`].
pub fn ranges_kept_from_view(editor: &Editor) -> Vec<Range<Anchor>> {
    let covers = covers(editor).into_iter();
    covers.flat_map(Covers::besides_sheet).cloned().collect()
}

/// The sheet as it lies now, down to the end of the note.
pub(crate) fn put_sheet(editor: &mut Editor, cx: &mut Context<Editor>) {
    let from = sheet::covered_from(editor, cx);
    let text = editor.buffer().read(cx).snapshot(cx);
    let range = from.map(|from| text.anchor_after(from)..text.anchor_after(text.len()));
    let cover = Cover::parts(Vec::new(), range.into_iter().collect());
    put(editor, CoverOf::Sheet, cover, cx);
}
