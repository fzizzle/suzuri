//! One line says that something was kept that is not on the page, and one key opens it beside the
//! note. The line stands where the notices of [`Keeper`] do, and goes when it was there long enough
//! to be read.

use super::{all_kept::AllKept, *};
use gpui::actions;
use language::Capability;
use project::{PathChange, ProjectEntryId, WorktreeId};
use suzuri_kept::KeptEvent;
use ui::KeyBinding;

actions!(
    kept_versions,
    [
        /// Opens the version of this note that was kept last, beside the note.
        OpenLast,
        /// Shows the versions of this note that are kept.
        ShowAll,
    ]
);

/// For so long the line is there, with the window in front.
const READ_AFTER: Duration = Duration::from_secs(20);

/// After so long without another change it is news again that one came.
const COMES_TO_REST: Duration = Duration::from_secs(60);

/// What was kept and is not told yet.
pub(super) struct Lines {
    kept: Vec<Kept>,
    /// Put aside in this window. Each is still shown on its own note.
    dismissed_elsewhere: HashSet<PathBuf>,
    /// It is being found out whether these are on the page after all. By their paths.
    looked_at: HashMap<PathBuf, Task<()>>,
    reading: Option<Reading>,
    /// The versions that a line was about, and when a change last brought up one of them again.
    were_read: HashMap<PathBuf, Instant>,
}

/// Runs while the line can be read.
struct Reading {
    note: PathBuf,
    _end: Task<()>,
}

pub(super) fn clean_up(cx: &mut App) {
    let Some(kept_versions) = KeptVersions::global(cx) else {
        return;
    };
    kept_versions.update(cx, |kept_versions, cx| kept_versions.clean_up(cx));
}

pub(super) fn register_actions(workspace: &mut Workspace, keeper: &Entity<Keeper>) {
    // The workspace is at work while it hands out an action, and the keeper asks it things.
    fn later(
        keeper: WeakEntity<Keeper>,
        window: &mut Window,
        cx: &mut App,
        work: fn(&mut Keeper, &mut Window, &mut Context<Keeper>),
    ) {
        window.defer(cx, move |window, cx| {
            keeper
                .update(cx, |keeper, cx| work(keeper, window, cx))
                // The window is being closed.
                .ok();
        });
    }

    let keeper = keeper.downgrade();
    workspace.register_action({
        let keeper = keeper.clone();
        move |_, _: &OpenLast, window, cx| later(keeper.clone(), window, cx, Keeper::open_last)
    });
    workspace.register_action(move |_, _: &ShowAll, window, cx| {
        later(keeper.clone(), window, cx, Keeper::show_all)
    });
}

/// Keeps the first text if something of it is not in the second.
pub(super) fn keep_before(
    note: Option<PathBuf>,
    why: Why,
    cx: &App,
    texts: impl FnOnce() -> (String, String) + Send + 'static,
) -> Task<Result<Option<Kept>>> {
    let Some((note, (store, fs))) = note.zip(KeptVersions::store(cx)) else {
        return Task::ready(Ok(None));
    };
    cx.background_spawn(async move {
        let (old, new) = texts();
        let keep = store.keep_before(fs.as_ref(), &note, &old, &new, why);
        keep.await
    })
}

pub(super) fn wait_until_saved(note: Option<PathBuf>, cx: &App) -> Task<()> {
    let Some((note, (store, _))) = note.zip(KeptVersions::store(cx)) else {
        return Task::ready(());
    };
    cx.background_spawn(async move { store.wait_until_saved(&note).await })
}

/// The file can have been changed since Suzuri saw it last.
pub(super) fn look_at_opened(note: PathBuf, page: &Entity<Buffer>, cx: &App) {
    let buffer = page.read(cx);
    let has_file = matches!(
        buffer.file().map(|file| file.disk_state()),
        Some(DiskState::Present { .. })
    );
    let Some((store, fs)) =
        KeptVersions::store(cx).filter(|_| has_file && suzuri_kept::is_note(&note))
    else {
        return;
    };
    let opened = page.downgrade();
    let (page, loaded) = (buffer.text_snapshot(), buffer.saved_version().clone());
    cx.spawn(async move |cx| {
        let look = cx.background_spawn({
            let note = note.clone();
            async move {
                let file = page.rope_for_version(&loaded).to_string();
                let page = page.text();
                let look = store.opened(fs.as_ref(), &note, &file, &page);
                look.await
            }
        });
        match look.await {
            Ok(kept) => cx.update(|cx| {
                // A sync may have replaced the file. Only now is its new number recorded.
                if let Some(page) = opened.upgrade()
                    && let Some(name) = page.read(cx).file_read(cx)
                {
                    KeptVersions::observe(&page, name, cx);
                }
                tell_all(kept, cx);
            }),
            Err(error) => log::error!("could not compare a note with what it was: {error:#}"),
        }
        cx.update(|cx| KeptVersions::tell_asked(note, cx));
    })
    .detach();
}

impl Lines {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Keeper>) -> Self {
        if let Some(kept_versions) = KeptVersions::global(cx) {
            cx.subscribe_in(
                &kept_versions,
                window,
                |keeper, _, event, window, cx| match event {
                    KeptEvent::Swapped(_) => {}
                    KeptEvent::Unavailable => keeper.say(
                        cx.entity_id(),
                        "Versions cannot be kept at the moment.".into(),
                        cx,
                    ),
                    KeptEvent::Kept(kept) => keeper.look_at_line(kept.clone(), cx),
                    KeptEvent::NotTakenIn { note, error } => keeper.not_taken_in(note, error, cx),
                    KeptEvent::Told(told) => {
                        let lines = &mut keeper.kept;
                        lines.kept.retain(|kept| !told.contains(kept));
                        for kept in told {
                            lines.looked_at.remove(&kept.path);
                            lines.dismissed_elsewhere.remove(&kept.path);
                        }
                        let of_note = |note: &Path| lines.kept.iter().any(|kept| kept.note == note);
                        if !lines
                            .reading
                            .as_ref()
                            .is_some_and(|reading| of_note(&reading.note))
                        {
                            lines.reading = None;
                        }
                        cx.notify();
                    }
                    KeptEvent::Renamed { folder, note } => {
                        // The tab does not tell of it if the window has the note alone.
                        keeper.check_all(window, cx);
                        for line in &mut keeper.kept.kept {
                            if line.path.starts_with(folder) {
                                line.note.clone_from(note);
                                line.is_left = false;
                            }
                        }
                        cx.notify();
                        // Nor does a page change that stays with a name that has no questions now.
                        for note in keeper.notes.values() {
                            if let Some(versions) = &note.two_versions {
                                versions.update(cx, |versions, cx| versions.load(cx));
                            }
                        }
                    }
                    KeptEvent::Asked { note } => keeper.look_at_questions(note, cx),
                },
            )
            .detach();
            let untold = kept_versions.read(cx).untold();
            cx.spawn(async move |keeper, cx| {
                for kept in untold.await {
                    keeper
                        .update(cx, |keeper, cx| keeper.look_at_line(kept, cx))
                        // The window was closed.
                        .ok();
                }
            })
            .detach();
        }
        Self {
            kept: Vec::new(),
            dismissed_elsewhere: HashSet::default(),
            looked_at: HashMap::default(),
            reading: None,
            were_read: HashMap::default(),
        }
    }

    /// While an agent goes on writing in a note, one line is enough about a version that has
    /// everything it took out.
    fn was_just_read(&mut self, kept: &Kept, now: Instant) -> bool {
        self.were_read
            .retain(|_, last| now.duration_since(*last) < COMES_TO_REST);
        if !kept.why().is_some_and(Why::is_change) {
            return false;
        }
        let last = self.were_read.get_mut(&kept.path);
        last.map(|last| *last = now).is_some()
    }

    /// Of the note in front, or else of the one that comes first.
    fn in_front(&self, note: Option<&Path>) -> Vec<Kept> {
        let of = |note: &Path| {
            let kept = self.kept.iter().filter(|kept| kept.note == note);
            kept.cloned().collect::<Vec<_>>()
        };
        match note.map(of) {
            Some(kept) if !kept.is_empty() => kept,
            _ => self
                .kept
                .iter()
                .find(|kept| !self.dismissed_elsewhere.contains(&kept.path))
                .map_or_else(Vec::new, |kept| of(&kept.note)),
        }
    }
}

/// Nothing can be lost of a page with nothing on it, from which nothing was taken either.
fn has_nothing(buffer: &Buffer) -> bool {
    buffer.is_empty() && buffer.deleted_text().is_empty()
}

impl Keeper {
    #[cfg(test)]
    pub(super) fn kept_lines(&self) -> Vec<Kept> {
        self.kept.kept.clone()
    }

    /// A line is there unless all of that version is on the page after all: another program can empty
    /// a file before it fills it, and Undo can bring everything back.
    fn look_at_line(&mut self, mut kept: Kept, cx: &mut Context<Self>) {
        let Some((store, fs)) = KeptVersions::store(cx) else {
            return;
        };
        let path = kept.path.clone();
        let look = cx.spawn(async move |keeper, cx| {
            let page = keeper.read_with(cx, |keeper, _| keeper.is_open(&kept.note));
            // Another window that has the note knows better, and looks first.
            let is_open = page.unwrap_or_default();
            let wait = if is_open { AT_REST } else { 2 * AT_REST };
            cx.background_executor().timer(wait).await;
            if let Ok(note) = store.note_of(fs.as_ref(), &kept.path).await {
                kept.note = note;
            }
            let page = keeper.read_with(cx, |keeper, cx| keeper.page_of(&kept.note, cx));
            let page = page.ok().flatten();
            let is_on_page = cx.background_spawn({
                let path = kept.path.clone();
                let whole_file = matches!(kept.why(), Some(Why::WhileClosed | Why::LeftBehind));
                async move {
                    let page = page?.text();
                    // One that cannot be read is told of all the same.
                    let kept = fs.load(&path).await.ok()?;
                    // A recovered file can have every paragraph in another order.
                    Some(if whole_file {
                        kept == page
                    } else {
                        join::gives_way(&kept, &page).is_empty()
                    })
                }
            });
            let is_on_page = is_on_page.await == Some(true);
            keeper
                .update(cx, |keeper, cx| {
                    let now = cx.background_executor().now();
                    let lines = &mut keeper.kept;
                    lines.looked_at.remove(&kept.path);
                    if lines.kept.contains(&kept) && !is_on_page {
                        return;
                    }
                    if is_on_page || lines.was_just_read(&kept, now) {
                        mark_told(vec![kept], cx);
                        return;
                    }
                    // The time to read the line does not begin again with every change.
                    if !kept.why().is_some_and(Why::is_change) {
                        lines.reading = None;
                    }
                    // The last one first.
                    lines.kept.insert(0, kept);
                    cx.notify();
                })
                // The window was closed.
                .ok();
        });
        self.kept.looked_at.insert(path, look);
    }

    fn is_open(&self, path: &Path) -> bool {
        let mut notes = self.notes.values();
        notes.any(|note| note.path.as_deref() == Some(path))
    }

    /// None if the note is not open here, or its file is gone: then its page does not last.
    fn page_of(&self, path: &Path, cx: &App) -> Option<text::BufferSnapshot> {
        let mut notes = self.notes.values();
        let note = notes.find(|note| note.path.as_deref() == Some(path))?;
        let buffer = note_buffer(note.item.upgrade()?.as_ref(), cx)?;
        let buffer = buffer.read(cx);
        let is_gone = buffer.file()?.disk_state().is_deleted();
        (!is_gone).then(|| buffer.text_snapshot())
    }

    /// The page has changed, so that the lines about it may no longer be true.
    pub(super) fn look_at_lines(&mut self, key: EntityId, cx: &mut Context<Self>) {
        let Some(path) = self.notes.get(&key).and_then(|note| note.path.as_ref()) else {
            return;
        };
        let lines = self.kept.kept.iter().filter(|kept| kept.note == *path);
        for kept in lines.cloned().collect::<Vec<_>>() {
            self.look_at_line(kept, cx);
        }
    }

    fn look_at_questions(&mut self, path: &Path, cx: &mut Context<Self>) {
        let mut notes = self.notes.values();
        let note = notes.find(|note| note.path.as_deref() == Some(path));
        if let Some(versions) = note.and_then(|note| note.two_versions.clone()) {
            versions.update(cx, |versions, cx| versions.load(cx));
        }
    }

    fn not_taken_in(&mut self, path: &Path, error: &str, cx: &mut Context<Self>) {
        let note = self.notes.iter_mut();
        let Some((key, note)) = note
            .into_iter()
            .find(|(_, note)| note.path.as_deref() == Some(path))
        else {
            return;
        };
        if note.is_busy {
            note.refused = Some(error.to_string());
        }
        let is_unsaved = note.trouble.is_some();
        let key = *key;
        if !is_unsaved {
            let reason = reason(error);
            self.tell(key, Notice::NotTakenIn { reason }, cx);
        }
    }

    pub(super) fn watch_deletions(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let project = workspace.read(cx).project().clone();
        cx.subscribe(&project, |keeper, project, event, cx| match event {
            project::Event::DeletedEntry(_, entry) => keeper.deleted_here(*entry, cx),
            project::Event::WorktreeUpdatedEntries(worktree, entries) => {
                let there = entries
                    .iter()
                    .filter(|(.., change)| *change != PathChange::Removed)
                    .map(|(path, ..)| path);
                look_at_second_files(&project, *worktree, there, cx);
            }
            _ => {}
        })
        .detach();
        // Those that were there before.
        for worktree in workspace.read(cx).project().read(cx).worktrees(cx) {
            let worktree = worktree.read(cx);
            let there = worktree.files(false, 0).map(|entry| &entry.path);
            look_at_second_files(workspace.read(cx).project(), worktree.id(), there, cx);
        }
    }

    fn deleted_here(&mut self, entry: ProjectEntryId, cx: &mut Context<Self>) {
        for note in self.notes.values_mut() {
            let entry_of_note = note.item.upgrade().and_then(|item| {
                let buffer = note_buffer(item.as_ref(), cx)?;
                File::from_dyn(buffer.read(cx).file())?.entry_id
            });
            if entry_of_note == Some(entry) {
                note.is_deleted_here = true;
            }
        }
    }

    /// After a restart a missing file is called new, but a new note
    /// has never had a time on disk.
    pub(super) fn deleted_elsewhere(&self, item: &dyn ItemHandle, cx: &App) -> bool {
        let Some(buffer) = note_buffer(item, cx) else {
            return false;
        };
        let Some(note) = self.notes.get(&buffer.entity_id()) else {
            return false;
        };
        let buffer = buffer.read(cx);
        !has_nothing(buffer)
            && !note.is_deleted_here
            && note.path.as_deref().is_some_and(suzuri_kept::is_note)
            && buffer.file().is_some_and(|file| match file.disk_state() {
                DiskState::Deleted => true,
                DiskState::New => buffer.saved_mtime().is_some(),
                _ => false,
            })
    }

    /// Keep a copy even if the tab closes before the change settles.
    pub(super) fn look_for_deletion(
        &mut self,
        key: EntityId,
        buffer: &Entity<Buffer>,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = self.notes.get_mut(&key) else {
            return;
        };
        let state = buffer.read(cx).file().map(|file| file.disk_state());
        if !state.is_some_and(|state| state.is_deleted()) {
            note.is_deleted_here = false;
            self.look_at_lines(key, cx);
            cx.notify();
            return;
        }
        let Some((path, (store, fs))) = note
            .path
            .clone()
            .filter(|path| {
                !note.is_deleted_here && !has_nothing(buffer.read(cx)) && suzuri_kept::is_note(path)
            })
            .zip(KeptVersions::store(cx))
        else {
            return;
        };
        let (page, buffer) = (buffer.read(cx).text_snapshot(), buffer.downgrade());
        // Goes on when the tab is closed.
        cx.spawn(async move |_, cx| {
            // Some programs save by deleting a file and writing it again.
            cx.background_executor().timer(AT_REST).await;
            let has_moved = buffer.read_with(cx, |buffer, _| {
                let state = buffer.file().map(|file| file.disk_state());
                !state.is_some_and(|state| state.is_deleted())
            });
            if has_moved.unwrap_or_default() {
                return;
            }
            let keep = cx.background_spawn(async move {
                if fs.is_file(&path).await {
                    return Ok(None);
                }
                let text = page.text();
                let keep = store.keep(fs.as_ref(), &path, text.as_bytes(), None, Why::Deleted);
                keep.await.map(Some)
            });
            match keep.await {
                Ok(kept) => cx.update(|cx| tell_all(kept, cx)),
                // The page still has it.
                Err(error) => log::error!("could not keep a deleted note: {error:#}"),
            }
        })
        .detach();
    }

    fn line_was_read(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let lines = &mut self.kept;
        if let Some(reading) = lines.reading.take()
            && window.is_window_active()
        {
            let kept = lines.kept.iter().filter(|kept| kept.note == reading.note);
            let read = kept.cloned().collect::<Vec<_>>();
            let paths = read.iter().map(|kept| (kept.path.clone(), now));
            lines.were_read.extend(paths);
            mark_told(read, cx);
        }
        cx.notify();
    }

    pub(super) fn kept_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let in_front = self
            .item_in_front(cx)
            .and_then(|item| note_path(item.as_ref(), cx));
        let kept = self.kept.in_front(in_front.as_deref());
        let first = kept.first()?;
        let name = if in_front.as_ref() == Some(&first.note) {
            "this note".to_string()
        } else {
            let name = first.note.file_stem().unwrap_or_default();
            format!("“{}”", name.to_string_lossy())
        };
        let deleted = self
            .item_in_front(cx)
            .is_some_and(|item| self.deleted_elsewhere(item.as_ref(), cx))
            && in_front.as_ref() == Some(&first.note);
        let message = match (kept.len(), first.why()) {
            _ if deleted => {
                "This note was deleted somewhere else. Its text is still on this page.".to_string()
            }
            _ if first.is_left => {
                format!("Versions kept under the name of {name} may belong to an earlier note.")
            }
            (1, Some(why)) => message(why, &name),
            (1, None) => format!("Another version of {name} is kept."),
            (count, _) => format!("{count} versions of {name} are kept that are not on the page."),
        };

        let note = &first.note;
        let reading = self.kept.reading.as_ref();
        let is_read = reading.is_some_and(|reading| reading.note == *note);
        if window.is_window_active() && !is_read {
            let end = cx.spawn_in(window, async move |keeper, cx| {
                cx.background_executor().timer(READ_AFTER).await;
                keeper
                    .update_in(cx, |keeper, window, cx| keeper.line_was_read(window, cx))
                    // The window was closed.
                    .ok();
            });
            self.kept.reading = Some(Reading {
                note: note.clone(),
                _end: end,
            });
        }

        let colors = cx.theme().colors();
        let line = first.clone();
        Some(
            h_flex()
                .debug_selector(|| "suzuri-kept".into())
                .w_full()
                .px_2()
                .py_0p5()
                .gap_2()
                .border_t_1()
                .border_color(colors.border_variant)
                .bg(colors.status_bar_background)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(deleted, |this| {
                            this.debug_selector(|| "deleted-elsewhere".into())
                        })
                        .child(
                            Label::new(message)
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        ),
                )
                .child(
                    div().flex_none().child(
                        Button::new("open-kept", "Open it beside")
                            .label_size(LabelSize::Small)
                            .key_binding(KeyBinding::for_action(&OpenLast, cx))
                            .on_click(cx.listener(move |keeper, _, window, cx| {
                                keeper.open_kept(line.clone(), window, cx)
                            })),
                    ),
                )
                .when(in_front.as_ref() != Some(&first.note), |this| {
                    this.child(
                        div()
                            .flex_none()
                            .debug_selector(|| "dismiss-kept".into())
                            .child(
                                Button::new("dismiss-kept", "Dismiss")
                                    .label_size(LabelSize::Small)
                                    .on_click(cx.listener(|keeper, _, _, cx| {
                                        let lines = &mut keeper.kept;
                                        lines.reading = None;
                                        lines.dismissed_elsewhere.extend(
                                            lines.kept.iter().map(|kept| kept.path.clone()),
                                        );
                                        cx.notify();
                                    })),
                            ),
                    )
                }),
        )
    }

    /// Of the line that is there, or else of the note in front.
    fn open_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = self
            .item_in_front(cx)
            .and_then(|item| note_path(item.as_ref(), cx));
        if let Some(kept) = self.kept.in_front(note.as_deref()).first() {
            self.open_kept(kept.clone(), window, cx);
            return;
        }
        self.with_versions(window, cx, |keeper, versions, window, cx| {
            match versions.into_iter().find(|kept| !kept.is_left) {
                Some(kept) => keeper.open_kept(kept, window, cx),
                None => keeper.show_all(window, cx),
            }
        });
    }

    fn show_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_versions(window, cx, |keeper, versions, window, cx| {
            let this = cx.weak_entity();
            keeper
                .workspace
                .update(cx, |workspace, cx| {
                    workspace.toggle_modal(window, cx, |window, cx| {
                        AllKept::new(this, versions, window, cx)
                    });
                })
                // The window is being closed.
                .ok();
        });
    }

    /// Those of the note in front. If that is itself a kept version, those of its note.
    fn with_versions(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: fn(&mut Self, Vec<Kept>, &mut Window, &mut Context<Self>),
    ) {
        let path = self
            .item_in_front(cx)
            .and_then(|item| path_in_front(item.as_ref(), cx));
        let Some((path, (store, fs))) = path.zip(KeptVersions::store(cx)) else {
            return;
        };
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |keeper, cx| {
            let note = if store.is_kept(&path) {
                store.note_of(fs.as_ref(), &path).await?
            } else {
                path
            };
            let versions = store.versions(fs.as_ref(), &note).await?;
            if versions.is_empty() {
                return workspace.update(cx, say_nothing_is_kept);
            }
            keeper.update_in(cx, |keeper, window, cx| work(keeper, versions, window, cx))
        })
        .detach_and_prompt_err("Failed to look", window, cx, |_, _, _| None);
    }

    pub(super) fn open_kept(&mut self, kept: Kept, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.kept.kept.iter();
        let mut told = all
            .filter(|other| other.note == kept.note)
            .cloned()
            .collect::<Vec<_>>();
        if told.is_empty() {
            told.push(kept.clone());
        }
        let workspace = self.workspace.clone();
        let page = self.page_of(&kept.note, cx).map(|page| page.text());
        let fs = KeptVersions::store(cx).map(|(_, fs)| fs);
        cx.spawn_in(window, async move |keeper, cx| {
            let reading = match fs.as_ref() {
                Some(fs) => kept.while_reading(fs.as_ref()).await?,
                None => None,
            };
            // The note as it is, for the place where the version differs from it.
            let page = match (page, fs) {
                (Some(page), _) => Some(page),
                (None, Some(fs)) => {
                    let file = fs.load(&kept.note).await.ok();
                    file.map(|file| file.replace("\r\n", "\n"))
                }
                (None, None) => None,
            };
            let find = workspace.update(cx, |workspace, cx| {
                Workspace::project_path_for_path(workspace.project().clone(), &kept.path, false, cx)
            })?;
            // Nothing else holds the folder until the page is there.
            let (_folder, path) = find.await?;
            let open = workspace.update_in(cx, |workspace, window, cx| {
                workspace.split_path(path, window, cx)
            })?;
            let item = open.await?;
            keeper.update_in(cx, |_, window, cx| {
                if let Some(editor) = item.downcast::<Editor>() {
                    editor.update(cx, |editor, cx| {
                        cx.on_release(move |_, _| drop(reading)).detach();
                        // Which note and when, in place of the long path it is kept at.
                        if let Some(when) = kept.when() {
                            let note = kept.note.file_stem().unwrap_or_default().to_string_lossy();
                            let when = when.format("%-d %b %H:%M");
                            editor.set_breadcrumb_header(format!("{note}, {when}"));
                            cx.emit(editor::EditorEvent::TitleChanged);
                        }
                        show_to_be_read(editor, kept.note, page.as_deref(), window, cx)
                    });
                }
                mark_told(told, cx);
            })
        })
        .detach_and_prompt_err("Failed to open", window, cx, |_, _, _| None);
    }
}

/// A kept version is there to be read, and not to be written in by mistake. It is drawn as its note
/// is, at the first place where the two differ.
fn show_to_be_read(
    editor: &mut Editor,
    note: PathBuf,
    page: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    editor.set_read_only(true);
    // What takes out a drawn thing writes to the text itself, past what a read-only editor refuses.
    if let Some(buffer) = editor.buffer().read(cx).as_singleton() {
        buffer.update(cx, |buffer, cx| {
            buffer.set_capability(Capability::ReadOnly, cx)
        });
    }
    markdown_live_preview::show_version_of(editor, note, cx);
    let version = editor.text(cx);
    let Some(place) = page.and_then(|page| first_difference(&version, page)) else {
        return;
    };
    let place = MultiBufferOffset(place);
    let effects = SelectionEffects::scroll(Autoscroll::center());
    editor.change_selections(effects, window, cx, |selections| {
        selections.select_ranges([place..place])
    });
}

/// Where in `version` it first differs from `page`: at what is not on the page any more, or else
/// where the page has something more.
fn first_difference(version: &str, page: &str) -> Option<usize> {
    if version == page {
        return None;
    }
    if let Some(gone) = join::gives_way(version, page).first() {
        return version.find(gone.as_str());
    }
    let same = version
        .split_inclusive('\n')
        .zip(page.split_inclusive('\n'))
        .take_while(|(version, page)| version == page);
    Some(same.map(|(line, _)| line.len()).sum())
}

/// A sync program that finds a note changed on two computers makes a second file of it, where nobody
/// looks.
fn look_at_second_files<'a>(
    project: &Entity<Project>,
    worktree: WorktreeId,
    paths: impl Iterator<Item = &'a Arc<RelPath>>,
    cx: &App,
) {
    let mut found = paths
        .filter(|path| suzuri_kept::note_of_second_file(path.as_std_path()).is_some())
        .peekable();
    if found.peek().is_none() {
        return;
    }
    let Some(worktree) = project.read(cx).worktree_for_id(worktree, cx) else {
        return;
    };
    let found = found
        .map(|path| worktree.read(cx).absolutize(path))
        .collect::<Vec<_>>();
    let Some((store, fs)) = KeptVersions::store(cx).filter(|_| worktree.read(cx).is_local()) else {
        return;
    };
    cx.spawn(async move |cx| {
        // The note itself can come a moment later.
        cx.background_executor().timer(AT_REST).await;
        for second in found {
            let Some(note) = suzuri_kept::note_of_second_file(&second) else {
                continue;
            };
            let look = store.look_at_second_file(fs.as_ref(), &note, &second);
            match look.await {
                Ok(kept) => cx.update(|cx| tell_all(kept, cx)),
                Err(error) => log::error!("could not look at {second:?}: {error:#}"),
            }
        }
    })
    .detach();
}

fn say_nothing_is_kept(workspace: &mut Workspace, cx: &mut Context<Workspace>) {
    struct NothingKept;

    let toast = Toast::new(
        NotificationId::unique::<NothingKept>(),
        "No other version of this note is kept.",
    );
    workspace.show_toast(toast.autohide(), cx)
}

fn mark_told(kept: Vec<Kept>, cx: &mut App) {
    if let Some(kept_versions) = KeptVersions::global(cx) {
        kept_versions.update(cx, |kept_versions, cx| kept_versions.mark_told(kept, cx));
    }
}

/// Also of a kept version.
fn path_in_front(item: &dyn ItemHandle, cx: &App) -> Option<PathBuf> {
    let buffer = note_buffer(item, cx)?;
    buffer.read(cx).file_read(cx)
}

pub(super) fn note_path(item: &dyn ItemHandle, cx: &App) -> Option<PathBuf> {
    let path = path_in_front(item, cx)?;
    let is_kept = KeptVersions::store(cx).is_some_and(|(store, _)| store.is_kept(&path));
    (!is_kept).then_some(path)
}

fn message(why: Why, name: &str) -> String {
    let message = match why {
        Why::CameWhileSaving => format!(
            "Another version of {name} came while it was being saved, with something that is not \
             on the page. It is kept."
        ),
        Why::LeftBehind => {
            format!("Suzuri ended while {name} was being saved. What was left is kept.")
        }
        Why::GaveWay => format!(
            "{name} was changed somewhere else, and something is no longer in it. The version \
             before is kept."
        ),
        Why::Undone => {
            format!("Undo also took something out of {name} that came from elsewhere. It is kept.")
        }
        // The file may already be back.
        Why::Deleted => format!("Another version of {name} is kept."),
        Why::Replaced => {
            format!("There was one more version of {name} that is not on the page. It is kept.")
        }
        Why::WhileClosed => format!("The other version of {name} is kept. You can compare both."),
        Why::NotWritten => format!("Some words could not be written into {name}. They are kept."),
        Why::NotOpened => {
            format!("{name} could not be opened again. What was not saved is kept.")
        }
        Why::OtherVersion => {
            format!("There were two versions of a paragraph in {name}. Both are kept.")
        }
        Why::SecondFile => format!(
            "A sync program put another version of {name} into a second file, with something that \
             is not on the page."
        ),
    };
    let mut letters = message.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

#[test]
fn a_kept_version_alone_does_not_say_the_file_is_still_deleted() {
    let line = message(Why::Deleted, "this note");
    assert!(line.contains("kept"));
    assert!(!line.contains("deleted"));
}
