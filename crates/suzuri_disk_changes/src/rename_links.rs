//! A note or a folder gets another name, and every link that led somewhere still leads there. What
//! `suzuri_note_text` decides is read from the disk and the open pages here, before anything moves.
//! The reader is asked, and the links are written once the move is made.

use crate::rename_record::{Record, Recovered, Recovery, is_listed, on_page};
use anyhow::{Context as _, Result, anyhow};
use collections::{HashMap, HashSet};
use fs::Fs;
#[cfg(test)]
use futures::channel::oneshot;
use gpui::{App, AppContext as _, AsyncApp, Entity, Global, PromptLevel, Task, WeakEntity};
use project::{AfterRename, Project};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};
use suzuri_note_text::{
    Decision, Files, Held, HeldList, LineRules, ListFate, Move, Renaming, Write, decide,
    is_hidden_folder, is_markdown, known_as, list_fate, name_key, shown_words, study_file_for,
};
use util::ResultExt as _;
use workspace::Workspace;

#[derive(Default)]
struct Renames {
    projects: Vec<WeakEntity<Project>>,
    /// One rename at a time: what it has to write depends on what the one before it wrote.
    turns: Arc<futures::lock::Mutex<()>>,
    /// Where the record of the rename under way is.
    record: PathBuf,
    #[cfg(test)]
    before_check: Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>,
}

impl Global for Renames {}

#[cfg(test)]
pub(super) fn turns(cx: &App) -> Arc<futures::lock::Mutex<()>> {
    cx.global::<Renames>().turns.clone()
}

#[cfg(test)]
pub(crate) fn before_check(cx: &mut App) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
    let (ready, checking) = oneshot::channel();
    let (resume, wait) = oneshot::channel();
    cx.global_mut::<Renames>().before_check = Some((ready, wait));
    (checking, resume)
}

/// `record` is the file in which a rename under way is written down.
pub(crate) fn init(record: PathBuf, cx: &mut App) {
    let renames = Renames {
        record: record.clone(),
        ..Renames::default()
    };
    // Reserve the first turn before looking. With nothing to finish, release it even if no
    // workspace opens.
    let turn = renames.turns.try_lock_owned();
    let startup = cx.background_spawn(async move {
        let pending = Recovery::read(&record);
        let turn = turn.filter(|_| matches!(pending, Ok(Recovery::Pending(..))));
        (pending, turn)
    });
    let startup = RefCell::new(Some(startup));
    cx.set_global(renames);
    cx.observe_new(move |workspace: &mut Workspace, _, cx| {
        let Some(startup) = startup.take() else {
            return;
        };
        let project = workspace.project().clone();
        let fs = project.read(cx).fs().clone();
        cx.spawn(async move |_, cx| {
            let (pending, _turn) = startup.await;
            let finished = cx
                .background_spawn(async move {
                    match pending? {
                        Recovery::Busy => Ok(Recovered::default()),
                        recovery => recovery.finish(fs.as_ref()).await,
                    }
                })
                .await;
            match finished {
                Ok(recovered) => follow_recovery(&project, recovered, cx).await,
                Err(error) => project.update(cx, |_, cx| {
                    say(
                        "rename-recovery",
                        format!("Could not finish an earlier rename: {error}"),
                        cx,
                    )
                }),
            }
        })
        .detach();
    })
    .detach();
    cx.observe_new(|_: &mut Project, _, cx| {
        let project = cx.weak_entity();
        cx.global_mut::<Renames>().projects.push(project);
    })
    .detach();
    project::on_rename(rename, cx);
}

pub(crate) fn rename(
    project: Entity<Project>,
    from: PathBuf,
    to: PathBuf,
    cx: &mut App,
) -> Task<Result<AfterRename>> {
    let renames = cx.global::<Renames>();
    let turns = renames.turns.clone();
    let record = renames.record.clone();
    cx.spawn(async move |cx| {
        // Files that are dragged together are all started at once, and wait here.
        let turn = turns.lock_owned().await;
        let fs = project.read_with(cx, |project, _| project.fs().clone());
        // A previous callback or another instance may have stopped since startup.
        let recovered = cx
            .background_spawn({
                let record = record.clone();
                let fs = fs.clone();
                async move { Recovery::read(&record)?.finish(fs.as_ref()).await }
            })
            .await?;
        follow_recovery(&project, recovered, cx).await;
        let moved = Move { from, to };
        let plan = agreed(&project, &moved, cx).await?;
        // Saving a page while asking can replace its file. Take its identity after agreement.
        let original = entry_at(fs.as_ref(), &moved.from, &moved.to).await?;
        let (journal, mut plan) = cx
            .background_spawn({
                let moved = moved.clone();
                let fs = fs.clone();
                async move {
                    let pending = Record::new(
                        fs.as_ref(),
                        &moved,
                        plan.searched.clone(),
                        &plan.decision.writes,
                    )
                    .await?;
                    let journal = pending.keep(&record)?;
                    anyhow::Ok((journal, plan))
                }
            })
            .await
            .context("Nothing was renamed, as that could not be written down.")?;
        let arriving = project.read_with(cx, |project, cx| arriving_notes(project, &moved, cx));
        let after: AfterRename = Box::new(move |succeeded, resume_saves, cx| {
            // A save already in flight can replace the source while the move waits. Only a
            // successful move can vouch for a new inode, before we request another listing.
            let indexed = if succeeded {
                let project = project.read(cx);
                project
                    .find_project_path(&moved.to, cx)
                    .and_then(|path| project.entry_for_path(&path, cx))
                    .map(|entry| entry.inode)
            } else {
                None
            };
            cx.spawn(async move |cx| {
                list_at_once(&project, &arriving, cx).await;
                #[cfg(test)]
                if let Some((ready, wait)) =
                    cx.update(|cx| cx.global_mut::<Renames>().before_check.take())
                {
                    ready.send(()).unwrap();
                    wait.await.unwrap();
                }
                if !succeeded {
                    plan.decision.writes = after_error(
                        &project,
                        moved.clone(),
                        original.is_dir,
                        plan.decision.writes,
                        cx,
                    )
                    .await;
                }
                let writes = &plan.decision.writes;
                if !writes.is_empty() {
                    let arrived = entry_at(fs.as_ref(), &moved.to, &moved.from)
                        .await
                        .is_ok_and(|entry| {
                            entry.is_symlink == original.is_symlink
                                && entry.is_dir == original.is_dir
                                && (entry.inode == original.inode || indexed == Some(entry.inode))
                        });
                    // A queued save can replace the file we just verified. Release it here,
                    // since the moved note may need to save a link to itself.
                    drop(resume_saves);
                    if arrived {
                        write_links(&project, &plan, cx).await;
                    } else {
                        let files = writes
                            .iter()
                            .filter_map(|write| write.path.file_name())
                            .map(|name| format!("“{}”", name.to_string_lossy()))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let message =
                            format!("Could not confirm the rename. Check links in {files}.");
                        project.update(cx, |_, cx| say("rename-links", message, cx));
                    }
                }
                cx.background_spawn(async move { journal.retire() })
                    .await
                    .log_err();
                drop(turn);
            })
        });
        Ok(after)
    })
}

/// The next rename reads both the listing and the open pages. Neither may have
/// heard about the move or the links just repaired on disk.
async fn follow_recovery(project: &Entity<Project>, recovered: Recovered, cx: &mut AsyncApp) {
    if let Some(message) = recovered.message {
        project.update(cx, |_, cx| say("rename-recovery", message, cx));
    }
    if !recovered.paths.is_empty() {
        list_at_once(project, &recovered.paths, cx).await;
    }
    if recovered.changed.is_empty() {
        return;
    }
    for (_, buffer) in open_pages(cx) {
        let reload = cx.update(|cx| {
            let path = page_path(&buffer, cx)?;
            let before = recovered.changed.get(&path)?;
            let page = buffer.read(cx);
            if page.is_dirty()
                || page.has_conflict()
                || page.is_being_saved()
                || page.file_read(cx).as_ref() != Some(&path)
                || page.text() != *before
            {
                return None;
            }
            Some(buffer.update(cx, |page, cx| page.reload(cx)))
        });
        if let Some(reload) = reload {
            // Typing or a save during the reload wins over it.
            let _ = reload.await;
        }
    }
}

/// Where the notes that are listed under what moves will be.
fn arriving_notes(project: &Project, moved: &Move, cx: &App) -> Vec<PathBuf> {
    let mut arriving = Vec::new();
    for worktree in project.worktrees(cx) {
        let worktree = worktree.read(cx);
        for entry in worktree.entries(false, 0).filter(|entry| entry.is_file()) {
            let path = worktree.absolutize(&entry.path);
            if let Ok(rest) = path.strip_prefix(&moved.from)
                && is_markdown(&path)
            {
                arriving.push(moved.to.components().chain(rest.components()).collect());
            }
        }
    }
    arriving
}

/// A moved folder is listed at once, the notes in it a moment later. The rename that waits behind
/// this one has to see them.
async fn list_at_once(project: &Entity<Project>, notes: &[PathBuf], cx: &mut AsyncApp) {
    let listed = project.update(cx, |project, cx| {
        let mut by_folder = HashMap::default();
        for note in notes {
            if let Some(found) = project.find_project_path(note, cx) {
                let paths = by_folder.entry(found.worktree_id).or_insert_with(Vec::new);
                paths.push(found.path);
            }
        }
        by_folder
            .into_iter()
            .filter_map(|(folder, mut paths)| {
                let worktree = project.worktree_for_id(folder, cx)?;
                let local = worktree.read(cx).as_local()?;
                let settings = local.settings();
                paths.retain(|path| !settings.is_path_excluded(path));
                (!paths.is_empty()).then(|| local.refresh_entries_for_paths(paths))
            })
            .collect::<Vec<_>>()
    });
    for mut listed in listed {
        futures::StreamExt::next(&mut listed).await;
    }
}

/// What is to be written, once the reader has agreed to all that needs it, and the folder under
/// which names are looked up.
async fn agreed(project: &Entity<Project>, moved: &Move, cx: &mut AsyncApp) -> Result<Plan> {
    let mut drafts = open_drafts(cx);
    let mut proposed = plan(project, moved, &drafts, cx).await?;
    if !proposed.decision.unsaved.is_empty() {
        let names = proposed
            .decision
            .unsaved
            .iter()
            .map(|path| format!("“{}”", known_as(path)))
            .collect::<Vec<_>>();
        let question = if names.len() == 1 {
            format!(
                "{} has unsaved words, and a link in it has to change.",
                names[0]
            )
        } else {
            let names = names.join(", ");
            format!("{names} have unsaved words, and links in them have to change.")
        };
        ask(question, "Save and rename", cx).await?;
        let fs = project.read_with(cx, |project, _| project.fs().clone());
        save_drafts(&drafts, &proposed, moved, fs.as_ref(), cx).await?;
        drafts = open_drafts(cx);
        proposed = plan(project, moved, &drafts, cx).await?;
        if let Some(path) = proposed.decision.unsaved.first() {
            anyhow::bail!("“{}” could not be saved.", known_as(path));
        }
    }
    if !proposed.decision.warnings.is_empty() {
        ask(proposed.decision.warnings.join(" "), "Rename anyway", cx).await?;
        let after = open_drafts(cx);
        let again = plan(project, moved, &after, cx).await?;
        let current = open_drafts(cx);
        anyhow::ensure!(
            again == proposed
                && current.iter().all(|(path, copies)| {
                    let affected = path.starts_with(&moved.from)
                        || proposed
                            .decision
                            .writes
                            .iter()
                            .any(|write| write.path == *path);
                    !affected || Some(copies) == drafts.get(path)
                }),
            "The notes changed. Please rename again."
        );
    }
    Ok(proposed)
}

async fn ask(question: String, yes: &'static str, cx: &mut AsyncApp) -> Result<()> {
    let window = cx
        .update(|cx| cx.active_window())
        .context("Nothing was renamed: there is no window to ask in.")?;
    let answer = window.update(cx, |_, window, cx| {
        let answers = [yes, "Don't rename"];
        window.prompt(PromptLevel::Info, &question, None, &answers, cx)
    })?;
    anyhow::ensure!(answer.await? == 0, "Nothing was renamed.");
    Ok(())
}

#[derive(PartialEq)]
struct Draft {
    buffer: gpui::EntityId,
    version: clock::Global,
    text: String,
    blocked: bool,
}

type Drafts = HashMap<PathBuf, Vec<Draft>>;

fn open_drafts(cx: &mut AsyncApp) -> Drafts {
    let mut drafts = Drafts::default();
    for (_, buffer) in open_pages(cx) {
        cx.update(|cx| {
            let page = buffer.read(cx);
            if (page.is_dirty() || page.is_being_saved())
                && let Some(path) = page_path(&buffer, cx)
            {
                drafts.entry(path).or_default().push(Draft {
                    buffer: buffer.entity_id(),
                    version: page.version(),
                    text: page.text(),
                    blocked: page.has_conflict() || page.is_being_saved(),
                });
            }
        });
    }
    drafts
}

async fn save_drafts(
    drafts: &Drafts,
    plan: &Plan,
    moved: &Move,
    fs: &dyn Fs,
    cx: &mut AsyncApp,
) -> Result<()> {
    let paths = &plan.decision.unsaved;
    let mut pending: HashMap<gpui::EntityId, (&PathBuf, &Draft)> = HashMap::default();
    for path in paths {
        let copies = drafts.get(path).context("The draft is no longer open.")?;
        pending.extend(copies.iter().map(|copy| (copy.buffer, (path, copy))));
    }
    // Two windows replacing the same file at once can each see the other's write as a conflict.
    while !pending.is_empty() {
        plan.check_scope(fs, moved).await?;
        let pages = open_pages(cx);
        let saves = cx.update(|cx| {
            let mut selected = HashSet::default();
            let mut to_save = Vec::new();
            let mut later = HashMap::default();
            for (project, buffer) in pages {
                let page = buffer.read(cx);
                let Some((path, draft)) = pending.remove(&buffer.entity_id()) else {
                    if (page.is_dirty() || page.is_being_saved())
                        && let Some(path) = page_path(&buffer, cx)
                        && paths.contains(&path)
                    {
                        anyhow::bail!("“{}” changed. Please rename again.", known_as(&path));
                    }
                    continue;
                };
                anyhow::ensure!(
                    page_path(&buffer, cx).as_ref() == Some(path)
                        && page.version() == draft.version
                        && page.text() == draft.text
                        && !page.has_conflict()
                        && !page.is_being_saved()
                        && (page.is_dirty() || page.saved_version() == &draft.version),
                    "“{}” changed. Please rename again.",
                    known_as(path)
                );
                if page.is_dirty() {
                    if selected.insert(path) {
                        to_save.push((project, buffer));
                    } else {
                        later.insert(draft.buffer, (path, draft));
                    }
                }
            }
            anyhow::ensure!(
                pending.is_empty(),
                "A draft was closed. Please rename again."
            );
            pending = later;
            Ok(to_save
                .into_iter()
                .map(|(project, buffer)| {
                    project.update(cx, |project, cx| project.save_buffer(buffer, cx))
                })
                .collect::<Vec<_>>())
        })?;
        for saved in futures::future::join_all(saves).await {
            saved?;
        }
    }
    Ok(())
}

async fn plan(
    project: &Entity<Project>,
    moved: &Move,
    drafts: &Drafts,
    cx: &mut AsyncApp,
) -> Result<Plan> {
    let mut unsaved = Unsaved::default();
    let mut alternatives = Vec::new();
    for (path, copies) in drafts {
        let Some((first, rest)) = copies.split_first() else {
            continue;
        };
        let mut blocked = first.blocked;
        for copy in rest {
            blocked |= copy.blocked;
            if copy.text != first.text {
                blocked = true;
                alternatives.push((path, &copy.text));
            }
        }
        unsaved.insert(path.clone(), (first.text.clone(), blocked));
    }
    // Only one draft may have the link. Let the usual planner decide whether it matters.
    for (path, text) in alternatives {
        let mut variant = unsaved.clone();
        variant.insert(path.clone(), (text.clone(), true));
        look(project, moved, variant, cx).await?;
    }
    look(project, moved, unsaved, cx).await
}

/// Every page of a file on this machine that is open in any window.
fn open_pages(cx: &mut AsyncApp) -> Vec<(Entity<Project>, Entity<language::Buffer>)> {
    cx.update(|cx| {
        let projects = cx.global::<Renames>().projects.clone();
        projects
            .iter()
            .filter_map(WeakEntity::upgrade)
            .flat_map(|project| {
                let buffers = project.read(cx).opened_buffers(cx);
                buffers
                    .into_iter()
                    .map(move |buffer| (project.clone(), buffer))
            })
            .collect()
    })
}

fn page_path(buffer: &Entity<language::Buffer>, cx: &App) -> Option<PathBuf> {
    let file = project::File::from_dyn(buffer.read(cx).file())?;
    file.worktree
        .read(cx)
        .is_local()
        .then(|| file.worktree.read(cx).absolutize(&file.path))
}

/// The unsaved words of a page, and whether its file was changed somewhere else too.
type Unsaved = HashMap<PathBuf, (String, bool)>;

#[derive(PartialEq)]
struct Plan {
    decision: Decision,
    searched: PathBuf,
    fate: ListFate,
    real_roots: Vec<PathBuf>,
}

impl Plan {
    async fn check(&self, fs: &dyn Fs, path: &Path) -> Result<()> {
        let real = fs.canonicalize(path).await?;
        anyhow::ensure!(
            self.real_roots.iter().any(|root| real.starts_with(root)),
            "“{}” is outside the opened folder.",
            known_as(path)
        );
        Ok(())
    }

    async fn check_parents(&self, fs: &dyn Fs, from: &Path, to: &Path) -> Result<()> {
        self.check(fs, from.parent().context("Cannot find the source folder.")?)
            .await?;
        // A move may make new folders. Resolve links in the part that exists already.
        for folder in to.ancestors().skip(1) {
            if fs.metadata(folder).await?.is_some() {
                return self.check(fs, folder).await;
            }
        }
        anyhow::bail!("Cannot find the destination folder.")
    }

    async fn check_scope(&self, fs: &dyn Fs, moved: &Move) -> Result<()> {
        // The reader can rename a link itself. Only a write through it changes its target.
        self.check_parents(fs, &moved.from, &moved.to).await?;
        if let ListFate::Moves { from, to } = &self.fate {
            self.check_parents(fs, from, to).await?;
            self.check(fs, from).await?;
        }
        for path in &self.decision.unsaved {
            self.check(fs, path).await?;
        }
        // Writes name their destinations. Check the files under their current names.
        for write in &self.decision.writes {
            if matches!(&self.fate, ListFate::Moves { to, .. } if to == &write.path) {
                continue;
            }
            if let Ok(rest) = write.path.strip_prefix(&moved.to) {
                let before: PathBuf = moved.from.components().chain(rest.components()).collect();
                self.check(fs, &before).await?;
            } else {
                self.check(fs, &write.path).await?;
            }
        }
        Ok(())
    }
}

async fn look(
    project: &Entity<Project>,
    moved: &Move,
    unsaved: Unsaved,
    cx: &mut AsyncApp,
) -> Result<Plan> {
    let folder = moved.from.parent().map(Path::to_path_buf);
    let (files, searched, roots, opened, fs) = cx.update(|cx| {
        let files = markdown_live_preview::link_files(project, folder.as_deref(), cx);
        let searched = markdown_live_preview::searched_folder(project, folder.as_deref(), cx);
        let project = project.read(cx);
        let roots = project
            .visible_worktrees(cx)
            .map(|worktree| worktree.read(cx).abs_path().to_path_buf())
            .collect::<Vec<_>>();
        let opened = project
            .visible_worktrees(cx)
            .filter(|worktree| !worktree.read(cx).is_single_file())
            .map(|worktree| worktree.read(cx).abs_path().to_path_buf())
            .collect::<Vec<_>>();
        (files, searched, roots, opened, project.fs().clone())
    });
    let searched = searched.context("The links cannot be looked for here.")?;
    let mut real_roots = Vec::new();
    for root in &roots {
        if let Some(real) = fs.canonicalize(root).await.log_err() {
            real_roots.push(real);
        }
    }
    let files = files.await;
    let moving = moved.clone();
    let disk = fs.clone();
    let looked_under = searched.clone();
    let (decision, fate) = cx
        .background_spawn(async move {
            read_and_decide(files, moving, roots, opened, looked_under, unsaved, disk).await
        })
        .await
        .map_err(|refusal| anyhow!(refusal))?;
    let plan = Plan {
        decision,
        searched,
        fate,
        real_roots,
    };
    plan.check_scope(fs.as_ref(), moved).await?;
    Ok(plan)
}

/// A search by name passes over hidden folders. What a move brings out of one is listed here, as it
/// is found afterwards.
fn list_hidden(files: &mut Files, moved: &Path, searched: &Path) {
    let is_hidden = moved.strip_prefix(searched).is_ok_and(|inside| {
        let mut parts = inside.iter();
        parts.any(|part| is_hidden_folder(&part.to_string_lossy()))
    });
    let mut paths = if is_hidden {
        vec![moved.to_path_buf()]
    } else {
        Vec::new()
    };
    while let Some(path) = paths.pop() {
        if path.is_dir() && !path.is_symlink() {
            let entries = path.read_dir().log_err().into_iter().flatten();
            paths.extend(entries.flatten().map(|entry| entry.path()));
        } else if path.is_file()
            && let Some(name) = path.file_name()
        {
            let named = files.named.entry(name_key(&name.to_string_lossy()));
            let named = named.or_default();
            if !named.contains(&path) {
                named.push(path);
            }
        }
    }
}

/// Under which folder the notes of each folder of `paths` look their names up, before the move
/// and after it.
fn search_folders(
    paths: &BTreeSet<PathBuf>,
    moved: &Move,
    opened: &[PathBuf],
) -> HashMap<PathBuf, PathBuf> {
    let root_of = |folder: &Path| {
        let holding = opened.iter().filter(|root| folder.starts_with(root));
        let opened = holding.max_by_key(|root| root.components().count());
        markdown_live_preview::search_root(Some(folder), opened.cloned())
    };
    let after_move = |path: &Path| match path.strip_prefix(&moved.from) {
        Ok(rest) => moved.to.components().chain(rest.components()).collect(),
        Err(_) => path.to_path_buf(),
    };
    let mut folders = HashMap::default();
    for path in paths {
        for path in [path.clone(), after_move(path)] {
            let Some(folder) = path.parent() else {
                continue;
            };
            if !folders.contains_key(folder)
                && let Some(root) = root_of(folder)
            {
                folders.insert(folder.to_path_buf(), root);
            }
        }
    }
    folders
}

async fn read_and_decide(
    mut files: Files,
    moved: Move,
    roots: Vec<PathBuf>,
    opened: Vec<PathBuf>,
    searched: PathBuf,
    unsaved: Unsaved,
    fs: Arc<dyn Fs>,
) -> Result<(Decision, ListFate), String> {
    entry_at(fs.as_ref(), &moved.from, &moved.to)
        .await
        .map_err(|error| error.to_string())?;
    list_hidden(&mut files, &moved.from, &searched);

    let every_file = files
        .notes
        .iter()
        .map(|(_, path)| path)
        .chain(files.named.values().flatten())
        .cloned()
        .collect::<BTreeSet<_>>();
    // The notes of another opened folder find their names under it, not where the moved file is.
    let mut folders = search_folders(&every_file, &moved, &opened);
    let mut listed = every_file.clone();
    for folder in folders.values().collect::<BTreeSet<_>>() {
        if *folder == searched {
            continue;
        }
        for (name, paths) in markdown_live_preview::files_by_name(folder.clone()) {
            let named = files.named.entry(name).or_default();
            for path in paths {
                if !named.contains(&path) {
                    named.push(path.clone());
                    listed.insert(path);
                }
            }
        }
    }
    let mut links = std::collections::HashMap::new();
    for path in &listed {
        let is_link = fs.metadata(path).await.ok().flatten();
        if is_link.is_some_and(|file| file.is_symlink)
            && let Some(real) = fs.canonicalize(path).await.log_err()
        {
            links.insert(path.clone(), real);
        }
    }

    let is_inside = |path: &Path| {
        path.starts_with(&searched) || roots.iter().any(|root| path.starts_with(root))
    };
    let moved_name = known_as(&moved.from);
    let mut notes = Vec::new();
    let mut lists = Vec::new();
    for path in every_file.iter().filter(|path| is_markdown(path)) {
        let path = match links.get(path) {
            // A note with two names is written once, and never through a link out of the folders.
            Some(real) if every_file.contains(real) => continue,
            Some(real) if !is_inside(real) => real,
            _ => path,
        };
        let bytes = fs
            .load_bytes(path)
            .await
            .map_err(|_| format!("“{}” cannot be read.", known_as(path)))?;
        let saved = match String::from_utf8(bytes) {
            Ok(saved) => saved,
            // A note in an old encoding is not written. It only matters if it names what moves.
            Err(error) if !String::from_utf8_lossy(error.as_bytes()).contains(&moved_name) => {
                continue;
            }
            Err(_) => return Err(format!("“{}” cannot be read.", known_as(path))),
        };
        if let Some(list) = study_file_for(path)
            && every_file.contains(&list)
            && let Ok(text) = fs.load(&list).await
        {
            lists.push(HeldList {
                path: list,
                note: path.clone(),
                text,
            });
        }
        let page = unsaved.get(path);
        notes.push(Held {
            path: path.clone(),
            saved,
            unsaved: page.map(|(text, _)| text.clone()),
            is_in_conflict: page.is_some_and(|(_, is_in_conflict)| *is_in_conflict),
        });
    }

    let mut boards = Vec::new();
    for path in &every_file {
        if path.extension().is_some_and(|ending| ending == "canvas")
            && let Ok(text) = fs.load(path).await
        {
            boards.push((path.clone(), text));
        }
    }

    let fate = if fs.is_dir(&moved.from).await {
        ListFate::Nothing
    } else {
        list_fate(&moved.from, &moved.to, &|path| {
            path.is_file() && is_listed(path)
        })
    };
    let outside = |path: &Path| path.is_file();
    let texts = notes
        .iter()
        .map(|note| (note.path.as_path(), shown_words(note)))
        .collect::<HashMap<_, _>>();
    let linked = links.clone();
    let finds_formulas = |note: &str, book: &Path| {
        let book = texts
            .get(book)
            .or_else(|| texts.get(linked.get(book)?.as_path()));
        book.is_some_and(|book| suzuri_line::finds_formulas(note, book))
    };
    let rules = LineRules {
        names_a_book: &suzuri_line::names_a_book,
        finds_formulas: &finds_formulas,
        is_book_file: &suzuri_line::is_book_file,
        book_near: &suzuri_line::book_near_path,
    };
    // A note that is written through its real path looks where its link does.
    for (link, real) in &linked {
        let root = link
            .parent()
            .and_then(|folder| folders.get(folder))
            .cloned();
        if let (Some(root), Some(folder)) = (root, real.parent()) {
            folders.entry(folder.to_path_buf()).or_insert(root);
        }
    }
    let looked_under = |note: &Path| {
        let root = note.parent().and_then(|folder| folders.get(folder));
        root.unwrap_or(&searched).clone()
    };
    let renaming = Renaming::new(
        files,
        links,
        vec![moved],
        roots.clone(),
        &looked_under,
        &outside,
        rules,
    );
    let decision = decide(
        &renaming,
        &notes,
        &lists,
        &boards,
        &fate,
        &suzuri_line::study_places,
    )?;
    Ok((decision, fate))
}

#[cfg(test)]
mod typing;

/// Writes one file, unless it is no longer what the decision was made from.
async fn write_one(
    project: &Entity<Project>,
    write: &Write,
    plan: &Plan,
    cx: &mut AsyncApp,
) -> Result<()> {
    let fs = project.read_with(cx, |project, _| project.fs().clone());
    plan.check(fs.as_ref(), &write.path).await?;
    let buffer = project
        .update(cx, |project, cx| project.open_local_buffer(&write.path, cx))
        .await?;
    let before = on_page(&write.before);
    let available = |page: &language::Buffer| {
        !page.is_dirty() && !page.has_conflict() && !page.is_being_saved()
    };
    let (target, current) = buffer.read_with(cx, |page, cx| {
        anyhow::ensure!(available(page), "changed on its page");
        Ok((
            page.file_read(cx).context("no file")?,
            page.text() == before,
        ))
    })?;
    // The window that started the rename may not have reloaded the draft another window saved.
    let (project, buffer) = if current {
        (project.clone(), buffer)
    } else {
        let pages = open_pages(cx);
        cx.update(|cx| {
            pages.into_iter().find(|(_, other)| {
                let page = other.read(cx);
                page_path(other, cx).as_ref() == Some(&write.path)
                    && page.file_read(cx).as_ref() == Some(&target)
                    && available(page)
                    && page.text() == before
            })
        })
        .context("changed on its page")?
    };
    let (file, diff) = buffer.read_with(cx, |page, cx| -> Result<_> {
        let file = project::File::from_dyn(page.file()).context("no file")?;
        // The page takes its line endings from these words, so only the mark is taken off them.
        let after = write.after.strip_prefix('\u{feff}').unwrap_or(&write.after);
        Ok((file.clone(), page.diff(after.to_string(), cx)))
    })?;
    let diff = diff.await;
    #[cfg(test)]
    typing::after_diff(cx).await;
    plan.check(fs.as_ref(), &write.path).await?;
    let siblings = |cx: &mut AsyncApp| {
        let pages = open_pages(cx);
        cx.update(|cx| {
            pages
                .into_iter()
                .filter_map(|(_, other)| {
                    (other != buffer
                        && (page_path(&other, cx).as_ref() == Some(&write.path)
                            || other.read(cx).file_read(cx).as_ref() == Some(&target)))
                    .then_some(other)
                })
                .collect::<Vec<_>>()
        })
    };
    // A page may have opened, saved and closed during the diff. Check the file now,
    // keeping the other pages alive until we can account for saves during the read.
    let mut saved = siblings(cx)
        .into_iter()
        .map(|other| {
            let state = other.read_with(cx, |page, _| {
                (page.saved_version().clone(), page.saved_mtime())
            });
            (other, Some(state))
        })
        .collect::<HashMap<_, _>>();
    anyhow::ensure!(fs.load(&write.path).await? == write.before, "changed");
    for other in siblings(cx) {
        saved.entry(other).or_insert(None);
    }
    // Start the save in this update. A queued save would read the page again after later typing.
    let saving = cx.update(|cx| {
        let page = buffer.read(cx);
        anyhow::ensure!(
            page.version() == diff.base_version
                && project::File::from_dyn(page.file()) == Some(&file)
                && page_path(&buffer, cx).as_ref() == Some(&write.path)
                && page.file_read(cx).as_ref() == Some(&target)
                && available(page),
            "changed on its page"
        );
        for (other, prior) in saved {
            let page = other.read(cx);
            let unchanged = prior.as_ref().is_some_and(|(version, mtime)| {
                page.saved_version() == version && page.saved_mtime() == *mtime
            });
            anyhow::ensure!(
                available(page) && (unchanged || page.text() == before),
                "changed in another window"
            );
        }
        buffer.update(cx, |page, cx| {
            page.finalize_last_transaction();
            page.apply_diff(diff, cx);
            page.finalize_last_transaction();
            // What lay under the reader's sheet stays there.
            markdown_live_preview::came_from_elsewhere(cx.entity_id(), page.version(), cx);
        });
        Ok(project.update(cx, |project, cx| project.save_buffer(buffer, cx)))
    })?;
    saving.await
}

/// A failed refresh returns before the project moves the study list. Never edit a
/// different list that may already be at the destination.
async fn after_error(
    project: &Entity<Project>,
    moved: Move,
    is_dir: bool,
    mut writes: Vec<Write>,
    cx: &mut AsyncApp,
) -> Vec<Write> {
    let (stayed, left) = cx
        .background_spawn(async move {
            if is_listed(&moved.from) {
                return (true, None);
            }
            let left = if is_dir {
                None
            } else {
                match list_fate(&moved.from, &moved.to, &|path| {
                    path.is_file() && is_listed(path)
                }) {
                    ListFate::Moves { from, to } => Some((from, to)),
                    ListFate::Taken(to) => study_file_for(&moved.from).map(|from| (from, to)),
                    _ => None,
                }
            };
            (false, left)
        })
        .await;
    if stayed {
        return Vec::new();
    }
    if let Some((from, to)) = left {
        writes.retain(|write| write.path != to);
        project.update(cx, |_, cx| {
            cx.emit(project::Event::Toast {
                notification_id: "study-file-left".into(),
                message: format!("The study list is still at “{}”.", from.display()),
                link: None,
            });
        });
    }
    writes
}

/// The file must have this name and not the other one, both before and after the move.
async fn entry_at(fs: &dyn Fs, here: &Path, other: &Path) -> Result<fs::Metadata> {
    let entry = fs
        .metadata(here)
        .await?
        .with_context(|| format!("“{}” is gone.", known_as(here)))?;
    if let Some(taken) = fs.metadata(other).await? {
        // On a case-insensitive disk both names find the same file. Two hard links also
        // share an inode, but the directory lists both spellings.
        let occupied = || anyhow!("“{}” already exists.", known_as(other));
        let folder = here.parent().ok_or_else(occupied)?;
        if other.parent() != Some(folder)
            || entry.inode != taken.inode
            || entry.is_symlink != taken.is_symlink
            || here.to_string_lossy().to_lowercase() != other.to_string_lossy().to_lowercase()
        {
            return Err(occupied());
        }
        use futures::TryStreamExt as _;
        let mut entries = fs.read_dir(folder).await?;
        let mut listed = false;
        while let Some(path) = entries.try_next().await? {
            if path == other {
                return Err(occupied());
            }
            listed |= path == here;
        }
        if !listed {
            return Err(occupied());
        }
    }
    Ok(entry)
}

#[cfg(test)]
#[gpui::test]
async fn case_insensitive_lookups_still_need_the_new_spelling(cx: &mut gpui::TestAppContext) {
    let fs = fs::FakeFs::new(cx.executor());
    fs.set_case_sensitive(false);
    let root = Path::new(util::path!("/vault"));
    fs.insert_tree(root, serde_json::json!({ "A.md": "first" }))
        .await;
    let from = root.join("A.md");
    let to = root.join("a.md");
    let original = entry_at(fs.as_ref(), &from, &to).await.unwrap();
    assert!(entry_at(fs.as_ref(), &to, &from).await.is_err());
    fs.rename(&from, &to, Default::default()).await.unwrap();
    assert_eq!(
        entry_at(fs.as_ref(), &to, &from).await.unwrap().inode,
        original.inode
    );
    assert!(entry_at(fs.as_ref(), &from, &to).await.is_err());
}

async fn write_links(project: &Entity<Project>, plan: &Plan, cx: &mut AsyncApp) {
    let writes = &plan.decision.writes;
    let mut notes = HashSet::default();
    let mut left = Vec::new();
    for write in writes {
        match write_one(project, write, plan, cx).await {
            Ok(()) => {
                if is_markdown(&write.path) {
                    notes.insert(&write.path);
                }
            }
            Err(error) => {
                log::warn!("{}: {error:#}", write.path.display());
                left.push(format!("“{}”", known_as(&write.path)));
            }
        }
    }
    let mut message = match notes.len() {
        0 => "Links changed.".to_string(),
        1 => "Links changed in 1 note.".to_string(),
        count => format!("Links changed in {count} notes."),
    };
    if left.len() == writes.len() {
        message.clear();
    } else {
        message += " Rename back to undo.";
    }
    if !left.is_empty() {
        message += &format!(" Still to change by hand: {}.", left.join(", "));
    }
    project.update(cx, |_, cx| {
        say("rename-links", message.trim().to_string(), cx)
    });
}

fn say(id: &'static str, message: String, cx: &mut gpui::Context<Project>) {
    cx.emit(project::Event::Toast {
        notification_id: id.into(),
        message,
        link: None,
    })
}
