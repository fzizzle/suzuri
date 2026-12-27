//! Saves the page of a note with [`suzuri_kept`], so that nothing is written over that no page has
//! seen.

use crate::ProjectPath;
use anyhow::Result;
use collections::HashMap;
use fs::MTime;
use futures::channel::oneshot;
use gpui::{App, AppContext as _, Entity, Task};
use language::{Buffer, DiskState};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use suzuri_kept::{Expected, Format, KeptVersions, NewText};
use text::BufferId;
use util::rel_path::RelPath;
use worktree::{Entry, File, Snapshot, Worktree};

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
    let (store, _) = KeptVersions::store(cx)
        .filter(|_| suzuri_kept::is_note(&worktree.read(cx).absolutize(&path)))?;
    let page = buffer.entity_id().as_u64();
    let buffer = buffer.read(cx);
    let text = buffer.text_snapshot();
    let has_file = !is_saved_as && matches!(buffer.file()?.disk_state(), DiskState::Present { .. });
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
        let write = cx.background_spawn(async move {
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
            tell.send(saved.kept).ok();
            saved.mtime
        });
        Some(worktree.write_with(path, write, cx))
    })?;
    Some(cx.spawn(async move |cx| {
        let saved = saved.await;
        for kept in told.await.unwrap_or_default() {
            cx.update(|cx| KeptVersions::tell(kept, cx));
        }
        let (file, mtime) = saved?;
        Ok((file, Some(mtime)))
    }))
}

/// Another program can put a file aside and take a moment to lay another in its place.
const SOON: Duration = Duration::from_secs(2);

/// The names that open notes had a moment ago.
#[derive(Default)]
pub(crate) struct OldNames(HashMap<ProjectPath, (BufferId, Instant)>);

impl OldNames {
    pub(crate) fn note(&mut self, old_file: &File, buffer: BufferId, now: Instant, cx: &App) {
        self.0.retain(|_, (_, at)| now.duration_since(*at) < SOON);
        if suzuri_kept::is_note(&old_file.worktree.read(cx).absolutize(&old_file.path)) {
            let path = ProjectPath {
                worktree_id: old_file.worktree.read(cx).id(),
                path: old_file.path.clone(),
            };
            self.0.insert(path, (buffer, now));
        }
    }

    pub(crate) fn take(&mut self, path: &ProjectPath, now: Instant) -> Option<BufferId> {
        let (buffer, at) = self.0.remove(path)?;
        (now.duration_since(at) < SOON).then_some(buffer)
    }
}

/// The file that has the name of a note whose own file is somewhere else now.
pub(crate) fn in_its_place<'a>(
    old_file: &File,
    entry: &Entry,
    snapshot: &'a Snapshot,
) -> Option<&'a Entry> {
    if entry.path == old_file.path || !suzuri_kept::is_note(&snapshot.absolutize(&old_file.path)) {
        return None;
    }
    let other = snapshot.entry_for_path(&old_file.path)?;
    other.is_file().then_some(other)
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
}
