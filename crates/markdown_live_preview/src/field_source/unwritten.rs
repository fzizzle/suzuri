//! Keep a field that could not write, even if its tab goes away.
//! Each save waits for the last. Only a successful save retires its predecessor.

use super::Refusal;
use editor::Editor;
use gpui::{App, AppContext as _, Context, Subscription, Task, Window};
use multi_buffer::MultiBufferSnapshot;
use std::{ops::Range, path::PathBuf, sync::Arc, time::Duration};
use suzuri_kept::{Kept, KeptVersions, Why};
use util::ResultExt as _;
use workspace::notifications::NotifyResultExt as _;

pub(super) struct Pending {
    pub reason: Refusal,
    path: Option<PathBuf>,
    newest: Option<CopyOfNote>,
    saving: Task<Option<Kept>>,
    rest: Option<Task<()>>,
    limit: Option<Task<()>>,
}

/// An immutable snapshot, cheap to take. Only build the whole text when saving.
#[derive(Clone)]
struct CopyOfNote {
    words: Arc<str>,
    page: MultiBufferSnapshot,
    place: Range<usize>,
}

impl Pending {
    pub fn new(reason: Refusal, path: Option<PathBuf>) -> Self {
        Self {
            reason,
            path,
            newest: None,
            saving: Task::ready(None),
            rest: None,
            limit: None,
        }
    }

    pub fn changed(
        &mut self,
        page: MultiBufferSnapshot,
        place: Range<usize>,
        replacement: String,
        cx: &mut Context<Editor>,
    ) {
        // A blur, or the deletion of the row, can ask again. Keep the
        // snapshot in which the writer actually typed these words.
        if self.path.is_none()
            || self
                .newest
                .as_ref()
                .is_some_and(|copy| *copy.words == replacement)
        {
            return;
        }
        let first = self.newest.is_none();
        self.newest = Some(CopyOfNote {
            page,
            place,
            words: replacement.into(),
        });
        if first {
            self.keep(cx);
        } else {
            self.rest = Some(after(1, cx));
            self.limit.get_or_insert_with(|| after(5, cx));
        }
    }

    fn keep(&mut self, cx: &App) {
        self.rest = None;
        self.limit = None;
        let Some((note, copy)) = self.path.clone().zip(self.newest.clone()) else {
            return;
        };
        let Some((store, fs)) = KeptVersions::store(cx) else {
            return;
        };
        let previous = std::mem::replace(&mut self.saving, Task::ready(None));
        let save = cx.background_spawn(async move {
            let previous = previous.await;
            let mut text = copy.page.text();
            text.replace_range(copy.place, &copy.words);
            let kept = store
                .keep(fs.as_ref(), &note, text.as_bytes(), None, Why::NotWritten)
                .await;
            if let (Ok(new), Some(old)) = (&kept, &previous)
                && old != new
            {
                store.mark_told(fs.as_ref(), old).await.log_err();
            }
            (kept, previous)
        });
        self.saving = cx.spawn(async move |cx| {
            let (kept, previous) = save.await;
            match kept {
                Ok(kept) => Some(kept),
                Err(error) => {
                    let message = format!("Could not keep a copy of the words in the field. Copy them before closing the note. {error:#}");
                    cx.update(|cx| Err::<(), _>(message).notify_app_err(cx));
                    previous
                }
            }
        });
    }

    /// The field wrote its words or the writer gave them up with Escape.
    pub fn resolved(self, cx: &App) {
        if let Some((store, fs)) = KeptVersions::store(cx) {
            let saving = self.saving;
            cx.background_spawn(async move {
                if let Some(kept) = saving.await {
                    store.mark_told(fs.as_ref(), &kept).await.log_err();
                }
            })
            .detach();
        }
    }

    /// Flush on closing, even in the middle of a word. When the row itself
    /// disappeared there is still a window in which to tell the writer.
    pub fn finish(mut self, tell: bool, cx: &App) -> Task<()> {
        self.keep(cx);
        let saving = self.saving;
        cx.spawn(async move |cx| {
            if let Some(kept) = saving.await
                && tell
            {
                cx.update(|cx| KeptVersions::tell(kept, cx));
            }
        })
    }
}

fn after(seconds: u64, cx: &Context<Editor>) -> Task<()> {
    cx.spawn(async move |editor, cx| {
        cx.background_executor()
            .timer(Duration::from_secs(seconds))
            .await;
        editor
            .update(cx, |editor, cx| {
                if let Some(open) = super::open_mut(editor)
                    && let Some(held) = &mut open.source_mut().pending
                {
                    held.keep(cx);
                }
            })
            .ok();
    })
}

fn closing(editor: &mut Editor, cx: &App) -> Task<()> {
    let held = super::open_mut(editor).and_then(|open| open.source_mut().pending.take());
    held.map_or_else(|| Task::ready(()), |held| held.finish(false, cx))
}

pub(super) fn watch(
    editor: &Editor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Vec<Subscription> {
    let here = window.window_handle().window_id();
    let note = cx.weak_entity();
    let mut watching = vec![
        cx.on_release(|editor, cx| closing(editor, cx).detach()),
        cx.on_app_quit(|editor, cx| closing(editor, cx)),
        cx.on_window_closed(move |cx, closed| {
            if here == closed {
                note.update(cx, |editor, cx| closing(editor, cx).detach())
                    .ok();
            }
        }),
    ];
    if let Some(workspace) = editor.workspace() {
        watching.push(cx.subscribe(&workspace, |editor, workspace, event, cx| {
            if let workspace::Event::ItemRemoved { item_id } = event
                && *item_id == cx.entity_id()
                && workspace.read(cx).pane_for_item_id(*item_id).is_none()
                && super::open_mut(editor).is_some_and(|open| open.source_mut().pending.is_some())
            {
                super::leave(editor, super::Exit::Closed, cx);
            }
        }));
    }
    watching
}
