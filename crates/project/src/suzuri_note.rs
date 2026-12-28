//! Saves the page of a note with [`suzuri_kept`], so that nothing is written over that no page has
//! seen.

use anyhow::Result;
use fs::MTime;
use futures::channel::oneshot;
use gpui::{App, AppContext as _, Entity, Task};
use language::{Buffer, DiskState};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use suzuri_kept::{Expected, Format, KeptVersions, NewText};
use util::rel_path::RelPath;
use worktree::{File, Worktree};

/// The study list beside a Markdown note, whether or not it exists yet.
pub fn study_file_for(note: &Path) -> Option<PathBuf> {
    suzuri_kept::is_markdown(note).then(|| note.with_extension("study"))
}

/// The note has already moved. Never replace a list or undo the note's move.
pub(crate) async fn move_study_file(fs: &dyn fs::Fs, old: &Path, new: &Path) -> Option<String> {
    let from = study_file_for(old)?;
    let to = study_file_for(new)?;
    if from == to {
        return None;
    }
    let left = || format!("The study list is still at “{}”.", from.display());
    match fs.metadata(&from).await {
        Ok(Some(file)) if !file.is_dir && !file.is_fifo => {}
        Ok(_) => return None,
        Err(_) => return Some(left()),
    }
    if fs.rename(&from, &to, Default::default()).await.is_ok() {
        return None;
    }
    if fs.is_file(&to).await {
        return Some(format!(
            "“{}” already exists, so the study list is still at “{}”.",
            to.display(),
            from.display()
        ));
    }
    Some(left())
}

/// Resolves to the file and the time at which the page was written into it. None if it is no note,
/// or if there is no place for kept versions, as on a server.
pub(crate) fn save(
    buffer: &Entity<Buffer>,
    is_saved_as: bool,
    worktree: &Entity<Worktree>,
    path: Arc<RelPath>,
    cx: &mut App,
) -> Option<Task<Result<(Arc<File>, Option<MTime>)>>> {
    let versions = KeptVersions::global(cx)
        .filter(|_| suzuri_kept::is_note(&worktree.read(cx).absolutize(&path)))?;
    let page = buffer.entity_id().as_u64();
    let buffer = buffer.read(cx);
    let text = buffer.text_snapshot();
    let has_file = !is_saved_as && matches!(buffer.file()?.disk_state(), DiskState::Present { .. });
    let is_new_note = File::from_dyn(buffer.file()).is_none_or(|file| {
        let has_name = file.path == path && file.worktree == *worktree;
        !has_name || file.disk_state == DiskState::New
    });
    let saved_version = has_file.then(|| buffer.saved_version().clone());
    let format = Format {
        line_ending: buffer.line_ending(),
        encoding: buffer.encoding(),
        has_bom: buffer.has_bom(),
    };

    let executor = cx.background_executor().clone();
    let (tell, told) = oneshot::channel();
    let saved = worktree.update(cx, |worktree, cx| {
        let worktree = worktree.as_local()?;
        let fs = worktree.fs().clone();
        let note = worktree.absolutize(&path);
        let check = versions.update(cx, |versions, cx| {
            versions.for_save(page, note.clone(), is_new_note, cx)
        });
        let write = cx.background_spawn(async move {
            let (store, available, mut kept) = check.await?;
            let new = NewText {
                page,
                expected: saved_version.map_or(Expected::NoFile, |version| {
                    Expected::Text(text.rope_for_version(&version).to_string())
                }),
                text: text.text(),
                format,
            };
            let saved = suzuri_kept::save(fs.as_ref(), &executor, &store, &note, new).await;
            // Nobody waits for it if the page has gone. It is told of at the next start then.
            kept.extend(saved.kept);
            tell.send((kept, available && saved.recorded)).ok();
            saved.mtime
        });
        Some(worktree.write_with(path, write, cx))
    })?;
    Some(cx.spawn(async move |cx| {
        let saved = saved.await;
        let (kept, available) = told.await.unwrap_or_default();
        if !available && saved.is_ok() {
            cx.update(KeptVersions::unavailable);
        }
        for kept in kept {
            cx.update(|cx| KeptVersions::tell(kept, cx));
        }
        let (file, mtime) = saved?;
        Ok((file, Some(mtime)))
    }))
}

/// The page has another name because it was saved under it. If its file is still there, that is one
/// more note, and the kept versions stay with the first.
pub(crate) fn saved_as(page: &Entity<Buffer>, old: Option<&dyn language::File>, cx: &mut App) {
    if let Some(new) = page.read(cx).file().and_then(|file| file.as_local()) {
        let name = new.abs_path(cx);
        if let Some(old) = old
            .and_then(|f| f.as_local())
            .filter(|f| f.disk_state().is_deleted())
        {
            KeptVersions::moved([(Some(page.entity_id()), old.abs_path(cx), name)], cx);
        } else {
            KeptVersions::observe(page, name, cx);
        }
    }
}

/// Whoever waits for a note to be saved may stop doing so, as when its file changes under the page.
/// It is saved to the end all the same, as another version can have come out of the file.
pub(crate) fn to_the_end<T: 'static>(work: Task<Result<T>>, cx: &App) -> Task<Result<T>> {
    let (sender, receiver) = oneshot::channel();
    cx.spawn(async move |_| {
        // Nobody may be waiting any more.
        sender.send(work.await).ok();
    })
    .detach();
    cx.spawn(async move |_| receiver.await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs::{FakeFs, Fs};
    use settings::SettingsStore;
    use std::path::Path;
    use util::path;

    #[gpui::test]
    async fn save_keeps_an_unseen_change_to_each_kind_of_standalone_note(
        cx: &mut gpui::TestAppContext,
    ) {
        let fs = FakeFs::new(cx.executor());
        let store = cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
            KeptVersions::store(cx).unwrap().0
        });
        let folder = Path::new(path!("/notes"));
        fs.create_dir(folder).await.unwrap();
        for name in ["Beam.md", "Beam.markdown", "Beam.QMD", "Beam.study"] {
            let path = folder.join(name);
            fs.write(&path, b"Before.").await.unwrap();
            let project = crate::Project::test(fs.clone(), [path.as_path()], cx).await;
            let buffer = project
                .update(cx, |project, cx| project.open_local_buffer(&path, cx))
                .await
                .unwrap();
            buffer.update(cx, |buffer, cx| {
                buffer.set_text("Here.", cx);
            });
            fs.pause_events();
            fs.write(&path, b"Elsewhere.").await.unwrap();
            project
                .update(cx, |project, cx| project.save_buffer(buffer, cx))
                .await
                .unwrap();
            fs.unpause_events_and_flush();
            assert_eq!(fs.load(&path).await.unwrap(), "Here.", "{name}");
            let kept = store.versions(fs.as_ref(), &path).await.unwrap();
            assert_eq!(kept.len(), 1, "{name}");
            assert_eq!(
                fs.load(&kept[0].path).await.unwrap(),
                "Elsewhere.",
                "{name}"
            );
        }
    }

    /// What is kept has no place, for one reason or another. The note is still saved.
    #[gpui::test]
    async fn a_note_is_saved_without_a_store(cx: &mut gpui::TestAppContext) {
        let mut faults = Vec::new();
        for why in ["a file is there", "it cannot be written", "locked"] {
            let mut lock = None;
            let fs = FakeFs::new(cx.executor());
            if why == "a file is there" {
                fs.insert_file(path!("/kept"), b"in the way".to_vec()).await;
            } else {
                fs.create_dir(Path::new(path!("/kept"))).await.unwrap();
                if why == "locked" {
                    lock = Some(
                        fs.lock_file(
                            Path::new(path!("/kept/.naming")),
                            fs::FileLockKind::Exclusive,
                        )
                        .await
                        .unwrap(),
                    );
                } else {
                    fs.set_read_only_path(Path::new(path!("/kept")));
                }
            }
            cx.update(|cx| {
                let settings = SettingsStore::test(cx);
                cx.set_global(settings);
                KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
            });
            let path = Path::new(path!("/notes/Beam.md"));
            fs.create_dir(path.parent().unwrap()).await.unwrap();
            fs.write(path, b"Before.").await.unwrap();
            let project = crate::Project::test(fs.clone(), [path], cx).await;
            let buffer = project
                .update(cx, |project, cx| project.open_local_buffer(path, cx))
                .await
                .unwrap();
            let told = std::rc::Rc::new(std::cell::Cell::new(0));
            let _watch = cx.update(|cx| {
                let count = told.clone();
                cx.subscribe(&KeptVersions::global(cx).unwrap(), move |_, event, _| {
                    if matches!(event, suzuri_kept::KeptEvent::Unavailable) {
                        count.set(count.get() + 1);
                    }
                })
            });
            buffer.update(cx, |buffer, cx| buffer.set_text("Here.", cx));
            let saved = project.update(cx, |project, cx| project.save_buffer(buffer, cx));
            cx.run_until_parked();
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(2));
            cx.run_until_parked();
            let saved = saved.await;
            drop(lock);
            assert_eq!(told.get(), 1, "{why}");
            let file = fs.load(path).await.unwrap();
            if saved.is_err() || file != "Here." {
                faults.push(format!("{why}: {saved:?}, the file has {file:?}"));
            }
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }
}
