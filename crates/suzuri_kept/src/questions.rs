//! A paragraph that was changed on both sides stays in the note as it was written here, and the
//! student says later which of the two is to stay. Until then the other one is noted down here.
//!
//! Nothing of this ever changes a note by itself. A question is about the paragraph that stands in
//! the file: when that is exchanged from somewhere else, it was answered there. So two computers
//! that ask each other come to rest with the last answer, and do not go on correcting each other.

use crate::{
    join::{self, Apart},
    save::{text_in, where_it_leads},
    store::{Kept, Store, Why, hash, names_in, remove, time_in, write_flushed},
};
use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, Local};
use collections::HashSet;
use fs::Fs;
use serde::{Deserialize, Serialize};
use std::{
    ops::Range,
    path::{Path, PathBuf},
    time::SystemTime,
};
use uuid::Uuid;

pub(crate) const QUESTIONS: &str = "questions";
/// So many attempts are noted down for one note. Of more, the oldest came to an end long ago: its
/// window was closed, and nobody said so.
const ATTEMPTS_AT_MOST: usize = 8;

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

/// All that is noted down about a note.
///
/// Whoever puts two versions together asks first, and only then writes the joined text into the
/// file. In between nobody knows whether it will get there. So what is asked about the file as it
/// is stands apart from what each attempt still hopes for, and an attempt that comes to nothing
/// takes nothing with it but itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Noted {
    /// What is asked about the file as it is, whatever becomes of the attempts.
    settled: Questions,
    /// In the order in which they asked. Each is here until the file has its text, or it is taken
    /// back.
    attempts: Vec<Attempt>,
}

/// The two versions of a note are being put together, and something is asked about them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Attempt {
    id: Uuid,
    /// The run of the program in which it was made. Nobody goes on with one of another run.
    run: Uuid,
    /// What was in the note here, and whether that was typed here.
    ours: String,
    is_typed: bool,
    /// A hash of the other version, which is in the file until the joined text is.
    theirs: String,
    /// The joined text.
    text: String,
    asked: Vec<Question>,
    /// The file has changed since, so that nobody counts on this one any more. Its text can come
    /// all the same: two windows can both have looked at the file before either of them saved.
    is_late: bool,
    /// What it asks has been settled, for certain or as a guess. It is not guessed a second time, as
    /// its questions can have ended since.
    is_settled: bool,
}

/// How [`Noted`] is written down. A program from before the attempts were noted down reads and
/// writes `list` and no more. Without an attempt that is all there is, as it was then.
#[derive(Serialize, Deserialize)]
struct NotedFile {
    #[serde(flatten)]
    list: Questions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    noted: Option<Noted>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum By {
    Student,
    SomebodyElse,
}

impl Questions {
    /// Leaves only what is lost if no page has it. Each question has its paragraph once.
    pub(crate) fn take_out_of(&self, missing: &mut Vec<String>) {
        for question in &self.open {
            let mut paragraphs = missing.iter();
            if let Some(index) = paragraphs.position(|paragraph| *paragraph == question.theirs) {
                missing.remove(index);
            }
        }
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

    /// Each takes the place of one that was asked about the same paragraph before.
    fn add(&mut self, new: Vec<Question>) {
        let is_asked_anew =
            |known: &Question| new.iter().any(|new| new.place.start == known.place.start);
        self.open.retain(|known| !is_asked_anew(known));
        self.open.extend(new);
        self.open.sort_by_key(|question| question.place.start);
    }
}

impl Attempt {
    /// Makes of what is asked about a file what is asked once this text is in it.
    fn add_to(&self, questions: &mut Questions) {
        let mut direct = questions.clone();
        direct.follow(&self.text, By::SomebodyElse);
        let by = if self.is_typed {
            By::Student
        } else {
            By::SomebodyElse
        };
        questions.follow(&self.ours, by);
        questions.follow(&self.text, By::SomebodyElse);
        // The page can be older than the file, and lack a paragraph that is asked about there.
        direct
            .open
            .retain(|question| !questions.open.iter().any(|open| open.is(question)));
        questions.open.extend(direct.open);
        questions.add(self.asked.clone());
    }

    /// What it asks about paragraphs that stand in `text`, and are not the other version there.
    fn asked_in(&self, text: &str) -> Vec<Question> {
        let mut questions = Questions {
            text: self.text.clone(),
            open: self.asked.clone(),
        };
        questions.follow(text, By::Student);
        questions.open
    }
}

impl Noted {
    fn read(json: &str) -> serde_json::Result<Self> {
        let NotedFile { list, noted } = serde_json::from_str(json)?;
        let mut noted = noted.unwrap_or(Self {
            settled: list,
            attempts: Vec::new(),
        });
        for question in &mut noted.settled.open {
            question.original_start.get_or_insert(question.place.start);
        }
        Ok(noted)
    }

    fn write(&self) -> serde_json::Result<Vec<u8>> {
        serde_json::to_vec(&NotedFile {
            list: self.list(),
            noted: (!self.attempts.is_empty()).then(|| self.clone()),
        })
    }

    /// The one place that says what is asked: what is settled, and on top of it each attempt that
    /// is under way.
    fn list(&self) -> Questions {
        let mut list = self.settled.clone();
        for attempt in self.attempts.iter().filter(|attempt| !attempt.is_late) {
            attempt.add_to(&mut list);
        }
        list
    }

    /// The names of the kept versions that any of it is about.
    fn kept(&self) -> impl Iterator<Item = &str> {
        let asked = self.attempts.iter().flat_map(|attempt| &attempt.asked);
        let questions = self.settled.open.iter().chain(asked);
        questions.map(|question| question.kept.as_str())
    }

    /// The file has `text` now, saved by a page or read from it. What an attempt asks is settled
    /// when its text is saved. `run` is this run of the program.
    fn follow(&mut self, text: &str, by: By, run: Uuid) {
        let hash = hash(text.as_bytes());
        // Nobody can say any more what became of one of another run, so the file has to.
        let is_over = |attempt: &Attempt| attempt.run != run;
        let mut is_that_of_an_attempt = false;
        for attempt in &mut self.attempts {
            if attempt.text == text && (by == By::Student || is_over(attempt)) {
                attempt.add_to(&mut self.settled);
                attempt.is_settled = true;
                is_that_of_an_attempt = true;
            }
        }
        // Until the joined text is written, what was there is no answer to anything. Once it is
        // there, whoever has written it says so.
        let is_awaited = |attempt: &Attempt| {
            !is_over(attempt) && (attempt.theirs == hash || attempt.text == text)
        };
        if by == By::SomebodyElse && self.attempts.iter().any(is_awaited) {
            return;
        }
        self.settled.follow(text, by);
        for attempt in &mut self.attempts {
            // The page can have been written on before it was saved. Then the paragraphs say whose
            // text it can be: rather one question too many than one too few.
            let can_be_saved = if is_over(attempt) {
                !attempt.is_late
            } else {
                by == By::Student
            };
            if !is_that_of_an_attempt && can_be_saved && !attempt.is_settled {
                let asked = attempt.asked_in(text);
                attempt.is_settled = !asked.is_empty();
                self.settled.add(asked);
            }
            attempt.is_late |= attempt.theirs != hash;
        }
        self.attempts.retain(|attempt| !is_over(attempt));
        // One page has saved. Another one with the same text can still do so.
        let mut attempts = self.attempts.iter();
        if by == By::Student
            && let Some(saved) = attempts.position(|attempt| attempt.text == text)
        {
            self.attempts.remove(saved);
        }
        // Else each saving would be a change of the list, with nothing in it.
        if self.settled.open.is_empty() {
            self.settled.text.clear();
        }
    }

    /// Another note can have had the name before `at`. Nothing is asked about that one here.
    pub(crate) fn forget_before(&mut self, at: DateTime<Local>) {
        let at = at.naive_local();
        let is_since =
            |question: &Question| time_in(&question.kept).is_none_or(|kept_at| kept_at >= at);
        self.settled.open.retain(is_since);
        self.attempts
            .retain(|attempt| attempt.asked.iter().all(is_since));
    }

    /// Takes in what was noted down under the name that the note has now, while this was still under
    /// the one before. `file` is what is in the file, if that can be told, and `by` whom.
    pub(crate) fn take_in(&mut self, mut newer: Self, file: Option<String>, by: By, run: Uuid) {
        let last = Some(&newer.settled.text).filter(|text| !text.is_empty());
        if let Some(text) = file.or(last.cloned()) {
            self.follow(&text, by, run);
            newer.follow(&text, By::SomebodyElse, run);
            self.settled.add(newer.settled.open);
            if !self.settled.open.is_empty() {
                self.settled.text = text;
            }
        }
        self.attempts.extend(newer.attempts);
    }
}

/// One time that was asked, as [`Store::did_not_ask`] needs it to take back that and no more.
#[derive(Clone)]
pub struct Asked {
    attempt: Uuid,
    note: PathBuf,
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
        Ok(self.noted(fs, note).await?.list())
    }

    pub(crate) async fn noted(&self, fs: &dyn Fs, note: &Path) -> Result<Noted> {
        match self.seen(fs, note, QUESTIONS).await? {
            Some(json) => Noted::read(&json)
                .with_context(|| format!("what is asked about {note:?} cannot be read")),
            None => Ok(Noted::default()),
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
        let asked = asking.apart.contested.iter().map(|contested| Question {
            place: contested.place.clone(),
            original_start: Some(contested.place.start),
            theirs: contested.theirs.clone(),
            before: contested.before.clone(),
            written: asking.written,
            kept: kept.clone(),
        });
        let attempt = Attempt {
            id: Uuid::new_v4(),
            run: self.run,
            ours: asking.ours.to_string(),
            is_typed: asking.is_typed,
            theirs: hash(theirs),
            text: asking.apart.text.clone(),
            asked: asked.collect(),
            is_late: false,
            is_settled: false,
        };
        let asked = Asked {
            attempt: attempt.id,
            note: note.to_path_buf(),
        };
        let _asking = self.asking.lock().await;
        let mut noted = self.noted(fs, note).await?;
        if noted.attempts.len() >= ATTEMPTS_AT_MOST {
            noted.attempts.remove(0);
        }
        noted.attempts.push(attempt);
        // One that was there before can be tidied away until it is noted down that it is needed.
        let _tidying = self.changes.lock().await;
        let is_there = fs.is_file(&self.folder_of(note).join(&kept)).await;
        ensure!(
            is_there,
            "the other version of {note:?} is not kept any more"
        );
        self.write_noted(fs, note, &noted, true).await?;
        Ok(asked)
    }

    /// The joined text did not come into the file after all. What has been asked or answered since
    /// stays. `now_at` is the name the note has now, as far as the caller knows.
    pub async fn did_not_ask(&self, fs: &dyn Fs, asked: &Asked, now_at: &Path) -> Result<()> {
        let _asking = self.asking.lock().await;
        // The store may not have heard of the new name yet.
        for name in [asked.note.as_path(), now_at] {
            let mut noted = self.noted(fs, name).await?;
            let is_it = |attempt: &Attempt| attempt.id == asked.attempt;
            if noted.attempts.iter().any(is_it) {
                noted.attempts.retain(|attempt| !is_it(attempt));
                return self.write_noted(fs, name, &noted, false).await;
            }
        }
        Ok(())
    }

    /// What is still asked now that a page has read `read` in the file of the note, where somebody
    /// else has put it.
    pub async fn questions_in(&self, fs: &dyn Fs, note: &Path, read: &str) -> Result<Questions> {
        // A page writes the note first and then says what became of the questions.
        let still_has = self.still_has(fs, note, read).await?;
        // Both versions stand in the file for the moment in which they are taken apart.
        if still_has.is_none() || join::has_marks(read) {
            return self.questions(fs, note).await;
        }
        self.follow_questions(fs, note, read, By::SomebodyElse)
            .await
    }

    /// A page has put `text` into the file.
    pub(crate) async fn questions_saved(&self, fs: &dyn Fs, note: &Path, text: &str) -> Result<()> {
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
        let _asking = self.asking.lock().await;
        let before = self.noted(fs, note).await?;
        // Nothing is asked about most notes, and this is done with every saving.
        if before == Noted::default() {
            return Ok(before.settled);
        }
        let mut noted = before.clone();
        noted.follow(text, by, self.run);
        if noted != before {
            self.write_noted(fs, note, &noted, false).await?;
        }
        Ok(noted.list())
    }

    /// The paragraph stays as it is.
    pub async fn answer(&self, fs: &dyn Fs, note: &Path, question: &Question) -> Result<()> {
        let _asking = self.asking.lock().await;
        let mut noted = self.noted(fs, note).await?;
        noted.settled.open.retain(|open| !open.is(question));
        for attempt in &mut noted.attempts {
            attempt.asked.retain(|open| !open.is(question));
        }
        self.write_noted(fs, note, &noted, false).await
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
        if let Some(file) = text_in(fs, &file).await
            && let Some(place) = join::follow(page, &file, &question.place)
        {
            question.place = place;
            text = file;
        }
        let _asking = self.asking.lock().await;
        let mut noted = self.noted(fs, note).await?;
        noted.settled.follow(&text, By::Student);
        noted.settled.add(vec![question]);
        self.write_noted(fs, note, &noted, true).await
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

    pub(crate) async fn write_noted(
        &self,
        fs: &dyn Fs,
        note: &Path,
        noted: &Noted,
        is_new: bool,
    ) -> Result<()> {
        let path = self.seen_path(note, QUESTIONS);
        if noted.kept().next().is_none() {
            return remove(fs, &path).await;
        }
        self.make_folder_of_seen(fs).await?;
        write_flushed(fs, &path, &noted.write()?, is_new).await
    }

    pub(crate) async fn is_asked_about(&self, fs: &dyn Fs, kept: &Kept) -> Result<bool> {
        let noted = self.noted(fs, &kept.note).await?;
        Ok(noted.kept().any(|name| name == name_of(kept)))
    }

    /// The names of the kept versions that a question is still about. Fails if one of them cannot
    /// be told, so that none is taken for old.
    pub(crate) async fn asked_about(&self, fs: &dyn Fs) -> Result<HashSet<String>> {
        let folder = self.folder_of_seen();
        let mut names = HashSet::default();
        for name in names_in(fs, &folder).await? {
            if is_of_questions(Path::new(&name)) {
                let noted = Noted::read(&fs.load(&folder.join(name)).await?)?;
                names.extend(noted.kept().map(str::to_string));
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
