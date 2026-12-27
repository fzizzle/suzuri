//! A paragraph that was changed here and somewhere else stays as it was written here. A second
//! stroke beside it says so, and opens both versions in the page, where one of them is kept. What is asked is written down by [`suzuri_kept::Questions`]; here it is shown and answered.

use clock::Global;
use futures::{FutureExt as _, future::Shared};
use gpui::{AsyncApp, actions};
use language::Operation;
use markdown_live_preview::{LayerOwner, came_from_elsewhere, has_page_layer, set_page_layer};
use suzuri_kept::{Question, Questions};
use text::{Anchor, BufferSnapshot, Operation as TextOperation};

use super::{
    arrivals::{anchors, editors_of, offsets},
    double_strokes::DoubleStrokes,
    *,
};

actions!(
    two_versions,
    [
        /// Shows both versions of the paragraph that was also changed somewhere else.
        Show,
        /// Goes to the other of the two versions that are shown.
        Switch,
        /// Keeps the version that is lit. Undo brings the other one back.
        Keep,
    ]
);

/// How long it says which one stays.
const SAID_FOR: Duration = Duration::from_secs(6);

/// What is asked about one note that is open.
pub(super) struct TwoVersions {
    buffer: WeakEntity<Buffer>,
    note: Option<PathBuf>,
    open: Vec<Open>,
    look: Option<Look>,
    answered: Vec<Answered>,
    /// The pages that have room between the lines for both versions, or are closing it.
    pages: Vec<EntityId>,
    next_id: usize,
    said: Option<(Said, Task<()>)>,
    /// What is written down goes one after the other, and to its end also when the note is closed.
    writing: Shared<Task<()>>,
}

/// A question where it is on the page.
#[derive(Clone)]
pub(super) struct Open {
    pub id: usize,
    pub question: Question,
    pub range: Range<Anchor>,
}

/// Both versions of a paragraph are shown in one of the pages of the note.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Look {
    pub id: usize,
    pub which: Which,
    pub editor: EntityId,
    /// The one that gives way is being kept, and nothing else can be chosen.
    is_chosen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Which {
    Here,
    Elsewhere,
}

#[derive(Clone)]
enum Said {
    Stays(Which),
    /// The version from here could not be kept, for this reason.
    NotKept(SharedString),
}

/// Undo and Redo go over the answers as over anything that was typed.
struct Answered {
    open: Open,
    which: Which,
    step: TransactionId,
    /// The page with the answer.
    version: Global,
    is_undone: bool,
    /// The other version is on the page, and is still to come into the file.
    is_to_be_saved: bool,
    /// So much is still to be written down about it.
    writing: usize,
}

impl TwoVersions {
    pub(super) fn new(buffer: &Entity<Buffer>, note: Option<PathBuf>) -> Self {
        Self {
            buffer: buffer.downgrade(),
            note,
            open: Vec::new(),
            look: None,
            answered: Vec::new(),
            pages: Vec::new(),
            next_id: 0,
            said: None,
            writing: Task::ready(()).shared(),
        }
    }

    pub(super) fn note_moved(&mut self, note: Option<PathBuf>, cx: &mut Context<Self>) {
        self.note = note;
        self.load(cx);
    }

    pub(super) fn open(&self) -> &[Open] {
        &self.open
    }

    pub(super) fn look(&self) -> Option<(&Open, Look)> {
        let look = self.look?;
        let open = self.open.iter().find(|open| open.id == look.id)?;
        Some((open, look))
    }

    /// Which one was kept, unless that was undone.
    pub(super) fn answer_to(&self, id: usize) -> Option<Which> {
        let mut answered = self.answered.iter().rev();
        let answered = answered.find(|answered| answered.open.id == id)?;
        (!answered.is_undone).then_some(answered.which)
    }

    pub(super) fn page_opens(&mut self, editor: EntityId) {
        if !self.pages.contains(&editor) {
            self.pages.push(editor);
        }
    }

    pub(super) fn page_closed(&mut self, editor: EntityId, cx: &mut Context<Self>) {
        self.pages.retain(|page| *page != editor);
        self.show_later(cx);
    }

    /// In the words for a page that is only read, or for one that is written.
    pub(super) fn said(&self, is_page: bool) -> Option<SharedString> {
        let which = match &self.said.as_ref()?.0 {
            Said::NotKept(reason) => {
                let stays = "What you wrote here stays.";
                return Some(format!("{stays} It could not be kept: {reason}.").into());
            }
            Said::Stays(which) => which,
        };
        let stays = match which {
            Which::Here => "What you wrote here stays.",
            Which::Elsewhere => "What came from elsewhere stays.",
        };
        // Nothing on a page in reading mode can be undone before it is left.
        let undo = match is_page {
            true => "Out of reading mode, Undo",
            false => "Undo",
        };
        Some(format!("{stays} {undo} brings the other back.").into())
    }

    pub(super) fn text(&self, cx: &App) -> Option<BufferSnapshot> {
        Some(self.buffer.upgrade()?.read(cx).text_snapshot())
    }

    /// What is on the page there now.
    pub(super) fn here(&self, open: &Open, cx: &App) -> Option<String> {
        let text = self.text(cx)?;
        let place = offsets(&open.range, &text);
        Some(text.text_for_range(place).collect())
    }

    /// `work` begins when all is written down that came before it.
    fn write(
        &mut self,
        cx: &mut Context<Self>,
        work: impl AsyncFnOnce(WeakEntity<Self>, &mut AsyncApp) + 'static,
    ) {
        let before = self.writing.clone();
        let writing = cx.spawn(async move |this, cx| {
            before.await;
            work(this, cx).await
        });
        self.writing = writing.shared();
        cx.background_spawn(self.writing.clone()).detach();
    }

    /// Looks again what is asked about the note.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        let Some((note, (store, fs))) = self.note.clone().zip(KeptVersions::store(cx)) else {
            return;
        };
        self.write(cx, async move |this, cx| {
            let questions = cx
                .background_spawn(async move { store.questions(fs.as_ref(), &note).await })
                .await;
            match questions {
                Ok(questions) => {
                    this.update(cx, |this, cx| this.set(questions, cx))
                        // The note was closed.
                        .ok();
                }
                Err(error) => log::error!("{error:#}"),
            }
        });
    }

    fn set(&mut self, questions: Questions, cx: &mut Context<Self>) {
        let Some(text) = self.text(cx) else {
            return;
        };
        if questions.open.is_empty() && self.open.is_empty() {
            return;
        }
        let content = text.text();
        // An answer, or its taking back, is not written down yet.
        let is_pending = |answered: &&Answered| answered.writing > 0 || answered.is_to_be_saved;
        let pending = self.answered.iter().filter(is_pending);
        let (undone, answered): (Vec<_>, Vec<_>) = pending.partition(|one| one.is_undone);
        let mut open: Vec<Open> = undone.into_iter().map(|one| one.open.clone()).collect();
        for question in questions.open {
            let is_known = open.iter().any(|open| open.question.is(&question));
            if is_known || answered.iter().any(|one| one.open.question.is(&question)) {
                continue;
            }
            let Some(place) = join::follow(&questions.text, &content, &question.place) else {
                continue;
            };
            if content.get(place.clone()) == Some(question.theirs.as_str()) {
                continue;
            }
            let known = self.open.iter().find(|open| open.question.is(&question));
            let id = known.map_or(self.next_id, |open| open.id);
            self.next_id = self.next_id.max(id + 1);
            open.push(Open {
                id,
                question,
                range: anchors(place, &text),
            });
        }
        open.sort_by_key(|open| offsets(&open.range, &text).start);
        self.open = open;
        if self.look().is_none() {
            self.look = None;
        }
        self.show_later(cx);
    }

    pub(super) fn open_look(&mut self, id: usize, editor: EntityId, cx: &mut Context<Self>) {
        self.said = None;
        self.look = Some(Look {
            id,
            which: Which::Here,
            editor,
            is_chosen: false,
        });
        self.show_later(cx);
    }

    pub(super) fn close_look(&mut self, cx: &mut Context<Self>) {
        self.look = None;
        self.show_later(cx);
    }

    pub(super) fn switch(&mut self, cx: &mut Context<Self>) {
        if let Some(look) = self.look.as_mut().filter(|look| !look.is_chosen) {
            look.which = match look.which {
                Which::Here => Which::Elsewhere,
                Which::Elsewhere => Which::Here,
            };
            self.show_later(cx);
        }
    }

    /// Keeps the version that is lit.
    pub(super) fn keep(&mut self, cx: &mut Context<Self>) {
        let look = self.look().filter(|(_, look)| !look.is_chosen);
        let Some((open, look)) = look.map(|(open, look)| (open.clone(), look)) else {
            return;
        };
        if look.which == Which::Here {
            self.look = None;
            self.answer(open, Which::Here, cx);
            return;
        }
        let kept = self
            .text(cx)
            .zip(self.here(&open, cx))
            .zip(self.note.clone().zip(KeptVersions::store(cx)));
        let Some(((text, here), (note, (store, fs)))) = kept else {
            self.close_look(cx);
            return;
        };
        // Both stay on the page until then.
        self.look = Some(Look {
            is_chosen: true,
            ..look
        });
        self.write(cx, async move |this, cx| {
            let gives_way = [here.clone()];
            let keep = cx.background_spawn(async move {
                let page = text.text();
                store
                    .keep_other_version(fs.as_ref(), &note, page.as_bytes(), Some(&gives_way))
                    .await
            });
            let kept = keep.await;
            this.update(cx, |this, cx| {
                if this.look.is_some_and(|look| look.is_chosen) {
                    this.close_look(cx);
                }
                match kept {
                    // It is asked again if somebody has written on in the meantime.
                    Ok(_) => {
                        if this.here(&open, cx) == Some(here) {
                            this.answer(open, Which::Elsewhere, cx);
                        }
                    }
                    Err(error) => {
                        log::error!("the version from here could not be kept: {error:#}");
                        let reason = reason(&error.root_cause().to_string());
                        this.say(Said::NotKept(reason), cx);
                    }
                }
            })
            // The note was closed, with the version from here in it.
            .ok();
        });
    }

    /// One step of Undo, also when the text stays as it is.
    fn answer(&mut self, open: Open, which: Which, cx: &mut Context<Self>) {
        let (Some(buffer), Some(text)) = (self.buffer.upgrade(), self.text(cx)) else {
            return;
        };
        let place = offsets(&open.range, &text);
        let step = buffer.update(cx, |buffer, cx| {
            buffer.finalize_last_transaction();
            buffer.start_transaction();
            match which {
                Which::Here => {
                    let end = place.end;
                    buffer.edit([(end..end, " ")], None, cx);
                    buffer.edit([(end..end + 1, "")], None, cx);
                }
                Which::Elsewhere => {
                    buffer.edit([(place, open.question.theirs.as_str())], None, cx);
                }
            }
            let step = buffer.end_transaction(cx);
            buffer.finalize_last_transaction();
            step
        });
        let Some(step) = step else {
            return;
        };
        // What lies under the reader's sheet stays there.
        came_from_elsewhere(buffer.entity_id(), buffer.read(cx).version(), cx);
        self.open.retain(|other| other.id != open.id);
        let id = open.id;
        self.answered.push(Answered {
            open,
            which,
            step,
            version: buffer.read(cx).version(),
            is_undone: false,
            is_to_be_saved: which == Which::Elsewhere,
            writing: 0,
        });
        if which == Which::Here {
            self.write_answer(id, cx);
        }
        self.say(Said::Stays(which), cx);
    }

    fn say(&mut self, said: Said, cx: &mut Context<Self>) {
        let end = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAID_FOR).await;
            this.update(cx, |this, cx| {
                this.said = None;
                this.show_later(cx);
            })
            // The note was closed.
            .ok();
        });
        self.said = Some((said, end));
        self.show_later(cx);
    }

    /// Writes down that a question has an answer, or none any more.
    fn write_answer(&mut self, id: usize, cx: &mut Context<Self>) {
        let (Some((note, (store, fs))), Some(text)) = (
            self.note.clone().zip(KeptVersions::store(cx)),
            self.text(cx),
        ) else {
            return;
        };
        let mut answered = self.answered.iter_mut().rev();
        let Some(answered) = answered.find(|answered| answered.open.id == id) else {
            return;
        };
        answered.writing += 1;
        let (step, is_undone) = (answered.step, answered.is_undone);
        let mut question = answered.open.question.clone();
        question.place = offsets(&answered.open.range, &text);
        self.write(cx, async move |this, cx| {
            let write = cx.background_spawn({
                let note = note.clone();
                async move {
                    match is_undone {
                        true => {
                            let page = text.text();
                            store.ask_again(fs.as_ref(), &note, &page, &question).await
                        }
                        false => store.answer(fs.as_ref(), &note, &question).await,
                    }
                }
            });
            // The question comes again then, or its other version is still kept.
            write.await.log_err();
            this.update(cx, |this, _| {
                let mut answered = this.answered.iter_mut();
                if let Some(answered) = answered.find(|answered| answered.step == step) {
                    answered.writing -= 1;
                }
            })
            // The note was closed.
            .ok();
            // It can be open in another window.
            cx.update(|cx| KeptVersions::tell_asked(note, cx));
        });
    }

    pub(super) fn follow(&mut self, event: &BufferEvent, cx: &mut Context<Self>) {
        match event {
            // Whoever writes on is not choosing.
            BufferEvent::Edited { .. } if self.look.is_some() => self.close_look(cx),
            BufferEvent::Operation {
                operation: Operation::Buffer(TextOperation::Undo { .. }),
                is_local: true,
            } => self.look_for_undo(cx),
            BufferEvent::Reloaded => self.load(cx),
            BufferEvent::Saved => {
                self.saved(cx);
                self.load(cx);
            }
            _ => {}
        }
    }

    fn look_for_undo(&mut self, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffer.upgrade() else {
            return;
        };
        let (undone, done) = {
            let buffer = buffer.read(cx);
            let undone = buffer.peek_redo_stack().map(|step| step.transaction_id());
            let done = buffer.peek_undo_stack().map(|step| step.transaction_id());
            (undone, done)
        };
        let turned = self.answered.iter_mut().find(|answered| {
            let last = if answered.is_undone { done } else { undone };
            last == Some(answered.step)
        });
        let Some(answered) = turned else {
            return;
        };
        answered.is_undone = !answered.is_undone;
        answered.is_to_be_saved = !answered.is_undone && answered.which == Which::Elsewhere;
        answered.version = buffer.read(cx).version();
        let (open, is_to_be_saved) = (answered.open.clone(), answered.is_to_be_saved);
        let id = open.id;
        self.open.retain(|other| other.id != id);
        if answered.is_undone {
            self.open.push(open);
        }
        self.look = None;
        self.said = None;
        if !is_to_be_saved {
            self.write_answer(id, cx);
        }
        self.show_later(cx);
    }

    /// The file has the answers now that were on the page.
    fn saved(&mut self, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffer.upgrade() else {
            return;
        };
        let saved = buffer.read(cx).saved_version().clone();
        let mut written = Vec::new();
        for answered in &mut self.answered {
            if answered.is_to_be_saved && saved.observed_all(&answered.version) {
                answered.is_to_be_saved = false;
                written.push(answered.open.id);
            }
        }
        for id in written {
            self.write_answer(id, cx);
        }
    }

    fn show_later(&self, cx: &mut Context<Self>) {
        cx.notify();
        let this = cx.entity();
        cx.defer(move |cx| Self::show(&this, cx));
    }

    /// In every page of the note that is open. No editor may be in an update.
    pub(super) fn show(this: &Entity<Self>, cx: &mut App) {
        let (buffer, is_empty) = {
            let this = this.read(cx);
            let is_empty = this.open.is_empty() && this.said.is_none();
            (this.buffer.clone(), is_empty)
        };
        let pages = this.read(cx).pages.clone();
        for editor in editors_of(&buffer, cx) {
            let is_empty = is_empty && !pages.contains(&editor.entity_id());
            editor.update(cx, |editor, cx| {
                let has_layer = has_page_layer(editor, LayerOwner::TwoVersions);
                if is_empty && has_layer {
                    set_page_layer(editor, LayerOwner::TwoVersions, None, cx);
                } else if !is_empty && !has_layer {
                    let strokes = Rc::new(DoubleStrokes::new(this.clone(), editor, cx));
                    set_page_layer(editor, LayerOwner::TwoVersions, Some(strokes), cx);
                } else if !is_empty {
                    cx.notify();
                }
            });
        }
    }
}
