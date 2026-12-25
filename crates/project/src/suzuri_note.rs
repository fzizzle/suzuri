//! Saves the page of a note with [`suzuri_kept`], so that nothing is written over that no page has
//! seen.

use anyhow::Result;
use fs::MTime;
use futures::channel::oneshot;
use gpui::{App, AppContext as _, Entity, Task};
use language::{Buffer, DiskState};
use std::sync::Arc;
use suzuri_kept::{Expected, Format, KeptVersions, NewText};
use util::rel_path::RelPath;
use worktree::{File, Worktree};

/// Resolves to the file and the time at which the page was written into it. None if it is no note,
/// or if there is no place for kept versions, as on a server.
pub(crate) fn save(
    buffer: &Entity<Buffer>,
    is_saved_as: bool,
    worktree: &Entity<Worktree>,
    path: Arc<RelPath>,
    cx: &mut App,
) -> Option<Task<Result<(Arc<File>, Option<MTime>)>>> {
    let (store, _) =
        KeptVersions::store(cx).filter(|_| suzuri_kept::is_note(path.as_std_path()))?;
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
            suzuri_kept::save(fs.as_ref(), &executor, &store, &note, new).await
        });
        Some(worktree.write_with(path, write, cx))
    })?;
    Some(cx.spawn(async move |cx| {
        let (file, saved) = saved.await?;
        if let Some(kept) = saved.kept {
            cx.update(|cx| KeptVersions::tell(kept, cx));
        }
        Ok((file, Some(saved.mtime)))
    }))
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
