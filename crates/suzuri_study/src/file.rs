//! The second file of a note, `note.study` beside `note.md`: read away from the page's thread
//! when the note is first read, after the note has been edited, and when the file changes.

use std::{path::PathBuf, rc::Rc, time::Duration};

use editor::Editor;
use futures::StreamExt as _;
use gpui::{App, AppContext as _, Context, Entity, Subscription};
use project::Project;

use crate::look::{NoteStudy, has_anything};

/// How long after the last edit of a note its second file is read again.
pub(crate) const AFTER_AN_EDIT: Duration = Duration::from_millis(500);
/// How soon a change of the second file is read.
const WATCH_LATENCY: Duration = Duration::from_millis(100);

/// Where the second file of a note that an editor shows is, or would be.
pub(crate) fn second_file_of(editor: &Editor, cx: &App) -> Option<PathBuf> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
    project::study_file_for(&path)
}

/// Tells the note when the project sees its second file come, change or go.
pub(crate) fn follow_folder(
    project: &Entity<Project>,
    cx: &mut Context<NoteStudy>,
) -> Subscription {
    cx.subscribe(project, |note, _, event, cx| match event {
        project::Event::EntryRenamed {
            old_abs_path,
            new_abs_path,
            study_file_left: false,
            ..
        } => {
            let next = if let Ok(inside) = note.path.strip_prefix(old_abs_path) {
                // A whole folder moved.
                new_abs_path.join(inside)
            } else if project::study_file_for(old_abs_path).as_ref() == Some(&note.path) {
                let Some(next) = project::study_file_for(new_abs_path) else {
                    return;
                };
                next
            } else {
                return;
            };
            if next != note.path {
                note.path = next;
                note.watching = None;
                note.read_file(None, cx);
            }
        }
        project::Event::WorktreeUpdatedEntries(_, changes) => {
            let name = note.path.file_name().and_then(|name| name.to_str());
            if changes.iter().any(|(path, _, _)| path.file_name() == name) {
                note.read_file(None, cx);
            }
        }
        _ => {}
    })
}

impl NoteStudy {
    /// Reads the second file, after a `pause` if the note is still being written. A note without
    /// one costs a single question to the disk.
    pub(crate) fn read_file(&mut self, pause: Option<Duration>, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let Some(file_system) = editor
            .read(cx)
            .project()
            .map(|project| project.read(cx).fs().clone())
        else {
            return;
        };
        let path = self.path.clone();
        self.reading_file = Some(cx.spawn(async move |note, cx| {
            if let Some(pause) = pause {
                cx.background_executor().timer(pause).await;
            }
            let Ok(Some(text)) = note.update(cx, |note, cx| {
                let editor = note.editor.upgrade()?;
                let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
                Some(snapshot.text())
            }) else {
                return;
            };
            let read = cx
                .background_spawn({
                    let file_system = file_system.clone();
                    let path = path.clone();
                    async move {
                        let file = file_system.load(&path).await.ok()?;
                        // Telling whether there is anything in it goes through every row.
                        Some(Some(crate::read::for_space(&text, &file)).filter(has_anything))
                    }
                })
                .await;
            let has_file = read.is_some();
            note.update(cx, |note, cx| {
                // A note whose file says nothing may still have something from elsewhere.
                let nothing = || note.from_elsewhere.is_there().then(crate::Study::default);
                let study = read.flatten().or_else(nothing);
                note.study_read(study.map(Rc::new), cx)
            })
            .ok();
            if !has_file {
                return;
            }
            // Outside the folders of the project nothing else tells of a change.
            let watching = note.update(cx, |note, _| note.watching.is_some());
            if watching.unwrap_or(true) {
                return;
            }
            let (mut events, watcher) = file_system.watch(&path, WATCH_LATENCY).await;
            note.update(cx, |note, cx| {
                note.watching = Some(cx.spawn(async move |note, cx| {
                    let _watcher = watcher;
                    while events.next().await.is_some() {
                        if note
                            .update(cx, |note, cx| note.read_file(None, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            })
            .ok();
        }));
    }
}
