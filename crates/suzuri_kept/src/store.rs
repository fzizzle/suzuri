//! The folder of kept versions. Each note has a folder in it, and each version is a file whose name
//! says when and why it was kept.

use anyhow::{Context as _, Result};
use chrono::{DateTime, Local, NaiveDateTime};
use collections::{HashMap, HashSet};
use fs::{Fs, RemoveOptions};
use futures::{StreamExt as _, lock::Mutex};
use sha2::{Digest as _, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

/// Has the path of the note.
const OF_NOTE: &str = ".note";
/// Stands before the name of a version that nobody was told of yet.
const UNTOLD: &str = ".untold ";
/// Stands before the name of a text that is being written over in its file at this moment.
const WRITTEN_OVER: &str = ".written over ";
/// Has the folders in which a file can be left behind, a line each.
const FOLDERS: &str = ".folders";
/// So many of the last versions are looked through for what is to be kept.
const LOOKED_THROUGH: usize = 20;

/// Why a version was kept. It is in the name of its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It was in the file when the note was saved, and no page had seen it.
    CameWhileSaving,
    /// It was on the disk beside the note after the program ended in the middle of saving.
    LeftBehind,
}

impl Why {
    fn words(self) -> &'static str {
        match self {
            Self::CameWhileSaving => "came while saving",
            Self::LeftBehind => "left when Suzuri ended",
        }
    }

    const ALL: [Self; 2] = [Self::CameWhileSaving, Self::LeftBehind];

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
}

impl Kept {
    pub fn why(&self) -> Option<Why> {
        Why::of(&self.path)
    }

    /// The day and the time, as they are in the name of the file.
    pub fn when(&self) -> Option<DateTime<Local>> {
        let name = self.path.file_name()?.to_str()?;
        let time = NaiveDateTime::parse_from_str(name.get(..19)?, "%Y-%m-%d %H.%M.%S").ok()?;
        time.and_local_timezone(Local).earliest()
    }
}

pub struct Store {
    folder: PathBuf,
    /// The folders that are noted down in this run of the program.
    noted_folders: Mutex<HashSet<PathBuf>>,
    /// One change of the folder at a time.
    changes: Mutex<()>,
    notes: Mutex<HashMap<PathBuf, Arc<Mutex<LastSaved>>>>,
}

/// What was put into the file of a note last, and by which page.
#[derive(Default)]
pub(crate) struct LastSaved(Option<(u64, String)>);

impl LastSaved {
    pub(crate) fn set(&mut self, page: u64, text: &[u8]) {
        self.0 = Some((page, hash(text)));
    }

    pub(crate) fn is(&self, page: u64, text: &[u8]) -> bool {
        let last = self.0.as_ref();
        last.is_some_and(|(by, last)| *by == page && *last == hash(text))
    }
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hash_of_path(path: &Path) -> String {
    hash(path.as_os_str().as_encoded_bytes())
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            noted_folders: Default::default(),
            changes: Default::default(),
            notes: Default::default(),
        }
    }

    /// A note is saved by one page at a time.
    pub(crate) async fn last_saved(&self, note: &Path) -> Arc<Mutex<LastSaved>> {
        let mut notes = self.notes.lock().await;
        notes.entry(note.to_path_buf()).or_default().clone()
    }

    fn folder_of(&self, note: &Path) -> PathBuf {
        let name = note.file_stem().unwrap_or_default().to_string_lossy();
        let name = name.chars().take(60).collect::<String>();
        self.folder.join(format!("{name} {}", hash_of_path(note)))
    }

    /// Keeps `text`, unless a version is there that has all of it, or at least the paragraphs
    /// `missing` in the note. Nobody is told of it yet.
    pub async fn keep(
        &self,
        fs: &dyn Fs,
        note: &Path,
        text: &[u8],
        missing: Option<&[String]>,
        why: Why,
    ) -> Result<Kept> {
        let _change = self.changes.lock().await;
        self.keep_alone(fs, note, text, missing, why)
            .await
            .with_context(|| format!("The version before could not be kept ({})", why.words()))
    }

    async fn keep_alone(
        &self,
        fs: &dyn Fs,
        note: &Path,
        text: &[u8],
        missing: Option<&[String]>,
        why: Why,
    ) -> Result<Kept> {
        for kept in self
            .versions(fs, note)
            .await?
            .into_iter()
            .take(LOOKED_THROUGH)
        {
            let there = fs.load_bytes(&kept.path).await?;
            let has_it = there == text
                || missing.is_some_and(|missing| {
                    let there = String::from_utf8_lossy(&there);
                    missing.iter().all(|paragraph| there.contains(paragraph))
                });
            if has_it {
                self.mark_untold(fs, &kept).await?;
                return Ok(kept);
            }
        }
        let folder = self.make_folder(fs, note).await?;
        let name = note.file_stem().unwrap_or_default().to_string_lossy();
        let name = name.chars().take(60).collect::<String>();
        let extension = note.extension().unwrap_or_default().to_string_lossy();
        let mut now: DateTime<Local> = Local::now();
        let path = loop {
            let when = now.format("%Y-%m-%d %H.%M.%S%.3f");
            let path = folder.join(format!("{when} {name}, {}.{extension}", why.words()));
            if !fs.is_file(&path).await {
                break path;
            }
            now += Duration::from_millis(1);
        };
        let kept = Kept {
            note: note.to_path_buf(),
            path,
        };
        // First, so that none is there that nobody is ever told of.
        self.mark_untold(fs, &kept).await?;
        write_new(fs, &kept.path, text).await?;
        Ok(kept)
    }

    async fn make_folder(&self, fs: &dyn Fs, note: &Path) -> Result<PathBuf> {
        let folder = self.folder_of(note);
        let of_note = folder.join(OF_NOTE);
        if !fs.is_file(&of_note).await {
            fs.create_dir(&folder).await?;
            let note = note.as_os_str().as_encoded_bytes();
            write_new(fs, &of_note, note).await?;
        }
        Ok(folder)
    }

    /// The newest first.
    pub async fn versions(&self, fs: &dyn Fs, note: &Path) -> Result<Vec<Kept>> {
        let names = names_in(fs, &self.folder_of(note)).await?;
        let mut names = names
            .into_iter()
            .filter(|name| !name.starts_with('.'))
            .collect::<Vec<_>>();
        names.sort_unstable_by(|one, other| other.cmp(one));
        let kept = names.into_iter().map(|name| Kept {
            note: note.to_path_buf(),
            path: self.folder_of(note).join(name),
        });
        Ok(kept.collect())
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
        let marks = names_in(fs, &self.folder_of(note)).await?;
        let mut kept = self.versions(fs, note).await?;
        kept.retain(|kept| {
            let mark = Self::untold_mark(kept);
            marks.iter().any(|name| mark.ends_with(name))
        });
        Ok(kept)
    }

    /// Of all notes, for the start of the program.
    pub async fn all_untold(&self, fs: &dyn Fs) -> Result<Vec<Kept>> {
        let mut untold = Vec::new();
        for note in self.notes(fs).await? {
            untold.extend(self.untold(fs, &note).await?);
        }
        Ok(untold)
    }

    /// Of which anything is kept.
    async fn notes(&self, fs: &dyn Fs) -> Result<Vec<PathBuf>> {
        let mut notes = Vec::new();
        for name in names_in(fs, &self.folder).await? {
            let of_note = self.folder.join(name).join(OF_NOTE);
            if fs.is_file(&of_note).await {
                notes.push(PathBuf::from(fs.load(&of_note).await?));
            }
        }
        Ok(notes)
    }

    /// Puts what a file has aside while the file is being written over, which can be interrupted.
    pub(crate) async fn put_aside(&self, fs: &dyn Fs, note: &Path, text: &[u8]) -> Result<PathBuf> {
        let _change = self.changes.lock().await;
        let folder = self.make_folder(fs, note).await?;
        let path = folder.join(format!("{WRITTEN_OVER}{}", hash(text)));
        if !fs.is_file(&path).await {
            write_new(fs, &path, text).await?;
        }
        Ok(path)
    }

    /// The notes that were being written over when the program ended, and what was in their files.
    pub(crate) async fn put_aside_before(&self, fs: &dyn Fs) -> Result<Vec<(PathBuf, PathBuf)>> {
        let mut found = Vec::new();
        for note in self.notes(fs).await? {
            let folder = self.folder_of(&note);
            for name in names_in(fs, &folder).await? {
                if name.starts_with(WRITTEN_OVER) {
                    found.push((note.clone(), folder.join(name)));
                }
            }
        }
        Ok(found)
    }

    /// Before anything is left there that has to be found again.
    pub(crate) async fn note_folder(&self, fs: &dyn Fs, folder: &Path) -> Result<()> {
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
        fs.create_dir(&self.folder).await?;
        fs.atomic_write(path, lines.collect()).await
    }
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
