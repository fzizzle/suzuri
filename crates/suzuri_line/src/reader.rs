//! Reads the notes of the folders that are open, and reads again what changes. All of it runs
//! beside the window at the lowest priority, a few notes at a time, and anew at each start: only
//! which notes were open is kept in Suzuri's own data folder, and nothing of what stands in them.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use collections::{HashMap, HashSet};
use editor::Editor;
use fs::{Fs, MTime, RemoveOptions};
use futures::StreamExt as _;
use gpui::{
    App, AppContext as _, AsyncApp, BackgroundExecutor, Context, Entity, Global, Priority,
    Subscription, Task, WeakEntity,
};
use project::Project;
use serde::{Deserialize, Serialize, de::IgnoredAny};
use util::ResultExt as _;
use workspace::Workspace;
use worktree::Snapshot;

use crate::{course::Course, note::Note, words::OtherWords};

/// A window that has just opened has better things to do.
const BEFORE_FIRST: Duration = Duration::from_secs(2);
/// Files change in bunches.
const AFTER_CHANGE: Duration = Duration::from_millis(250);
const BEFORE_KEEPING: Duration = Duration::from_secs(10);
const AT_ONCE: usize = 16;
/// No note is longer than this. What is, is a table or a book.
const LONGEST: u64 = 2 << 20;
const FOLDER: &str = "line";
/// In the first format the text of every note was kept too.
const FORMAT: u32 = 2;
const MOST_PLACES: usize = 24;

/// How new a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: Option<MTime>,
    length: u64,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    format: u32,
    #[serde(default)]
    places: Vec<Visited>,
    /// Only in the first format.
    #[serde(default, skip_serializing)]
    notes: Option<Vec<IgnoredAny>>,
}

impl Kept {
    fn has_notes(&self) -> bool {
        self.format == 1 && self.notes.is_some()
    }
}

/// A note that was open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visited {
    pub path: Arc<Path>,
    /// Since 1970.
    pub seconds: u64,
}

/// A note in the folders, whether it was read or not.
#[derive(Clone)]
struct File {
    path: Arc<Path>,
    folder: String,
    stamp: Stamp,
}

pub struct CourseReader {
    project: WeakEntity<Project>,
    fs: Arc<dyn Fs>,
    course: Course,
    others: Arc<OtherWords>,
    stamps: HashMap<Arc<Path>, Stamp>,
    /// The last first.
    visited: Vec<Visited>,
    /// Whether a note was open since the places were written down.
    has_new_place: bool,
    kept_in: Option<PathBuf>,
    is_reading: bool,
    reading: Option<Task<()>>,
    keeping: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// One for each project, so that two windows on the same folder read it once.
#[derive(Default)]
struct Readers(Vec<(WeakEntity<Project>, Entity<CourseReader>)>);

impl Global for Readers {}

pub fn reader_of(project: &Entity<Project>, cx: &mut App) -> Entity<CourseReader> {
    let readers = cx.default_global::<Readers>();
    readers.0.retain(|(project, _)| project.upgrade().is_some());
    let weak = project.downgrade();
    if let Some((_, reader)) = readers.0.iter().find(|(of, _)| *of == weak) {
        return reader.clone();
    }
    let reader = cx.new(|cx| CourseReader::new(project, cx));
    cx.default_global::<Readers>()
        .0
        .push((weak, reader.clone()));
    reader
}

/// Begins to read a while after a window has opened, and remembers which notes were looked at.
pub fn follow(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let reader = reader_of(workspace.project(), cx);
    let entity = cx.entity();
    cx.subscribe(&entity, move |workspace, _, event, cx| {
        if !matches!(event, workspace::Event::ActiveItemChanged) {
            return;
        }
        let path = workspace
            .active_item_as::<Editor>(cx)
            .and_then(|note| path_of(&note, cx));
        if let Some(path) = path {
            reader.update(cx, |reader, cx| reader.visit(path, cx));
        }
    })
    .detach();
}

/// Where the note is that an editor shows. None if it is no note of its own.
pub fn path_of(editor: &Entity<Editor>, cx: &App) -> Option<Arc<Path>> {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let buffer = buffer.read(cx);
    let path = buffer.file()?.as_local()?.abs_path(cx);
    is_note(&path).then(|| path.into())
}

pub fn is_note(path: &Path) -> bool {
    path.extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(|ending| {
            ["md", "markdown", "qmd"]
                .iter()
                .any(|known| ending.eq_ignore_ascii_case(known))
        })
}

impl CourseReader {
    fn new(project: &Entity<Project>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(project, |this, _, event, cx| {
            if matches!(
                event,
                project::Event::WorktreeUpdatedEntries(..)
                    | project::Event::WorktreeAdded(_)
                    | project::Event::WorktreeRemoved(_)
            ) {
                this.read_after(AFTER_CHANGE, cx);
            }
        });
        let mut this = Self {
            project: project.downgrade(),
            fs: project.read(cx).fs().clone(),
            course: Course::default(),
            others: Arc::default(),
            stamps: HashMap::default(),
            visited: Vec::new(),
            has_new_place: false,
            kept_in: None,
            is_reading: true,
            reading: None,
            keeping: None,
            _subscriptions: vec![subscription],
        };
        this.read_after(BEFORE_FIRST, cx);
        this
    }

    /// Cheap to clone, and it does not change while something is asked.
    pub fn course(&self) -> Course {
        self.course.clone()
    }

    pub fn others(&self) -> Arc<OtherWords> {
        self.others.clone()
    }

    /// Whether some notes were not read yet.
    pub fn is_reading(&self) -> bool {
        self.is_reading
    }

    /// The notes that were open, the last one first.
    pub fn visited(&self) -> &[Visited] {
        &self.visited
    }

    /// Somebody asks: there is nothing left to wait for.
    pub fn read_now(&mut self, cx: &mut Context<Self>) {
        if self.stamps.is_empty() && self.is_reading {
            self.read_after(Duration::ZERO, cx);
        }
    }

    fn visit(&mut self, path: Arc<Path>, cx: &mut Context<Self>) {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.visited.retain(|visited| visited.path != path);
        self.visited.insert(0, Visited { path, seconds });
        self.visited.truncate(MOST_PLACES);
        self.has_new_place = true;
        if !self.is_reading {
            self.keep_later(cx);
        }
    }

    fn snapshots(&self, cx: &App) -> Vec<Snapshot> {
        let Some(project) = self.project.upgrade() else {
            return Vec::new();
        };
        let folders = project.read(cx).visible_worktrees(cx);
        folders
            .filter(|folder| folder.read(cx).root_dir().is_some())
            .map(|folder| folder.read(cx).snapshot())
            .collect()
    }

    fn scans(&self, cx: &App) -> Vec<impl Future<Output = ()> + use<>> {
        let Some(project) = self.project.upgrade() else {
            return Vec::new();
        };
        let folders = project.read(cx).visible_worktrees(cx);
        folders
            .filter_map(|folder| Some(folder.read(cx).as_local()?.scan_complete()))
            .collect()
    }

    /// Compares the folders with what is known. A reading that is not over begins anew, and goes on
    /// where it was, because what it read is known by now.
    fn read_after(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.reading = Some(cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            Self::read(this, cx).await.log_err();
        }));
    }

    async fn read(this: WeakEntity<Self>, cx: &mut AsyncApp) -> anyhow::Result<()> {
        let executor = cx.background_executor().clone();
        // A folder that is still being listed seems to have lost its notes.
        let scans = this.read_with(cx, |this, cx| this.scans(cx))?;
        futures::future::join_all(scans).await;
        let (snapshots, fs) =
            this.read_with(cx, |this, cx| (this.snapshots(cx), this.fs.clone()))?;
        let kept_in = kept_in(&snapshots);
        if this.read_with(cx, |this, _| this.kept_in != kept_in)? {
            Self::take_kept(&this, kept_in, &fs, cx).await?;
        }

        let files = low(&executor, async move { notes_in(&snapshots) }).await;
        let to_read = this.update(cx, |this, cx| {
            let there = files
                .iter()
                .map(|file| file.path.clone())
                .collect::<HashSet<_>>();
            let gone = this
                .stamps
                .extract_if(|path, _| !there.contains(path))
                .map(|(path, _)| path)
                .collect::<Vec<_>>();
            for path in &gone {
                this.course.remove(path);
            }
            let to_read = files
                .into_iter()
                .filter(|file| this.stamps.get(&file.path) != Some(&file.stamp))
                .collect::<Vec<_>>();
            if !gone.is_empty() {
                cx.notify();
            }
            to_read
        })?;

        for files in to_read.chunks(AT_ONCE) {
            let files = files.to_vec();
            let fs = fs.clone();
            let notes = low(&executor, async move {
                let mut notes = Vec::new();
                for file in files {
                    // It may be gone again, or not be text.
                    let text = fs.load(&file.path).await.ok();
                    let note =
                        text.map(|text| Note::read(file.path.clone(), file.folder, text.into()));
                    notes.push((file.path, file.stamp, note));
                }
                notes
            })
            .await;
            this.update(cx, |this, cx| {
                for (path, stamp, note) in notes {
                    match note {
                        Some(note) => this.course.put(note),
                        None => {
                            this.course.remove(&path);
                        }
                    }
                    this.stamps.insert(path, stamp);
                }
                cx.notify();
            })?;
        }
        this.update(cx, |this, cx| {
            this.is_reading = false;
            if this.has_new_place {
                this.keep_later(cx);
            }
            cx.notify();
        })
    }

    async fn take_kept(
        this: &WeakEntity<Self>,
        kept_in: Option<PathBuf>,
        fs: &Arc<dyn Fs>,
        cx: &mut AsyncApp,
    ) -> anyhow::Result<()> {
        let path = kept_in.clone();
        let fs = fs.clone();
        let (kept, others) = low(cx.background_executor(), async move {
            let kept = match &path {
                Some(path) => fs.load(path).await.ok(),
                None => None,
            };
            let kept = kept.and_then(|kept| serde_json::from_str::<Kept>(&kept).log_err());
            remove_kept_notes(fs.as_ref()).await.log_err();
            let others = fs.load(&folder().join(OtherWords::FILE)).await.ok();
            let others = others.and_then(|others| OtherWords::parse(&others).log_err());
            (kept, others.unwrap_or_default())
        })
        .await;
        this.update(cx, |this, _| {
            this.kept_in = kept_in;
            this.others = Arc::new(others);
            if let Some(kept) = kept.filter(|kept| kept.format == FORMAT || kept.has_notes()) {
                this.has_new_place |= kept.has_notes();
                let known = this
                    .visited
                    .iter()
                    .map(|visited| visited.path.clone())
                    .collect::<Vec<_>>();
                let before = kept.places.into_iter();
                this.visited
                    .extend(before.filter(|visited| !known.contains(&visited.path)));
            }
        })
    }

    fn keep_later(&mut self, cx: &mut Context<Self>) {
        if self.keeping.is_some() {
            return;
        }
        self.keeping = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BEFORE_KEEPING).await;
            // The reader may be gone.
            this.update(cx, |this, cx| {
                // This task ends with the field that holds it, and the writing goes on.
                this.keep(cx).detach();
                this.keeping = None;
            })
            .ok();
        }));
    }

    /// Writes down which notes were open, in a file of Suzuri's own.
    fn keep(&mut self, cx: &App) -> Task<()> {
        let Some(path) = self.kept_in.clone() else {
            return Task::ready(());
        };
        self.has_new_place = false;
        let kept = Kept {
            format: FORMAT,
            places: self.visited.clone(),
            notes: None,
        };
        let fs = self.fs.clone();
        low(cx.background_executor(), async move {
            let written = async {
                fs.create_dir(&folder()).await?;
                fs.atomic_write(path, serde_json::to_string(&kept)?).await
            };
            written.await.log_err();
        })
    }
}

fn low<T: Send + 'static>(
    executor: &BackgroundExecutor,
    work: impl Future<Output = T> + Send + 'static,
) -> Task<T> {
    executor.spawn_with_priority(Priority::Low, work)
}

/// The place for what this crate keeps.
fn folder() -> PathBuf {
    paths::data_dir().join(FOLDER)
}

/// The first format held the text of every note, also of notes that are deleted by now. Only a file
/// that this crate wrote is removed: its name and what stands in it both say so.
async fn remove_kept_notes(fs: &dyn Fs) -> anyhow::Result<()> {
    let folder = folder();
    if !fs.is_dir(&folder).await {
        return Ok(());
    }
    let mut files = fs.read_dir(&folder).await?;
    while let Some(path) = files.next().await {
        let path = path?;
        let is_name_of_ours = path.extension().is_some_and(|ending| ending == "json")
            && path
                .file_stem()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.len() == 16 && name.chars().all(|digit| digit.is_ascii_hexdigit())
                });
        if !is_name_of_ours || !fs.is_file(&path).await {
            continue;
        }
        let Ok(text) = fs.load(&path).await else {
            continue;
        };
        if serde_json::from_str::<Kept>(&text).is_ok_and(|kept| kept.has_notes()) {
            fs.remove_file(&path, RemoveOptions::default()).await?;
        }
    }
    Ok(())
}

/// One file for the folders that are open together.
fn kept_in(snapshots: &[Snapshot]) -> Option<PathBuf> {
    use std::hash::{Hash as _, Hasher as _};
    if snapshots.is_empty() {
        return None;
    }
    let mut roots = snapshots
        .iter()
        .map(|snapshot| snapshot.abs_path().to_path_buf())
        .collect::<Vec<_>>();
    roots.sort();
    let mut hasher = collections::FxHasher::default();
    roots.hash(&mut hasher);
    Some(folder().join(format!("{:016x}.json", hasher.finish())))
}

fn notes_in(snapshots: &[Snapshot]) -> Vec<File> {
    let mut files = Vec::new();
    for snapshot in snapshots {
        for entry in snapshot.files(false, 0) {
            if entry.is_hidden || entry.is_external || entry.size > LONGEST {
                continue;
            }
            let path = snapshot.absolutize(&entry.path);
            if !is_note(&path) {
                continue;
            }
            let folder = entry
                .path
                .parent()
                .map(|folder| folder.as_unix_str().to_string())
                .unwrap_or_default();
            files.push(File {
                path: path.into(),
                folder,
                stamp: Stamp {
                    modified: entry.mtime,
                    length: entry.size,
                },
            });
        }
    }
    files
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
