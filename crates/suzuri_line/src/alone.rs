//! To the project a note opened by itself is a folder of one file: nothing can be made in it, and
//! nothing beside it is listed. A new note goes into the folder that the note is in all the same.

use std::{path::Path, sync::Arc};

use anyhow::Context as _;
use fs::CreateOptions;
use gpui::{Context, Task, Window};
use util::{ResultExt as _, rel_path::RelPath};
use workspace::{ItemHandle, OpenOptions, OpenVisible, Workspace};

/// What is said when a note cannot be made.
pub(crate) const NOT_MADE: &str = "No new note could be made beside this one.";

/// Makes a note of this name beside `note` and opens it. One that is there stays as it is.
pub(crate) fn new_note(
    note: Arc<Path>,
    name: &str,
    is_in_split: bool,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Task<anyhow::Result<Box<dyn ItemHandle>>> {
    let path = RelPath::from_unix_str(name).and_then(|name| {
        let folder = note.parent().context("the note is in no folder")?;
        Ok(folder.join(suzuri_notes::with_note_ending(name).as_unix_str()))
    });
    let fs = workspace.project().read(cx).fs().clone();
    cx.spawn_in(window, async move |workspace, cx| {
        let made = async {
            let path = path?;
            let kept = CreateOptions {
                overwrite: false,
                ignore_if_exists: true,
            };
            fs.create_file(&path, kept).await?;
            anyhow::Ok(path)
        };
        let Some(path) = made.await.log_err() else {
            anyhow::bail!(NOT_MADE);
        };
        workspace
            .update_in(cx, |workspace, window, cx| {
                if is_in_split {
                    return workspace.split_abs_path(path, true, window, cx);
                }
                let options = OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..OpenOptions::default()
                };
                workspace.open_abs_path(path, options, window, cx)
            })?
            .await
    })
}
