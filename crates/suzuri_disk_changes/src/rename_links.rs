//! A note or a folder gets another name, and every link that led somewhere still leads there. What
//! `suzuri_note_text` decides is read from the disk and the open pages here, before anything moves.
//! The reader is asked, and the links are written once the move is made.

use crate::rename_record::{Record, is_listed, on_page};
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
pub(crate) fn before_check(cx: &mut App) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
    let (ready, checking) = oneshot::channel();
    let (resume, wait) = oneshot::channel();
    cx.global_mut::<Renames>().before_check = Some((ready, wait));
    (checking, resume)
}

/// `record` is the file in which a rename under way is written down.
pub(crate) fn init(record: PathBuf, cx: &mut App) {
    cx.set_global(Renames {
        record: record.clone(),
        ..Renames::default()
    });
    // A rename that was cut short is seen to when the first window opens.
    let cut_short = RefCell::new(Record::read(&record));
    cx.observe_new(move |workspace: &mut Workspace, _, cx| {
        let Some(cut_short) = cut_short.take() else {
            return;
        };
        let project = workspace.project().clone();
        let fs = project.read(cx).fs().clone();
        let record = record.clone();
        cx.spawn(async move |_, cx| {
            let said = cut_short.finish(fs.as_ref()).await;
            fs.remove_file(&record, Default::default()).await.log_err();
            if let Some(message) = said {
                project.update(cx, |_, cx| say(message, cx));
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
        let moved = Move { from, to };
        let (writes, searched) = agreed(&project, &moved, cx).await?;
        let fs = project.read_with(cx, |project, _| project.fs().clone());
        // Saving a page while asking can replace its file. Take its identity after agreement.
        let original = entry_at(fs.as_ref(), &moved.from, &moved.to).await?;
        Record::new(fs.as_ref(), &moved, searched, &writes)
            .await
            .and_then(|kept| kept.keep(&record))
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
                let writes = if succeeded {
                    writes
                } else {
                    after_error(&project, moved.clone(), original.is_dir, writes, cx).await
                };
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
                        write_links(&project, writes, cx).await;
                    } else {
                        let files = writes
                            .iter()
                            .filter_map(|write| write.path.file_name())
                            .map(|name| format!("“{}”", name.to_string_lossy()))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let message =
                            format!("Could not confirm the rename. Check links in {files}.");
                        project.update(cx, |_, cx| say(message, cx));
                    }
                }
                fs.remove_file(&record, Default::default()).await.log_err();
                drop(turn);
            })
        });
        Ok(after)
    })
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
                let first = paths.pop()?;
                worktree.update(cx, |worktree, cx| {
                    Some(worktree.as_local()?.refresh_entry(first, paths, cx))
                })
            })
            .collect::<Vec<_>>()
    });
    for listed in listed {
        listed.await.log_err();
    }
}

/// What is to be written, once the reader has agreed to all that needs it, and the folder under
/// which names are looked up.
async fn agreed(
    project: &Entity<Project>,
    moved: &Move,
    cx: &mut AsyncApp,
) -> Result<(Vec<Write>, PathBuf)> {
    let (mut decision, searched) = look(project, moved, cx).await?;
    if !decision.unsaved.is_empty() {
        let names = decision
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
        for (project, buffer) in open_pages(cx) {
            let is_asked = cx.update(|cx| {
                page_path(&buffer, cx).is_some_and(|path| decision.unsaved.contains(&path))
            });
            if is_asked {
                project
                    .update(cx, |project, cx| project.save_buffer(buffer, cx))
                    .await?;
            }
        }
        decision = look(project, moved, cx).await?.0;
        if let Some(path) = decision.unsaved.first() {
            anyhow::bail!("“{}” could not be saved.", known_as(path));
        }
    }
    if !decision.warnings.is_empty() {
        ask(decision.warnings.join(" "), "Rename anyway", cx).await?;
    }
    Ok((decision.writes, searched))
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

async fn look(
    project: &Entity<Project>,
    moved: &Move,
    cx: &mut AsyncApp,
) -> Result<(Decision, PathBuf)> {
    let mut unsaved = Unsaved::default();
    for (_, buffer) in open_pages(cx) {
        cx.update(|cx| {
            let page = buffer.read(cx);
            if page.is_dirty()
                && let Some(path) = page_path(&buffer, cx)
            {
                unsaved.insert(path, (page.text(), page.has_conflict()));
            }
        });
    }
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
    let files = files.await;
    let moved = moved.clone();
    let looked_under = searched.clone();
    let decision = cx
        .background_spawn(async move {
            read_and_decide(files, moved, roots, opened, looked_under, unsaved, fs).await
        })
        .await
        .map_err(|refusal| anyhow!(refusal))?;
    Ok((decision, searched))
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
) -> Result<Decision, String> {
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
    decide(
        &renaming,
        &notes,
        &lists,
        &boards,
        &fate,
        &suzuri_line::study_places,
    )
}

/// Writes one file, unless it is no longer what the decision was made from.
async fn write_one(project: &Entity<Project>, write: &Write, cx: &mut AsyncApp) -> Result<()> {
    let fs = project.read_with(cx, |project, _| project.fs().clone());
    anyhow::ensure!(fs.load(&write.path).await? == write.before, "changed");
    let buffer = project
        .update(cx, |project, cx| project.open_local_buffer(&write.path, cx))
        .await?;
    let diff = buffer.update(cx, |page, cx| {
        let before = on_page(&write.before);
        anyhow::ensure!(
            !page.is_dirty() && !page.has_conflict() && page.text() == before,
            "changed on its page"
        );
        // The page takes its line endings from these words, so only the mark is taken off them.
        let after = write.after.strip_prefix('\u{feff}').unwrap_or(&write.after);
        Ok(page.diff(after.to_string(), cx))
    })?;
    let diff = diff.await;
    buffer.update(cx, |page, cx| {
        page.finalize_last_transaction();
        page.apply_diff(diff, cx);
        page.finalize_last_transaction();
        // What lay under the reader's sheet stays there.
        markdown_live_preview::came_from_elsewhere(cx.entity_id(), page.version(), cx);
    });
    project
        .update(cx, |project, cx| project.save_buffer(buffer, cx))
        .await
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

async fn write_links(project: &Entity<Project>, writes: Vec<Write>, cx: &mut AsyncApp) {
    let mut notes = HashSet::default();
    let mut left = Vec::new();
    for write in &writes {
        match write_one(project, write, cx).await {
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
    project.update(cx, |_, cx| say(message.trim().to_string(), cx));
}

fn say(message: String, cx: &mut gpui::Context<Project>) {
    cx.emit(project::Event::Toast {
        notification_id: "rename-links".into(),
        message,
        link: None,
    })
}
