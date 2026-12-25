//! What came into an open note from somewhere else, until it was read. It only says so: how a
//! change comes into a note and what is kept of it is decided elsewhere. `strokes` draws it.

use std::{
    ops::Range,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use collections::HashSet;
use editor::Editor;
use git::blame::Blame;
use gpui::{App, AppContext as _, Context, Entity, Task, WeakEntity};
use language::Buffer;
use markdown_live_preview::{
    LayerOwner, has_page_layer, note_editors, reading::is_reading, set_page_layer,
};
use project::Project;
use suzuri_kept::{KeptVersions, Unread, join};
use text::{Anchor, BufferSnapshot, ToOffset as _, ToPoint as _};
use util::ResultExt as _;

use super::strokes::Strokes;

/// Of more paragraphs than one in so many nothing is said: the note was written anew.
const ONE_IN: usize = 3;
/// What comes in right beside something else so soon after it belongs to it.
const TOGETHER: Duration = Duration::from_secs(10 * 60);
/// Git brings the text first, and then says whose it is.
const GIT_IS_DONE: Duration = Duration::from_millis(500);

pub(super) struct Arrivals {
    buffer: WeakEntity<Buffer>,
    note: Option<PathBuf>,
    marks: Vec<Mark>,
    fresh: Vec<Fresh>,
    next_id: usize,
    saving: Option<Task<()>>,
    dating: Option<Task<()>>,
}

/// One or more paragraphs in a row that came in together.
#[derive(Clone)]
pub(super) struct Mark {
    pub id: usize,
    pub range: Range<Anchor>,
    /// When it was written. `None` until that is known.
    pub written: Option<SystemTime>,
    /// `None` when it was there before the note was opened.
    pub came: Option<Instant>,
    pub read: Option<Instant>,
    /// It came together with so much else that nothing is drawn.
    pub is_quiet: bool,
}

/// Paragraphs that were not there in any form, and fade in.
#[derive(Clone)]
pub(super) struct Fresh {
    pub range: Range<Anchor>,
    pub came: Instant,
}

/// What came in, and where it came from.
pub(super) struct Coming {
    /// The paragraphs that the page did not have.
    pub paragraphs: Vec<String>,
    /// The time of the file.
    pub written: Option<SystemTime>,
    pub project: Option<Entity<Project>>,
}

/// From the first to the last of its signs, also when the text of it was exchanged.
pub(super) fn offsets(range: &Range<Anchor>, text: &BufferSnapshot) -> Range<usize> {
    let (start, end) = (range.start.to_offset(text), range.end.to_offset(text));
    start.min(end)..start.max(end)
}

fn touches(one: &Range<usize>, other: &Range<usize>) -> bool {
    one.start <= other.end && other.start <= one.end
}

pub(super) fn anchors(range: Range<usize>, text: &BufferSnapshot) -> Range<Anchor> {
    text.anchor_after(range.start)..text.anchor_before(range.end)
}

/// The pages of a note, in every window.
pub(super) fn editors_of(note: &WeakEntity<Buffer>, cx: &App) -> Vec<Entity<Editor>> {
    let mut editors = note_editors(cx);
    editors.retain(|editor| {
        let buffer = editor.read(cx).buffer().read(cx).as_singleton();
        buffer.is_some_and(|buffer| buffer.downgrade() == *note)
    });
    editors
}

impl Arrivals {
    pub(super) fn new(buffer: &Entity<Buffer>, note: Option<PathBuf>) -> Self {
        Self {
            buffer: buffer.downgrade(),
            note,
            marks: Vec::new(),
            fresh: Vec::new(),
            next_id: 0,
            saving: None,
            dating: None,
        }
    }

    pub(super) fn note_moved(&mut self, note: Option<PathBuf>) {
        self.note = note;
    }

    pub(super) fn marks(&self) -> &[Mark] {
        &self.marks
    }

    pub(super) fn fresh(&self) -> &[Fresh] {
        &self.fresh
    }

    pub(super) fn text(&self, cx: &App) -> Option<BufferSnapshot> {
        Some(self.buffer.upgrade()?.read(cx).text_snapshot())
    }

    /// The page has it now.
    pub(super) fn take_in(&mut self, coming: Coming, cx: &mut Context<Self>) {
        let Some(text) = self.text(cx) else {
            return;
        };
        let now = cx.background_executor().now();
        // What came with a note written anew says nothing. The savings right after it belong to
        // it. Later it is forgotten, and what comes then is judged without it.
        self.marks.retain(|mark| {
            let came = mark.came.map(|came| now.saturating_duration_since(came));
            mark.read.is_none() && (!mark.is_quiet || came.is_some_and(|ago| ago < TOGETHER))
        });
        let content = text.text();
        let places = join::places_on_page(&content);
        let new = coming.paragraphs.iter().collect::<HashSet<_>>();
        let is_new = |place: &Range<usize>| {
            let paragraph = content.get(place.clone());
            paragraph.is_some_and(|paragraph| new.contains(&paragraph.to_string()))
        };
        let mut runs: Vec<Range<usize>> = Vec::new();
        for (index, place) in places.iter().enumerate() {
            if !is_new(place) {
                continue;
            }
            // Written once more, as by an agent that is still at it.
            if let Some(mark) = self
                .marks
                .iter_mut()
                .find(|mark| touches(&offsets(&mark.range, &text), place))
            {
                let known = offsets(&mark.range, &text);
                let whole = known.start.min(place.start)..known.end.max(place.end);
                mark.range = anchors(whole, &text);
                mark.written = None;
                continue;
            }
            match runs.last_mut() {
                Some(run) if run.end == index => run.end += 1,
                _ => runs.push(index..index + 1),
            }
        }
        for run in runs {
            let (Some(first), Some(last)) = (places.get(run.start), places.get(run.end - 1)) else {
                continue;
            };
            let whole = first.start..last.end;
            self.fresh.push(Fresh {
                range: anchors(whole.clone(), &text),
                came: now,
            });
            let beside = [
                run.start.checked_sub(1).and_then(|index| places.get(index)),
                places.get(run.end),
            ];
            let neighbor = self.marks.iter_mut().find(|mark| {
                let known = offsets(&mark.range, &text);
                let is_beside = beside.iter().flatten().any(|place| touches(&known, place));
                let came = mark.came.map(|came| now.saturating_duration_since(came));
                is_beside && came.is_some_and(|ago| ago < TOGETHER)
            });
            if let Some(mark) = neighbor {
                let known = offsets(&mark.range, &text);
                let whole = known.start.min(whole.start)..known.end.max(whole.end);
                mark.range = anchors(whole, &text);
                mark.written = None;
            } else {
                self.push(anchors(whole, &text), None, Some(now));
            }
        }
        self.marks
            .retain(|mark| !offsets(&mark.range, &text).is_empty());
        let unread = places.iter().filter(|place| {
            let mut marks = self.marks.iter();
            marks.any(|mark| touches(&offsets(&mark.range, &text), place))
        });
        if unread.count() * ONE_IN > places.len() {
            self.fresh.clear();
            for mark in &mut self.marks {
                mark.is_quiet = true;
            }
        }
        self.save(cx);
        self.find_dates(coming, cx);
        let this = cx.entity();
        cx.defer(move |cx| Self::show(&this, cx));
    }

    fn push(&mut self, range: Range<Anchor>, written: Option<SystemTime>, came: Option<Instant>) {
        self.marks.push(Mark {
            id: self.next_id,
            range,
            written,
            came,
            read: None,
            is_quiet: false,
        });
        self.next_id += 1;
    }

    /// What was not read before the note was closed.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        let Some((note, (store, fs))) = self.note.clone().zip(KeptVersions::store(cx)) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let unread = cx
                .background_spawn(async move { store.unread(fs.as_ref(), &note).await })
                .await;
            let Some(unread) = unread.log_err().filter(|unread| !unread.is_empty()) else {
                return;
            };
            this.update(cx, |this, cx| this.put_back(unread, cx)).ok();
        })
        .detach();
    }

    fn put_back(&mut self, mut unread: Vec<Unread>, cx: &mut Context<Self>) {
        let Some(text) = self.text(cx) else {
            return;
        };
        let content = text.text();
        let mut last: Option<(Range<usize>, SystemTime)> = None;
        let mut runs = Vec::new();
        for place in join::places_on_page(&content) {
            let paragraph = content.get(place.clone()).unwrap_or_default();
            let found = unread.iter().position(|unread| unread.is(paragraph));
            let is_known = |mark: &Mark| touches(&offsets(&mark.range, &text), &place);
            let Some(found) = found.filter(|_| !self.marks.iter().any(is_known)) else {
                runs.extend(last.take());
                continue;
            };
            let written = unread.remove(found).written;
            match &mut last {
                Some((run, when)) if *when == written => run.end = place.end,
                _ => runs.extend(last.replace((place, written))),
            }
        }
        runs.extend(last);
        for (run, written) in runs {
            self.push(anchors(run, &text), Some(written), None);
        }
        let this = cx.entity();
        cx.defer(move |cx| Self::show(&this, cx));
    }

    /// For the next start. One after the other, so that the last one stays.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(((note, (store, fs)), text)) = self
            .note
            .clone()
            .zip(KeptVersions::store(cx))
            .zip(self.text(cx))
        else {
            return;
        };
        let marks = self
            .marks
            .iter()
            .filter(|mark| mark.read.is_none() && !mark.is_quiet)
            .map(|mark| {
                let written = mark.written.unwrap_or_else(SystemTime::now);
                (offsets(&mark.range, &text), written)
            })
            .collect::<Vec<_>>();
        let before = self.saving.take();
        self.saving = Some(cx.background_spawn(async move {
            if let Some(before) = before {
                before.await;
            }
            let content = text.text();
            let mut unread = Vec::new();
            if !marks.is_empty() {
                for place in join::places_on_page(&content) {
                    let mark = marks.iter().find(|(range, _)| touches(range, &place));
                    if let Some((_, written)) = mark
                        && let Some(paragraph) = content.get(place)
                    {
                        unread.push(Unread::new(paragraph, *written));
                    }
                }
            }
            store
                .set_unread(fs.as_ref(), &note, &unread)
                .await
                .log_err();
        }));
    }

    /// When a paragraph was written is said by the commit that has it. A file that git brought has
    /// the time at which it came.
    fn find_dates(&mut self, coming: Coming, cx: &mut Context<Self>) {
        let is_missing = |mark: &Mark| mark.written.is_none();
        if !self.marks.iter().any(is_missing) || self.marks.iter().any(|mark| mark.is_quiet) {
            return;
        }
        let of_file = coming.written;
        self.dating = Some(cx.spawn(async move |this, cx| {
            let mut blamed = None;
            if let Some(project) = coming.project {
                cx.background_executor().timer(GIT_IS_DONE).await;
                let blame = this.update(cx, |this, cx| {
                    let buffer = this.buffer.upgrade()?;
                    let text = buffer.read(cx).text_snapshot();
                    let blame =
                        project.update(cx, |project, cx| project.blame_buffer(&buffer, None, cx));
                    Some((text, blame))
                });
                if let Ok(Some((text, blame))) = blame {
                    // Most notes are in no repository, or not yet.
                    blamed = blame.await.ok().flatten().map(|blame| (text, blame));
                }
            }
            this.update(cx, |this, cx| {
                for mark in &mut this.marks {
                    if mark.written.is_none() {
                        let committed = blamed
                            .as_ref()
                            .and_then(|(text, blame)| committed(&mark.range, text, blame));
                        let written = [of_file, committed].into_iter().flatten().min();
                        mark.written = Some(written.unwrap_or_else(SystemTime::now));
                    }
                }
                this.save(cx);
                let this = cx.entity();
                cx.defer(move |cx| Self::show(&this, cx));
            })
            // The note was closed.
            .ok();
        }));
    }

    pub(super) fn has_read(&mut self, id: usize, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let marks = self.marks.iter_mut();
        for mark in marks.filter(|mark| mark.id == id && mark.read.is_none()) {
            mark.read = Some(now);
        }
        self.save(cx);
    }

    /// Takes away what is not drawn any more.
    pub(super) fn tidy(
        &mut self,
        is_gone: impl Fn(&Mark) -> bool,
        is_there: impl Fn(&Fresh) -> bool,
    ) {
        self.marks.retain(|mark| !is_gone(mark));
        self.fresh.retain(is_there);
    }

    /// In every page of the note that is open. No editor may be in an update.
    pub(super) fn show(this: &Entity<Self>, cx: &mut App) {
        let is_empty = this.read(cx).marks.is_empty() && this.read(cx).fresh.is_empty();
        for editor in editors_of(&this.read(cx).buffer, cx) {
            editor.update(cx, |editor, cx| {
                let has_layer = has_page_layer(editor, LayerOwner::Elsewhere);
                if is_empty && has_layer {
                    set_page_layer(editor, LayerOwner::Elsewhere, None, cx);
                } else if !is_empty && !has_layer {
                    let strokes = Rc::new(Strokes::new(this.clone()));
                    set_page_layer(editor, LayerOwner::Elsewhere, Some(strokes), cx);
                } else if !is_empty {
                    cx.notify();
                }
            });
        }
    }

    /// The text of the note changes, or has just changed, by no hand on this page: the line that is
    /// written or read stays where it is. No editor may be in an update.
    pub(super) fn hold_lines(this: &Entity<Self>, cx: &mut App) {
        for editor in editors_of(&this.read(cx).buffer, cx) {
            editor.update(cx, |editor, cx| {
                let is_written = !is_reading(editor);
                editor.hold_line(is_written, cx);
            });
        }
    }
}

/// When the last of these lines was committed, if all of them are.
fn committed(range: &Range<Anchor>, text: &BufferSnapshot, blame: &Blame) -> Option<SystemTime> {
    let rows = range.start.to_point(text).row..=range.end.to_point(text).row;
    let mut last = None;
    for row in rows.filter(|row| !text.is_line_blank(*row)) {
        let entry = blame
            .entries
            .iter()
            .find(|entry| entry.range.contains(&row))?;
        if entry.sha.is_zero() {
            return None;
        }
        last = last.max(Some(entry.author_time?));
    }
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(last?.try_into().ok()?))
}
