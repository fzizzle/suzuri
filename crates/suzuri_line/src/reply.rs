//! What the line shows for what was typed: from the notes what they say, and then the files that
//! have such a name. These come first only when a name was typed with its ending.

use std::{path::Path, sync::Arc};

use crate::{
    course::{Answer, Course, Said},
    files::{Files, FoundFile, Named},
    row::{Row, file_row, found_rows, new_note_row},
    words::OtherWords,
};

/// All that a question is put to. Cheap to clone.
#[derive(Clone)]
pub struct Known {
    pub course: Course,
    pub files: Files,
    pub others: Arc<OtherWords>,
    /// What was open lately, the last one first.
    pub recent: Vec<Arc<Path>>,
}

pub struct Reply {
    pub answer: Answer,
    pub names: Vec<FoundFile>,
    named: Named,
    /// What a new note would be called.
    new_note: Option<String>,
}

impl Reply {
    /// `here` is the note that is open.
    pub fn find(typed: &str, here: Option<&Path>, known: &Known) -> Self {
        let named = Named::new(typed);
        let mut reply = Self {
            answer: Answer::default(),
            names: Vec::new(),
            named,
            new_note: None,
        };
        let named = &reply.named;
        if named.place.is_some() {
            // Only a file has a line of that number.
            reply.names = known.files.find(named, true, &known.recent);
            if !reply.names.is_empty() {
                return reply;
            }
        }
        reply.answer = known.course.ask(typed, here, &known.recent, &known.others);
        let answer = &mut reply.answer;
        let has_all = !answer.found.is_empty() && answer.said.is_none();
        let may_be_name = named.is_path() || !answer.asked.has_formula();
        if named.place.is_none() && may_be_name {
            let with_notes = named.is_path() || !has_all;
            reply.names = known.files.find(named, with_notes, &known.recent);
        }
        let is_missing = matches!(answer.said, Some(Said::Missing(_) | Said::NotTogether));
        if !reply.names.is_empty() && !has_all {
            // A name that has all of it says more than a page that has a part.
            answer.found.clear();
            answer.said = None;
        }
        let is_there = reply
            .names
            .iter()
            .any(|found| found.is_note || named.has_ending_of(found));
        if is_missing && !is_there {
            reply.new_note = suzuri_notes::name_from_line(typed);
        }
        reply
    }

    pub fn is_nothing(&self) -> bool {
        self.answer.found.is_empty() && self.answer.said.is_none() && self.names.is_empty()
    }

    /// Whether something is said, or offered, that may be too early.
    pub fn is_open(&self) -> bool {
        self.answer.is_open && (self.answer.said.is_some() || self.new_note.is_some())
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut rows = found_rows(&self.answer);
        let is_name = self.names.iter().any(|found| self.named.is_name_of(found));
        let place = if is_name { 0 } else { rows.len() };
        rows.splice(place..place, self.name_rows());
        rows.extend(self.new_note.as_deref().map(new_note_row));
        rows
    }

    pub fn name_rows(&self) -> impl Iterator<Item = Row> {
        self.names.iter().map(|found| file_row(found, &self.named))
    }
}

#[cfg(test)]
#[path = "reply_tests.rs"]
mod tests;
