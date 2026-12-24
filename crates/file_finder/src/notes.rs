//! What the finder does otherwise in a folder of notes. Someone who writes notes
//! asks for one by name and means that one, open or not; Zed, made for code, takes
//! the file that is open to be the one not meant.
//!
//! - What is typed opens what matches it best. With nothing typed, Enter goes to
//!   the note before this one.
//! - Before anything was opened, the notes of the folder are listed, newest first.
//! - A new file is a note, in the folder that was meant: see `suzuri_notes`.

use std::sync::Arc;

use fuzzy_nucleo::PathMatch;
use gpui::{App, Context};
use open_path_prompt::file_finder_settings::FileFinderSettings;
use project::{ProjectPath, Worktree};
use settings::Settings as _;
use util::rel_path::RelPath;

use crate::{
    FileFinder, FileFinderDelegate, Match, ProjectPanelOrdMatch, project_path_for_search_match,
    should_hide_root_in_entry_path,
};

impl FileFinder {
    pub(crate) fn look_at_folder_again(&mut self, event: &project::Event, cx: &mut Context<Self>) {
        if matches!(
            event,
            project::Event::WorktreeUpdatedEntries(..)
                | project::Event::WorktreeAdded(_)
                | project::Event::WorktreeRemoved(_)
        ) {
            self.picker.update(cx, |picker, cx| {
                let delegate = &mut picker.delegate;
                delegate.in_notes = suzuri_notes::is_folder_of_notes(delegate.project.read(cx), cx);
            });
        }
    }
}

impl FileFinderDelegate {
    /// Whether an empty search lists the notes of the folder: nothing but the
    /// open note was opened lately.
    pub(crate) fn lists_newest_notes(&self) -> bool {
        self.in_notes
            && self
                .history_items
                .iter()
                .all(|item| Some(item) == self.currently_opened_path.as_ref())
    }

    /// What the arrow keys chose while nothing was typed.
    pub(crate) fn chosen_in_empty_search(&self) -> Option<Match> {
        (self.has_changed_selected_index && self.latest_search_query.is_none())
            .then(|| self.matches.get(self.selected_index).cloned())
            .flatten()
    }

    pub(crate) fn finish_empty_search(
        &mut self,
        lists_notes: bool,
        chosen: Option<Match>,
        cx: &App,
    ) {
        if lists_notes {
            self.list_newest_notes(cx);
        }
        let chosen = chosen.and_then(|chosen| {
            let chosen = self.path_of(&chosen, cx)?;
            self.matches
                .matches
                .iter()
                .position(|listed| self.path_of(listed, cx).as_ref() == Some(&chosen))
        });
        self.selected_index = match chosen {
            Some(index) => index,
            None if self.starts_after_open_note(cx) => 1,
            None => 0,
        };
    }

    /// The second press of the shortcut goes to the note before, as it does in a
    /// list that starts at the open file. Here that note is chosen already.
    pub(crate) fn settles_on_note_before(&mut self, cx: &App) -> bool {
        let settles = !self.has_changed_selected_index
            && self.latest_search_query.is_none()
            && self.selected_index == 1
            && self.starts_after_open_note(cx);
        self.has_changed_selected_index |= settles;
        settles
    }

    fn list_newest_notes(&mut self, cx: &App) {
        let project = self.project.read(cx);
        let hide_root = should_hide_root_in_entry_path(&project.worktree_store(), cx);
        let open_note = self.currently_opened_path.as_ref();
        let notes = suzuri_notes::newest_notes(project, cx)
            .into_iter()
            .filter(|note| open_note.is_none_or(|open_note| open_note.project != *note))
            .filter_map(|note| {
                let worktree = project.worktree_for_id(note.worktree_id, cx)?;
                let path_prefix = if hide_root {
                    RelPath::empty_arc()
                } else {
                    worktree.read(cx).root_name().into()
                };
                Some(Match::Search(ProjectPanelOrdMatch(PathMatch {
                    score: 0.0,
                    positions: Vec::new(),
                    worktree_id: note.worktree_id.to_usize(),
                    path: note.path,
                    path_prefix,
                    is_dir: false,
                    distance_to_relative_ancestor: usize::MAX,
                })))
            })
            .collect::<Vec<_>>();
        self.matches.matches.extend(notes);
    }

    /// Whether Enter goes past the first entry, which is the note already open.
    fn starts_after_open_note(&self, cx: &App) -> bool {
        self.in_notes
            && FileFinderSettings::get_global(cx).skip_focus_for_active_in_search
            && self.matches.len() > 1
            && self.currently_opened_path.as_ref().is_some_and(|opened| {
                self.matches
                    .get(0)
                    .and_then(|first| self.path_of(first, cx))
                    .is_some_and(|first| first == opened.project)
            })
    }

    fn path_of(&self, entry: &Match, cx: &App) -> Option<ProjectPath> {
        match entry {
            Match::History { path, .. } => Some(path.project.clone()),
            Match::Search(path_match) => Some(project_path_for_search_match(
                &self.project,
                &path_match.0,
                cx,
            )),
            Match::CreateNew(path) => Some(path.clone()),
            Match::Absolute(_) | Match::Channel { .. } => None,
        }
    }

    pub(crate) fn path_of_new_note(&self, typed: &RelPath, worktree: &Worktree) -> Arc<RelPath> {
        let open_note = self
            .open_note
            .as_ref()
            .filter(|opened| opened.worktree_id == worktree.id())
            .map(|opened| &*opened.path);
        suzuri_notes::new_note_path(typed, open_note, worktree)
    }
}

#[cfg(test)]
mod tests;
