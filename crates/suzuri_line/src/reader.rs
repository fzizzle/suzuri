//! Reads the notes of the folders that are open, and reads again what changes. All of it runs
//! beside the window at the lowest priority, a few notes at a time, and anew at each start: only
//! which files were open is kept in Suzuri's own data folder, and nothing of what stands in them.
//! Of files that are no notes it knows the names that the project has, and does not open them.

use std::{
    ops::Range,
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
use markdown_live_preview::{callout_bodies, covered_files, folded_on_page, in_both, note_editors};
use project::Project;
use serde::{Deserialize, Serialize, de::IgnoredAny};
pub use suzuri_note_text::is_markdown as is_note;
use util::ResultExt as _;
use workspace::Workspace;
use worktree::{Snapshot, Worktree};

use crate::{
    course::Course,
    files::{Entry, Files},
    note::Note,
    reply::Known,
    words::OtherWords,
};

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

/// A file that was open.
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

/// Names in the index that differ from the path used to compare two views.
type OtherNames = HashMap<Arc<Path>, Vec<Arc<Path>>>;

pub struct CourseReader {
    project: WeakEntity<Project>,
    fs: Arc<dyn Fs>,
    course: Course,
    /// The notes that are open, as they were in the last [`Self::course_now`].
    on_pages: Vec<Arc<Note>>,
    others: Arc<OtherWords>,
    files: Files,
    /// Changes with the names, and not with what stands in the files.
    names: u64,
    stamps: HashMap<Arc<Path>, Stamp>,
    other_names: OtherNames,
    /// The last first.
    visited: Vec<Visited>,
    /// Whether a file was open since the places were written down.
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

/// Begins to read a while after a window has opened, and remembers what was looked at.
pub fn follow(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    let reader = reader_of(workspace.project(), cx);
    let entity = cx.entity();
    cx.subscribe(&entity, move |workspace, _, event, cx| {
        if workspace.is_restoring() || !matches!(event, workspace::Event::ActiveItemChanged) {
            return;
        }
        if let Some(path) = open_file(workspace, cx) {
            reader.update(cx, |reader, cx| reader.visit(path, cx));
        }
    })
    .detach();
}

/// The file that is looked at, a note or not, if it is in one of the folders, or a note that was
/// opened by itself.
pub fn open_file(workspace: &Workspace, cx: &App) -> Option<Arc<Path>> {
    let place = workspace.active_item(cx)?.project_path(cx)?;
    let project = workspace.project().read(cx);
    let folder = project.worktree_for_id(place.worktree_id, cx)?.read(cx);
    let is_known = folder.is_visible() && !folder.is_single_file() || is_a_note_alone(folder);
    is_known.then(|| folder.absolutize(&place.path).into())
}

/// Where the note is that an editor shows. None if it is no note of its own.
pub fn path_of(editor: &Entity<Editor>, cx: &App) -> Option<Arc<Path>> {
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    let buffer = buffer.read(cx);
    let path = buffer.file()?.as_local()?.abs_path(cx);
    is_note(&path).then(|| path.into())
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
            on_pages: Vec::new(),
            others: Arc::default(),
            files: Files::default(),
            names: 0,
            stamps: HashMap::default(),
            other_names: OtherNames::default(),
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

    /// The notes of which a part is covered in some view, by all their names. They answer nothing
    /// until that is over, since what answers could be what is covered.
    pub(crate) fn covered(&self, cx: &App) -> HashSet<Arc<Path>> {
        let files = covered_files(cx);
        let names = files
            .iter()
            .filter_map(|file| self.other_names.get(file.as_path()));
        let names = names.flatten().cloned().collect::<Vec<_>>();
        files.into_iter().map(Arc::from).chain(names).collect()
    }

    /// The course as its pages show it now, without the covered notes. A hint or an answer that is
    /// folded in every view of its note is not in it, and one that is open in some view is. What no
    /// view has drawn is as its own marks say.
    pub fn course_now(&mut self, cx: &App) -> Course {
        let mut pages = HashMap::<Arc<Path>, (String, Vec<Range<usize>>)>::default();
        for page in note_editors(cx) {
            if let Some(path) = path_of(&page, cx)
                && let Some(folded) = folded_on_page(page.read(cx), cx)
            {
                let text = page.read(cx).text(cx);
                pages
                    .entry(path)
                    .and_modify(|(first, in_all)| {
                        // Another window can have other words. Where those are folded says nothing
                        // of these.
                        if *first == text {
                            *in_all = in_both(in_all, &folded);
                        }
                    })
                    .or_insert((text, folded));
            }
        }
        let mut course = self.course.clone();
        let before = std::mem::take(&mut self.on_pages);
        for (path, (text, folded)) in pages {
            let Some(read) = self.course.note(&path) else {
                continue;
            };
            let kept = in_both(&folded, &callout_bodies(&text).answers);
            let mut known = before.iter().filter(|note| note.path == path).chain([read]);
            let known = known.find(|note| note.kept == kept && *note.text == *text);
            let note = known.cloned().unwrap_or_else(|| {
                let folder = read.folder.clone();
                Arc::new(Note::read_without(path, folder, text.into(), kept))
            });
            course.put(note.clone());
            self.on_pages.push(note);
        }
        course.without(&self.covered(cx))
    }

    pub fn files(&self) -> &Files {
        &self.files
    }

    /// All that a question is put to, as it is now.
    pub fn known(&self) -> Known {
        let recent = self.visited.iter();
        Known {
            course: self.course.clone(),
            files: self.files.clone(),
            others: self.others.clone(),
            recent: recent.map(|visited| visited.path.clone()).collect(),
        }
    }

    /// Whether some notes were not read yet.
    pub fn is_reading(&self) -> bool {
        self.is_reading
    }

    /// The files that were open, the last one first.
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

    /// The folders that are shown, and each note that was opened by itself and is in none of them.
    fn snapshots(&self, cx: &App) -> Vec<Snapshot> {
        let Some(project) = self.project.upgrade() else {
            return Vec::new();
        };
        let project = project.read(cx);
        let mut snapshots = project
            .visible_worktrees(cx)
            .filter(|folder| !folder.read(cx).is_single_file())
            .map(|folder| folder.read(cx).snapshot())
            .collect::<Vec<_>>();
        let alone = project
            .worktrees(cx)
            .map(|folder| folder.read(cx))
            .filter(|folder| is_a_note_alone(folder))
            .map(|folder| folder.snapshot())
            .filter(|note| {
                let mut folders = snapshots.iter();
                !folders.any(|folder| note.abs_path().starts_with(folder.abs_path()))
            })
            .collect::<Vec<_>>();
        snapshots.extend(alone);
        snapshots
    }

    fn scans(&self, cx: &App) -> Vec<impl Future<Output = ()> + use<>> {
        let Some(project) = self.project.upgrade() else {
            return Vec::new();
        };
        let folders = project.read(cx).worktrees(cx);
        folders
            .filter(|folder| {
                let folder = folder.read(cx);
                folder.is_visible() || is_a_note_alone(folder)
            })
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

        let before = this.read_with(cx, |this, _| this.names)?;
        let case_sensitive = fs.is_case_sensitive().await;
        let ((files, other_names), names) = low(&executor, async move {
            (
                notes_in(&snapshots, case_sensitive),
                names_in(&snapshots, before),
            )
        })
        .await;
        let to_read = this.update(cx, |this, cx| {
            this.other_names = other_names;
            if let Some((sum, files)) = names {
                this.names = sum;
                this.files = files;
                cx.notify();
            }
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

/// A note opened by itself, the file and not the folder it is in. Suzuri's own files are none.
fn is_a_note_alone(folder: &Worktree) -> bool {
    let path = folder.abs_path();
    folder.is_single_file()
        && folder.is_local()
        && is_note(&path)
        && !path.starts_with(paths::data_dir())
        && !path.starts_with(paths::config_dir())
}

fn is_alone(snapshot: &Snapshot) -> bool {
    snapshot.root_entry().is_some_and(|entry| entry.is_file())
}

/// One file for the folders that are open together. Notes that are open beside them do not count.
fn kept_in(snapshots: &[Snapshot]) -> Option<PathBuf> {
    use std::hash::{Hash as _, Hasher as _};
    if snapshots.is_empty() {
        return None;
    }
    let has_folder = snapshots.iter().any(|snapshot| !is_alone(snapshot));
    let mut roots = snapshots
        .iter()
        .filter(|snapshot| !has_folder || !is_alone(snapshot))
        .map(|snapshot| snapshot.abs_path().to_path_buf())
        .collect::<Vec<_>>();
    roots.sort();
    let mut hasher = collections::FxHasher::default();
    roots.hash(&mut hasher);
    Some(folder().join(format!("{:016x}.json", hasher.finish())))
}

/// The files of a folder, without those that the project leaves out.
fn files_in(snapshot: &Snapshot) -> impl Iterator<Item = &worktree::Entry> {
    // Somebody who opened a note by itself means it, wherever it is.
    let is_alone = is_alone(snapshot);
    snapshot
        .files(false, 0)
        .filter(move |entry| is_alone || !entry.is_hidden && !entry.is_external)
}

/// A note that is too long is found by its name only.
fn is_read(snapshot: &Snapshot, entry: &worktree::Entry) -> bool {
    entry.size <= LONGEST && is_note(&snapshot.absolutize(&entry.path))
}

/// The folder that is open, the way from there and the name. A note opened by itself has no way
/// in the project: it is named after the folder it is in.
fn place_of<'a>(
    snapshot: &'a Snapshot,
    entry: &'a worktree::Entry,
) -> Option<(&'a Path, &'a str, &'a str)> {
    if is_alone(snapshot) {
        let path: &Path = snapshot.abs_path();
        return Some((path.parent()?, "", path.file_name()?.to_str()?));
    }
    Some((
        snapshot.abs_path(),
        folder_of(entry),
        entry.path.file_name()?,
    ))
}

fn folder_of(entry: &worktree::Entry) -> &str {
    let folder = entry.path.parent();
    folder
        .map(|folder| folder.as_unix_str())
        .unwrap_or_default()
}

/// The names of all files, and what they add up to. None if they still add up to `before`: a note
/// that is written every second changes no name.
fn names_in(snapshots: &[Snapshot], before: u64) -> Option<(u64, Files)> {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = collections::FxHasher::default();
    for snapshot in snapshots {
        snapshot.abs_path().hash(&mut hasher);
        for entry in files_in(snapshot) {
            (entry.path.as_unix_str(), is_read(snapshot, entry)).hash(&mut hasher);
        }
    }
    let sum = hasher.finish();
    if sum == before {
        return None;
    }
    let entries = snapshots.iter().flat_map(|snapshot| {
        files_in(snapshot).filter_map(|entry| {
            let (root, folder, name) = place_of(snapshot, entry)?;
            Some(Entry {
                root,
                folder,
                name,
                is_note: is_read(snapshot, entry),
            })
        })
    });
    Some((sum, Files::new(entries)))
}

/// A covered note can be listed under a link or with different capitals.
pub(crate) fn include_other_names(paths: &mut HashSet<Arc<Path>>, cx: &App) {
    if paths.is_empty() {
        return;
    }
    let Some(readers) = cx.try_global::<Readers>() else {
        return;
    };
    let mut names = Vec::new();
    for (_, reader) in &readers.0 {
        let other_names = &reader.read(cx).other_names;
        for path in paths.iter() {
            if let Some(also) = other_names.get(path) {
                names.extend(also.iter().cloned());
            }
        }
    }
    paths.extend(names);
}

fn notes_in(snapshots: &[Snapshot], case_sensitive: bool) -> (Vec<File>, OtherNames) {
    let mut other_names = OtherNames::default();
    let mut files = Vec::new();
    for snapshot in snapshots {
        for entry in files_in(snapshot).filter(|entry| is_read(snapshot, entry)) {
            let path: Arc<Path> = snapshot.absolutize(&entry.path).into();
            let target = entry.path.ancestors().find_map(|ancestor| {
                let target = snapshot.entry_for_path(ancestor)?.canonical_path.as_ref()?;
                let rest = entry.path.strip_prefix(ancestor).ok()?;
                Some(target.join(rest.as_std_path()))
            });
            let target = target.as_deref().unwrap_or(&path);
            let folded;
            let key = if !case_sensitive && let Some(name) = target.to_str() {
                folded = name.to_lowercase();
                Path::new(&folded)
            } else {
                target
            };
            if key != path.as_ref() {
                other_names
                    .entry(key.into())
                    .or_default()
                    .push(path.clone());
            }
            files.push(File {
                path,
                folder: folder_of(entry).to_string(),
                stamp: Stamp {
                    modified: entry.mtime,
                    length: entry.size,
                },
            });
        }
    }
    (files, other_names)
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
