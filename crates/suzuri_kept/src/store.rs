//! The folder of kept versions. Each note has a folder in it, and each version is a file whose name
//! says when and why it was kept.

use crate::left_behind::clean_folder;
use crate::{join, names::Home, questions::is_of_questions, save::text_in, taking_apart::Syncs};
use anyhow::{Context as _, Result};
use chrono::{DateTime, Local, NaiveDateTime, TimeDelta};
use collections::{HashMap, HashSet};
use fs::{FileLockKind, Fs, MTime, RemoveOptions, RenameOptions};
use futures::{
    StreamExt as _,
    lock::{Mutex, OwnedMutexGuard},
};
use sha2::{Digest as _, Sha256};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

/// The path when this folder was made. Later moves are in the names table.
pub(crate) const OF_NOTE: &str = ".note";
/// Stands before the name of a version that nobody was told of yet.
const UNTOLD: &str = ".untold ";
/// Stands before the name of a text that is being written over in its file at this moment.
const WRITTEN_OVER: &str = ".written over ";
/// Locked as long as a text is being written over.
pub(crate) const WRITING: &str = ".writing";
/// How the time is written in the name of a version.
const WHEN: &str = "%Y-%m-%d %H.%M.%S%.3f";
const KEPT_FOR: TimeDelta = TimeDelta::days(90);
/// In bytes, all notes together.
const KEPT_AT_MOST: u64 = 200 * 1024 * 1024;
/// How long to keep marks about a note that has not been opened.
const SEEN_FOR: TimeDelta = TimeDelta::days(365);
/// Has the folders in which a file can be left behind, a line each.
const FOLDERS: &str = ".folders";
/// Has the text of each note that was in its file last, for the next start.
const SEEN: &str = ".seen";
/// So many of the last versions are looked through for what is to be kept.
const LOOKED_THROUGH: usize = 20;

/// Why a version was kept. It is in the name of its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It was in the file when the note was saved, and no page had seen it.
    CameWhileSaving,
    /// It was on the disk beside the note after the program ended in the middle of saving.
    LeftBehind,
    /// The page followed its file, or was joined with it, and this was on it.
    GaveWay,
    /// Undo took it off the page, and somebody else had written it.
    Undone,
    /// The note was deleted somewhere else, with the page still open.
    Deleted,
    /// It was asked about, and then the file had yet another version.
    Replaced,
    /// It was in the file when Suzuri saw it last, and the file was changed since.
    WhileClosed,
    /// It was not saved, and its page could not be opened again.
    NotOpened,
    /// A cell or property still had words that could not reach its note.
    NotWritten,
    /// A sync program put it into a second file beside the note.
    SecondFile,
    /// A paragraph was changed on both sides, and this is the whole text of the side that is not in
    /// the note.
    OtherVersion,
}

impl Why {
    pub fn words(self) -> &'static str {
        match self {
            Self::CameWhileSaving => "came while saving",
            Self::LeftBehind => "left when Suzuri ended",
            Self::GaveWay => "before a change from elsewhere",
            Self::Undone => "taken out by undo",
            Self::Deleted => "deleted elsewhere",
            Self::Replaced => "not answered",
            Self::WhileClosed => "changed while closed",
            Self::NotOpened => "unsaved",
            Self::NotWritten => "not written",
            Self::SecondFile => "from a second file",
            Self::OtherVersion => "the other version",
        }
    }

    /// The note was changed by somebody else, as agents do it all day.
    pub fn is_change(self) -> bool {
        matches!(self, Self::GaveWay | Self::WhileClosed)
    }

    const ALL: [Self; 11] = [
        Self::CameWhileSaving,
        Self::LeftBehind,
        Self::GaveWay,
        Self::Undone,
        Self::Deleted,
        Self::Replaced,
        Self::WhileClosed,
        Self::NotOpened,
        Self::NotWritten,
        Self::SecondFile,
        Self::OtherVersion,
    ];

    fn of(path: &Path) -> Option<Self> {
        let name = path.file_stem()?.to_string_lossy();
        let mut all = Self::ALL.into_iter();
        all.find(|why| name.ends_with(why.words()))
    }
}

/// A version of a note that is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub note: PathBuf,
    pub path: PathBuf,
    /// Of another note, which had the name before.
    pub is_left: bool,
}

impl Kept {
    /// Hold this as long as a comparison is open. Other windows can read it too.
    pub async fn while_reading(&self, fs: &dyn Fs) -> Result<Option<fs::FileLock>> {
        // Cleanup ignores hidden backups. Opening one on a full disk must create no files.
        if self.is_backup() {
            return Ok(None);
        }
        let lock = self.path.with_file_name(".reading");
        Ok(Some(fs.lock_file(&lock, fs::FileLockKind::Shared).await?))
    }

    pub(crate) fn is_backup(&self) -> bool {
        self.path.file_name().is_some_and(|name| {
            let name = name.to_string_lossy();
            name.starts_with(WRITTEN_OVER)
                || fs::label_beside(&name).is_some_and(|label| label.starts_with("aside-"))
        })
    }

    pub fn why(&self) -> Option<Why> {
        if self.is_backup() {
            return Some(Why::LeftBehind);
        }
        Why::of(&self.path)
    }

    /// The day and the time, as they are in the name of the file.
    pub fn when(&self) -> Option<DateTime<Local>> {
        let time = time_in(self.path.file_name()?.to_str()?)?;
        time.and_local_timezone(Local).earliest()
    }
}

/// The last one, as the name of the note stands before it and can have a time too.
fn time_in(name: &str) -> Option<NaiveDateTime> {
    const LENGTH: usize = "2026-12-25 10.20.30.456".len();
    let mut starts = name.char_indices().rev();
    starts.find_map(|(start, _)| {
        let time = name.get(start..start + LENGTH)?;
        NaiveDateTime::parse_from_str(time, WHEN).ok()
    })
}

/// Whoever needs several of its locks at once takes them in this order, so that no two wait for
/// each other: that of [`Store::last_saved`], `asking`, `changes`.
#[derive(Clone)]
pub struct Store {
    /// A single operation uses the homes it found at its start.
    pub(crate) homes: Option<Vec<Home>>,
    /// Told the number and the time of the file that a save has put at the name of the note, at the
    /// moment it is there: the note can be renamed before anybody could look.
    pub placed: Option<Arc<dyn Fn(u64, MTime) + Send + Sync>>,
    pub(crate) folder: PathBuf,
    /// Tells what this run of the program has begun from what an earlier one left.
    pub(crate) run: Uuid,
    /// Held as long as this run of the program lasts, whatever else the store can be given.
    goes_on: Arc<Mutex<Option<fs::FileLock>>>,
    /// The folders that are noted down in this run of the program.
    noted_folders: Arc<Mutex<HashSet<PathBuf>>>,
    /// One change of the folder at a time.
    pub(crate) changes: Arc<Mutex<()>>,
    pub(crate) names: Arc<parking_lot::Mutex<crate::names::Names>>,
    pub(crate) naming: Arc<Mutex<()>>,
    notes: Arc<Mutex<HashMap<PathBuf, Arc<Mutex<LastSaved>>>>>,
    /// One change of what is asked at a time.
    pub(crate) asking: Arc<Mutex<()>>,
    pub(crate) syncs: Syncs,
}

/// What was put into the file of a note last, and by which page.
#[derive(Default)]
pub(crate) struct LastSaved {
    page: u64,
    text: String,
    /// The texts from which that one was made here, one after the other.
    before: VecDeque<String>,
}

impl LastSaved {
    /// `expected` is what the page took to be in the file before.
    pub(crate) fn set(&mut self, page: u64, text: &str, expected: &str) {
        const AT_MOST: usize = 100;

        let expected = hash(expected.as_bytes());
        if expected != self.text {
            self.before.clear();
        }
        self.before.push_back(expected);
        if self.before.len() > AT_MOST {
            self.before.pop_front();
        }
        self.page = page;
        self.text = hash(text.as_bytes());
    }

    pub(crate) fn is(&self, page: u64, text: &str) -> bool {
        self.page == page && self.has(text)
    }

    /// Whether a page put this there last, whichever it was.
    pub(crate) fn has(&self, text: &str) -> bool {
        self.text == hash(text.as_bytes())
    }
}

/// Tells one text from another, whatever the time of its file says.
pub fn base_digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            homes: None,
            placed: None,
            run: Uuid::new_v4(),
            goes_on: Default::default(),
            noted_folders: Default::default(),
            changes: Default::default(),
            names: Default::default(),
            naming: Default::default(),
            notes: Default::default(),
            asking: Default::default(),
            syncs: Default::default(),
        }
    }

    /// A note is saved by one page at a time.
    pub(crate) async fn last_saved(&self, note: &Path) -> Arc<Mutex<LastSaved>> {
        let mut notes = self.notes.lock().await;
        notes.entry(note.to_path_buf()).or_default().clone()
    }

    /// While a note is being saved, its file looks as if somebody else had changed it.
    pub async fn wait_until_saved(&self, note: &Path) {
        self.last_saved(note).await.lock().await;
    }

    /// Whether the file still has what a page has `read` in it. A page can have taken its time to
    /// say so, and then it says nothing any more: whoever has written the new text, or reads it,
    /// says what is so now. As long as this is held, no page is saved.
    pub(crate) async fn still_has(
        &self,
        fs: &dyn Fs,
        note: &Path,
        read: &str,
    ) -> Result<Option<OwnedMutexGuard<LastSaved>>> {
        let last_saved = self.last_saved(note).await.lock_owned().await;
        let text = text_in(fs, note).await;
        Ok(text.is_some_and(|text| text == read).then_some(last_saved))
    }

    pub(crate) fn folder_of(&self, home: &Home) -> PathBuf {
        self.folder.join(&home.folder)
    }

    /// Keeps `text`, unless a version is there that has all of it, or at least the paragraphs
    /// `missing` in the note, each as often as `text` has it. Nobody is told of it yet.
    pub async fn keep(
        &self,
        fs: &dyn Fs,
        note: &Path,
        text: &[u8],
        missing: Option<&[String]>,
        why: Why,
    ) -> Result<Kept> {
        self.keep_and_tell(fs, note, text, missing, why, true).await
    }

    pub(crate) async fn keep_and_tell(
        &self,
        fs: &dyn Fs,
        note: &Path,
        text: &[u8],
        missing: Option<&[String]>,
        why: Why,
        is_told: bool,
    ) -> Result<Kept> {
        let _change = self.changes.lock().await;
        let kept = self.keep_alone(fs, note, text, missing, why, is_told).await;
        kept.with_context(|| format!("The version before could not be kept ({})", why.words()))
    }

    /// Looks at a second file of the note. None if the note has all of it, or if it is kept already
    /// and was told of.
    pub async fn look_at_second_file(
        &self,
        fs: &dyn Fs,
        note: &Path,
        second: &Path,
    ) -> Result<Option<Kept>> {
        if !fs.is_file(note).await {
            return Ok(None);
        }
        let (text, second) = (fs.load(note).await?, fs.load(second).await?);
        let missing = join::gives_way(&second, &text);
        let _change = self.changes.lock().await;
        for kept in self.versions(fs, note).await? {
            if fs.load_bytes(&kept.path).await? == second.as_bytes() {
                return Ok(None);
            }
        }
        if missing.is_empty() {
            return Ok(None);
        }
        let why = Why::SecondFile;
        let kept = self.keep_alone(fs, note, second.as_bytes(), None, why, true);
        kept.await.map(Some)
    }

    async fn keep_alone(
        &self,
        fs: &dyn Fs,
        note: &Path,
        text: &[u8],
        missing: Option<&[String]>,
        why: Why,
        is_told: bool,
    ) -> Result<Kept> {
        let folder = self.make_folder(fs, note).await?;
        let path = folder.join(".reading");
        let lock = fs.try_lock_file(&path, fs::FileLockKind::Shared);
        let _reading = lock.await?.context("The store is busy")?;
        let versions = self.versions(fs, note).await?;
        for kept in versions
            .iter()
            .filter(|k| k.path.starts_with(&folder) || why == Why::OtherVersion)
            .take(LOOKED_THROUGH)
        {
            let there = fs.load_bytes(&kept.path).await?;
            let has_it = there == text
                || missing.is_some_and(|missing| {
                    let there = std::str::from_utf8(&there);
                    there.is_ok_and(|there| {
                        std::str::from_utf8(text)
                            .is_ok_and(|text| join::has_as_often(there, text, missing))
                    })
                });
            if has_it {
                if is_told {
                    self.mark_untold(fs, kept).await?;
                }
                return Ok(kept.clone());
            }
        }
        let name = note.file_stem().unwrap_or_default().to_string_lossy();
        // In front, where a tab shows it. With a dot there the file would be hidden.
        let name = name.trim_start_matches('.').chars().take(60);
        let name = name.collect::<String>();
        let extension = note.extension().unwrap_or_default().to_string_lossy();
        // No two of a note have the same time, so that it is clear which one is newer.
        let times = versions.iter().filter_map(|kept| {
            let name = kept.path.file_name()?.to_str()?;
            Some(time_in(name)?.format(WHEN).to_string())
        });
        let times = times.collect::<HashSet<_>>();
        let mut now: DateTime<Local> = Local::now();
        while times.contains(&now.format(WHEN).to_string()) {
            now += Duration::from_millis(1);
        }
        let when = now.format(WHEN);
        let path = folder.join(format!("{name}, {when}, {}.{extension}", why.words()));
        let kept = Kept {
            note: note.to_path_buf(),
            path,
            is_left: false,
        };
        // First, so that none is there that nobody is ever told of.
        if is_told {
            self.mark_untold(fs, &kept).await?;
        }
        write_new(fs, &kept.path, text).await?;
        Ok(kept)
    }

    async fn make_folder(&self, fs: &dyn Fs, note: &Path) -> Result<PathBuf> {
        let home = self.home(fs, note).await?;
        let folder = self.folder_of(&home);
        let of_note = folder.join(OF_NOTE);
        if !home.displaced && !fs.is_file(&of_note).await {
            fs.create_private_dir(&folder).await?;
            write_new(fs, &of_note, home.name.as_os_str().as_encoded_bytes()).await?;
        }
        Ok(folder)
    }

    /// The newest first, also of what another note has left under this name.
    pub async fn versions(&self, fs: &dyn Fs, note: &Path) -> Result<Vec<Kept>> {
        let mut versions = Vec::new();
        for (i, home) in self.homes(fs, note).await?.iter().enumerate() {
            let folder = self.folder_of(home);
            let names = names_in(fs, &folder).await?;
            for name in names.into_iter().filter(|n| !n.starts_with('.')) {
                versions.push(Kept {
                    note: note.into(),
                    path: folder.join(name),
                    is_left: i > 0 || home.displaced,
                });
            }
        }
        versions.sort_by_cached_key(|k| std::cmp::Reverse((k.when(), k.path.clone())));
        Ok(versions)
    }

    fn untold_mark(kept: &Kept) -> PathBuf {
        let name = kept.path.file_name().unwrap_or_default().to_string_lossy();
        kept.path.with_file_name(format!("{UNTOLD}{name}"))
    }

    async fn mark_untold(&self, fs: &dyn Fs, kept: &Kept) -> Result<()> {
        let mark = Self::untold_mark(kept);
        if !fs.is_file(&mark).await {
            write_new(fs, &mark, b"").await?;
        }
        Ok(())
    }

    pub async fn mark_told(&self, fs: &dyn Fs, kept: &Kept) -> Result<()> {
        remove(fs, &Self::untold_mark(kept)).await
    }

    /// The newest first.
    pub async fn untold(&self, fs: &dyn Fs, note: &Path) -> Result<Vec<Kept>> {
        let mut untold = Vec::new();
        for kept in self.versions(fs, note).await? {
            if fs.is_file(&Self::untold_mark(&kept)).await {
                untold.push(kept);
            }
        }
        Ok(untold)
    }

    /// Whether `new` was written in another window of this program, by somebody who had `old` before
    /// them. What it lacks was taken away on purpose.
    pub async fn is_from_here(&self, note: &Path, old: &str, new: &str) -> bool {
        let last_saved = self.last_saved(note).await;
        let last_saved = last_saved.lock().await;
        last_saved.text == hash(new.as_bytes()) && last_saved.before.contains(&hash(old.as_bytes()))
    }

    /// Keeps `old` if something of it is not in `new`, which is to take its place. Resolves to what
    /// has to be told: if nothing goes that was written here, it is kept without a word.
    pub async fn keep_before(
        &self,
        fs: &dyn Fs,
        note: &Path,
        old: &str,
        new: &str,
        why: Why,
    ) -> Result<Option<Kept>> {
        let missing = join::gives_way(old, new);
        if missing.is_empty() || self.is_from_here(note, old, new).await {
            return Ok(None);
        }
        let home = self.home(fs, note).await?;
        // A page can follow an agent word by word. Only skip copies after the first
        // change to what was typed here. An unsaved page can differ from the last file.
        if why == Why::GaveWay
            && join::only_extended(old, new, &missing)
            && self.last_saved(note).await.lock().await.text != hash(old.as_bytes())
            && self
                .seen(fs, &home, "file")
                .await?
                .is_none_or(|seen| seen == old)
        {
            return Ok(None);
        }
        let texts = [old, new];
        let is_told = self.has_to_be_told(fs, &home, why, texts, &missing).await;
        let kept = self.keep_and_tell(fs, note, old.as_bytes(), Some(&missing), why, is_told);
        kept.await.map(|kept| is_told.then_some(kept))
    }

    pub(crate) async fn make_folder_of_seen(&self, fs: &dyn Fs) -> Result<()> {
        fs.create_private_dir(&self.folder_of_seen()).await
    }

    pub(crate) fn folder_of_seen(&self) -> PathBuf {
        self.folder.join(SEEN)
    }

    pub(crate) fn seen_path(&self, home: &Home, extension: &str) -> PathBuf {
        let name = format!("{}.{extension}", home.hash());
        self.folder_of_seen().join(name)
    }

    /// Notes down what the file has. Not flushed, as it is done with every saving.
    pub async fn remember(&self, fs: &dyn Fs, note: &Path, text: &str) -> Result<()> {
        let home = self.home(fs, note).await?;
        let path = self.seen_path(&home, "file");
        self.make_folder_of_seen(fs).await?;
        self.identify(fs, &home, note).await?;
        fs.atomic_write(path, text.to_string()).await
    }

    pub(crate) async fn seen(
        &self,
        fs: &dyn Fs,
        home: &Home,
        extension: &str,
    ) -> Result<Option<String>> {
        let path = self.seen_path(home, extension);
        if !fs.is_file(&path).await {
            return Ok(None);
        }
        fs.load(&path).await.map(Some)
    }

    /// The student was asked about `theirs`, or answered (None). Another version that was asked
    /// about before is kept, if something of it is neither there nor on the `page`.
    pub async fn ask_about(
        &self,
        fs: &dyn Fs,
        note: &Path,
        theirs: Option<&str>,
        page: &str,
    ) -> Result<Option<Kept>> {
        let home = self.home(fs, note).await?;
        let mut kept = None;
        if let Some(before) = self.seen(fs, &home, "asked").await? {
            let mut missing = join::gives_way(&before, page);
            // What was in the file from the beginning was taken away here.
            for known in [theirs, self.seen(fs, &home, "file").await?.as_deref()] {
                let not_known = join::gives_way(&before, known.unwrap_or_default());
                missing.retain(|paragraph| not_known.contains(paragraph));
            }
            let questions = self.noted(fs, &home).await?.list();
            questions.take_out_of(&mut missing);
            if !missing.is_empty() {
                let text = before.as_bytes();
                let keep = self.keep(fs, note, text, Some(&missing), Why::Replaced);
                kept = Some(keep.await?);
            }
            if theirs.is_none() {
                remove(fs, &self.seen_path(&home, "asked")).await?;
            }
        }
        if let Some(theirs) = theirs {
            self.make_folder_of_seen(fs).await?;
            let path = self.seen_path(&home, "asked");
            fs.atomic_write(path, theirs.to_string()).await?;
        }
        Ok(kept)
    }

    /// A page of the note was opened. What the file had when it was seen last can be gone from it.
    /// Resolves to all that nobody was told of.
    pub async fn opened(
        &self,
        fs: &dyn Fs,
        note: &Path,
        file: &str,
        page: &str,
    ) -> Result<Vec<Kept>> {
        let mut compared = self.compare_on_open(fs, note, file, page).await;
        let mut pending = Vec::new();
        // The folder may have moved, or the store may still be unavailable.
        let found = compared.as_mut().unwrap_or(&mut pending);
        if let Some(folder) = note.parent()
            && let Err(error) = clean_folder(fs, self, folder, found).await
        {
            log::error!("could not clean up in {folder:?}: {error:#}");
        }
        match compared {
            Err(error) if !pending.is_empty() => {
                log::error!("could not compare a note with what it was: {error:#}");
                Ok(pending)
            }
            result => result,
        }
    }

    async fn compare_on_open(
        &self,
        fs: &dyn Fs,
        note: &Path,
        file: &str,
        page: &str,
    ) -> Result<Vec<Kept>> {
        let homes = if text_in(fs, note).await.as_deref() == Some(file) {
            self.on_open(fs, note).await?
        } else {
            self.homes(fs, note).await?
        };
        let home = &homes[0];
        for earlier in homes.iter().filter(|h| h.name.as_os_str().is_empty()) {
            let mark = self.folder_of(earlier).join(".damaged");
            if !fs.is_file(&mark).await {
                let old = self.with_homes(vec![earlier.clone()]);
                old.keep_what_went(fs, note, earlier, ["", ""]).await?;
                if let Some(kept) = old.versions(fs, note).await?.first() {
                    self.mark_untold(fs, kept).await?;
                    write_new(fs, &mark, b"").await?;
                }
            }
        }
        let store = self.with_homes(homes.clone());
        store.keep_what_went(fs, note, home, [file, page]).await?;
        store.questions_in(fs, note, file).await?;
        store.take_in(fs, note, file).await?;
        remove(fs, &self.seen_path(home, "asked")).await?;
        store.untold(fs, note).await
    }

    pub(crate) fn with_homes(&self, homes: Vec<Home>) -> Self {
        Self {
            homes: Some(homes),
            ..self.clone()
        }
    }

    /// What the file had when it was seen last, and what was asked about, can be gone by now.
    pub(crate) async fn keep_what_went(
        &self,
        fs: &dyn Fs,
        note: &Path,
        home: &Home,
        [file, page]: [&str; 2],
    ) -> Result<Vec<Kept>> {
        let mut told = Vec::new();
        let questions = self.noted(fs, home).await?.list();
        for (extension, why) in [("asked", Why::Replaced), ("file", Why::WhileClosed)] {
            let Some(seen) = self.seen(fs, home, extension).await? else {
                continue;
            };
            let mut missing = join::gives_way(&seen, file);
            let not_on_page = join::gives_way(&seen, page);
            missing.retain(|paragraph| not_on_page.contains(paragraph));
            questions.take_out_of(&mut missing);
            if !missing.is_empty()
                && (home.displaced || !self.is_from_here(note, &seen, file).await)
            {
                let texts = [seen.as_str(), file];
                let is_told =
                    !home.displaced && self.has_to_be_told(fs, home, why, texts, &missing).await;
                let text = seen.as_bytes();
                let keep = self.keep_and_tell(fs, note, text, Some(&missing), why, is_told);
                told.extend(Some(keep.await?).filter(|_| is_told));
            }
        }
        Ok(told)
    }

    /// Such a file is not a note of its own.
    pub fn is_kept(&self, path: &Path) -> bool {
        path.starts_with(&self.folder)
    }

    /// Removes the oldest versions when they are older than a season or take too much room. Never
    /// the last one of a note, and never one that nobody was told of. What a question is about does
    /// not count at all until it is answered.
    pub(crate) async fn tidy(&self, fs: &dyn Fs, now: DateTime<Local>) -> Result<()> {
        let _change = self.changes.lock().await;
        if !fs.is_dir(&self.folder).await {
            return Ok(());
        }
        let Some(_tidying) = fs
            .try_lock_file(&self.folder.join(".tidying"), fs::FileLockKind::Exclusive)
            .await?
        else {
            return Ok(());
        };
        let mut all = Vec::new();
        let mut size = 0;
        let asked_about = self.asked_about(fs).await?;
        for home in self.all_homes(fs).await? {
            if home.name.as_os_str().is_empty() {
                continue;
            }
            let store = self.with_homes(vec![home.clone()]);
            let versions = store.versions(fs, &home.name).await?;
            for (index, kept) in versions.into_iter().enumerate() {
                let name = kept.path.file_name().unwrap_or_default().to_string_lossy();
                if asked_about.contains(name.as_ref()) {
                    continue;
                }
                let length = fs.metadata(&kept.path).await?.map_or(0, |file| file.len);
                size += length;
                if index > 0 && !fs.is_file(&Self::untold_mark(&kept)).await {
                    all.push((kept.when(), length, kept));
                }
            }
        }
        all.sort_by_key(|(when, ..)| *when);
        for (when, length, kept) in all {
            // One with a name that somebody changed has no time, and stays.
            let Some(when) = when else {
                continue;
            };
            let is_old = now.signed_duration_since(when) > KEPT_FOR;
            if !is_old && size <= KEPT_AT_MOST {
                break;
            }
            // Another program can have opened a comparison or asked about it since the scan.
            let lock = kept.path.with_file_name(".reading");
            let Some(_unused) = fs.try_lock_file(&lock, fs::FileLockKind::Exclusive).await? else {
                continue;
            };
            if fs.is_file(&Self::untold_mark(&kept)).await || self.is_asked_about(fs, &kept).await?
            {
                continue;
            }
            remove(fs, &kept.path).await?;
            size -= length;
        }

        let seen = self.folder_of_seen();
        for name in names_in(fs, &seen).await? {
            let path = seen.join(name);
            // The last file and an unanswered change can each be the only copy.
            let kind = path.extension().and_then(|e| e.to_str());
            if is_of_questions(&path) || matches!(kind, Some("file" | "asked" | "inode")) {
                continue;
            }
            let written = fs.metadata(&path).await?.map(|file| file.mtime);
            let written = written.map(|time| DateTime::<Local>::from(time.timestamp_for_user()));
            if written.is_some_and(|written| now.signed_duration_since(written) > SEEN_FOR) {
                remove(fs, &path).await?;
            }
        }
        Ok(())
    }

    /// Of all notes, for the start of the program.
    pub async fn all_untold(&self, fs: &dyn Fs) -> Result<Vec<Kept>> {
        let mut untold = Vec::new();
        for home in self.all_homes(fs).await? {
            if !home.name.as_os_str().is_empty() {
                let store = self.with_homes(vec![home.clone()]);
                untold.extend(store.untold(fs, &home.name).await?);
            }
        }
        Ok(untold)
    }

    /// Puts what a file has aside while the file is being written over, which can be interrupted.
    /// Hold the lock until the write ends. Remove the copy only when the file is safe.
    pub async fn put_aside(
        &self,
        fs: &dyn Fs,
        note: &Path,
        text: &[u8],
    ) -> Result<(PathBuf, fs::FileLock)> {
        let folder = self.make_folder(fs, note).await?;
        // A second program can start before the first byte changes. Hold this until
        // the file is safe again. The system releases it if the program stops.
        let lock = folder.join(WRITING);
        let writing = fs
            .try_lock_file(&lock, fs::FileLockKind::Exclusive)
            .await?
            .context("The store is busy")?;
        let path = folder.join(format!("{WRITTEN_OVER}{}", hash(text)));
        if !fs.is_file(&path).await {
            write_new(fs, &path, text).await?;
        } else {
            anyhow::ensure!(
                fs.load_bytes(&path).await? == text,
                "The backup has changed."
            );
        }
        Ok((path, writing))
    }

    /// The notes that were being written over when the program ended, and what was in their files.
    pub(crate) async fn put_aside_before(&self, fs: &dyn Fs) -> Result<Vec<(PathBuf, PathBuf)>> {
        let mut found = Vec::new();
        for home in self.all_homes(fs).await? {
            if home.displaced {
                continue;
            }
            let folder = self.folder_of(&home);
            for name in names_in(fs, &folder).await? {
                if name.starts_with(WRITTEN_OVER) {
                    found.push((home.name.clone(), folder.join(name)));
                }
            }
        }
        Ok(found)
    }

    /// Before anything is left there that has to be found again.
    pub(crate) async fn note_folder(&self, fs: &dyn Fs, folder: &Path) -> Result<()> {
        let mut goes_on = self.goes_on.lock().await;
        if goes_on.is_none() {
            self.make_folder_of_seen(fs).await?;
            let run = self.run_path(&self.run());
            *goes_on = fs.try_lock_file(&run, FileLockKind::Exclusive).await?;
        }
        let mut noted = self.noted_folders.lock().await;
        if noted.contains(folder) {
            return Ok(());
        }
        let mut folders = self.folders(fs).await?;
        if !folders.iter().any(|noted| noted == folder) {
            folders.push(folder.to_path_buf());
            self.write_folders(fs, &folders).await?;
        }
        noted.insert(folder.to_path_buf());
        Ok(())
    }

    /// By this a file that is left behind says which run of the program made it.
    pub(crate) fn run(&self) -> String {
        hash(self.run.as_bytes())
    }

    pub(crate) async fn backup_run(&self, fs: &dyn Fs, note: &Path) -> Result<String> {
        let run = self.run();
        if self.goes_on.lock().await.is_some() && fs.is_file(&self.run_path(&run)).await {
            return Ok(run);
        }
        let (file, path) = self.local_backup_ids(fs, note).await?;
        Ok(format!("~{file}~{path}"))
    }

    /// The file number follows a moved folder. The path survives a replacement or remount.
    pub(crate) async fn local_backup_ids(
        &self,
        fs: &dyn Fs,
        note: &Path,
    ) -> Result<(String, String)> {
        let file = fs.metadata(note).await?.context("The note is gone")?;
        anyhow::ensure!(!file.is_symlink, "The note was replaced by a link");
        let store = self.folder.as_os_str().as_encoded_bytes();
        let by_file = hash(&[store, &file.inode.to_le_bytes()].concat());
        let by_path = hash(&[store, b"\0", note.as_os_str().as_encoded_bytes()].concat());
        Ok((by_file, by_path))
    }

    fn run_path(&self, run: &str) -> PathBuf {
        self.folder_of_seen().join(format!("{run}.run"))
    }

    /// None if that run goes on, or was not on this computer. The number of a process would say
    /// neither.
    pub(crate) async fn ended(&self, fs: &dyn Fs, run: &str) -> Result<Option<fs::FileLock>> {
        let path = self.run_path(run);
        if !fs.is_file(&path).await {
            return Ok(None);
        }
        fs.try_lock_file(&path, FileLockKind::Exclusive).await
    }

    /// The folders in which notes were saved.
    pub(crate) async fn folders(&self, fs: &dyn Fs) -> Result<Vec<PathBuf>> {
        let path = self.folder.join(FOLDERS);
        if !fs.is_file(&path).await {
            return Ok(Vec::new());
        }
        let folders = fs.load(&path).await?;
        Ok(folders.lines().map(PathBuf::from).collect())
    }

    /// Nothing is left behind in these any more.
    pub(crate) async fn forget_folders(&self, fs: &dyn Fs, folders: &[PathBuf]) -> Result<()> {
        let noted = self.noted_folders.lock().await;
        let mut left = self.folders(fs).await?;
        left.retain(|folder| noted.contains(folder) || !folders.contains(folder));
        self.write_folders(fs, &left).await
    }

    async fn write_folders(&self, fs: &dyn Fs, folders: &[PathBuf]) -> Result<()> {
        let path = self.folder.join(FOLDERS);
        let lines = folders
            .iter()
            .map(|folder| format!("{}\n", folder.to_string_lossy()));
        fs.create_private_dir(&self.folder).await?;
        fs.atomic_write(path, lines.collect()).await
    }
}

/// In place of what is there, and flushed. With `is_named` also the name is on the disk, before
/// anything is written on another one that relies on it.
pub(crate) async fn write_flushed(
    fs: &dyn Fs,
    path: &Path,
    text: &[u8],
    is_named: bool,
) -> Result<()> {
    let beside = fs::path_beside(path, "new");
    remove(fs, &beside).await?;
    fs.write_beside(&beside, None, text).await?;
    let options = RenameOptions {
        overwrite: true,
        ..Default::default()
    };
    fs.rename(&beside, path, options).await?;
    if is_named {
        // The same once more: flushing a file after it got its name flushes the name too.
        fs.overwrite(path, text).await?;
    }
    Ok(())
}

/// Never half of it under that name.
async fn write_new(fs: &dyn Fs, path: &Path, text: &[u8]) -> Result<()> {
    let beside = fs::path_beside(path, "new");
    fs.write_beside(&beside, None, text).await?;
    let renamed = fs.rename(&beside, path, Default::default()).await;
    if renamed.is_err() {
        remove(fs, &beside).await?;
    }
    renamed
}

pub(crate) async fn remove(fs: &dyn Fs, path: &Path) -> Result<()> {
    let options = RemoveOptions {
        recursive: false,
        ignore_if_not_exists: true,
    };
    fs.remove_file(path, options).await
}

pub(crate) async fn names_in(fs: &dyn Fs, folder: &Path) -> Result<Vec<String>> {
    if !fs.is_dir(folder).await {
        return Ok(Vec::new());
    }
    let mut paths = fs.read_dir(folder).await?;
    let mut names = Vec::new();
    while let Some(path) = paths.next().await {
        if let Some(name) = path?.file_name() {
            names.push(name.to_string_lossy().into_owned());
        }
    }
    Ok(names)
}
