//! SUZURI: A note saved under a name without an ending gets `.md`, in a folder of notes. Whoever
//! asked for the name has only asked about a file called just that, so whether the note with the
//! ending is there already is asked here.

use std::path::{Path, PathBuf};

use anyhow::Result;
use gpui::{AsyncWindowContext, Entity, PromptLevel};
use project::Project;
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
    let note = cx.update(|_, cx| {
        let project = project.read(cx);
        // Nobody could tell a guest whether the note is there.
        let is_note = !project.is_via_collab()
            && item.suggested_filename(cx).ends_with(".md")
            && suzuri_notes::is_folder_of_notes(project, cx);
        is_note.then(|| with_note_ending(&chosen)).flatten()
    })?;
    let Some(note) = note.filter(|note| *note != chosen) else {
        return Ok(Some(chosen));
    };
    if is_there(project, &chosen, cx).await == Some(File) {
        return Ok(Some(chosen));
    }
    if !is_taken(project, &note, cx).await {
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
                if !is_taken(project, &beside, cx).await {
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
/// for the first time, and saving another under its name would close it with what is in it.
async fn is_taken(project: &Entity<Project>, path: &Path, cx: &mut AsyncWindowContext) -> bool {
    let is_open = project.read_with(cx, |project, cx| {
        project
            .find_project_path(path, cx)
            .is_some_and(|path| project.get_open_buffer(&path, cx).is_some())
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
