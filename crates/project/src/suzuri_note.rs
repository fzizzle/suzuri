//! Saves the page of a note with [`suzuri_kept`], so that nothing is written over that no page has
//! seen.

use anyhow::Result;
use fs::MTime;
use futures::channel::oneshot;
use gpui::{App, AppContext as _, AsyncApp, Entity, Global, Task};
use language::{Buffer, DiskState};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use suzuri_kept::{Expected, Format, KeptVersions, NewText, PlacedNote};
use util::rel_path::RelPath;
use worktree::{File, Worktree};

pub use suzuri_kept::study_file_for;

/// Asked before a file or folder of this machine gets another path, with the old and the new one.
/// An error calls the rename off. What it returns runs once the move is made or has failed.
pub type RenameHook =
    fn(Entity<crate::Project>, PathBuf, PathBuf, &mut App) -> Task<Result<AfterRename>>;
pub type AfterRename = Box<dyn FnOnce(&mut App) -> Task<()>>;

struct Renames(RenameHook);

impl Global for Renames {}

/// Whoever is asked also writes the links of notes, so no language server is asked to.
pub fn on_rename(hook: RenameHook, cx: &mut App) {
    cx.set_global(Renames(hook));
}

pub(crate) fn rename_hook(cx: &App) -> Option<RenameHook> {
    cx.try_global::<Renames>().map(|renames| renames.0)
}

/// The note has already moved. Never replace a list or undo the note's move.
pub(crate) async fn move_study_file(fs: &dyn fs::Fs, old: &Path, new: &Path) -> Option<String> {
    let from = study_file_for(old)?;
    let to = study_file_for(new)?;
    if from == to {
        return None;
    }
    let left = || format!("The study list is still at “{}”.", from.display());
    for ending in suzuri_kept::NOTE_ENDINGS {
        let other = old.with_extension(ending);
        // Another note of the same name reads the list too.
        if other != old && fs.is_file(&other).await && fs.is_file(&from).await {
            let other = other.file_name()?.to_string_lossy().into_owned();
            return Some(format!("The study list stays with “{other}”."));
        }
    }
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

pub(crate) fn renamed_here(
    before: &worktree::Snapshot,
    entry: &worktree::Entry,
    after: &worktree::Snapshot,
    new: &RelPath,
    cx: &mut App,
) {
    // Renaming a link leaves its target where it is.
    if entry.canonical_path.is_some() || KeptVersions::global(cx).is_none() {
        return;
    }
    let old = file_behind(before, &entry.path);
    let new = file_behind(after, new);
    let moves: collections::HashMap<_, _> = moved_files(before, &entry.path, &old, &new).collect();
    KeptVersions::moved(
        moves
            .into_iter()
            .map(|(from, (to, inode))| (None, from, to, Some(inode))),
        cx,
    );
}

/// A link may be the only scanned name of a note in an ignored folder.
/// Only targets inside the moved folder go along.
pub(crate) fn moved_files(
    before: &worktree::Snapshot,
    path: &RelPath,
    old: &Path,
    new: &Path,
) -> impl Iterator<Item = (PathBuf, (PathBuf, u64))> {
    before
        .traverse_from_path(true, false, true, path)
        .take_while(move |entry| entry.path.starts_with(path))
        .filter_map(move |entry| {
            let from = file_behind(before, &entry.path);
            let rest = from.strip_prefix(old).ok()?;
            let to = new.components().chain(rest.components()).collect();
            Some((from, (to, entry.inode)))
        })
}

/// What the worktree knows about a new name, including links in its parents.
pub fn file_behind(tree: &worktree::Snapshot, path: &RelPath) -> PathBuf {
    file_before(tree, path, tree)
}

pub(crate) fn file_before(
    tree: &worktree::Snapshot,
    path: &RelPath,
    now: &worktree::Snapshot,
) -> PathBuf {
    path.ancestors()
        .find_map(|parent| {
            let entry = tree.entry_for_path(parent)?;
            // The first scan to resolve the root can be the rename itself.
            let target = if parent.is_empty() && entry.canonical_path.is_none() {
                now.root_entry().filter(|root| root.inode == entry.inode)?
            } else {
                entry
            };
            let target = target.canonical_path.as_ref()?;
            let rest = path.strip_prefix(parent).ok()?.as_std_path().components();
            Some(target.components().chain(rest).collect())
        })
        .unwrap_or_else(|| tree.absolutize(path))
}

/// Check also before asking what to do with a page. A sync can preserve the file's date.
pub fn check_note_link(page: &Entity<Buffer>, cx: &App) -> Option<Task<Result<PathBuf>>> {
    check_note_link_in(page, cx, false)
}

/// The automatic check of a link whose entry was reported gone. A page with no edits declines to
/// be marked changed, so a clean page still follows its file when the list reports it back.
pub(crate) fn check_missing_note_link(
    page: &Entity<Buffer>,
    cx: &App,
) -> Option<Task<Result<PathBuf>>> {
    check_note_link_in(page, cx, true)
}

fn check_note_link_in(
    page: &Entity<Buffer>,
    cx: &App,
    background: bool,
) -> Option<Task<Result<PathBuf>>> {
    let buffer = page.read(cx);
    let file = File::from_dyn(buffer.file())?;
    let tree = file.worktree.read(cx).as_local()?;
    let name = tree.absolutize(&file.path);
    let linked = buffer.read_link_target.is_some();
    let deleted = file.disk_state.is_deleted();
    if !suzuri_kept::is_note(&name) {
        return None;
    }
    let fs = tree.fs().clone();
    let page = page.clone();
    let mut file = file.clone();
    Some(cx.spawn(async move |cx| {
        let quiet = |page: &Buffer| background && !page.has_unsaved_edits();
        let target = match worktree::read_link_target(fs.as_ref(), &name).await {
            Err(_) if linked => {
                page.update(cx, |page, cx| {
                    if quiet(page) {
                        return;
                    }
                    if File::from_dyn(page.file()) == Some(&file) {
                        file.disk_state = DiskState::Deleted;
                        page.file_updated(Arc::new(file), cx);
                        page.check_link(&None, cx).ok();
                    }
                });
                anyhow::bail!("Suzuri cannot find the linked file. Use Save As.");
            }
            Err(_) if deleted => None,
            result => result?,
        };
        // A link whose target came back is a file again, as before the target went away.
        let missing = page.read_with(cx, |page, _| {
            File::from_dyn(page.file()).is_some_and(|file| file.disk_state.is_deleted())
        });
        if linked
            && missing
            && let Some(resolved) = target.clone()
        {
            let metadata = fs.metadata(&resolved).await;
            // Read the link once more after the metadata, and apply nothing unless it still
            // leads to the file that was resolved.
            let current = worktree::read_link_target(fs.as_ref(), &name).await;
            match current {
                Ok(Some(current)) if current == resolved => match metadata {
                    Ok(Some(metadata)) => page.update(cx, |page, cx| {
                        let same_file = File::from_dyn(page.file()) == Some(&file)
                            && page.read_link_target == target;
                        if same_file
                            && let Some(mut file) = File::from_dyn(page.file())
                                .filter(|file| file.disk_state.is_deleted())
                                .cloned()
                        {
                            file.disk_state = DiskState::Present {
                                mtime: metadata.mtime,
                                size: metadata.len,
                            };
                            page.file_updated(Arc::new(file), cx);
                        }
                    }),
                    _ => {
                        page.update(cx, |page, cx| {
                            if quiet(page) {
                                return;
                            }
                            if File::from_dyn(page.file()) == Some(&file)
                                && page.read_link_target == target
                            {
                                file.disk_state = DiskState::Deleted;
                                page.file_updated(Arc::new(file), cx);
                                page.check_link(&None, cx).ok();
                            }
                        });
                        anyhow::bail!("Suzuri cannot find the linked file. Use Save As.");
                    }
                },
                Ok(current) => {
                    page.update(cx, |page, cx| {
                        if quiet(page) {
                            return Ok(());
                        }
                        page.check_link(&current, cx)
                    })?;
                    return Ok(current.unwrap_or(name));
                }
                Err(_) => {
                    page.update(cx, |page, cx| {
                        if quiet(page) {
                            return;
                        }
                        if File::from_dyn(page.file()) == Some(&file)
                            && page.read_link_target == target
                        {
                            file.disk_state = DiskState::Deleted;
                            page.file_updated(Arc::new(file), cx);
                            page.check_link(&None, cx).ok();
                        }
                    });
                    anyhow::bail!("Suzuri cannot find the linked file. Use Save As.");
                }
            }
        }
        page.update(cx, |page, cx| {
            if quiet(page) {
                return Ok(());
            }
            page.check_link(&target, cx)
        })?;
        Ok(target.unwrap_or(name))
    }))
}

async fn inode_at(fs: &dyn fs::Fs, path: &Path) -> Option<u64> {
    let file = fs.metadata(path).await.ok().flatten()?;
    (!file.is_dir).then_some(file.inode)
}

/// The list can see a link or its new target before it sees the file that the save wrote.
async fn is_written_file(
    file: &File,
    placed: &PlacedNote,
    through_link: bool,
    fs: &dyn fs::Fs,
    cx: &mut AsyncApp,
) -> bool {
    let inode = placed.inode;
    // A replacement may already be on disk while the list still shows our write.
    let path = cx.update(|cx| {
        file.worktree
            .read_with(cx, |worktree, _| worktree.absolutize(&file.path))
    });
    let on_disk = inode_at(fs, &path).await;
    if on_disk == Some(inode) {
        return true;
    }
    if through_link && placed.path != path && inode_at(fs, &placed.path).await == Some(inode) {
        return true;
    }
    if on_disk.is_some() {
        return false;
    }

    // Between reports of a rename, neither name is in the list. The open folder
    // distinguishes a move from a sync that put the written file aside.
    if let Some(folder) = placed.folder.as_ref().and_then(|f| f.current_path(fs).ok())
        && let Some(name) = placed.path.file_name()
        && let moved = folder.join(name)
        && moved != path
        && let Some(found) = inode_at(fs, &moved).await
    {
        return found == inode;
    }
    // The note itself may have been renamed, or unlinked and replaced.
    let Some(moved) = placed.file.as_ref().and_then(|f| f.current_path(fs).ok()) else {
        return false;
    };
    inode_at(fs, &moved).await == Some(inode)
}

/// The file took the bytes of a save, and another program put another file in its place before the
/// save ended. The page must not take that file as its own, but what the save wrote is still the
/// last text that reached the note.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FileReplaced {
    pub(crate) written_at: MTime,
}

impl std::fmt::Display for FileReplaced {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Another program changed the file while it was being saved.")
    }
}

impl std::error::Error for FileReplaced {}

/// Resolves to the file and the time at which the page was written into it. None if it is no note,
/// or if there is no place for kept versions, as on a server.
pub(crate) fn save(
    handle: &Entity<Buffer>,
    is_saved_as: bool,
    worktree: &Entity<Worktree>,
    path: Arc<RelPath>,
    cx: &mut App,
) -> Option<Task<Result<(Arc<File>, Option<MTime>, Option<PathBuf>)>>> {
    let versions = KeptVersions::global(cx)
        .filter(|_| suzuri_kept::is_note(&worktree.read(cx).absolutize(&path)))?;
    let page = handle.entity_id().as_u64();
    let buffer = handle.read(cx);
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

    let existing = (!is_new_note).then_some(handle);
    let checked = existing.and_then(|page| check_note_link(page, cx));
    let executor = cx.background_executor().clone();
    let (tell, told) = oneshot::channel();
    let fs = worktree.read(cx).as_local()?.fs().clone();
    let saved = worktree.update(cx, |worktree, cx| {
        let worktree = worktree.as_local()?;
        let fs = fs.clone();
        let placed = Arc::new(worktree.put_in_place(path.clone()));
        let name = worktree.absolutize(&path);
        let new_name = file_behind(worktree, &path);
        let write = cx.spawn(async move |_, cx| {
            let note = match checked {
                Some(checked) => checked.await?,
                None => fs.canonicalize(&name).await.unwrap_or(new_name),
            };
            let target = (note != name).then(|| note.clone());
            let check = versions.update(cx, |versions, cx| {
                versions.for_save(page, note.clone(), is_new_note, cx)
            });
            let (mut store, available, mut kept) = check.await?;
            store.placed = Some(placed);
            let saved = cx
                .background_spawn(async move {
                    let new = NewText {
                        page,
                        expected: saved_version.map_or(Expected::NoFile, |version| {
                            Expected::Text(text.rope_for_version(&version).to_string())
                        }),
                        text: text.text(),
                        format,
                    };
                    suzuri_kept::save(fs.as_ref(), &executor, &store, &note, new).await
                })
                .await;
            // Nobody waits for it if the page has gone. It is told of at the next start then.
            kept.extend(saved.kept);
            let written_at = saved.mtime.as_ref().ok().copied();
            tell.send((
                kept,
                available && saved.recorded,
                written_at,
                saved.placed,
                target.is_some(),
            ))
            .ok();
            saved.mtime.map(|at| (at, target))
        });
        Some(worktree.write_with(path, write, cx))
    })?;
    let page = handle.clone();
    Some(cx.spawn(async move |cx| {
        let mut saved = saved.await;
        let (kept, available, written_at, placed, through_link) = told.await.unwrap_or_default();
        let replaced = || {
            if !is_new_note
                && !is_saved_as
                && placed.is_some()
                && let Some(written_at) = written_at
            {
                anyhow::Error::new(FileReplaced { written_at })
            } else {
                anyhow::anyhow!("Another program changed the file while it was being saved.")
            }
        };
        if let (Ok((file, _)), Some(placed)) = (&saved, &placed)
            && !is_written_file(file, placed, through_link, fs.as_ref(), cx).await
        {
            saved = Err(replaced());
        }
        // The page can already have followed the file to its new name.
        if let (Err(_), Some(at), false) = (&saved, written_at, is_new_note || is_saved_as)
            && let Some(file) = page.read_with(cx, |page, _| File::from_dyn(page.file()).cloned())
        {
            saved = match &placed {
                Some(placed)
                    if !is_written_file(&file, placed, through_link, fs.as_ref(), cx).await =>
                {
                    Err(replaced())
                }
                _ => Ok((Arc::new(file), (at, None))),
            };
        }
        if !available && saved.is_ok() {
            cx.update(KeptVersions::unavailable);
        }
        for kept in kept {
            cx.update(|cx| KeptVersions::tell(kept, cx));
        }
        let (file, (mtime, target)) = saved?;
        Ok((file, Some(mtime), target))
    }))
}

/// The page has another name because it was saved under it. If its file is still there, that is one
/// more note, and the kept versions stay with the first.
pub(crate) fn saved_as(page: &Entity<Buffer>, old: Option<&dyn language::File>, cx: &mut App) {
    if let Some(name) = page.read(cx).file_read(cx) {
        if let Some(old) = old
            .and_then(|f| f.as_local())
            .filter(|f| f.disk_state().is_deleted())
        {
            KeptVersions::moved([(Some(page.entity_id()), old.abs_path(cx), name, None)], cx);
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
    use rand::{Rng as _, rngs::StdRng};
    use settings::SettingsStore;
    use std::path::Path;
    use util::path;

    #[gpui::test]
    async fn a_replaced_save_stays_in_conflict_when_a_folder_link_returns(
        cx: &mut gpui::TestAppContext,
    ) {
        let mut faults = Vec::new();
        for typed_more in [false, true] {
            for redirected in [false, true] {
                if let Err(error) = folder_link_returns(Some(typed_more), redirected, cx).await {
                    faults.push(format!(
                        "further typing {typed_more}, redirected {redirected}: {error:#}"
                    ));
                }
            }
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }

    #[gpui::test]
    async fn a_clean_page_reloads_when_a_folder_link_returns(cx: &mut gpui::TestAppContext) {
        folder_link_returns(None, false, cx).await.unwrap();
    }

    async fn folder_link_returns(
        typed_more: Option<bool>,
        redirected: bool,
        cx: &mut gpui::TestAppContext,
    ) -> Result<()> {
        use anyhow::{Context as _, ensure};

        let fs = FakeFs::new(cx.executor());
        let notes = Path::new(path!("/notes"));
        let away = Path::new(path!("/away"));
        let one = away.join("one");
        let two = away.join("two");
        let original = one.join("Beam.md");
        let other = two.join("Beam.md");
        let link = notes.join("linked");
        fs.create_dir(notes).await?;
        fs.insert_tree(
            away,
            serde_json::json!({
                "one": {"Beam.md": "Before."},
                "two": {"Beam.md": "Another note."}
            }),
        )
        .await;
        fs.insert_symlink(&link, one.clone()).await;
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
        });
        let project = crate::Project::test(fs.clone(), [notes], cx).await;
        let page = project
            .update(cx, |project, cx| {
                project.open_local_buffer(link.join("Beam.md"), cx)
            })
            .await?;
        cx.run_until_parked();
        let settle = |cx: &mut gpui::TestAppContext| {
            for _ in 0..2 {
                cx.executor()
                    .advance_clock(std::time::Duration::from_secs(1));
                cx.run_until_parked();
            }
        };
        let check_page = |expected: &str, edited: bool, cx: &gpui::TestAppContext| {
            page.read_with(cx, |page, _| -> Result<()> {
                ensure!(page.text() == expected, "page contains {:?}", page.text());
                ensure!(
                    page.read_link_target.as_ref() == Some(&original),
                    "page target {:?}",
                    page.read_link_target
                );
                ensure!(
                    page.has_conflict() && page.is_dirty(),
                    "the conflict or dirty indication disappeared"
                );
                ensure!(
                    page.has_unsaved_edits() == edited,
                    "unexpected edits since the write"
                );
                Ok(())
            })
        };
        ensure!(
            page.read_with(cx, |page, _| page.text() == "Before."
                && page.read_link_target.as_ref() == Some(&original)),
            "wrong initial target"
        );
        let typed = if typed_more == Some(true) {
            "Mine, and more."
        } else {
            "Mine."
        };
        if let Some(more) = typed_more {
            page.update(cx, |page, cx| page.set_text("Mine.", cx));
            // Change the inode after the guarded write and before its refresh completes.
            fs.pause_events();
            let saved = project.update(cx, |project, cx| project.save_buffer(page.clone(), cx));
            while fs.read_file_sync(&original)? != b"Mine." {
                ensure!(
                    cx.dispatcher.tick(false),
                    "save stopped before writing the linked note"
                );
            }
            fs.insert_file(&original, b"Replacement.".to_vec()).await;
            ensure!(
                page.read_with(cx, |page, _| page.is_being_saved()),
                "replacement came too late"
            );
            let result = saved.await;
            fs.unpause_events_and_flush();
            cx.run_until_parked();
            ensure!(
                result.as_ref().is_err_and(|e| e.is::<FileReplaced>()),
                "expected a replaced save, got {result:?}"
            );
            check_page("Mine.", false, cx).context("after replacement")?;
            if more {
                page.update(cx, |page, cx| page.set_text(typed, cx));
            }
            check_page(typed, more, cx).context("before losing the link")?;
            ensure!(
                fs.read_file_sync(&original)? == b"Replacement.",
                "replacement changed"
            );
        }
        fs.remove_file(&link, Default::default()).await?;
        settle(cx);
        ensure!(
            page.read_with(cx, |p, _| p
                .file()
                .is_some_and(|f| f.disk_state().is_deleted())),
            "link loss was not observed"
        );
        if let Some(more) = typed_more {
            check_page(typed, more, cx).context("while the link was missing")?;
        }
        fs.write(&original, b"Changed while away.").await?;
        fs.insert_symlink(&link, if redirected { two } else { one })
            .await;
        settle(cx);
        let target = fs.canonicalize(&link.join("Beam.md")).await?;
        ensure!(
            &target == if redirected { &other } else { &original },
            "link returned to {target:?}"
        );
        if !redirected {
            ensure!(
                page.read_with(cx, |p, _| p
                    .file()
                    .is_some_and(|f| matches!(f.disk_state(), DiskState::Present { .. }))),
                "original file still missing after return"
            );
        }
        let check_files = || -> Result<()> {
            ensure!(
                fs.read_file_sync(&original)? == b"Changed while away.",
                "original target changed"
            );
            ensure!(
                fs.read_file_sync(&other)? == b"Another note.",
                "other target changed"
            );
            Ok(())
        };
        check_files()?;
        if let Some(more) = typed_more {
            check_page(typed, more, cx).context("after the link returned")?;
            if redirected {
                let saved = project
                    .update(cx, |p, cx| p.save_buffer(page.clone(), cx))
                    .await;
                settle(cx);
                check_files()?;
                check_page(typed, more, cx).context("after manual save")?;
                ensure!(
                    saved
                        .as_ref()
                        .is_err_and(|error| error.to_string().contains("leads to another file")),
                    "redirected save returned {saved:?}"
                );
            } else {
                // Check the save destination without authorizing an overwrite of the changed note.
                let check = cx
                    .update(|cx| check_note_link(&page, cx))
                    .context("missing link check")?;
                ensure!(check.await? == original, "save destination changed");
                settle(cx);
                check_files()?;
                check_page(typed, more, cx).context("after checking the original target")?;
            }
        } else {
            page.read_with(cx, |page, _| -> Result<()> {
                ensure!(
                    page.text() == "Changed while away.",
                    "clean page contains {:?}",
                    page.text()
                );
                ensure!(
                    !page.is_dirty() && !page.has_conflict(),
                    "clean reload left a conflict"
                );
                Ok(())
            })?;
        }
        Ok(())
    }

    #[gpui::test]
    async fn two_notes_move_into_an_unread_folder(cx: &mut gpui::TestAppContext) {
        use suzuri_kept::Why;
        use util::rel_path::rel_path;

        for (linked, pause) in [(true, false), (true, true), (false, false), (false, true)] {
            let fs = FakeFs::new(cx.executor());
            let root = Path::new(path!("/notes"));
            let mut notes = serde_json::json!({"A.md": "First.", "B.md": "Second."});
            let away = if linked {
                Path::new(path!("/elsewhere"))
            } else {
                notes[".git"] = serde_json::json!({});
                notes[".gitignore"] = "away\n".into();
                Path::new(path!("/notes/away"))
            };
            fs.insert_tree(root, notes).await;
            fs.insert_tree(away, serde_json::json!({"C.md": "Third."}))
                .await;
            if linked {
                fs.insert_symlink(root.join("away"), away.into()).await;
            }
            let store = cx.update(|cx| {
                let settings = SettingsStore::test(cx);
                cx.set_global(settings);
                KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
                KeptVersions::store(cx).unwrap().0
            });
            let project = crate::Project::test(fs.clone(), [root], cx).await;
            let mut pages = Vec::new();
            for name in ["A.md", "B.md"] {
                let old = root.join(name);
                let text = format!("An older {name}.");
                store
                    .keep(fs.as_ref(), &old, text.as_bytes(), None, Why::GaveWay)
                    .await
                    .unwrap();
                let page = project
                    .update(cx, |p, cx| p.open_local_buffer(old, cx))
                    .await
                    .unwrap();
                page.update(cx, |p, cx| p.set_text(format!("New in {name}."), cx));
                pages.push((name, page, text));
            }
            cx.run_until_parked();
            let tree = project.read_with(cx, |p, cx| p.worktrees(cx).next().unwrap());
            assert!(tree.read_with(cx, |tree, _| {
                tree.entry_for_path(rel_path("away"))
                    .unwrap()
                    .kind
                    .is_unloaded()
            }));
            let rename = |name: &str, cx: &mut gpui::TestAppContext| {
                project.update(cx, |p, cx| {
                    let tree = tree.read(cx);
                    let entry = tree.entry_for_path(rel_path(name)).unwrap().id;
                    let path = rel_path(&format!("away/{name}")).into();
                    p.rename_entry(
                        entry,
                        crate::ProjectPath {
                            worktree_id: tree.id(),
                            path,
                        },
                        cx,
                    )
                })
            };
            let one = rename("A.md", cx);
            if pause {
                cx.executor().simulate_random_delay().await;
            }
            let two = rename("B.md", cx);
            futures::future::try_join(one, two).await.unwrap();
            cx.run_until_parked();
            for (name, page, text) in pages {
                project
                    .update(cx, |p, cx| p.save_buffer(page, cx))
                    .await
                    .unwrap();
                cx.run_until_parked();
                let new = away.join(name);
                assert_eq!(fs.load(&new).await.unwrap(), format!("New in {name}."));
                assert!(!fs.is_file(&root.join(name)).await);
                let versions = store.versions(fs.as_ref(), &new).await.unwrap();
                let kept = versions
                    .iter()
                    .find(|v| !v.is_left && v.why() == Some(Why::GaveWay))
                    .unwrap();
                assert_eq!(fs.load(&kept.path).await.unwrap(), text);
            }
        }
    }

    type OpenNote = (
        Arc<FakeFs>,
        Arc<suzuri_kept::Store>,
        Entity<crate::Project>,
        Entity<Buffer>,
    );

    async fn open_a_note(cx: &mut gpui::TestAppContext) -> OpenNote {
        let fs = FakeFs::new(cx.executor());
        let root = Path::new(path!("/notes"));
        let notes = serde_json::json!({"week 1": {"A.md": "Before."}});
        fs.insert_tree(root, notes).await;
        let store = cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
            KeptVersions::store(cx).unwrap().0
        });
        let project = crate::Project::test(fs.clone(), [root], cx).await;
        let page = project
            .update(cx, |p, cx| {
                p.open_local_buffer(root.join("week 1/A.md"), cx)
            })
            .await
            .unwrap();
        cx.run_until_parked();
        page.update(cx, |page, cx| page.set_text("After.", cx));
        (fs, store, project, page)
    }

    /// The folder of the note is "week 2" now. The page went along, and nothing came back.
    async fn assert_it_went_along(note: OpenNote, row: &str, cx: &mut gpui::TestAppContext) {
        let (fs, store, project, page) = note;
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        let name = page.read_with(cx, |page, cx| page.file().unwrap().full_path(cx));
        assert!(name.ends_with("week 2/A.md"), "{row}: {name:?}");

        page.update(cx, |page, cx| page.set_text("Later.", cx));
        let saved = project.update(cx, |p, cx| p.save_buffer(page, cx)).await;
        assert!(saved.is_ok(), "{row}: {saved:?}");
        let note = Path::new(path!("/notes/week 2/A.md"));
        assert_eq!(fs.load(note).await.unwrap(), "Later.", "{row}");
        assert!(!fs.is_dir(Path::new(path!("/notes/week 1"))).await, "{row}");
        let kept = store.versions(fs.as_ref(), note).await.unwrap();
        assert!(kept.is_empty(), "{row}: {} versions", kept.len());
    }

    /// At whatever step of the save another program renames its folder, the page goes along, and
    /// nothing of it comes back as a version.
    #[gpui::test(iterations = 200)]
    async fn save_while_the_folder_is_renamed(cx: &mut gpui::TestAppContext, mut rng: StdRng) {
        let note = open_a_note(cx).await;
        let (fs, _, project, page) = note.clone();
        let saved = project.update(cx, |p, cx| p.save_buffer(page, cx));
        let steps = rng.random_range(0..40);
        let renamed = async {
            for _ in 0..steps {
                cx.executor().simulate_random_delay().await;
            }
            let (old, new) = (path!("/notes/week 1"), path!("/notes/week 2"));
            fs.rename(old.as_ref(), new.as_ref(), Default::default())
                .await
                .unwrap();
        };
        // Before the text is in the file, the save fails, and the page keeps it.
        let (saved, ()) = futures::join!(saved, renamed);
        assert_it_went_along(note, &format!("{steps} steps, {saved:?}"), cx).await;
    }

    /// The folder is renamed after so many `looks` at a name, counted from the moment the text is in
    /// the file. With `later`, the list hears of the new name so many steps after it lost the old
    /// one. False if the save was over by then.
    async fn rename_at(looks: usize, later: Option<usize>, cx: &mut gpui::TestAppContext) -> bool {
        use util::rel_path::rel_path;

        let note = open_a_note(cx).await;
        let (fs, _, project, page) = note.clone();
        let tree = project.read_with(cx, |p, cx| p.worktrees(cx).next().unwrap());
        let is_saving = |cx: &gpui::TestAppContext| page.read_with(cx, |page, _| page.is_dirty());
        fs.pause_events();
        let saved = project.update(cx, |p, cx| p.save_buffer(page.clone(), cx));
        while fs.read_file_sync(path!("/notes/week 1/A.md")).unwrap() != b"After." {
            assert!(cx.dispatcher.tick(false));
        }
        let before = fs.metadata_call_count();
        while fs.metadata_call_count() < before + looks {
            if !is_saving(cx) || !cx.dispatcher.tick(false) {
                return false;
            }
        }
        // Nothing else runs until the folder has its new name.
        let (old, new) = (path!("/notes/week 1"), path!("/notes/week 2"));
        let mut renamed = fs.rename(old.as_ref(), new.as_ref(), Default::default());
        while futures::poll!(&mut renamed).is_pending() {}

        if let Some(steps) = later {
            let (old, new) = (rel_path("week 1/A.md"), rel_path("week 2/A.md"));
            while tree.read_with(cx, |tree, _| tree.entry_for_path(old).is_some()) {
                assert!(cx.dispatcher.tick(false));
            }
            for _ in 0..steps {
                while cx.dispatcher.tick(true) {}
                cx.dispatcher.tick(false);
            }
            if !is_saving(cx) {
                return false;
            }
            let _seen = tree.read_with(cx, |tree, _| {
                let tree = tree.as_local().unwrap();
                tree.refresh_entries_for_paths(vec![new.into()])
            });
            while cx.dispatcher.tick(true) {}
        }
        let saved = saved.await;
        let row = format!("{looks} looks, {later:?} later, {saved:?}");
        assert!(saved.is_ok(), "{row}");
        let file = fs.read_file_sync(path!("/notes/week 2/A.md")).unwrap();
        assert_eq!(file, b"After.", "{row}");
        assert_eq!(page.read_with(cx, |page, _| page.text()), "After.", "{row}");
        fs.unpause_events_and_flush();
        assert_it_went_along(note, &row, cx).await;
        true
    }

    /// Two renames once cost the page its new name: one while the list looked at the saved file, and
    /// one that the list heard of just before the save ended. Each point is tried until the save is
    /// over, so it does not matter how many steps a save has.
    #[gpui::test]
    async fn save_while_the_list_hears_of_a_rename(cx: &mut gpui::TestAppContext) {
        let (mut later, mut tries) = (0, 0);
        while rename_at(0, Some(later), cx).await {
            later += 1;
        }
        // The made-up disk stops inside about every second look, so each look has ten tries.
        while rename_at(tries / 10, None, cx).await {
            tries += 1;
        }
        assert!(later > 1 && tries > 10, "{later} and {tries}");
    }

    fn finish<T>(future: impl std::future::Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        loop {
            if let std::task::Poll::Ready(value) =
                std::future::Future::poll(future.as_mut(), &mut context)
            {
                return value;
            }
        }
    }

    /// A file that another program puts in the note's place while the save ends is not the file that
    /// the save wrote, though it has the note's name and the folder moves afterwards. The page keeps
    /// the typed text, says it is unsaved, and the other program's bytes stay untouched.
    #[gpui::test]
    async fn a_file_that_takes_the_note_place_before_the_folder_moves_is_not_saved_as_it(
        cx: &mut gpui::TestAppContext,
    ) {
        use fs::RenameOptions;
        use util::rel_path::rel_path;

        let mut faults = Vec::new();
        for same_time in [false, true] {
            for types_again in [false, true] {
                let (fs, _store, project, page) = open_a_note(cx).await;
                let tree = project.read_with(cx, |p, cx| p.worktrees(cx).next().unwrap());
                let first_inode = tree.read_with(cx, |tree, _| {
                    tree.entry_for_path(rel_path("week 1/A.md")).unwrap().inode
                });
                fs.pause_events();
                let saved = project.update(cx, |p, cx| p.save_buffer(page.clone(), cx));
                while fs.read_file_sync(path!("/notes/week 1/A.md")).unwrap() != b"After." {
                    assert!(
                        cx.dispatcher.tick(false),
                        "the save stopped before writing the note"
                    );
                }
                if same_time {
                    let written = fs
                        .metadata(path!("/notes/week 1/A.md").as_ref())
                        .await
                        .unwrap()
                        .unwrap();
                    fs.set_next_mtime(written.mtime.timestamp_for_user());
                }
                fs.insert_file(path!("/notes/week 1/.new.part"), b"Another.".to_vec())
                    .await;
                let (from, to) = (
                    path!("/notes/week 1/.new.part"),
                    path!("/notes/week 1/A.md"),
                );
                finish(fs.rename(
                    from.as_ref(),
                    to.as_ref(),
                    RenameOptions {
                        overwrite: true,
                        ..Default::default()
                    },
                ))
                .unwrap();
                // The list sees the other file before the folder moves.
                fs.unpause_events_and_flush();
                while tree.read_with(cx, |tree, _| {
                    tree.entry_for_path(rel_path("week 1/A.md"))
                        .map(|entry| entry.inode)
                }) == Some(first_inode)
                    || fs.read_file_sync(path!("/notes/week 1/A.md")).unwrap() != b"Another."
                {
                    assert!(
                        cx.dispatcher.tick(false),
                        "the list stopped before seeing the other file"
                    );
                }
                let saved = saved.await;
                fs.pause_events();
                let (old, new) = (path!("/notes/week 1"), path!("/notes/week 2"));
                finish(fs.rename(old.as_ref(), new.as_ref(), Default::default())).unwrap();
                fs.unpause_events_and_flush();
                cx.run_until_parked();
                let typed = if types_again {
                    page.update(cx, |page, cx| page.set_text("After, more.", cx));
                    "After, more."
                } else {
                    "After."
                };
                let row = format!("same time {same_time}, types again {types_again}: {saved:?}");
                if saved.is_ok() {
                    faults.push(format!("{row}: the save succeeded"));
                }
                let text = page.read_with(cx, |page, _| page.text());
                if text != typed {
                    faults.push(format!("{row}: the page has {text:?}"));
                }
                if !page.read_with(cx, |page, _| page.is_dirty()) {
                    faults.push(format!("{row}: the page is clean"));
                }
                let other = fs.read_file_sync(path!("/notes/week 2/A.md")).unwrap();
                if other != b"Another." {
                    faults.push(format!("{row}: the other file has {other:?}"));
                }
            }
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }

    #[gpui::test]
    async fn a_vanished_save_as_destination_does_not_take_the_page(cx: &mut gpui::TestAppContext) {
        use util::rel_path::rel_path;
        for existing in [false, true] {
            let (fs, _, project, page) = open_a_note(cx).await;
            let name = Path::new(path!("/notes/B.md"));
            if existing {
                fs.insert_file(name, b"Earlier.".to_vec()).await;
                cx.run_until_parked();
            }
            let target = project.read_with(cx, |p, cx| crate::ProjectPath {
                worktree_id: p.worktrees(cx).next().unwrap().read(cx).id(),
                path: rel_path("B.md").into(),
            });
            fs.pause_events();
            let saved = project.update(cx, |p, cx| p.save_buffer_as(page.clone(), target, cx));
            while fs.read_file_sync(name).unwrap_or_default() != b"After." {
                assert!(cx.dispatcher.tick(false));
            }
            finish(fs.remove_file(name, Default::default())).unwrap();
            assert!(page.read_with(cx, |p, _| p.is_being_saved()));
            assert!(saved.await.is_err());
            fs.unpause_events_and_flush();
            cx.run_until_parked();
            page.read_with(cx, |p, cx| {
                assert_eq!(p.text(), "After.");
                assert!(p.is_dirty());
                assert_eq!(
                    p.file_read(cx).unwrap(),
                    Path::new(path!("/notes/week 1/A.md"))
                );
            });
            assert_eq!(
                fs.read_file_sync(path!("/notes/week 1/A.md")).unwrap(),
                b"Before."
            );
            assert!(!fs.is_file(name).await);
        }
    }

    #[gpui::test]
    async fn save_before_the_list_hears_of_a_move(cx: &mut gpui::TestAppContext) {
        use fs::RenameOptions;

        let mut faults = Vec::new();
        let moves = [
            (false, false, false),
            (false, false, true),
            (true, false, false),
            (true, false, true),
            (true, true, true),
        ];
        for ((replace, aside, move_folder), refreshed) in
            moves.into_iter().flat_map(|m| [(m, false), (m, true)])
        {
            let (fs, _, project, page) = open_a_note(cx).await;
            let root = Path::new(path!("/notes"));
            let old = root.join("week 1/A.md");
            let new = root.join(if move_folder {
                "week 2/A.md"
            } else {
                "week 1/B.md"
            });
            let other = root.join("week 1/.new.part");
            let backup = root.join("week 1/.old");
            if replace {
                fs.insert_file(&other, b"Another.".to_vec()).await;
            }
            let tree = project.read_with(cx, |p, cx| p.worktrees(cx).next().unwrap());
            let listed = |cx: &gpui::TestAppContext| {
                tree.read_with(cx, |tree, _| {
                    tree.entry_for_path(util::rel_path::rel_path("week 1/A.md"))
                        .map(|entry| entry.inode)
                })
            };
            let original = listed(cx).unwrap();
            fs.pause_events();
            let saved = project.update(cx, |p, cx| p.save_buffer(page.clone(), cx));
            while fs.read_file_sync(&old).unwrap() != b"After." {
                assert!(cx.dispatcher.tick(false));
            }
            if refreshed {
                while listed(cx) == Some(original) {
                    assert!(cx.dispatcher.tick(false));
                }
                assert!(listed(cx).is_some());
            }
            // Finish all the moves without letting the save's own refresh run between them.
            let rename = |from: &Path, to: &Path| {
                finish(fs.rename(
                    from,
                    to,
                    RenameOptions {
                        overwrite: true,
                        ..Default::default()
                    },
                ))
                .unwrap();
            };
            if aside {
                rename(&old, &backup);
            }
            if replace {
                rename(&other, &old);
            }
            if move_folder {
                rename(&root.join("week 1"), &root.join("week 2"));
            } else {
                rename(&old, &new);
            }
            assert!(page.read_with(cx, |p, _| p.is_being_saved()));
            let saved = saved.await;
            fs.unpause_events_and_flush();
            cx.run_until_parked();
            let (text, dirty, conflict, name) = page.read_with(cx, |p, cx| {
                (p.text(), p.is_dirty(), p.has_conflict(), p.file_read(cx))
            });
            let bytes = fs.read_file_sync(&new).unwrap();
            let right = if replace {
                saved.is_err() && dirty && conflict && bytes == b"Another."
            } else {
                saved.is_ok()
                    && !dirty
                    && !conflict
                    && name.as_ref() == Some(&new)
                    && bytes == b"After."
            };
            if text != "After." || !right || fs.read_file_sync(&old).is_ok() {
                faults.push(format!("refreshed {refreshed}, replace {replace}, aside {aside}, folder {move_folder}: {saved:?}, {text:?} at {name:?}, dirty {dirty}, conflict {conflict}, file {bytes:?}"));
            }
            if aside {
                assert_eq!(
                    fs.read_file_sync(root.join("week 2/.old")).unwrap(),
                    b"After."
                );
            }
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }

    /// The new name of a renamed folder can come one report before what is in it. The page goes along
    /// all the same, with its history, but not to another note that has the name by then.
    #[gpui::test]
    async fn save_after_a_rename_in_three_reports(cx: &mut gpui::TestAppContext) {
        use suzuri_kept::Why;
        use util::rel_path::rel_path;

        let mut faults = Vec::new();
        for (is_another, is_typed) in [(false, false), (false, true), (true, false), (true, true)] {
            let fs = FakeFs::new(cx.executor());
            let root = Path::new(path!("/notes"));
            let notes = serde_json::json!({"week 1": {"A.md": "Before."}, "B.md": "Another."});
            fs.insert_tree(root, notes).await;
            let store = cx.update(|cx| {
                let settings = SettingsStore::test(cx);
                cx.set_global(settings);
                KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
                KeptVersions::store(cx).unwrap().0
            });
            let (old, new) = (root.join("week 1/A.md"), root.join("week 2/A.md"));
            let older = store.keep(fs.as_ref(), &old, b"Older.", None, Why::GaveWay);
            older.await.unwrap();
            let project = crate::Project::test(fs.clone(), [root], cx).await;
            let page = project
                .update(cx, |p, cx| p.open_local_buffer(&old, cx))
                .await
                .unwrap();
            cx.run_until_parked();

            if is_typed {
                page.update(cx, |page, cx| page.set_text("Now.", cx));
            }
            fs.pause_events();
            fs.rename(
                &root.join("week 1"),
                &root.join("week 2"),
                Default::default(),
            )
            .await
            .unwrap();
            if is_another {
                fs.rename(&new, &root.join("C.md"), Default::default())
                    .await
                    .unwrap();
                fs.rename(&root.join("B.md"), &new, Default::default())
                    .await
                    .unwrap();
            }
            let tree = project.read_with(cx, |p, cx| p.worktrees(cx).next().unwrap());
            for name in ["week 1/A.md", "week 2"] {
                let mut seen = tree.read_with(cx, |tree, _| {
                    let name = rel_path(name).into();
                    let tree = tree.as_local().unwrap();
                    tree.refresh_entries_for_paths(vec![name])
                });
                futures::StreamExt::next(&mut seen).await;
                cx.run_until_parked();
                let has =
                    |name| tree.read_with(cx, |t, _| t.entry_for_path(rel_path(name)).is_some());
                assert!(
                    !has("week 1/A.md") && !has("week 2/A.md"),
                    "a report too early"
                );
            }
            fs.unpause_events_and_flush();
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(2));
            cx.run_until_parked();

            page.update(cx, |page, cx| page.set_text("Later.", cx));
            let saved = project.update(cx, |p, cx| p.save_buffer(page, cx)).await;
            let text = fs.load(&new).await.unwrap();
            let versions = store.versions(fs.as_ref(), &new).await.unwrap();
            let is_right = if is_another {
                (&*text, versions.len()) == ("Another.", 0)
            } else {
                saved.is_ok() && (&*text, versions.len()) == ("Later.", 1)
            };
            if !is_right {
                let versions = versions.len();
                faults.push(format!(
                    "another {is_another}, typed {is_typed}: {saved:?}, {text:?}, {versions} versions"
                ));
            }
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }

    #[gpui::test]
    async fn save_after_a_move_through_a_link(cx: &mut gpui::TestAppContext) {
        let mut failures = Vec::new();
        for (root_moves, target) in [
            (true, "A.md"),
            (true, path!("ignored/A.md")),
            (false, "A.md"),
        ] {
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(
                path!("/house"),
                serde_json::json!({"notes": {
                    "A.md": "Before.", ".git": {}, ".gitignore": "ignored\n",
                    "ignored": {"A.md": "Before."}
                }}),
            )
            .await;
            fs.insert_symlink(path!("/door"), path!("/house").into())
                .await;
            fs.insert_symlink(path!("/house/notes/link.md"), target.into())
                .await;
            cx.update(|cx| {
                let settings = SettingsStore::test(cx);
                cx.set_global(settings);
                KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
            });
            let (folder, name) = if root_moves {
                (path!("/house/notes"), "link.md")
            } else {
                (path!("/door/notes"), "A.md")
            };
            let folder = Path::new(folder);
            let project = crate::Project::test(fs.clone(), [folder], cx).await;
            let page = project
                .update(cx, |p, cx| p.open_local_buffer(folder.join(name), cx))
                .await
                .unwrap();
            cx.run_until_parked();
            let destination = if root_moves {
                fs.rename(folder, Path::new(path!("/moved")), Default::default())
                    .await
                    .unwrap();
                cx.run_until_parked();
                cx.executor()
                    .advance_clock(worktree::ROOT_PATH_CHECK_INTERVAL);
                Path::new(path!("/moved")).join(target)
            } else {
                project
                    .update(cx, |p, cx| {
                        let file = page.read(cx).file().unwrap();
                        let worktree_id = file.worktree_id(cx);
                        let entry = File::from_dyn(Some(file)).unwrap().entry_id.unwrap();
                        let path = util::rel_path::rel_path("B.md").into();
                        p.rename_entry(entry, crate::ProjectPath { worktree_id, path }, cx)
                    })
                    .await
                    .unwrap();
                PathBuf::from(path!("/house/notes/B.md"))
            };
            cx.run_until_parked();
            page.update(cx, |page, cx| page.set_text("After.", cx));
            let saved = project.update(cx, |p, cx| p.save_buffer(page, cx)).await;
            if saved.is_err() || fs.load(&destination).await.unwrap() != "After." {
                failures.push((destination, saved));
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }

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

    /// A folder that holds open notes is dragged into a folder that is a link to somewhere else.
    /// Each page follows its own file, with the version that was kept under its old name.
    #[gpui::test(iterations = 5)]
    async fn a_folder_of_open_notes_moves_into_an_unread_linked_folder(
        cx: &mut gpui::TestAppContext,
    ) {
        use suzuri_kept::Why;
        use util::rel_path::rel_path;
        let fs = FakeFs::new(cx.executor());
        let notes = serde_json::json!({
            "A.md": "First.", "B.md": "Second.",
            "sub": { "A.md": "First.", "B.md": "Second." },
        });
        fs.insert_tree(path!("/notes"), notes).await;
        fs.insert_tree(path!("/elsewhere"), serde_json::json!({ "C.md": "Third." }))
            .await;
        fs.insert_symlink(path!("/notes/away"), path!("/elsewhere").into())
            .await;
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
        });
        let (store, _) = cx.update(|cx| KeptVersions::store(cx)).unwrap();
        let old = Path::new(path!("/notes/sub"));
        let new = Path::new(path!("/elsewhere/sub"));
        let mut older = Vec::new();
        for name in ["A.md", "B.md"] {
            let text = format!("An older {name}.");
            let old_note = old.join(name);
            let keep = store.keep(fs.as_ref(), &old_note, text.as_bytes(), None, Why::GaveWay);
            keep.await.unwrap();
            older.push(text);
        }
        let project = crate::Project::test(fs.clone(), [Path::new(path!("/notes"))], cx).await;
        cx.run_until_parked();
        let mut pages = Vec::new();
        for name in ["A.md", "B.md"] {
            let page = project
                .update(cx, |project, cx| {
                    project.open_local_buffer(old.join(name), cx)
                })
                .await
                .unwrap();
            page.update(cx, |page, cx| page.set_text(format!("New in {name}."), cx));
            pages.push((name, page));
        }
        cx.run_until_parked();
        let tree = project.read_with(cx, |project, cx| project.worktrees(cx).next().unwrap());
        assert!(tree.read_with(cx, |tree, _| {
            tree.entry_for_path(rel_path("away"))
                .unwrap()
                .kind
                .is_unloaded()
        }));
        project
            .update(cx, |project, cx| {
                let tree = project.worktrees(cx).next().unwrap().read(cx);
                let worktree_id = tree.id();
                let entry = tree.entry_for_path(rel_path("sub")).unwrap().id;
                let path = rel_path("away/sub").into();
                project.rename_entry(entry, crate::ProjectPath { worktree_id, path }, cx)
            })
            .await
            .unwrap();
        cx.run_until_parked();
        let mut faults = Vec::new();
        for ((name, page), older) in pages.into_iter().zip(older) {
            let new_note = new.join(name);
            let saved = project.update(cx, |project, cx| project.save_buffer(page.clone(), cx));
            let saved = saved.await.map_err(|error| error.to_string());
            cx.run_until_parked();
            let there = fs.load(&new_note).await.ok();
            let left = fs.load(&old.join(name)).await.ok();
            let versions = store.versions(fs.as_ref(), &new_note).await.unwrap();
            let mut moved_older = Vec::new();
            for kept in versions.iter().filter(|kept| !kept.is_left) {
                moved_older.push(fs.load(&kept.path).await.unwrap());
            }
            let old_versions = store.versions(fs.as_ref(), &old.join(name)).await.unwrap();
            let (read, link_changed) = page.read_with(cx, |page, _| {
                (page.read_link_target.clone(), page.link_changed)
            });
            if saved.is_err()
                || there.as_deref() != Some(&format!("New in {name}."))
                || left.is_some()
                || moved_older != [older]
                || !old_versions.is_empty()
                || read.as_deref() != Some(new_note.as_path())
                || link_changed
            {
                faults.push(format!(
                    "{name}: saved {saved:?}, there {there:?}, left {left:?}, versions \
                     {moved_older:?}, old versions {}, read {read:?}, link changed {link_changed}",
                    old_versions.len()
                ));
            }
        }
        for (name, text) in [("A.md", "First."), ("B.md", "Second.")] {
            assert_eq!(
                fs.load(&Path::new(path!("/notes")).join(name))
                    .await
                    .unwrap(),
                text
            );
        }
        assert_eq!(
            fs.load(Path::new(path!("/elsewhere/C.md"))).await.unwrap(),
            "Third."
        );
        assert!(faults.is_empty(), "{faults:#?}");
    }

    /// The link led to A.md, A.md went away, and the link now leads to B.md. While the worktree
    /// has not heard of either change, checking the link must fail and must not take B.md's place.
    #[gpui::test]
    async fn a_link_retargeted_while_its_file_is_missing_is_not_taken_back(
        cx: &mut gpui::TestAppContext,
    ) {
        let fs = FakeFs::new(cx.executor());
        let notes = Path::new(path!("/notes"));
        fs.insert_tree(
            notes,
            serde_json::json!({"A.md": "First.", "B.md": "Second, longer."}),
        )
        .await;
        fs.insert_symlink(notes.join("link.md"), "A.md".into())
            .await;
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
        });
        let project = crate::Project::test(fs.clone(), [notes], cx).await;
        let page = project
            .update(cx, |project, cx| {
                project.open_local_buffer(notes.join("link.md"), cx)
            })
            .await
            .unwrap();
        cx.run_until_parked();
        assert_eq!(page.read_with(cx, |page, _| page.text()), "First.");
        assert_eq!(
            page.read_with(cx, |page, _| page.read_link_target.clone()),
            Some(notes.join("A.md"))
        );
        let reloads = std::rc::Rc::new(std::cell::Cell::new(0));
        let _subscription = {
            let reloads = reloads.clone();
            cx.update(|cx| {
                cx.subscribe(&page, move |_, event, _| {
                    if matches!(
                        event,
                        language::BufferEvent::ReloadNeeded | language::BufferEvent::Reloaded
                    ) {
                        reloads.set(reloads.get() + 1);
                    }
                })
            })
        };
        fs.pause_events();
        fs.remove_file(&notes.join("A.md"), Default::default())
            .await
            .unwrap();
        let gone = cx
            .update(|cx| check_note_link(&page, cx))
            .expect("a note")
            .await;
        assert!(
            gone.unwrap_err()
                .to_string()
                .contains("cannot find the linked file"),
            "the missing file was not reported"
        );
        let second = fs.metadata(&notes.join("B.md")).await.unwrap().unwrap();
        fs.insert_symlink(notes.join("link.md"), "B.md".into())
            .await;
        let moved = cx
            .update(|cx| check_note_link(&page, cx))
            .expect("a note")
            .await;
        let error = moved.expect_err("the link no longer leads to the file that was read");
        assert!(
            error.to_string().contains("leads to another file"),
            "{error:#}"
        );
        let (state, read, link_changed, text, file) = page.read_with(cx, |page, _| {
            (
                page.file().map(|file| file.disk_state()),
                page.read_link_target.clone(),
                page.link_changed,
                page.text(),
                page.file().map(|file| file.path().clone()),
            )
        });
        assert_eq!(
            state,
            Some(DiskState::Deleted),
            "{state:?}, B has {second:?}"
        );
        assert_eq!(read, Some(notes.join("A.md")));
        assert!(link_changed);
        assert_eq!(text, "First.");
        assert_eq!(
            file.as_deref().map(|path| path.as_unix_str()),
            Some("link.md")
        );
        assert_eq!(reloads.get(), 0, "the page was asked to reload");
        fs.unpause_events_and_flush();
    }

    /// A.md is back and the link still leads to it when the check reads it. The link is pointed at
    /// B.md while the check awaits its metadata; the page must not end up with B.md's state.
    #[gpui::test]
    async fn a_link_pointed_elsewhere_while_checking_never_takes_its_metadata(
        cx: &mut gpui::TestAppContext,
    ) {
        for ticks in 0..=20 {
            let fs = FakeFs::new(cx.executor());
            let notes = Path::new(path!("/notes"));
            fs.insert_tree(
                notes,
                serde_json::json!({"A.md": "First.", "B.md": "Second, longer."}),
            )
            .await;
            fs.insert_symlink(notes.join("link.md"), "A.md".into())
                .await;
            cx.update(|cx| {
                let settings = SettingsStore::test(cx);
                cx.set_global(settings);
                KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
            });
            let project = crate::Project::test(fs.clone(), [notes], cx).await;
            let page = project
                .update(cx, |project, cx| {
                    project.open_local_buffer(notes.join("link.md"), cx)
                })
                .await
                .unwrap();
            cx.run_until_parked();
            let reloads = std::rc::Rc::new(std::cell::Cell::new(0));
            let _subscription = {
                let reloads = reloads.clone();
                cx.update(|cx| {
                    cx.subscribe(&page, move |_, event, _| {
                        if matches!(
                            event,
                            language::BufferEvent::ReloadNeeded | language::BufferEvent::Reloaded
                        ) {
                            reloads.set(reloads.get() + 1);
                        }
                    })
                })
            };
            fs.pause_events();
            fs.remove_file(&notes.join("A.md"), Default::default())
                .await
                .unwrap();
            let gone = cx
                .update(|cx| check_note_link(&page, cx))
                .expect("a note")
                .await;
            assert!(gone.is_err());
            fs.write(&notes.join("A.md"), b"First.").await.unwrap();
            let check = cx.update(|cx| check_note_link(&page, cx)).expect("a note");
            for _ in 0..ticks {
                cx.dispatcher.tick(false);
            }
            fs.insert_symlink(notes.join("link.md"), "B.md".into())
                .await;
            cx.run_until_parked();
            let result = check.await;
            let (state, read, link_changed, text) = page.read_with(cx, |page, _| {
                (
                    page.file().map(|file| file.disk_state()),
                    page.read_link_target.clone(),
                    page.link_changed,
                    page.text(),
                )
            });
            let first = fs.metadata(&notes.join("A.md")).await.unwrap().unwrap();
            let second = fs.metadata(&notes.join("B.md")).await.unwrap().unwrap();
            eprintln!(
                "RESULT ticks {ticks}: result {result:?}, state {state:?}, read {read:?}, \
                 changed {link_changed}, reloads {}, text {text:?}, A {:?}, B {:?}",
                reloads.get(),
                (first.mtime, first.len),
                (second.mtime, second.len),
            );
            match state {
                Some(DiskState::Present { mtime, size }) => {
                    assert_eq!(
                        (mtime, size),
                        (first.mtime, first.len),
                        "took another file's state after {ticks} ticks"
                    );
                    assert_eq!(text, "First.");
                }
                _ => {
                    assert_eq!(state, Some(DiskState::Deleted), "after {ticks} ticks");
                    assert!(
                        link_changed,
                        "the change of link was lost after {ticks} ticks"
                    );
                    assert_eq!(reloads.get(), 0, "the page was asked to reload");
                }
            }
            assert_eq!(read, Some(notes.join("A.md")));
            fs.unpause_events_and_flush();
            cx.run_until_parked();
        }
    }
    /// A folder that is a link leads outside the project. Its target is moved and the link
    /// follows. The page keeps the file it read, under the target's new name.
    #[gpui::test]
    async fn a_note_in_a_linked_folder_follows_its_target_moved_outside(
        cx: &mut gpui::TestAppContext,
    ) {
        let fs = FakeFs::new(cx.executor());
        let notes = Path::new(path!("/notes"));
        fs.create_dir(notes).await.unwrap();
        fs.create_dir(Path::new(path!("/away"))).await.unwrap();
        fs.insert_tree(path!("/shared"), serde_json::json!({"Beam.md": "First."}))
            .await;
        fs.insert_symlink(notes.join("linked"), path!("/shared").into())
            .await;
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
        });
        let project = crate::Project::test(fs.clone(), [notes], cx).await;
        let page = project
            .update(cx, |project, cx| {
                project.open_local_buffer(notes.join("linked/Beam.md"), cx)
            })
            .await
            .unwrap();
        cx.run_until_parked();
        assert_eq!(page.read_with(cx, |page, _| page.text()), "First.");
        assert_eq!(
            page.read_with(cx, |page, _| page.read_link_target.clone()),
            Some(PathBuf::from(path!("/shared/Beam.md")))
        );
        fs.rename(
            Path::new(path!("/shared")),
            Path::new(path!("/away/new")),
            Default::default(),
        )
        .await
        .unwrap();
        fs.remove_file(&notes.join("linked"), Default::default())
            .await
            .unwrap();
        fs.insert_symlink(notes.join("linked"), path!("/away/new").into())
            .await;
        for _ in 0..3 {
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(1));
            cx.run_until_parked();
        }
        let target = PathBuf::from(path!("/away/new/Beam.md"));
        let (read, link_changed) = page.read_with(cx, |page, _| {
            (page.read_link_target.clone(), page.link_changed)
        });
        assert_eq!(read, Some(target.clone()));
        assert!(!link_changed);
        page.update(cx, |page, cx| page.set_text("Second.", cx));
        let saved = project.update(cx, |project, cx| project.save_buffer(page, cx));
        assert!(saved.await.is_ok());
        assert_eq!(fs.load(&target).await.unwrap(), "Second.");
    }
    /// A linked folder disappears and comes back leading to another folder with a file of the
    /// same name. An open edit of the old file must not be written into the new one.
    #[gpui::test]
    async fn a_link_to_another_folder_does_not_save_over_the_other_file(
        cx: &mut gpui::TestAppContext,
    ) {
        let fs = FakeFs::new(cx.executor());
        let notes = Path::new(path!("/notes"));
        let away = Path::new(path!("/away"));
        fs.create_dir(notes).await.unwrap();
        fs.create_dir(away).await.unwrap();
        let one = away.join("one");
        let two = away.join("two");
        fs.create_dir(&one).await.unwrap();
        fs.create_dir(&two).await.unwrap();
        fs.write(&one.join("Beam.md"), b"Mine.").await.unwrap();
        fs.write(&two.join("Beam.md"), b"Theirs.").await.unwrap();
        fs.insert_symlink(notes.join("linked"), one.clone()).await;
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            KeptVersions::init(path!("/kept").into(), fs.clone(), cx);
        });
        let project = crate::Project::test(fs.clone(), [notes], cx).await;
        let page = project
            .update(cx, |project, cx| {
                project.open_local_buffer(notes.join("linked/Beam.md"), cx)
            })
            .await
            .unwrap();
        cx.run_until_parked();
        assert_eq!(page.read_with(cx, |page, _| page.text()), "Mine.");
        page.update(cx, |page, cx| page.set_text("My edit.", cx));
        fs.remove_file(&notes.join("linked"), Default::default())
            .await
            .unwrap();
        for _ in 0..2 {
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(1));
            cx.run_until_parked();
        }
        fs.insert_symlink(notes.join("linked"), two.clone()).await;
        for _ in 0..2 {
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(1));
            cx.run_until_parked();
        }
        let saved = project.update(cx, |project, cx| project.save_buffer(page.clone(), cx));
        let saved = saved.await.map_err(|error| error.to_string());
        assert!(saved.is_err(), "the edit was saved: {saved:?}");
        assert_eq!(fs.load(&two.join("Beam.md")).await.unwrap(), "Theirs.");
        assert_eq!(fs.load(&one.join("Beam.md")).await.unwrap(), "Mine.");
        assert_eq!(page.read_with(cx, |page, _| page.text()), "My edit.");
    }
}
