//! F2 in a note. On a link it renames the file that the link leads to, on plain words the note that
//! is open, and its box holds the name of that file. A heading, a tag and a block id are left to
//! the server.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::{Context as _, Result};
use collections::HashSet;
use editor::{Editor, FileRename, RenameFile};
use gpui::{App, AppContext as _, Task, WeakEntity};
use multi_buffer::Anchor;
use project::Project;
use suzuri_note_text::{LinkAt, is_markdown, link_at, property_block};
use text::ToOffset as _;
use util::paths::normalize_path;

use crate::{links::buffer_base_directory, note_files::link_files};

pub(crate) fn file_to_rename(
    editor: &Editor,
    at: Anchor,
    cx: &mut App,
) -> Option<Task<Result<FileRename>>> {
    let project = editor.project()?.clone();
    let (buffer, position) = editor.buffer().read(cx).text_anchor_for_position(at, cx)?;
    let page = buffer.read(cx);
    let file = project::File::from_dyn(page.file()).filter(|_| project.read(cx).is_local())?;
    let note = file.worktree.read(cx).absolutize(&file.path);
    let text = page.text();
    let offset = position.to_offset(&page.snapshot());
    let in_properties = property_block(&text).is_some_and(|block| offset < block.range.end);
    if !is_markdown(&note) || in_properties {
        return None;
    }
    let linked = match link_at(&text, offset) {
        Some(LinkAt::File(name, written)) => Some((name, written)),
        Some(LinkAt::Part) => return None,
        None if names_a_part(&text, offset) => return None,
        None => None,
    };
    let folder = buffer_base_directory(editor, cx);
    let files = linked
        .is_some()
        .then(|| link_files(&project, folder.as_deref(), cx));
    let project = project.downgrade();
    Some(cx.spawn(async move |_| {
        let old: PathBuf = match (linked, files) {
            (Some((name, written)), Some(files)) => {
                let files = files.await;
                let notes = files.notes.iter().map(|(_, full)| full);
                let present = notes
                    .chain(files.named.values().flatten())
                    .collect::<HashSet<_>>();
                let there = |path: &Path| {
                    let path = normalize_path(path);
                    present.contains(&path).then_some(path)
                };
                files
                    .follow(&name, written, folder.as_deref(), &there)
                    .with_context(|| format!("There is no note “{name}” yet."))?
            }
            _ => note,
        };
        let name = old.file_stem().context("This file has no name.")?;
        let name = name.to_string_lossy().into_owned();
        let apply: RenameFile =
            Rc::new(move |new_name, _, cx| rename(&project, &old, new_name.trim(), cx));
        Ok(FileRename {
            range: position..position,
            name,
            apply,
        })
    }))
}

/// Whether the cursor is on a heading, a tag or a block id.
fn names_a_part(text: &str, offset: usize) -> bool {
    let (before, after) = text.split_at(offset);
    let line = before.rsplit('\n').next().unwrap_or_default();
    let word = line.rsplit(char::is_whitespace).next().unwrap_or_default();
    let first = word.chars().next().or_else(|| after.chars().next());
    let heading = format!("{line}{}", after.lines().next().unwrap_or_default());
    heading.trim_start().starts_with("# ")
        || heading.trim_start().starts_with("##")
        || matches!(first, Some('#' | '^'))
}

/// Gives the file at `old` another name, in its folder and with its ending.
fn rename(project: &WeakEntity<Project>, old: &Path, name: &str, cx: &mut App) -> Task<Result<()>> {
    let renamed = project.update(cx, |project, cx| {
        anyhow::ensure!(!name.contains(['/', '\\']), "A name cannot hold “/”.");
        let mut file_name = name.to_string();
        if let Some(ending) = old.extension().map(|ending| ending.to_string_lossy())
            && !name
                .to_lowercase()
                .ends_with(&format!(".{}", ending.to_lowercase()))
        {
            file_name = format!("{name}.{ending}");
        }
        let new = old.with_file_name(file_name);
        if new == old {
            return Ok(None);
        }
        let outside = || {
            let name = old.file_name().unwrap_or_default().to_string_lossy();
            format!("“{name}” is outside the opened folder.")
        };
        let entry = project
            .find_project_path(old, cx)
            .and_then(|path| project.entry_for_path(&path, cx))
            .with_context(outside)?
            .id;
        let to = project.find_project_path(&new, cx).with_context(outside)?;
        Ok(Some(project.rename_entry(entry, to, cx)))
    });
    cx.background_spawn(async move {
        if let Some(renamed) = renamed?? {
            renamed.await?;
        }
        Ok(())
    })
}
