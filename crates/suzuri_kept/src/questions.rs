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
use collections::{HashMap, HashSet};
use fs::Fs;
use serde::{Deserialize, Serialize};
use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::SystemTime,
};
use text::LineEnding;

const QUESTIONS: &str = "questions";

/// Stands behind a question in [`Attempts`] as an attempt does, but no attempt has this number.
const BEFORE: u64 = 0;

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

/// What only this run of the program knows about asking. The list on the disk does not say who
/// asked a question, and two attempts can ask the very same about the very same file.
#[derive(Default)]
pub(crate) struct Attempts {
    last: u64,
    /// Who stands behind a question that was asked in this run, without those that came to
    /// nothing; [`BEFORE`] for one that was there when an attempt began, and never comes to
    /// nothing. A question that is not here stays. Only [`Attempts::forget`] takes one out: a
    /// question that is missing from a list need not be answered, another attempt can have put
    /// it aside. So one that came to nothing stays here, with its texts, until the program ends.
    askers: Vec<(Question, Vec<u64>)>,
    /// The notes whose file is about to be written with a question open: for each attempt a hash
    /// of what is there until then.
    giving_way: HashMap<PathBuf, Vec<(u64, String)>>,
}

impl Attempts {
    /// An attempt has noted down `asked` where `before` was there, and is about to write over a
    /// file with the hash `file`.
    fn begin(&mut self, note: &Path, file: String, asked: &[Question], before: &[Question]) -> u64 {
        self.last += 1;
        let attempt = self.last;
        let is_known = |askers: &[(Question, Vec<u64>)], question: &Question| {
            askers.iter().any(|(known, _)| known.is(question))
        };
        for question in before {
            if !is_known(&self.askers, question) {
                self.askers.push((question.clone(), vec![BEFORE]));
            }
        }
        for question in asked {
            if !is_known(&self.askers, question) {
                self.askers.push((question.clone(), Vec::new()));
            }
            for (known, askers) in &mut self.askers {
                if known.is(question) {
                    askers.push(attempt);
                }
            }
        }
        let giving_way = self.giving_way.entry(note.to_path_buf()).or_default();
        giving_way.push((attempt, file));
        attempt
    }

    fn came_to_nothing(&mut self, attempt: u64) {
        for (_, askers) in &mut self.askers {
            askers.retain(|asker| *asker != attempt);
        }
        for giving_way in self.giving_way.values_mut() {
            giving_way.retain(|(asker, _)| *asker != attempt);
        }
    }

    /// The student or the file has decided about the question: it was answered, its paragraph
    /// was exchanged, or it was asked back. Who asked it until now says nothing any more.
    fn forget(&mut self, question: &Question) {
        self.askers.retain(|(known, _)| !known.is(question));
    }

    /// False once every attempt that asked it has come to nothing.
    fn stands(&self, question: &Question) -> bool {
        let mut askers = self.askers.iter();
        !askers.any(|(known, askers)| askers.is_empty() && known.is(question))
    }

    fn is_giving_way(&self, note: &Path, file: &str) -> bool {
        let file = hash(file.as_bytes());
        let giving_way = self.giving_way.get(note);
        giving_way.is_some_and(|attempts| attempts.iter().any(|(_, there)| *there == file))
    }

    pub(crate) fn note_moved(&mut self, old: &Path, new: &Path) {
        if let Some(moved) = self.giving_way.remove(old) {
            let giving_way = self.giving_way.entry(new.to_path_buf()).or_default();
            giving_way.extend(moved);
        }
    }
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

    /// What is left of this list once `asked` has come to nothing: without what nobody else
    /// stands behind, and with what it had put aside.
    fn without(mut self, asked: &Asked, attempts: &Attempts) -> Self {
        let Asked { before, after, .. } = asked;
        let is_in = |list: &[Question], question: &Question| list.iter().any(|q| q.is(question));
        self.open.retain(|open| attempts.stands(open));
        let left_on = after.open.iter();
        let left_on = left_on
            .filter(|question| is_in(&before.open, question) && attempts.stands(question))
            .collect::<Vec<_>>();
        // With nothing noted in between, the list before is exactly right.
        if self.text == after.text
            && self.open.len() == left_on.len()
            && left_on.iter().all(|question| is_in(&self.open, question))
        {
            let mut list = before.clone();
            list.open.retain(|open| attempts.stands(open));
            return list;
        }
        // The file of a list goes with its last question, and the text with it.
        if self.text.is_empty() {
            self.text.clone_from(&before.text);
        }
        // Also where the question that had taken its place was answered since: rather one question
        // more than one less.
        for dropped in &before.open {
            let is_still_there = is_in(&after.open, dropped) || is_in(&self.open, dropped);
            if is_still_there || !attempts.stands(dropped) {
                continue;
            }
            if let Some(place) = join::follow(&before.text, &self.text, &dropped.place)
                && !self.open.iter().any(|open| open.place.start == place.start)
            {
                let mut question = dropped.clone();
                question.place = place;
                self.open.push(question);
            }
        }
        self.open.sort_by_key(|question| question.place.start);
        self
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
    attempt: u64,
    note: PathBuf,
    /// What was noted down before, and what this made of it.
    before: Questions,
    after: Questions,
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
        let new = new.collect::<Vec<_>>();
        questions.add(new.clone());
        // One that was there before can be tidied away until it is noted down that it is needed.
        let tidying = self.changes.lock().await;
        let is_there = fs.is_file(&self.folder_of(note).join(&kept)).await;
        ensure!(
            is_there,
            "the other version of {note:?} is not kept any more"
        );
        self.write_questions(fs, note, &questions, true).await?;
        // Before the note can get another name, which takes this along.
        let mut attempts = self.attempts.lock().await;
        let attempt = attempts.begin(note, hash(theirs), &new, &before.open);
        drop(tidying);
        Ok(Asked {
            attempt,
            note: note.to_path_buf(),
            before,
            after: questions,
        })
    }

    /// The joined text did not come into the file after all. What has been asked or answered since
    /// stays. `now_at` is the name the note has now, as far as the caller knows.
    pub async fn did_not_ask(&self, fs: &dyn Fs, asked: &Asked, now_at: &Path) -> Result<()> {
        // The note is not saved in the middle of this.
        let file = where_it_leads(fs, now_at).await;
        let file = file.unwrap_or_else(|_| now_at.to_path_buf());
        let last_saved = self.last_saved(&file).await;
        let last_saved = last_saved.lock().await;
        let _change = self.asking.lock().await;
        // The note does not get another name in the middle of this.
        let _moving = self.changes.lock().await;
        let mut attempts = self.attempts.lock().await;
        attempts.came_to_nothing(asked.attempt);
        // Both are looked at: the store may not have heard of the new name yet.
        let mut names = vec![asked.note.as_path()];
        if now_at != asked.note {
            names.push(now_at);
        }
        let mut lists = Vec::new();
        for name in names {
            let list = self.questions(fs, name).await?;
            if !list.open.is_empty() {
                lists.push((name, list));
            }
        }
        // With a list under neither name, what was put aside still has to come back. The text of
        // a list went with its last question: what a page has saved since is followed below.
        let mut saved_since = None;
        if lists.is_empty() {
            lists.push((now_at, Questions::default()));
            if let Ok(mut text) = fs.load(&file).await {
                LineEnding::normalize(&mut text);
                saved_since = Some(text).filter(|text| last_saved.has(text));
            }
        }
        for (name, list) in lists {
            let mut left = list.without(asked, &attempts);
            if let Some(text) = &saved_since {
                left.follow(text, By::Student);
            }
            self.write_questions(fs, name, &left, false).await?;
        }
        Ok(())
    }

    /// What is still asked now that somebody else has put `file` into the note.
    pub async fn questions_in(&self, fs: &dyn Fs, note: &Path, file: &str) -> Result<Questions> {
        // A page writes the note first and then says what became of the questions.
        self.wait_until_saved(fs, note).await;
        // Both versions stand in the file for the moment in which they are taken apart.
        if join::has_marks(file) {
            return self.questions(fs, note).await;
        }
        self.follow_questions(fs, note, file, By::SomebodyElse)
            .await
    }

    /// A page has put `text` into the file.
    pub(crate) async fn questions_saved(&self, fs: &dyn Fs, note: &Path, text: &str) -> Result<()> {
        self.attempts.lock().await.giving_way.remove(note);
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
        // Until the joined text is written, what was there is no answer to it. Looked at only
        // now, as the question can have been written down while this waited for its turn.
        if by == By::SomebodyElse && self.attempts.lock().await.is_giving_way(note, text) {
            return Ok(before);
        }
        let mut after = before.clone();
        after.follow(text, by);
        self.write_questions(fs, note, &after, false).await?;
        let mut attempts = self.attempts.lock().await;
        for question in &before.open {
            if !after.open.iter().any(|open| open.is(question)) {
                attempts.forget(question);
            }
        }
        Ok(after)
    }

    /// The paragraph stays as it is.
    pub async fn answer(&self, fs: &dyn Fs, note: &Path, question: &Question) -> Result<()> {
        let _change = self.asking.lock().await;
        let mut questions = self.questions(fs, note).await?;
        questions.open.retain(|open| !open.is(question));
        self.write_questions(fs, note, &questions, false).await?;
        self.attempts.lock().await.forget(question);
        Ok(())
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
        self.attempts.lock().await.forget(&question);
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
