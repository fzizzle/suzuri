//! Which links of a note lead to nothing, so that they can look a little different and say so when
//! they are clicked. A link is looked for the way a click on it does.

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use collections::{HashMap, HashSet};
use editor::Editor;
use gpui::{App, Context, Entity, SharedString, WeakEntity};
use project::Project;
use workspace::{Toast, Workspace, notifications::NotificationId};

use crate::{
    is_note_extension,
    links::{WikilinkTarget, has_scheme},
    markers::LinkDestination,
    note_files,
    note_files::{Lookup, RESCAN_INTERVAL},
    pdf_page,
};

enum Known {
    Leads,
    MissingSince(Instant),
}

/// What is known of the links of a note, so that moving the cursor does not look for them again.
#[derive(Default)]
pub(crate) struct MissingLinks {
    directory: Option<PathBuf>,
    known: HashMap<LinkDestination, Known>,
    /// From the pass before this one. Links the note no longer holds are forgotten with it.
    known_before: HashMap<LinkDestination, Known>,
    /// The notes of the opened folders by name and by path, for the links that are new.
    notes: Option<HashSet<String>>,
}

impl MissingLinks {
    pub(crate) fn begin_pass(&mut self, directory: Option<PathBuf>) {
        let known = std::mem::take(&mut self.known);
        self.known_before = if self.directory == directory {
            known
        } else {
            HashMap::default()
        };
        self.directory = directory;
        self.notes = None;
    }

    /// `editor` is redrawn when a file with the name of a missing one comes.
    pub(crate) fn is_missing(
        &mut self,
        destination: &LinkDestination,
        project: Option<&Entity<Project>>,
        editor: &WeakEntity<Editor>,
        cx: &mut App,
    ) -> bool {
        let now = cx.background_executor().now();
        let known = self.known_before.remove(destination);
        let known = known.or_else(|| self.known.remove(destination));
        let known = known.filter(|known| match known {
            Known::Leads => true,
            Known::MissingSince(since) => now.duration_since(*since) < RESCAN_INTERVAL,
        });
        let known = match known {
            Some(known) => known,
            None => match self.look_for(destination, project, editor, cx) {
                Lookup::Found(_) => Known::Leads,
                Lookup::Missing => Known::MissingSince(now),
                // The answer redraws the note.
                Lookup::Searching => return false,
            },
        };
        let is_missing = matches!(known, Known::MissingSince(_));
        self.known.insert(destination.clone(), known);
        is_missing
    }

    fn look_for(
        &mut self,
        destination: &LinkDestination,
        project: Option<&Entity<Project>>,
        editor: &WeakEntity<Editor>,
        cx: &mut App,
    ) -> Lookup {
        let leads = || Lookup::Found(PathBuf::new());
        // The files of another machine are only asked for by a click.
        let project = project.filter(|project| !project.read(cx).is_via_remote_server());
        let Some((project, file)) = project.zip(file_of(destination)) else {
            return leads();
        };
        let directory = self.directory.as_deref();
        match destination {
            LinkDestination::Wikilink(_) if pdf_page::pdf_target(&file).is_none() => {
                let notes = self
                    .notes
                    .get_or_insert_with(|| names_of_notes(project, cx));
                let is_there = WikilinkTarget::new(&file).is_some_and(|target| {
                    notes.contains(target.stem()) || notes.contains(target.path())
                });
                if is_there {
                    return leads();
                }
                note_files::find_note(&file, directory, Some(project), editor.clone(), cx)
            }
            LinkDestination::Wikilink(_) | LinkDestination::Markdown(_) => {
                let folder = directory
                    .is_none()
                    .then(|| note_files::folder_of_new_notes(project, cx))
                    .flatten();
                let directory = directory.or(folder.as_deref());
                note_files::find_file(&file, directory, Some(project), editor.clone(), cx)
            }
        }
    }
}

/// The file that a link names. `None` for a place in the note itself, and for the web.
fn file_of(destination: &LinkDestination) -> Option<String> {
    let (LinkDestination::Wikilink(target) | LinkDestination::Markdown(target)) = destination;
    let target = target.trim();
    let file = target.split_once('#').map_or(target, |(file, _)| file);
    let file = match destination {
        LinkDestination::Wikilink(_) => file.trim().to_string(),
        LinkDestination::Markdown(_) if has_scheme(target) => return None,
        LinkDestination::Markdown(_) => note_files::decoded(file),
    };
    (!file.is_empty()).then_some(file)
}

/// In small letters and without `.md`, as [`WikilinkTarget`] has them.
fn names_of_notes(project: &Entity<Project>, cx: &App) -> HashSet<String> {
    let mut names = HashSet::default();
    for worktree in project.read(cx).worktrees(cx) {
        for entry in worktree.read(cx).entries(false, 0) {
            let path = &entry.path;
            if !entry.is_file() || !path.extension().is_some_and(is_note_extension) {
                continue;
            }
            names.extend(path.file_stem().map(str::to_lowercase));
            let path = path.as_unix_str().to_lowercase();
            names.insert(path.trim_end_matches(".md").to_string());
        }
    }
    names
}

/// Says in one line that a link leads to nothing. Nothing is made.
pub(crate) fn say_missing(
    workspace: &mut Workspace,
    destination: &LinkDestination,
    cx: &mut Context<Workspace>,
) {
    let id = match destination {
        LinkDestination::Wikilink(_) => "markdown-live-preview-wikilink",
        LinkDestination::Markdown(_) => "markdown-live-preview-link",
    };
    let id = NotificationId::Named(SharedString::new_static(id));
    let toast = Toast::new(id, words_for_missing(destination));
    workspace.show_toast(toast.autohide(), cx);
}

fn words_for_missing(destination: &LinkDestination) -> String {
    let file = file_of(destination).unwrap_or_default();
    let is_wikilink = matches!(destination, LinkDestination::Wikilink(_));
    let path = Path::new(&file);
    let extension = path.extension().and_then(|extension| extension.to_str());
    if extension.is_some_and(is_note_extension) {
        let name = path.file_stem().unwrap_or(path.as_os_str());
        format!("There is no note “{}”.", name.to_string_lossy())
    } else if is_wikilink && pdf_page::pdf_target(&file).is_none() {
        format!("There is no note “{file}”.")
    } else {
        format!("There is no file “{file}”.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_what_is_said_of_a_missing_file() {
        for (destination, words) in [
            (
                LinkDestination::Wikilink("Flux#Units".into()),
                "There is no note “Flux”.",
            ),
            (
                LinkDestination::Wikilink("3.1 Flux".into()),
                "There is no note “3.1 Flux”.",
            ),
            (
                LinkDestination::Wikilink("a.pdf#page=2".into()),
                "There is no file “a.pdf”.",
            ),
            (
                LinkDestination::Markdown("week/Two%20walls.md#one".into()),
                "There is no note “Two walls”.",
            ),
            (
                LinkDestination::Markdown("data/a.csv".into()),
                "There is no file “data/a.csv”.",
            ),
        ] {
            assert_eq!(words_for_missing(&destination), words);
        }
    }
}
