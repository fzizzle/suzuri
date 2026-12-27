//! A paragraph that was changed on both sides stays in the note as it was written here, and the
//! student says later which of the two is to stay. Until then the other one is noted down here.
//!
//! Nothing of this ever changes a note by itself. A question is about the paragraph that stands in
//! the file: when that is exchanged from somewhere else, it was answered there. So two computers
//! that ask each other come to rest with the last answer, and do not go on correcting each other.

use crate::{
    join::{self, Apart},
    save::where_it_leads,
    store::{Kept, Store, Why, hash, names_in, remove, write_flushed},
};
use anyhow::{Context as _, Result, ensure};
use collections::HashSet;
use fs::Fs;
use serde::{Deserialize, Serialize};
use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::SystemTime,
};
use text::LineEnding;

const QUESTIONS: &str = "questions";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Question {
    /// Where the paragraph is in the text of [`Questions`].
    pub place: Range<usize>,
    /// Two paragraphs can have the same replacement in the same kept file.
    /// Unlike place, this stays put when the question follows edits.
    #[serde(default)]
    original_start: Option<usize>,
    pub theirs: String,
    /// What both have made theirs of.
    pub before: String,
    /// When the other one was written.
    pub written: Option<SystemTime>,
    /// The name of the kept version with the whole text of the other side.
    pub(crate) kept: String,
}

impl Question {
    /// Whether it is about the same two versions, wherever the paragraph has gone.
    pub fn is(&self, other: &Self) -> bool {
        self.original_start == other.original_start
            && self.theirs == other.theirs
            && self.kept == other.kept
    }
}

/// What is asked about a note.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Questions {
    /// The text of the note when this was written down. The places are found again by it.
    pub text: String,
    pub open: Vec<Question>,
}

#[derive(Clone, Copy, PartialEq)]
enum By {
    Student,
    SomebodyElse,
}

impl Questions {
    /// Whether nothing is lost when this is not on any page.
    pub(crate) fn have(&self, paragraph: &str) -> bool {
        self.open
            .iter()
            .any(|question| question.theirs == paragraph)
    }

    /// `text` is what the note has now.
    fn follow(&mut self, text: &str, by: By) {
        if self.text == text {
            return;
        }
        let before = std::mem::replace(&mut self.text, text.to_string());
        self.open.retain_mut(|question| {
            let Some(place) = join::follow(&before, text, &question.place) else {
                return false;
            };
            let is_same = before.get(question.place.clone()) == text.get(place.clone());
            let is_theirs = text.get(place.clone()) == Some(question.theirs.as_str());
            question.place = place;
            is_same || by == By::Student && !is_theirs
        });
    }

    fn add(&mut self, new: Vec<Question>) {
        let is_asked_anew =
            |known: &Question| new.iter().any(|new| new.place.start == known.place.start);
        self.open.retain(|known| !is_asked_anew(known));
        self.open.extend(new);
        self.open.sort_by_key(|question| question.place.start);
    }
}

/// One time that was asked, as [`Store::did_not_ask`] needs it to take back that and no more.
#[derive(Clone)]
pub struct Asked {
    note: PathBuf,
    /// What was noted down before, and what this made of it.
    before: Questions,
    after: Questions,
    /// The hash of the other version, which the file has until it is written over.
    theirs: String,
}

impl Asked {
    /// The name the note had then.
    pub fn note(&self) -> &Path {
        &self.note
    }
}

/// A note of which the other version is in the file now, and the joined text is about to be put
/// there.
pub struct Asking<'a> {
    pub note: &'a Path,
    pub apart: &'a Apart,
    /// What was in the note here.
    pub ours: &'a str,
    /// Whether that was typed here since the note was read.
    pub is_typed: bool,
    /// The whole other version.
    pub theirs: &'a str,
    pub written: Option<SystemTime>,
}

impl Store {
    /// As it was noted down last.
    pub async fn questions(&self, fs: &dyn Fs, note: &Path) -> Result<Questions> {
        match self.seen(fs, note, QUESTIONS).await? {
            Some(json) => {
                let mut questions: Questions = serde_json::from_str(&json)
                    .with_context(|| format!("what is asked about {note:?} cannot be read"))?;
                for question in &mut questions.open {
                    question.original_start.get_or_insert(question.place.start);
                }
                Ok(questions)
            }
            None => Ok(Questions::default()),
        }
    }

    /// Writes down what is asked, and all that is needed to have the other version back. The file
    /// may be written only when this has succeeded. Resolves to what [`Self::did_not_ask`] takes
    /// back.
    pub async fn ask(&self, fs: &dyn Fs, asking: Asking<'_>) -> Result<Asked> {
        let Asking { note, .. } = asking;
        let theirs = asking.theirs.as_bytes();
        let kept = self.keep_other_version(fs, note, theirs, None).await?;
        let _reading = kept.while_reading(fs).await?;
        let kept = name_of(&kept);
        let _change = self.asking.lock().await;
        let before = self.questions(fs, note).await?;
        let mut questions = before.clone();
        if !questions.open.is_empty() {
            let by = if asking.is_typed {
                By::Student
            } else {
                By::SomebodyElse
            };
            questions.follow(asking.ours, by);
        }
        questions.follow(&asking.apart.text, By::SomebodyElse);
        questions.text.clone_from(&asking.apart.text);
        let new = asking.apart.contested.iter().map(|contested| Question {
            place: contested.place.clone(),
            original_start: Some(contested.place.start),
            theirs: contested.theirs.clone(),
            before: contested.before.clone(),
            written: asking.written,
            kept: kept.clone(),
        });
        questions.add(new.collect());
        // One that was there before can be tidied away until it is noted down that it is needed.
        let tidying = self.changes.lock().await;
        let is_there = fs.is_file(&self.folder_of(note).join(&kept)).await;
        ensure!(
            is_there,
            "the other version of {note:?} is not kept any more"
        );
        self.write_questions(fs, note, &questions, true).await?;
        drop(tidying);
        let theirs = hash(theirs);
        let mut giving_way = self.giving_way.lock().await;
        giving_way.insert(note.to_path_buf(), theirs.clone());
        Ok(Asked {
            note: note.to_path_buf(),
            before,
            after: questions,
            theirs,
        })
    }

    /// The joined text did not come into the file after all. What has been asked or answered since
    /// stays. `now_at` is the name the note has now, as far as the caller knows.
    pub async fn did_not_ask(&self, fs: &dyn Fs, asked: &Asked, now_at: &Path) -> Result<()> {
        let _change = self.asking.lock().await;
        // The note does not get another name in the middle of this.
        let _moving = self.changes.lock().await;
        let mut giving_way = self.giving_way.lock().await;
        if giving_way.get(&asked.note) == Some(&asked.theirs) {
            giving_way.remove(&asked.note);
        }
        drop(giving_way);
        // Both are looked at: the store may not have heard of the new name yet.
        self.take_back_at(fs, &asked.note, asked).await?;
        if now_at != asked.note {
            self.take_back_at(fs, now_at, asked).await?;
        }
        Ok(())
    }

    /// Takes out of the list at `note` what `asked` has put into it.
    async fn take_back_at(&self, fs: &dyn Fs, note: &Path, asked: &Asked) -> Result<()> {
        let Asked { before, after, .. } = asked;
        let mut now = self.questions(fs, note).await?;
        // With nothing left, somebody has answered, or the list went to another name.
        if now.open.is_empty() {
            return Ok(());
        }
        if now == *after {
            return self.write_questions(fs, note, before, false).await;
        }
        let is_in = |list: &[Question], question: &Question| list.iter().any(|q| q.is(question));
        now.open
            .retain(|open| !is_in(&after.open, open) || is_in(&before.open, open));
        for dropped in &before.open {
            if is_in(&after.open, dropped) || is_in(&now.open, dropped) {
                continue;
            }
            if let Some(place) = join::follow(&before.text, &now.text, &dropped.place)
                && !now.open.iter().any(|open| open.place.start == place.start)
            {
                let mut question = dropped.clone();
                question.place = place;
                now.open.push(question);
            }
        }
        now.open.sort_by_key(|question| question.place.start);
        self.write_questions(fs, note, &now, false).await
    }

    /// What is still asked now that somebody else has put `file` into the note.
    pub async fn questions_in(&self, fs: &dyn Fs, note: &Path, file: &str) -> Result<Questions> {
        // A page writes the note first and then says what became of the questions.
        self.wait_until_saved(fs, note).await;
        let giving_way = self.giving_way.lock().await.get(note).cloned();
        let is_giving_way = giving_way.is_some_and(|theirs| theirs == hash(file.as_bytes()));
        // Both versions stand in the file for the moment in which they are taken apart.
        if is_giving_way || join::has_marks(file) {
            return self.questions(fs, note).await;
        }
        self.follow_questions(fs, note, file, By::SomebodyElse)
            .await
    }

    /// A page has put `text` into the file.
    pub(crate) async fn questions_saved(&self, fs: &dyn Fs, note: &Path, text: &str) -> Result<()> {
        self.giving_way.lock().await.remove(note);
        let follow = self.follow_questions(fs, note, text, By::Student);
        follow.await.map(drop)
    }

    async fn follow_questions(
        &self,
        fs: &dyn Fs,
        note: &Path,
        text: &str,
        by: By,
    ) -> Result<Questions> {
        let _change = self.asking.lock().await;
        let before = self.questions(fs, note).await?;
        if before.open.is_empty() || before.text == text {
            return Ok(before);
        }
        let mut after = before.clone();
        after.follow(text, by);
        self.write_questions(fs, note, &after, false).await?;
        Ok(after)
    }

    /// The paragraph stays as it is.
    pub async fn answer(&self, fs: &dyn Fs, note: &Path, question: &Question) -> Result<()> {
        let _change = self.asking.lock().await;
        let mut questions = self.questions(fs, note).await?;
        questions.open.retain(|open| !open.is(question));
        self.write_questions(fs, note, &questions, false).await
    }

    /// An answer was taken back. `page` is what is on the page now, and has the paragraph at the
    /// place of the question.
    pub async fn ask_again(
        &self,
        fs: &dyn Fs,
        note: &Path,
        page: &str,
        question: &Question,
    ) -> Result<()> {
        let mut question = question.clone();
        if !fs.is_file(&self.folder_of(note).join(&question.kept)).await {
            let theirs = question.theirs.as_bytes();
            question.kept = name_of(&self.keep_other_version(fs, note, theirs, None).await?);
        }
        // The page can be saved at this moment, or not yet.
        let file = where_it_leads(fs, note).await?;
        let last_saved = self.last_saved(&file).await;
        let _saved = last_saved.lock().await;
        let mut text = page.to_string();
        if let Ok(mut file) = fs.load(&file).await {
            LineEnding::normalize(&mut file);
            if let Some(place) = join::follow(page, &file, &question.place) {
                question.place = place;
                text = file;
            }
        }
        let _change = self.asking.lock().await;
        let mut questions = self.questions(fs, note).await?;
        questions.follow(&text, By::Student);
        questions.text = text;
        questions.add(vec![question]);
        self.write_questions(fs, note, &questions, true).await
    }

    /// Without a word, as the student knows of both.
    pub async fn keep_other_version(
        &self,
        fs: &dyn Fs,
        note: &Path,
        text: &[u8],
        missing: Option<&[String]>,
    ) -> Result<Kept> {
        let why = Why::OtherVersion;
        self.keep_and_tell(fs, note, text, missing, why, false)
            .await
    }

    async fn write_questions(
        &self,
        fs: &dyn Fs,
        note: &Path,
        questions: &Questions,
        is_new: bool,
    ) -> Result<()> {
        let path = self.seen_path(note, QUESTIONS);
        if questions.open.is_empty() {
            return remove(fs, &path).await;
        }
        self.make_folder_of_seen(fs).await?;
        let text = serde_json::to_vec(questions)?;
        write_flushed(fs, &path, &text, is_new).await
    }

    /// The names of the kept versions that a question is still about. Fails if one of them cannot
    /// be told, so that none is taken for old.
    pub(crate) async fn asked_about(&self, fs: &dyn Fs) -> Result<HashSet<String>> {
        let folder = self.folder_of_seen();
        let mut names = HashSet::default();
        for name in names_in(fs, &folder).await? {
            if is_of_questions(Path::new(&name)) {
                let questions: Questions =
                    serde_json::from_str(&fs.load(&folder.join(name)).await?)?;
                names.extend(questions.open.into_iter().map(|question| question.kept));
            }
        }
        Ok(names)
    }
}

/// Such a file is there until there is an answer, however long that takes.
pub(crate) fn is_of_questions(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == QUESTIONS)
}

fn name_of(kept: &Kept) -> String {
    let name = kept.path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}
