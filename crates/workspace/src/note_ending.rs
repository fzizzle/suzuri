//! SUZURI: A note saved under a name without an ending gets `.md`, in a folder of notes. Whoever
//! asked for the name has only looked for a file called just that on the disk, so whether the note
//! with the ending is there already, or is open and was never saved, is asked here.

use std::path::{Path, PathBuf};

use anyhow::Result;
use gpui::{AsyncWindowContext, Entity, PromptLevel};
use project::{Project, ProjectPath};
use util::rel_path::RelPath;

use crate::ItemHandle;

/// Where `item` is saved when `chosen` is the answer to the question for its name. `None` when it
/// is not saved after all.
pub(crate) async fn path_to_save(
    item: &dyn ItemHandle,
    project: &Entity<Project>,
    chosen: PathBuf,
    cx: &mut AsyncWindowContext,
) -> Result<Option<PathBuf>> {
    let (note, own_path) = cx.update(|_, cx| {
        let project = project.read(cx);
        // Nobody could tell a guest whether the note is there.
        let is_note = !project.is_via_collab()
            && item.suggested_filename(cx).ends_with(".md")
            && suzuri_notes::is_folder_of_notes(project, cx);
        let note = is_note.then(|| with_note_ending(&chosen)).flatten();
        (note, item.project_path(cx))
    })?;
    let own_path = own_path.as_ref();
    let Some(note) = note else {
        return Ok(Some(chosen));
    };
    if is_there(project, &chosen, cx).await == Some(File) {
        return Ok(Some(chosen));
    }
    if !is_taken(project, &note, own_path, cx).await {
        return Ok(Some(note));
    }

    let name = note.file_name().unwrap_or_default().to_string_lossy();
    let answer = cx.update(|window, cx| {
        window.prompt(
            PromptLevel::Warning,
            &format!("“{name}” is there already."),
            Some("Keep both saves this note beside it, with a number in its name."),
            &["Keep both", "Replace", "Cancel"],
            cx,
        )
    })?;
    match answer.await {
        Ok(0) => {
            let mut number = 2;
            loop {
                let beside = suzuri_notes::numbered_path(&note, number);
                if !is_taken(project, &beside, own_path, cx).await {
                    return Ok(Some(beside));
                }
                number += 1;
            }
        }
        Ok(1) => Ok(Some(note)),
        _ => Ok(None),
    }
}

fn with_note_ending(path: &Path) -> Option<PathBuf> {
    let name = RelPath::from_unix_str(path.file_name()?.to_str()?).ok()?;
    Some(path.with_file_name(suzuri_notes::with_note_ending(name).as_unix_str()))
}

/// Whether a note is called `path` already. One made in the finder is only open until it is saved
/// for the first time, and saving another under its name would close it with what is in it. The
/// note that is being saved, at `own_path`, is not in its own way.
async fn is_taken(
    project: &Entity<Project>,
    path: &Path,
    own_path: Option<&ProjectPath>,
    cx: &mut AsyncWindowContext,
) -> bool {
    let is_open = project.read_with(cx, |project, cx| {
        project.find_project_path(path, cx).is_some_and(|path| {
            Some(&path) != own_path && project.get_open_buffer(&path, cx).is_some()
        })
    });
    is_open || is_there(project, path, cx).await.is_some()
}

/// What is at a path.
#[derive(PartialEq)]
enum Kind {
    File,
    Folder,
}
use Kind::{File, Folder};

async fn is_there(
    project: &Entity<Project>,
    path: &Path,
    cx: &mut AsyncWindowContext,
) -> Option<Kind> {
    let path = path.to_string_lossy();
    let found = project.read_with(cx, |project, cx| project.resolve_abs_path(&path, cx));
    Some(if found.await?.is_dir() { Folder } else { File })
}

/// The file picker asks about replacing the file on disk. A page may have words
/// that have never reached it, including in another pane.
pub(crate) async fn keep_destination(
    item: &dyn ItemHandle,
    project: &Entity<Project>,
    path: &ProjectPath,
    cx: &mut AsyncWindowContext,
) -> Result<Option<(Entity<language::Buffer>, clock::Global)>> {
    let Some(buffer) = project.read_with(cx, |project, cx| {
        let buffer = project.get_open_buffer(path, cx)?;
        (!item
            .project_item_model_ids(cx)
            .contains(&buffer.entity_id()))
        .then_some(buffer)
    }) else {
        return Ok(None);
    };
    let (version, unsaved) = buffer.read_with(cx, |buffer, cx| {
        let unsaved = buffer
            .is_dirty()
            .then(|| (buffer.text(), suzuri_kept::KeptVersions::store(cx)));
        (buffer.version(), unsaved)
    });
    if let Some((text, store)) = unsaved {
        let path = project.read_with(cx, |project, cx| project.absolute_path(path, cx));
        let Some((path, (store, fs))) = path.filter(|path| suzuri_kept::is_note(path)).zip(store)
        else {
            anyhow::bail!("Save the other open file first or choose another name.");
        };
        let kept = store
            .keep(
                fs.as_ref(),
                &path,
                text.as_bytes(),
                None,
                suzuri_kept::Why::NotOpened,
            )
            .await?;
        cx.update(|_, cx| suzuri_kept::KeptVersions::tell(kept, cx))?;
        anyhow::ensure!(
            buffer.read_with(cx, |buffer, _| buffer.version() == version),
            "The other note has changed. Save it first or choose another name."
        );
    }
    Ok(Some((buffer, version)))
}
