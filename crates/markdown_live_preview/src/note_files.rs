//! Finds the files a note names: figures, notes and anything else a link can
//! hold. A name that does not lead anywhere from the note's own folder is
//! looked up in an index of the folder the note belongs to, the way Obsidian
//! resolves names in a vault.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use collections::{HashMap, HashSet};
use editor::Editor;
use futures::{FutureExt as _, future::Shared};
use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, Context, Entity, EntityId, Hsla,
    Subscription, Task, WeakEntity, Window,
};
use project::{PathChange, Project, Worktree};
use suzuri_note_text::{Files, best_match, file_directly, name_key, note_names};
use ui::prelude::*;
use workspace::{Pane, Workspace};

use crate::{
    LivePreviewAddon,
    blocks::apply_decorations,
    links::{buffer_base_directory, jump_to_heading, notes_of, resolve_embed_target},
    markers::LinkDestination,
    missing_links::{MissingLinks, say_missing},
};

/// How long an index is trusted when a name is not in it. A note opened on its
/// own has no project watching its folder, so looking again is the only way to
/// notice a new file.
pub(crate) const RESCAN_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Lookup {
    Found(PathBuf),
    Missing,
    /// The folder is being read for the first time, or a changed name is
    /// being looked at again. `waiting` is redrawn once the answer is known.
    Searching,
}

/// Paths by the [`name_key`] of the file name.
type FilesByName = HashMap<String, Vec<PathBuf>>;

#[derive(Default)]
struct FileIndexes {
    roots: HashMap<Root, IndexedRoot>,
    #[cfg(test)]
    scans: usize,
    #[cfg(test)]
    held_scan: Option<futures::channel::oneshot::Receiver<()>>,
}

impl gpui::Global for FileIndexes {}

/// A folder whose files are looked up by name.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Root {
    folder: PathBuf,
    /// Set for a folder on another machine, whose files are only known through
    /// its worktree. The same path may exist on this one.
    remote: Option<WeakEntity<Worktree>>,
}

impl Root {
    fn of_note(
        note_directory: Option<&Path>,
        project: Option<&Entity<Project>>,
        cx: &App,
    ) -> Option<Self> {
        let is_remote = is_remote(project, cx);
        let opened_folder = project.and_then(|project| {
            project
                .read(cx)
                .worktrees(cx)
                .filter(|worktree| {
                    let worktree = worktree.read(cx);
                    // A remote note may not know its own folder.
                    worktree.is_visible()
                        && !worktree.is_single_file()
                        && note_directory.map_or(is_remote, |directory| {
                            directory.starts_with(worktree.abs_path())
                        })
                })
                .max_by_key(|worktree| worktree.read(cx).abs_path().components().count())
        });
        if is_remote {
            let worktree = opened_folder?;
            return Some(Self {
                folder: worktree.read(cx).abs_path().to_path_buf(),
                remote: Some(worktree.downgrade()),
            });
        }
        let opened_folder =
            opened_folder.map(|worktree| worktree.read(cx).abs_path().to_path_buf());
        let folder = search_root(note_directory, opened_folder)?;
        Some(Self {
            folder,
            remote: None,
        })
    }
}

struct IndexedRoot {
    /// `None` until the first scan lands.
    files: Option<FilesByName>,
    scan: Option<Shared<Task<()>>>,
    scanned_at: Instant,
    /// Name keys of files added or removed since the last scan began.
    changed: HashSet<String>,
    /// Name keys whose change the scan now under way answers. The list from
    /// before that scan cannot be used for them.
    scanning: HashSet<String>,
    /// The editors that asked for each name key.
    users: HashMap<String, HashSet<WeakEntity<Editor>>>,
    project_subscriptions: HashMap<EntityId, Subscription>,
}

/// `target` is a file name or relative path, already percent-decoded, without
/// `#fragment` or `|size`. `waiting` keeps the index alive, and is redrawn when
/// the answer may have changed.
pub(crate) fn find_file(
    target: &str,
    note_directory: Option<&Path>,
    project: Option<&Entity<Project>>,
    waiting: WeakEntity<Editor>,
    cx: &mut App,
) -> Lookup {
    let target_path = Path::new(target);
    let Some(name) = target_path.file_name() else {
        return Lookup::Missing;
    };
    let name = name_key(&name.to_string_lossy());
    let is_remote = is_remote(project, cx);
    if !is_remote {
        if let Some(path) = file_directly(target_path, note_directory, &existing_file) {
            return Lookup::Found(path);
        }
        if target_path.is_absolute() {
            return Lookup::Missing;
        }
    }
    let Some(root) = Root::of_note(note_directory, project, cx) else {
        return Lookup::Missing;
    };
    watch_project(&root, project, cx);

    let now = cx.background_executor().now();
    let indexed = cx
        .default_global::<FileIndexes>()
        .roots
        .entry(root.clone())
        .or_insert_with(|| IndexedRoot::new(now));
    indexed
        .users
        .entry(name.clone())
        .or_default()
        .insert(waiting);
    let found = indexed
        .files
        .as_ref()
        .and_then(|files| best_match(files.get(&name)?, target, note_directory))
        .and_then(|path| {
            if is_remote {
                Some(path.to_path_buf())
            } else {
                // The file may have been deleted since the scan.
                existing_file(path)
            }
        });
    let first_scan = indexed.files.is_none();
    let changed = indexed.changed.contains(&name);
    let scanning = indexed.scanning.contains(&name);
    let outdated =
        changed || found.is_none() && now.duration_since(indexed.scanned_at) >= RESCAN_INTERVAL;
    if indexed.scan.is_none() && (first_scan || outdated) {
        start_scan(root, cx);
    }
    if first_scan || changed || scanning {
        return Lookup::Searching;
    }
    match found {
        Some(path) => Lookup::Found(path),
        None => Lookup::Missing,
    }
}

/// Where the names of a note on this machine are looked up: the opened folder that holds it, or
/// the vault around it.
pub fn search_root(
    note_directory: Option<&Path>,
    opened_folder: Option<PathBuf>,
) -> Option<PathBuf> {
    // Whichever is wider: a figure may lie outside the part of a vault that is open, and a vault
    // can hold a repository of its own.
    note_directory
        .and_then(enclosing_root)
        .into_iter()
        .chain(opened_folder)
        .min_by_key(|folder| folder.components().count())
}

/// The nearest ancestor of `directory` holding `.obsidian` or `.git`.
pub(crate) fn enclosing_root(directory: &Path) -> Option<PathBuf> {
    directory
        .ancestors()
        .find(|ancestor| ancestor.join(".obsidian").exists() || ancestor.join(".git").exists())
        .map(Path::to_path_buf)
}

/// The canonical path, which is also how a change on disk evicts an image: a
/// link through `..` or a symlink would otherwise name the file differently
/// from the worktree reporting the change.
pub(crate) fn existing_file(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path)
        .ok()
        .filter(|path| path.is_file())
}

fn is_remote(project: Option<&Entity<Project>>, cx: &App) -> bool {
    project.is_some_and(|project| project.read(cx).is_remote())
}

impl IndexedRoot {
    fn new(now: Instant) -> Self {
        Self {
            files: None,
            scan: None,
            scanned_at: now,
            changed: HashSet::default(),
            scanning: HashSet::default(),
            users: HashMap::default(),
            project_subscriptions: HashMap::default(),
        }
    }
}

fn start_scan(root: Root, cx: &mut App) {
    let files = match &root.remote {
        None => {
            let folder = root.folder.clone();
            cx.background_spawn(async move { files_on_disk(folder) })
        }
        Some(worktree) => {
            let Some(worktree) = worktree.upgrade() else {
                return;
            };
            let snapshot = worktree.read(cx).snapshot();
            cx.background_spawn(async move {
                let mut files = FilesByName::default();
                for entry in snapshot.entries(true, 0) {
                    let path = entry.path.as_unix_str();
                    let is_hidden = path
                        .rsplit('/')
                        .skip(1)
                        .any(suzuri_note_text::is_hidden_folder);
                    if let Some(name) = entry.path.file_name()
                        && entry.is_file()
                        && !is_hidden
                    {
                        files
                            .entry(name_key(name))
                            .or_default()
                            .push(snapshot.absolutize(&entry.path));
                    }
                }
                files
            })
        }
    };
    #[cfg(test)]
    let held = cx.update_global::<FileIndexes, _>(|indexes, _| indexes.held_scan.take());
    let scan = cx
        .spawn({
            let root = root.clone();
            async move |cx| {
                let files = files.await;
                #[cfg(test)]
                if let Some(held) = held {
                    let _ = held.await;
                }
                cx.update(|cx| finish_scan(&root, files, cx));
            }
        })
        .shared();
    cx.update_global::<FileIndexes, _>(|indexes, _| {
        #[cfg(test)]
        {
            indexes.scans += 1;
        }
        if let Some(indexed) = indexes.roots.get_mut(&root) {
            indexed.scanning = std::mem::take(&mut indexed.changed);
            indexed.scan = Some(scan);
        }
    });
}

fn files_on_disk(root: PathBuf) -> FilesByName {
    let mut files = FilesByName::default();
    let mut folders = vec![root];
    while let Some(folder) = folders.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) => {
                log::debug!("not looking for files in {}: {error}", folder.display());
                continue;
            }
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let name = name_key(&entry.file_name().to_string_lossy());
            // A linked folder is not followed: it can lead back to its parent.
            if file_type.is_dir() {
                if !suzuri_note_text::is_hidden_folder(&name) {
                    folders.push(entry.path());
                }
            } else if file_type.is_file() || entry.path().is_file() {
                files.entry(name).or_default().push(entry.path());
            }
        }
    }
    files
}

/// The file a line of a note names, looked for as [`ImageFiles::find_page`]
/// does but at once and without an index. For work in the background.
pub(crate) fn find_on_disk(destination: &str, note_directory: &Path) -> Option<PathBuf> {
    let target = decoded(destination);
    let path = Path::new(&target);
    if let Some(found) = existing_file(&note_directory.join(path)) {
        return Some(found);
    }
    let name = path.file_name()?.to_string_lossy();
    let target = if path.is_absolute() {
        &name
    } else {
        target.as_str()
    };
    let files = files_on_disk(enclosing_root(note_directory)?);
    let found = best_match(files.get(&name_key(&name))?, target, Some(note_directory))?;
    Some(found.to_path_buf())
}

fn finish_scan(root: &Root, files: FilesByName, cx: &mut App) {
    let now = cx.background_executor().now();
    // Nothing is left to update once the last editor using the folder closed.
    let Some(indexed) = cx.default_global::<FileIndexes>().roots.get_mut(root) else {
        return;
    };
    indexed.files = Some(files);
    indexed.scan = None;
    indexed.scanning.clear();
    indexed.scanned_at = now;
    // Each editor asks again for the names it still shows.
    let editors = std::mem::take(&mut indexed.users)
        .into_values()
        .flatten()
        .collect();
    refresh_editors(editors, cx);
}

/// Has `root` hear about files the project sees come and go.
fn watch_project(root: &Root, project: Option<&Entity<Project>>, cx: &mut App) {
    let Some(project) = project else {
        return;
    };
    let now = cx.background_executor().now();
    let project_id = project.entity_id();
    let is_watched = cx
        .default_global::<FileIndexes>()
        .roots
        .get(root)
        .is_some_and(|indexed| indexed.project_subscriptions.contains_key(&project_id));
    if is_watched {
        return;
    }
    let subscription = cx.subscribe(project, {
        let root = root.clone();
        move |_, event, cx| {
            let project::Event::WorktreeUpdatedEntries(_, changes) = event else {
                return;
            };
            let names = changes
                .iter()
                .filter(|(_, _, change)| {
                    !matches!(change, PathChange::Updated | PathChange::Loaded)
                })
                .filter_map(|(path, ..)| Some(name_key(path.file_name()?)))
                .collect::<HashSet<_>>();
            let Some(indexed) = cx.default_global::<FileIndexes>().roots.get_mut(&root) else {
                return;
            };
            let editors = names
                .iter()
                .filter_map(|name| indexed.users.get(name))
                .flatten()
                .cloned()
                .collect();
            indexed.changed.extend(names);
            refresh_editors(editors, cx);
        }
    });
    cx.default_global::<FileIndexes>()
        .roots
        .entry(root.clone())
        .or_insert_with(|| IndexedRoot::new(now))
        .project_subscriptions
        .insert(project_id, subscription);
}

fn refresh_editors(editors: HashSet<WeakEntity<Editor>>, cx: &mut App) {
    for editor in editors.iter().filter_map(WeakEntity::upgrade) {
        editor.update(cx, refresh);
    }
}

/// Looks up every file the note shows again.
pub(crate) fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.image_files = ImageFiles::default();
        addon.missing_links = MissingLinks::default();
    }
    apply_decorations(editor, cx);
}

/// Drops the indexes no editor uses once `editor` has closed. `heir` is the
/// editor a callout's body was drawn in: bodies come and go as the note
/// scrolls, which must not have the folder read again.
pub(crate) fn release(editor: &WeakEntity<Editor>, heir: Option<WeakEntity<Editor>>, cx: &mut App) {
    if !cx.has_global::<FileIndexes>() {
        return;
    }
    let heir = heir.filter(|heir| heir.upgrade().is_some());
    cx.global_mut::<FileIndexes>().roots.retain(|_, indexed| {
        indexed.users.retain(|_, users| {
            if users.remove(editor) {
                users.extend(heir.clone());
            }
            !users.is_empty()
        });
        !indexed.users.is_empty()
    });
}

/// The images a note shows, so that moving the cursor does not go back to the
/// disk for each one. Only files that were found are kept.
#[derive(Default)]
pub(crate) struct ImageFiles {
    directory: Option<PathBuf>,
    found: HashMap<String, PathBuf>,
    /// What the pass before this one found. Links the note no longer holds are
    /// forgotten with it.
    previously_found: HashMap<String, PathBuf>,
}

impl ImageFiles {
    pub(crate) fn begin_pass(&mut self, directory: Option<PathBuf>) {
        let found = std::mem::take(&mut self.found);
        self.previously_found = if self.directory == directory {
            found
        } else {
            HashMap::default()
        };
        self.directory = directory;
    }

    /// `None` for an image that is not a file, such as one on the web.
    pub(crate) fn find(
        &mut self,
        destination: &str,
        project: Option<&Entity<Project>>,
        editor: WeakEntity<Editor>,
        cx: &mut App,
    ) -> Option<Lookup> {
        if is_not_a_file(destination) {
            return None;
        }
        if let Some(path) = self.found.get(destination) {
            return Some(Lookup::Found(path.clone()));
        }
        let lookup = match self.previously_found.remove(destination) {
            Some(path) => Lookup::Found(path),
            None => find_file(
                &decoded(destination),
                self.directory.as_deref(),
                project,
                editor,
                cx,
            ),
        };
        if let Lookup::Found(path) = &lookup {
            // There is no copy on this machine to draw, but the file is not
            // missing either: its name alone stands in for it.
            if is_remote(project, cx) {
                return Some(Lookup::Searching);
            }
            self.found.insert(destination.to_string(), path.clone());
        }
        Some(lookup)
    }

    /// [`Self::find`] for a page of drawings. A note has the full path of one,
    /// which leads nowhere on another computer, so then its name is looked up.
    pub(crate) fn find_page(
        &mut self,
        destination: &str,
        project: Option<&Entity<Project>>,
        editor: WeakEntity<Editor>,
        cx: &mut App,
    ) -> Option<Lookup> {
        let lookup = self.find(destination, project, editor.clone(), cx)?;
        let path = decoded(destination);
        let path = Path::new(&path);
        if lookup != Lookup::Missing || !path.is_absolute() {
            return Some(lookup);
        }
        let name = path.file_name()?.to_string_lossy();
        let lookup = find_file(&name, self.directory.as_deref(), project, editor, cx);
        if let Lookup::Found(path) = &lookup {
            self.found.insert(destination.to_string(), path.clone());
        }
        Some(lookup)
    }

    /// Says where the note is before its first pass.
    pub(crate) fn start_in(&mut self, directory: Option<PathBuf>) {
        if self.directory.is_none() {
            self.directory = directory;
        }
    }
}

/// Whether an image is on the web, or written out in the note itself.
fn is_not_a_file(destination: &str) -> bool {
    ["data:", "http://", "https://"]
        .iter()
        .any(|scheme| destination.starts_with(scheme))
}

/// Markdown links percent-encode spaces; the filesystem stores them raw.
pub(crate) fn decoded(destination: &str) -> String {
    urlencoding::decode(destination)
        .map_or_else(|_| destination.to_string(), |decoded| decoded.into_owned())
}

/// Where a reference-style image (`![alt][label]`) leads, given its source
/// followed by the note's link definitions.
pub(crate) fn reference_image_destination(source: &str) -> Option<String> {
    pulldown_cmark::Parser::new(source).find_map(|event| match event {
        pulldown_cmark::Event::Start(pulldown_cmark::Tag::Image { dest_url, .. }) => {
            Some(dest_url.to_string()).filter(|destination| !destination.is_empty())
        }
        _ => None,
    })
}

/// Stands in for an image with no picture to show: the name of its file, and
/// whether the file is missing or still being looked for.
pub(crate) fn render_absent_image(destination: &str, is_missing: bool, muted: Hsla) -> AnyElement {
    div()
        .text_color(muted)
        .when(is_missing, |this| {
            this.debug_selector(|| "mdlp-missing-file".into())
        })
        .child(absent_image_text(destination, is_missing))
        .into_any_element()
}

pub(crate) fn absent_image_text(destination: &str, is_missing: bool) -> String {
    let path = decoded(destination);
    let name = Path::new(&path)
        .file_name()
        .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
    if is_missing {
        format!("{name} not found")
    } else {
        name
    }
}

/// `find_file` for a note, whose extension a wikilink leaves out.
pub(crate) fn find_note(
    target: &str,
    note_directory: Option<&Path>,
    project: Option<&Entity<Project>>,
    waiting: WeakEntity<Editor>,
    cx: &mut App,
) -> Lookup {
    find_first(&note_names(target), note_directory, project, &waiting, cx)
}

fn find_first(
    targets: &[String],
    note_directory: Option<&Path>,
    project: Option<&Entity<Project>>,
    waiting: &WeakEntity<Editor>,
    cx: &mut App,
) -> Lookup {
    let mut outcome = Lookup::Missing;
    for target in targets {
        match find_file(target, note_directory, project, waiting.clone(), cx) {
            Lookup::Found(path) => return Lookup::Found(path),
            Lookup::Searching => outcome = Lookup::Searching,
            Lookup::Missing => {}
        }
    }
    outcome
}

/// The folder that a note would be saved in that has no place yet. Its links begin there.
pub(crate) fn folder_of_new_notes(project: &Entity<Project>, cx: &App) -> Option<PathBuf> {
    let project = project.read(cx);
    let mut folders = project
        .visible_worktrees(cx)
        .map(|worktree| worktree.read(cx))
        .filter(|worktree| !worktree.is_single_file());
    folders.next().map(|folder| folder.abs_path().to_path_buf())
}

/// `find_file` for a click, which has nothing to redraw and so waits for the
/// folder to be read. The first of `targets` with a file wins.
pub(crate) fn find_file_for_click(
    targets: Vec<String>,
    note_directory: Option<PathBuf>,
    project: Entity<Project>,
    editor: WeakEntity<Editor>,
    cx: &mut App,
) -> Task<Option<PathBuf>> {
    enum Next {
        Done(Option<PathBuf>),
        Scan(Shared<Task<()>>),
    }
    let root = Root::of_note(note_directory.as_deref(), Some(&project), cx);
    let next = move |cx: &mut App| {
        let lookup = find_first(
            &targets,
            note_directory.as_deref(),
            Some(&project),
            &editor,
            cx,
        );
        match lookup {
            Lookup::Found(path) => Next::Done(Some(path)),
            Lookup::Missing | Lookup::Searching => {
                let scan = root.as_ref().and_then(|root| {
                    let indexed = cx.try_global::<FileIndexes>()?.roots.get(root)?;
                    indexed.scan.clone()
                });
                match scan {
                    Some(scan) => Next::Scan(scan),
                    None => Next::Done(None),
                }
            }
        }
    };
    let mut scan = match next(cx) {
        Next::Done(path) => return Task::ready(path),
        Next::Scan(scan) => scan,
    };
    cx.spawn(async move |cx| {
        loop {
            scan.await;
            match cx.update(|cx| next(cx)) {
                Next::Done(path) => return path,
                Next::Scan(waiting) => scan = waiting,
            }
        }
    })
}

/// Where a file opens that a link leads to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum OpenIn {
    /// In the pane of the note with the link.
    Place,
    /// In the pane to the right of it, which is made when there is none.
    Beside,
}

impl OpenIn {
    /// The pane to ask the workspace for, which has one of its own when that is `None`.
    pub(crate) fn pane(
        self,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Option<WeakEntity<Pane>> {
        match self {
            Self::Place => None,
            Self::Beside => Some(workspace.adjacent_pane(window, cx).downgrade()),
        }
    }
}

/// What a link of a note names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkedFile {
    /// A wikilink's note, as written. A `#heading` after it plays no part.
    Note(String),
    /// Where any other link or figure leads, as written.
    File(String),
}

/// The files that the links of the notes in `note_directory` can lead to, read now, for work that
/// asks about many links at once. Only for folders on this machine.
pub fn link_files(
    project: &Entity<Project>,
    note_directory: Option<&Path>,
    cx: &mut App,
) -> Task<Files> {
    let notes = notes_of(project.read(cx), cx)
        .map(|(worktree, entry)| {
            (
                entry.path.as_unix_str().to_string(),
                worktree.absolutize(&entry.path),
            )
        })
        .collect();
    let root = searched_folder(project, note_directory, cx);
    cx.background_spawn(async move {
        let named = root.map(files_on_disk);
        Files {
            notes,
            named: named.unwrap_or_default().into_iter().collect(),
        }
    })
}

/// Every file under `root` by the key of its name, as a search by name sees them.
pub fn files_by_name(root: PathBuf) -> std::collections::HashMap<String, Vec<PathBuf>> {
    files_on_disk(root).into_iter().collect()
}

/// The folder under which a name is looked up for the notes in `note_directory`: the opened folder,
/// or the vault around it if that is wider.
pub fn searched_folder(
    project: &Entity<Project>,
    note_directory: Option<&Path>,
    cx: &App,
) -> Option<PathBuf> {
    Root::of_note(note_directory, Some(project), cx).map(|root| root.folder)
}

/// The file a link of the note leads to, looked for the way a click on it
/// does. `None` when there is none on this machine.
pub fn find_linked_file(
    editor: &Entity<Editor>,
    link: LinkedFile,
    cx: &mut App,
) -> Task<Option<PathBuf>> {
    let (project, note_directory) = {
        let editor = editor.read(cx);
        (editor.project().cloned(), buffer_base_directory(editor, cx))
    };
    let Some(project) = project.filter(|project| !is_remote(Some(project), cx)) else {
        return Task::ready(None);
    };
    let targets = match link {
        LinkedFile::Note(name) => {
            let name = name
                .split_once('#')
                .map_or(name.as_str(), |(name, _)| name)
                .trim();
            if name.is_empty() {
                return Task::ready(None);
            }
            // As in `open_wikilink`, a note of the opened folder comes first.
            if let Some((_, path)) =
                resolve_embed_target(&project, note_directory.as_deref(), name, cx)
            {
                return Task::ready(Some(path));
            }
            note_names(name)
        }
        LinkedFile::File(destination) => {
            if destination.is_empty() || is_not_a_file(&destination) {
                return Task::ready(None);
            }
            vec![decoded(&destination)]
        }
    };
    find_file_for_click(targets, note_directory, project, editor.downgrade(), cx)
}

/// As [`find_linked_file`], for a picture that another note shows, looked for from that note.
pub fn find_picture_of(
    editor: &Entity<Editor>,
    note: &Path,
    picture: &str,
    cx: &mut App,
) -> Task<Option<PathBuf>> {
    let project = editor.read(cx).project().cloned();
    let Some(project) = project.filter(|project| !is_remote(Some(project), cx)) else {
        return Task::ready(None);
    };
    let folder = note.parent().map(Path::to_path_buf);
    let targets = vec![decoded(picture)];
    find_file_for_click(targets, folder, project, editor.downgrade(), cx)
}

/// Opens a file a link leads to. One inside the project opens as its own;
/// anything else is opened by absolute path, which the workspace adds as a
/// single-file worktree.
pub(crate) fn open_file(
    workspace: &mut Workspace,
    path: PathBuf,
    place: OpenIn,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Task<anyhow::Result<Box<dyn workspace::ItemHandle>>> {
    match workspace.project().read(cx).find_project_path(&path, cx) {
        Some(project_path) => {
            let pane = place.pane(workspace, window, cx);
            workspace.open_path(project_path, pane, true, window, cx)
        }
        None if place == OpenIn::Beside => workspace.split_abs_path(path, false, window, cx),
        None => workspace.open_abs_path(path, workspace::OpenOptions::default(), window, cx),
    }
}

/// Opens the note a wikilink names when the opened folder holds none, which is
/// always so for a note opened on its own.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_note_by_name(
    note: &str,
    section: Option<String>,
    place: OpenIn,
    note_directory: Option<PathBuf>,
    workspace: Entity<Workspace>,
    editor: WeakEntity<Editor>,
    window: &mut Window,
    cx: &mut App,
) {
    let project = workspace.read(cx).project().clone();
    let origin = editor.clone();
    let destination = LinkDestination::Wikilink(note.to_string().into());
    let path = find_file_for_click(note_names(note), note_directory, project, editor, cx);
    window
        .spawn(cx, async move |cx| {
            let Some(path) = path.await else {
                workspace.update(cx, |workspace, cx| {
                    say_missing(workspace, &destination, cx);
                });
                return anyhow::Ok(());
            };
            let item = workspace
                .update_in(cx, |workspace, window, cx| {
                    open_file(workspace, path, place, window, cx)
                })?
                .await?;
            if let Some(section) = section
                && let Some(opened) = item.downcast::<Editor>()
            {
                let leaves_here = origin == opened;
                opened.update_in(cx, |editor, window, cx| {
                    jump_to_heading(editor, &section, leaves_here, window, cx)
                })?;
            }
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
}

#[cfg(test)]
pub(crate) fn hold_next_scan(cx: &mut App) -> futures::channel::oneshot::Sender<()> {
    let (sender, receiver) = futures::channel::oneshot::channel();
    cx.default_global::<FileIndexes>().held_scan = Some(receiver);
    sender
}

#[cfg(test)]
pub(crate) fn scan_count(cx: &App) -> usize {
    cx.try_global::<FileIndexes>()
        .map_or(0, |indexes| indexes.scans)
}

#[cfg(test)]
pub(crate) fn index_count(cx: &App) -> usize {
    cx.try_global::<FileIndexes>()
        .map_or(0, |indexes| indexes.roots.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best(candidates: &[&str], target: &str, note_directory: &str) -> Option<PathBuf> {
        let candidates = candidates.iter().map(PathBuf::from).collect::<Vec<_>>();
        best_match(&candidates, target, Some(Path::new(note_directory))).map(Path::to_path_buf)
    }

    #[test]
    fn the_copy_beside_the_note_wins() {
        assert_eq!(
            best(&["/v/x.png", "/v/a/b/x.png", "/v/a/x.png"], "x.png", "/v/a"),
            Some("/v/a/x.png".into())
        );
        // The path as written wins over a nearer folder of the same name.
        assert_eq!(
            best(
                &["/v/a/figures/x.png", "/v/figures/x.png"],
                "../figures/x.png",
                "/v/a"
            ),
            Some("/v/figures/x.png".into())
        );
    }

    #[test]
    fn then_the_nearest_folder_wins() {
        assert_eq!(
            best(&["/v/c/x.png", "/v/a/b/x.png"], "x.png", "/v/a"),
            Some("/v/a/b/x.png".into())
        );
    }

    #[test]
    fn ties_go_to_the_shallowest_then_alphabetical() {
        assert_eq!(
            best(&["/v/a/b/x.png", "/v/x.png"], "x.png", "/v/a"),
            Some("/v/x.png".into())
        );
        assert_eq!(
            best(&["/v/a/c/x.png", "/v/a/b/x.png"], "x.png", "/v/a"),
            Some("/v/a/b/x.png".into())
        );
        let candidates = ["/v/a/b/x.png", "/v/c/x.png"].map(PathBuf::from);
        assert_eq!(
            best_match(&candidates, "x.png", None),
            Some(Path::new("/v/c/x.png"))
        );
    }

    #[test]
    fn names_match_whatever_their_case() {
        assert_eq!(
            best(&["/v/Figures/Plot.PNG"], "figures/plot.png", "/v/a"),
            Some("/v/Figures/Plot.PNG".into())
        );
    }

    #[test]
    fn a_target_with_a_folder_must_match_that_folder() {
        let candidates = [
            "/v/a/x.png",
            "/v/deep/figures/x.png",
            "/v/a/my-figures/x.png",
        ];
        assert_eq!(
            best(&candidates, "figures/x.png", "/v/a"),
            Some("/v/deep/figures/x.png".into())
        );
        assert_eq!(best(&candidates, "plots/x.png", "/v/a"), None);
    }

    #[test]
    fn the_root_is_the_nearest_marked_folder() {
        let directory = tempfile::tempdir().expect("failed to create a temp dir");
        let vault = directory.path().join("vault");
        let course = vault.join("course");
        let week = course.join("week");
        std::fs::create_dir_all(&week).expect("failed to create the folders");
        std::fs::create_dir(vault.join(".obsidian")).expect("failed to mark the vault");
        assert_eq!(enclosing_root(&week), Some(vault.clone()));
        assert_eq!(enclosing_root(&vault), Some(vault));

        std::fs::create_dir(course.join(".git")).expect("failed to mark the course");
        assert_eq!(enclosing_root(&week), Some(course));
    }

    #[test]
    fn no_marked_folder_means_no_root() {
        let directory = tempfile::tempdir().expect("failed to create a temp dir");
        assert_eq!(enclosing_root(directory.path()), None);
    }
}
