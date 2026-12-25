//! The one thing here that writes into the note itself: an answer that is kept, and the
//! same step taken back.
//!
//! It is written only when the note is what was read, in the editor and on the
//! disk, and when it can be saved so that no other byte of it changes.

use std::{path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result};
use gpui::{Context, Entity, Window};
use language::{Buffer, DiskState, LineEnding, TransactionId};
use util::ResultExt as _;

use crate::{
    asked::{NoteAsked, in_window},
    footnote::Insertion,
};

pub(crate) const CHANGED: &str = "The note has changed meanwhile. Nothing was written.";
pub(crate) const CANNOT: &str = "The note cannot be written. Nothing was kept.";

pub(crate) enum Change {
    Keep([Insertion; 2]),
    TakeBack,
    /// Do again what was taken back.
    Again,
}

/// What the file has to be for the change.
struct OnDisk {
    path: PathBuf,
    text: String,
    line_ending: LineEnding,
    /// The editor has something that is not saved yet, so that only the time tells
    /// whether somebody else wrote the file.
    is_dirty: bool,
    saved_at: Option<fs::MTime>,
}

impl OnDisk {
    async fn check(self, file_system: Arc<dyn fs::Fs>) -> Result<(), &'static str> {
        let metadata = file_system
            .metadata(&self.path)
            .await
            .log_err()
            .flatten()
            .ok_or(CANNOT)?;
        if !metadata.is_writable {
            return Err(CANNOT);
        }
        if self.is_dirty {
            return if Some(metadata.mtime) == self.saved_at {
                Ok(())
            } else {
                Err(CHANGED)
            };
        }
        let written = file_system.load(&self.path).await.map_err(|_| CANNOT)?;
        let written = written.strip_prefix('\u{feff}').unwrap_or(&written);
        let mut text = written.to_string();
        LineEnding::normalize(&mut text);
        if text != self.text {
            return Err(CHANGED);
        }
        // A file with both kinds of line ends would be saved with one of them.
        let saved = match self.line_ending {
            LineEnding::Unix => text,
            LineEnding::Windows => text.replace('\n', "\r\n"),
        };
        if saved == written {
            Ok(())
        } else {
            Err(CANNOT)
        }
    }
}

impl NoteAsked {
    /// Undo and redo on the page. Returns false when the last step is not one that
    /// kept an answer.
    pub(crate) fn take_back(
        &mut self,
        again: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.take_back_file(again, window, cx) {
            return true;
        }
        let Some(buffer) = self.buffer(cx) else {
            return false;
        };
        let step = {
            let buffer = buffer.read(cx);
            let step = if again {
                buffer.peek_redo_stack()
            } else {
                buffer.peek_undo_stack()
            };
            step.map(|step| step.transaction_id())
        };
        if !step.is_some_and(|step| self.steps.contains(&step)) {
            return false;
        }
        let change = if again {
            Change::Again
        } else {
            Change::TakeBack
        };
        self.write(change, window, cx);
        true
    }

    pub(crate) fn buffer(&self, cx: &Context<Self>) -> Option<Entity<Buffer>> {
        let editor = self.editor.upgrade()?;
        editor.read(cx).buffer().read(cx).as_singleton()
    }

    pub(crate) fn write(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.is_some() {
            return;
        }
        let (Some(editor), Some(buffer)) = (self.editor.upgrade(), self.buffer(cx)) else {
            return;
        };
        let read = buffer.read(cx);
        let text = read.text();
        let is_dirty = read.is_dirty();
        let file = read.file().cloned();
        let is_deleted = file
            .as_ref()
            .is_some_and(|file| matches!(file.disk_state(), DiskState::Deleted));
        if read.read_only() || is_deleted {
            return self.say(CANNOT, cx);
        }
        if read.has_conflict() {
            return self.say(CHANGED, cx);
        }
        let on_disk = file
            .as_ref()
            .and_then(|file| file.as_local())
            .map(|file| OnDisk {
                path: file.abs_path(cx),
                text: text.clone(),
                line_ending: read.line_ending(),
                is_dirty,
                saved_at: read.saved_mtime(),
            });
        let project = editor.read(cx).project().cloned();
        let file_system = project
            .as_ref()
            .map(|project| project.read(cx).fs().clone());
        // What is not saved yet is saved with the rest, as always.
        let saves = file.is_some() && !is_dirty;
        let is_taken_back = matches!(change, Change::TakeBack);
        self.writing = Some(cx.spawn_in(window, async move |note, cx| {
            let allowed = match on_disk.zip(file_system) {
                Some((on_disk, file_system)) => on_disk.check(file_system).await,
                None => Ok(()),
            };
            let step = in_window(&note, cx, |note, _, cx| {
                let allowed = allowed.and_then(|()| {
                    if buffer.read(cx).text() == text {
                        Ok(())
                    } else {
                        Err(CHANGED)
                    }
                });
                if let Err(words) = allowed {
                    note.writing = None;
                    note.say(words, cx);
                    return None;
                }
                note.make(change, &buffer, cx)
            });
            let Some(Some(step)) = step else {
                note.update(cx, |note, _| note.writing = None).ok();
                return;
            };
            let saved = match project.filter(|_| saves) {
                Some(project) => {
                    let saving =
                        project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
                    saving.await.context("saving a kept answer")
                }
                None => Ok(()),
            };
            in_window(&note, cx, |note, window, cx| {
                note.writing = None;
                if saved.log_err().is_some() {
                    note.go_home(window, cx);
                    return;
                }
                buffer.update(cx, |buffer, cx| {
                    if is_taken_back {
                        buffer.redo(cx);
                    } else {
                        buffer.undo_transaction(step, cx);
                    }
                });
                note.say(CANNOT, cx);
            });
        }));
    }

    fn make(
        &mut self,
        change: Change,
        buffer: &Entity<Buffer>,
        cx: &mut Context<Self>,
    ) -> Option<TransactionId> {
        match change {
            Change::Keep(insertions) => {
                let step = buffer.update(cx, |buffer, cx| {
                    // A step of its own, whatever was written just before.
                    buffer.finalize_last_transaction();
                    buffer.start_transaction();
                    let edits = insertions
                        .into_iter()
                        .map(|insertion| (insertion.at..insertion.at, insertion.text));
                    buffer.edit(edits, None, cx);
                    let step = buffer.end_transaction(cx);
                    buffer.finalize_last_transaction();
                    step
                })?;
                self.steps.push(step);
                Some(step)
            }
            Change::TakeBack | Change::Again => {
                let editor = self.editor.upgrade()?;
                let buffer = editor.read(cx).buffer().clone();
                buffer.update(cx, |buffer, cx| match change {
                    Change::Again => buffer.redo(cx),
                    _ => buffer.undo(cx),
                })
            }
        }
    }
}
