//! Sees to it that nobody writes into a note that is not being saved without being told.
//!
//! Saving stands still while a note was changed or deleted somewhere else and the page has
//! something the file does not, so that neither version is thrown away. A page can already
//! be in that state when it opens, after a restart for example, so what counts is the state
//! of every open page and not the moment it changes. A notice says so for as long as it
//! lasts. Unlike a dialog it cannot take a keystroke meant for the text being typed.
//!
//! Changes in different blocks of a note need no answer: both are put on the page. What was
//! written here is never taken out that way, as the other program may not have seen it. Of a single
//! paragraph that both have changed the page keeps its own, and asks beside it which one is to stay.

mod ago;
mod all_kept;
mod arrivals;
mod double_strokes;
mod kept;
mod spread;
mod strokes;
mod two_versions;

pub use kept::{OpenLast, ShowAll};
pub use two_versions::{Keep, Show, Switch};

use anyhow::{Context as _, Result};
use arrivals::{Arrivals, Coming, editors_of};
use chrono::{DateTime, Local};
use collections::{HashMap, HashSet};
use editor::{Editor, MultiBufferOffset, SelectionEffects, scroll::Autoscroll};
use fs::Fs;
use gpui::{
    App, AppContext as _, AsyncWindowContext, Context, Entity, EntityId, InteractiveElement as _,
    SharedString, Subscription, Task, WeakEntity, Window,
};
use language::{Buffer, BufferEvent, DiskState, File as _, TransactionId, text_diff};
use project::{File, MTime, Project};
use std::{
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use suzuri_kept::{
    Asking, DoesNotFit, Kept, KeptVersions, Questions, Why,
    join::{self, Apart, Base, Joined},
};
use two_versions::TwoVersions;
use ui::prelude::*;
use util::{ResultExt as _, rel_path::RelPath};
use workspace::{
    AutosaveSetting, ItemHandle, Pane, Save, SaveIntent, SaveWithoutFormat, Toast, WeakItemHandle,
    Workspace,
    item::{ItemBufferKind, SaveOptions},
    notifications::{DetachAndPromptErr as _, NotificationId},
    pane::{Event as PaneEvent, KeepsBoth},
};

const LOOK_AGAIN: Duration = Duration::from_millis(250);
/// Suzuri's own saving looks like a change from somewhere else for a moment, and another
/// program may still be writing the file. What stays the same for this long is neither.
const AT_REST: Duration = Duration::from_secs(1);
/// A file that never comes to rest is told about all the same.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long after it was due an autosave counts as one that did not happen.
const AUTOSAVE_GRACE: Duration = Duration::from_secs(2);

pub fn init(cx: &mut App) {
    init_keeping_in(paths::data_dir().join("kept versions"), cx);
}

/// `init` with the kept versions in `folder`. Tests give a folder of their own.
fn init_keeping_in(folder: PathBuf, cx: &mut App) {
    KeptVersions::init(folder, <dyn Fs>::global(cx), cx);
    kept::clean_up(cx);
    watch_notes(cx);
}

/// What `init` does in each window. The rule tests call it alone, with a store of kept versions of
/// their own.
pub fn watch_notes(cx: &mut App) {
    cx.observe_new(
        |workspace: &mut Workspace, window: Option<&mut Window>, cx: &mut Context<Workspace>| {
            let Some(window) = window else {
                return;
            };
            let this = cx.entity();
            let panes = workspace.panes().to_vec();
            let keeper = cx.new(|cx| Keeper::new(&this, &panes, window, cx));
            workspace.set_notice_strip(keeper.clone().into(), cx);
            kept::register_actions(workspace, &keeper);
            workspace.register_action_renderer(move |div, workspace, _, cx| {
                let Some(item) = workspace.active_item(cx).filter(|item| {
                    note_buffer(item.as_ref(), cx)
                        .is_some_and(|buffer| can_be_joined(buffer.read(cx), cx))
                }) else {
                    return div;
                };
                let save = {
                    let keeper = keeper.clone();
                    move |intent: SaveIntent, window: &mut Window, cx: &mut App| {
                        keeper.update(cx, |keeper, cx| {
                            keeper.save_by_hand(item.boxed_clone(), intent, window, cx)
                        })
                    }
                };
                let save = Rc::new(save);
                div.on_action({
                    let save = save.clone();
                    move |action: &Save, window, cx| match action.save_intent {
                        None | Some(SaveIntent::Save) => save(SaveIntent::Save, window, cx),
                        Some(_) => cx.propagate(),
                    }
                })
                .on_action(move |_: &SaveWithoutFormat, window, cx| {
                    save(SaveIntent::SaveWithoutFormat, window, cx)
                })
            });
        },
    )
    .detach();
}

/// Gives the question of a tab that is being closed the answer that loses nothing.
struct WhileClosing(WeakEntity<Keeper>);

impl KeepsBoth for WhileClosing {
    fn deleted_elsewhere(&self, item: &dyn ItemHandle, cx: &App) -> bool {
        self.0
            .upgrade()
            .is_some_and(|keeper| keeper.read(cx).deleted_elsewhere(item, cx))
    }

    fn can_keep_both(&self, item: &dyn ItemHandle, cx: &App) -> bool {
        note_buffer(item, cx).is_some_and(|buffer| can_be_joined(buffer.read(cx), cx))
    }

    fn keep_both(
        &self,
        item: Box<dyn ItemHandle>,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<bool>> {
        self.0
            .update(cx, |keeper, cx| {
                keeper.keep_both_while_closing(item, window, cx)
            })
            .unwrap_or_else(|error| Task::ready(Err(error)))
    }
}

/// Why something on a page is not in its file.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Trouble {
    /// The file was changed somewhere else, and saving waits so as not to overwrite it.
    Changed,
    /// The file is no longer there, and saving would quietly bring it back.
    Gone,
    /// Nothing is in the way, so it is saved shortly, unless that fails.
    Unsaved,
}

/// Knows for every note open in a window whether it is being saved.
struct Keeper {
    workspace: WeakEntity<Workspace>,
    /// By buffer, as a note can be open in two panes.
    notes: HashMap<EntityId, Note>,
    kept: kept::Lines,
}

struct Note {
    item: Box<dyn WeakItemHandle>,
    trouble: Option<Trouble>,
    /// Whether the text that was last loaded or saved is the one that both versions started
    /// from. It is not for a page that came back after a restart with the file changed in
    /// the meantime: that was loaded with the other version.
    base_is_known: bool,
    /// The blocks that came from the file since the note was opened. All others were written
    /// here.
    read: Arc<HashSet<String>>,
    /// The text that was last loaded or saved.
    saved_version: clock::Global,
    /// The steps that put something of another version on the page, but for those that were undone,
    /// and what the page was after each.
    joined_in: Vec<(TransactionId, clock::Global)>,
    path: Option<PathBuf>,
    /// What came from somewhere else and was not read yet, to be shown.
    arrivals: Option<Entity<Arrivals>>,
    /// The paragraphs of which there are two versions.
    two_versions: Option<Entity<TwoVersions>>,
    /// The student deleted it in this window.
    is_deleted_here: bool,
    /// Why what is on the page could not be kept, so that the answer was not carried out.
    refused: Option<String>,
    /// What is said about it below the page.
    notice: Option<Notice>,
    /// Runs until the trouble is told, mended or gone.
    watch: Option<Task<()>>,
    /// An answer is being carried out. What the page looks like meanwhile means nothing.
    is_busy: bool,
    _buffer_events: Option<Subscription>,
}

enum Notice {
    Changed {
        at: Option<MTime>,
        can_keep_both: bool,
    },
    Gone,
    NotSaved {
        reason: SharedString,
        has_old_encoding: bool,
    },
    /// Nothing is unsaved, but the file has another version now, and what the page would lose by
    /// following it could not be kept.
    NotTakenIn {
        reason: SharedString,
    },
}

impl Keeper {
    fn new(
        workspace: &Entity<Workspace>,
        panes: &[Entity<Pane>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        for pane in panes {
            Self::watch_pane(pane, window, cx);
        }
        cx.subscribe_in(workspace, window, |keeper, _, event, window, cx| {
            if let workspace::Event::PaneAdded(pane) = event {
                Self::watch_pane(pane, window, cx);
                keeper.check_all(window, cx);
            }
        })
        .detach();
        cx.defer_in(window, |keeper, window, cx| {
            keeper.watch_deletions(cx);
            keeper.check_all(window, cx)
        });
        Self {
            workspace: workspace.downgrade(),
            notes: HashMap::default(),
            kept: kept::Lines::new(window, cx),
        }
    }

    fn watch_pane(pane: &Entity<Pane>, window: &mut Window, cx: &mut Context<Self>) {
        let while_closing = Rc::new(WhileClosing(cx.weak_entity()));
        pane.update(cx, |pane, _| pane.set_keeps_both(while_closing));
        cx.subscribe_in(pane, window, |keeper, _, event, window, cx| {
            // `ChangeItemTitle` is sent whenever an item may have become dirty or clean, or
            // its file has changed.
            if matches!(
                event,
                PaneEvent::ChangeItemTitle
                    | PaneEvent::AddItem { .. }
                    | PaneEvent::RemovedItem { .. }
            ) {
                keeper.check_all(window, cx);
            }
        })
        .detach();
    }

    fn check_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let mut items: HashMap<EntityId, Box<dyn ItemHandle>> = HashMap::default();
        for item in workspace
            .read(cx)
            .panes()
            .iter()
            .flat_map(|pane| pane.read(cx).items())
            .filter(|item| item.buffer_kind(cx) == ItemBufferKind::Singleton)
        {
            // Of a note that is open twice, once only for reading, the other one counts.
            let key = note_key(item.as_ref(), cx);
            if items.get(&key).is_none_or(|item| !item.can_save(cx)) {
                items.insert(key, item.boxed_clone());
            }
        }
        let closed = self
            .notes
            .iter()
            .filter(|(key, note)| !note.is_busy && !items.contains_key(*key))
            .map(|(key, _)| *key)
            .collect::<Vec<_>>();
        for key in closed {
            self.withdraw_notice(key, cx);
            self.notes.remove(&key);
        }
        for (key, item) in items {
            self.check(key, item.as_ref(), window, cx);
        }
    }

    fn check_note(&mut self, key: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        match self.notes.get(&key).and_then(|note| note.item.upgrade()) {
            Some(item) if item.can_save(cx) => self.check(key, item.as_ref(), window, cx),
            _ => self.check_all(window, cx),
        }
    }

    fn check(
        &mut self,
        key: EntityId,
        item: &dyn ItemHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trouble = trouble(item, cx);
        let is_told = self.is_told(key);
        let buffer = note_buffer(item, cx);
        let is_in_step = buffer
            .as_ref()
            .is_some_and(|buffer| is_in_step(buffer.read(cx)));
        let path = kept::note_path(item, cx);
        if !self.notes.contains_key(&key)
            && let Some((path, buffer)) = path.as_ref().zip(buffer.as_ref())
        {
            kept::look_at_opened(path.clone(), buffer.read(cx), cx);
        }
        let is_opened = !self.notes.contains_key(&key);
        let note = self.notes.entry(key).or_insert_with(|| Note {
            item: item.downgrade_item(),
            trouble: None,
            base_is_known: false,
            read: buffer.as_ref().map_or_else(Default::default, |buffer| {
                let buffer = buffer.read(cx);
                let text = can_be_joined(buffer, cx)
                    .then(|| buffer.rope_for_version(buffer.saved_version()).to_string());
                Arc::new(join::blocks(&text.unwrap_or_default()))
            }),
            saved_version: buffer.as_ref().map_or_else(clock::Global::new, |buffer| {
                buffer.read(cx).saved_version().clone()
            }),
            joined_in: Vec::new(),
            path: path.clone(),
            arrivals: buffer
                .as_ref()
                .filter(|buffer| can_be_joined(buffer.read(cx), cx))
                .map(|buffer| cx.new(|_| Arrivals::new(buffer, path.clone()))),
            two_versions: buffer
                .as_ref()
                .filter(|buffer| can_be_joined(buffer.read(cx), cx))
                .map(|buffer| cx.new(|_| TwoVersions::new(buffer, path.clone()))),
            is_deleted_here: false,
            refused: None,
            notice: None,
            watch: None,
            is_busy: false,
            _buffer_events: buffer
                .as_ref()
                .map(|buffer| Self::watch_buffer(key, buffer, window, cx)),
        });
        note.item = item.downgrade_item();
        note.base_is_known |= is_in_step;
        if let Some(arrivals) = &note.arrivals {
            if is_opened {
                arrivals.update(cx, |arrivals, cx| arrivals.load(cx));
            } else if !arrivals.read(cx).marks().is_empty() {
                // The note can have been opened once more, beside this one.
                Arrivals::show(arrivals, cx);
            }
        }
        if let Some(versions) = &note.two_versions
            && !versions.read(cx).open().is_empty()
        {
            TwoVersions::show(versions, cx);
        }
        if note.path != path {
            let old = std::mem::replace(&mut note.path, path.clone());
            if let Some(arrivals) = &note.arrivals {
                arrivals.update(cx, |arrivals, _| arrivals.note_moved(path.clone()));
            }
            if let Some(versions) = &note.two_versions {
                versions.update(cx, |versions, _| versions.note_moved(path.clone()));
            }
            if let Some((old, new)) = old.zip(path) {
                KeptVersions::note_moved(old, new, cx);
            }
        }
        if note.is_busy {
            return;
        }
        let is_looked_after = trouble.is_none() || is_told || note.watch.is_some();
        if note.trouble == trouble && is_looked_after {
            // While it is asked about one version, another can come.
            if let Some(Notice::Changed { at, .. }) = note.notice
                && note.watch.is_none()
                && buffer.is_some_and(|buffer| file_time(buffer.read(cx)) != at)
            {
                note.watch = Some(Self::look(key, Trouble::Changed, window, cx));
            }
            return;
        }
        note.trouble = trouble;
        note.watch = trouble.map(|trouble| Self::look(key, trouble, window, cx));
        if is_told {
            self.withdraw_notice(key, cx);
        }
    }

    fn watch_buffer(
        key: EntityId,
        buffer: &Entity<Buffer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(buffer, window, move |keeper, buffer, event, window, cx| {
            let note = keeper.notes.get(&key);
            if let Some(versions) = note.and_then(|note| note.two_versions.clone()) {
                versions.update(cx, |versions, cx| versions.follow(event, cx));
            }
            match event {
                BufferEvent::Edited { .. } => {
                    keeper.check_note(key, window, cx);
                    let undone = buffer.read(cx).peek_redo_stack();
                    let undone = undone.map(|step| step.transaction_id());
                    keeper.look_for_undo(key, undone, buffer, cx);
                    keeper.look_at_lines(key, cx);
                }
                BufferEvent::FileHandleChanged => keeper.look_for_deletion(key, buffer, cx),
                BufferEvent::Saved => {
                    if let Some(note) = keeper.notes.get_mut(&key) {
                        note.saved_version = buffer.read(cx).saved_version().clone();
                    }
                }
                // Somebody typed while the other version was being put on the page. What
                // was loaded last is then the page as it was, not what both started from.
                BufferEvent::Reloaded => {
                    if let Some(note) = keeper.notes.get_mut(&key)
                        && note.trouble == Some(Trouble::Changed)
                    {
                        note.base_is_known = false;
                    }
                    keeper.look_at_reload(key, buffer, cx);
                    keeper.look_at_lines(key, cx);
                }
                _ => {}
            }
        })
    }

    /// Going back through what was typed can also take out the other version, far off the
    /// screen and long after it was put on the page.
    fn look_for_undo(
        &mut self,
        key: EntityId,
        undone: Option<TransactionId>,
        buffer: &Entity<Buffer>,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = self.notes.get_mut(&key) else {
            return;
        };
        let joined_in = &mut note.joined_in;
        let Some(place) = joined_in.iter().position(|(step, _)| Some(*step) == undone) else {
            return;
        };
        let (_, joined) = joined_in.remove(place);
        let page = buffer.read(cx).text_snapshot();
        let keep = kept::keep_before(note.path.clone(), Why::Undone, cx, move || {
            (page.rope_for_version(&joined).to_string(), page.text())
        });
        cx.spawn(async move |keeper, cx| {
            let result = keep.await;
            keeper
                .update(cx, |keeper, cx| match result {
                    Ok(Some(kept)) => KeptVersions::tell(kept, cx),
                    Ok(None) => {}
                    Err(error) => {
                        log::error!("could not keep what was undone: {error:#}");
                        let message = "What Undo took out came from another version, and could not \
                                       be kept. Redo puts it back.";
                        keeper.say(key, message.into(), cx);
                    }
                })
                // The window was closed.
                .ok();
        })
        .detach();
    }

    /// The page follows a file that is changed somewhere else.
    fn look_at_reload(&mut self, key: EntityId, buffer: &Entity<Buffer>, cx: &mut Context<Self>) {
        self.show_reload(key, buffer, cx);
        let buffer = buffer.read(cx);
        let Some(note) = self.notes.get_mut(&key) else {
            return;
        };
        let after = buffer.saved_version().clone();
        let before = std::mem::replace(&mut note.saved_version, after.clone());
        // One Undo for a word of one's own takes this out instead, if it came after it.
        if is_in_step(buffer)
            && buffer.has_edits_since(&before)
            && let Some(step) = buffer.peek_undo_stack()
        {
            note.joined_in
                .push((step.transaction_id(), buffer.version()));
        }
        if !is_in_step(buffer) {
            return;
        }
        let page = can_be_joined(buffer, cx).then(|| buffer.text_snapshot());
        if let Some(Notice::NotTakenIn { .. }) = note.notice {
            self.withdraw_notice(key, cx);
        }
        let Some(page) = page else {
            return;
        };
        let compared = cx.background_spawn(async move {
            let before = page.rope_for_version(&before).to_string();
            let after = page.rope_for_version(&after).to_string();
            join::new_blocks(&before, &after)
        });
        cx.spawn(async move |keeper, cx| {
            let new = compared.await;
            keeper
                .update(cx, |keeper, _| {
                    if let Some(note) = keeper.notes.get_mut(&key) {
                        Arc::make_mut(&mut note.read).extend(new);
                    }
                })
                // The window was closed.
                .ok();
        })
        .detach();
    }

    /// Before anything is drawn.
    fn show_reload(&self, key: EntityId, buffer: &Entity<Buffer>, cx: &mut Context<Self>) {
        let Some(note) = self.notes.get(&key) else {
            return;
        };
        let buffer = buffer.read(cx);
        if !is_in_step(buffer) || !buffer.has_edits_since(&note.saved_version) {
            return;
        }
        let Some(arrivals) = note.arrivals.clone() else {
            return;
        };
        let page = buffer.text_snapshot();
        let written = buffer.saved_mtime().map(|time| time.timestamp_for_user());
        let before = page.rope_for_version(&note.saved_version).to_string();
        let is_from_here = note
            .path
            .as_ref()
            .is_some_and(|note| KeptVersions::has_followed_from_here(note, cx));
        Arrivals::hold_lines(&arrivals, cx);
        if !is_from_here {
            let coming = Coming {
                paragraphs: join::new_blocks(&before, &page.text()),
                written,
                project: self.project(cx),
            };
            arrivals.update(cx, |arrivals, cx| arrivals.take_in(coming, cx));
        }
    }

    fn project(&self, cx: &App) -> Option<Entity<Project>> {
        let workspace = self.workspace.upgrade()?;
        Some(workspace.read(cx).project().clone())
    }

    fn look(
        key: EntityId,
        trouble: Trouble,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(window, async move |keeper, cx| {
            let notice = match trouble {
                Trouble::Changed => look_at_change(&keeper, key, cx).await,
                Trouble::Gone => {
                    // Some programs save by deleting a file and writing it again.
                    cx.background_executor().timer(AT_REST).await;
                    Some(Notice::Gone)
                }
                Trouble::Unsaved => wait_for_autosave(&keeper, key, cx).await,
            };
            keeper
                .update_in(cx, |keeper, window, cx| {
                    let Some(note) = keeper.notes.get_mut(&key).filter(|note| !note.is_busy) else {
                        return;
                    };
                    note.watch = None;
                    if let Some(notice) = notice {
                        keeper.tell(key, notice, cx);
                    }
                    keeper.check_note(key, window, cx);
                })
                // The window was closed.
                .ok();
        })
    }

    /// The note, if it is still in that trouble.
    fn note_in(&self, key: EntityId, expected: Trouble, cx: &App) -> Option<Box<dyn ItemHandle>> {
        self.notes
            .get(&key)?
            .item
            .upgrade()
            .filter(|item| trouble(item.as_ref(), cx) == Some(expected))
    }

    /// What of the note came from its file, if the text that both versions started from is known.
    fn base(&self, key: EntityId) -> Option<Arc<HashSet<String>>> {
        let note = self.notes.get(&key)?;
        note.base_is_known.then(|| note.read.clone())
    }

    fn is_told(&self, key: EntityId) -> bool {
        self.notes
            .get(&key)
            .is_some_and(|note| note.notice.is_some())
    }

    fn withdraw_notice(&mut self, key: EntityId, cx: &mut Context<Self>) {
        if let Some(note) = self.notes.get_mut(&key) {
            note.notice = None;
            cx.notify();
        }
    }

    fn tell(&mut self, key: EntityId, notice: Notice, cx: &mut Context<Self>) {
        let Some(item) = self.notes.get(&key).and_then(|note| note.item.upgrade()) else {
            return;
        };
        if let Notice::Changed { .. } = notice
            && let Some(buffer) = note_buffer(item.as_ref(), cx)
        {
            buffer.update(cx, |buffer, cx| {
                // A file that travelled here can be older than the one that was saved here
                // last, which a buffer does not take for a change.
                if !buffer.has_conflict() {
                    buffer.set_conflict();
                    cx.notify();
                }
            });
        }
        if let Some(note) = self.notes.get_mut(&key) {
            note.notice = Some(notice);
            cx.notify();
        }
        let in_front = self.item_in_front(cx);
        if in_front.is_some_and(|in_front| in_front.item_id() == item.item_id()) {
            make_room_below_cursor(item.as_ref(), cx);
        }
    }

    fn say(&self, key: EntityId, message: SharedString, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| {
                let toast = Toast::new(toast_id(key), message.to_string());
                workspace.show_toast(toast.autohide(), cx)
            })
            .log_err();
    }

    /// Carries out an answer. Whatever comes of it, the note is looked at again afterwards.
    fn run(
        &mut self,
        key: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl AsyncFnOnce(
            Box<dyn ItemHandle>,
            Entity<Project>,
            &WeakEntity<Self>,
            &mut AsyncWindowContext,
        ) -> Result<Option<SharedString>>
        + 'static,
    ) {
        let project = self
            .workspace
            .read_with(cx, |workspace, _| workspace.project().clone());
        let Some((note, project)) = self.notes.get_mut(&key).zip(project.log_err()) else {
            return;
        };
        let Some(item) = note.item.upgrade() else {
            return;
        };
        note.is_busy = true;
        note.watch = Some(cx.spawn_in(window, async move |keeper, cx| {
            let result = work(item, project, &keeper, cx).await;
            keeper
                .update_in(cx, |keeper, window, cx| {
                    keeper.finish(key, result, window, cx)
                })
                // The window was closed.
                .ok();
        }));
        self.withdraw_notice(key, cx);
    }

    fn finish(
        &mut self,
        key: EntityId,
        result: Result<Option<SharedString>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = self.notes.get_mut(&key) else {
            return;
        };
        note.is_busy = false;
        note.watch = None;
        note.trouble = None;
        let refused = note.refused.take().map(anyhow::Error::msg);
        match refused.map_or(result, Err) {
            Ok(Some(message)) => self.say(key, message, cx),
            Ok(None) => {}
            Err(error) => {
                log::error!("could not save a note: {error:#}");
                note.trouble = note
                    .item
                    .upgrade()
                    .and_then(|item| trouble(item.as_ref(), cx));
                if note.trouble.is_some() {
                    self.tell(key, Notice::not_saved(&error), cx);
                }
            }
        }
        self.check_all(window, cx);
    }

    /// An answer too: it asks for the page to be kept, and with both versions in the note there
    /// is nothing left to choose.
    fn save_by_hand(
        &mut self,
        item: Box<dyn ItemHandle>,
        intent: SaveIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = note_key(item.as_ref(), cx);
        if trouble(item.as_ref(), cx) == Some(Trouble::Changed) {
            self.keep_both(key, false, window, cx);
            return;
        }
        let look = item.look_at_files(None, cx);
        cx.spawn_in(window, async move |keeper, cx| {
            look.await;
            let save = keeper.update_in(cx, |keeper, window, cx| {
                if trouble(item.as_ref(), cx) == Some(Trouble::Changed) {
                    keeper.check_all(window, cx);
                    keeper.keep_both(key, false, window, cx);
                    return None;
                }
                let workspace = keeper.workspace.upgrade()?;
                let workspace = workspace.read(cx);
                Some((
                    workspace.project().clone(),
                    workspace.pane_for(item.as_ref())?,
                ))
            })?;
            if let Some((project, pane)) = save {
                if let Err(error) = Pane::save_item(project, pane, item.as_ref(), intent, cx).await
                {
                    if !error.root_cause().is::<DoesNotFit>() {
                        return Err(error);
                    }
                    // With autosave off there will be no second attempt to offer UTF-8.
                    keeper.update(cx, |keeper, cx| {
                        if item.is_dirty(cx) {
                            keeper.tell(key, Notice::not_saved(&error), cx);
                        }
                    })?;
                }
            }
            anyhow::Ok(())
        })
        .detach_and_prompt_err("Failed to save", window, cx, |_, _, _| None);
    }

    /// Says no if the page was written on since. One Undo takes it back.
    fn put_on_page(&mut self, key: EntityId, versions: &Versions, cx: &mut Context<Self>) -> bool {
        let project = self.project(cx);
        let note = self.notes.get(&key);
        let arrivals = note.and_then(|note| note.arrivals.clone());
        if let Some(arrivals) = arrivals.as_ref().filter(|_| !versions.edits.is_empty()) {
            Arrivals::hold_lines(arrivals, cx);
        }
        if !versions.put_on_page(cx) {
            return false;
        }
        if let Some(arrivals) = arrivals.filter(|_| !versions.is_from_here) {
            let coming = Coming {
                paragraphs: versions.new_in_other.clone(),
                written: versions.at.map(|time| time.timestamp_for_user()),
                project,
            };
            arrivals.update(cx, |arrivals, cx| arrivals.take_in(coming, cx));
        }
        if let Some(note) = self.notes.get_mut(&key) {
            Arc::make_mut(&mut note.read).extend(versions.new_in_other.iter().cloned());
            if !versions.edits.is_empty() {
                let buffer = versions.buffer.read(cx);
                let step = buffer.peek_undo_stack();
                note.joined_in
                    .extend(step.map(|step| (step.transaction_id(), buffer.version())));
            }
        }
        true
    }

    fn keep_both(
        &mut self,
        key: EntityId,
        shows_the_place: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notes.get(&key).is_some_and(|note| note.is_busy) {
            return;
        }
        let is_told = self.is_told(key);
        self.run(key, window, cx, async move |item, project, keeper, cx| {
            put_both_together(
                item.as_ref(),
                project,
                keeper,
                key,
                is_told,
                shows_the_place,
                cx,
            )
            .await
        });
    }

    /// Resolves to whether nothing is left that the file does not have.
    fn keep_both_while_closing(
        &mut self,
        item: Box<dyn ItemHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<bool>> {
        let key = note_key(item.as_ref(), cx);
        cx.spawn_in(window, async move |keeper, cx| {
            // They may be put together behind the question at this very moment.
            wait_while_busy(&keeper, key, cx).await?;
            if !cx.update(|_, cx| item.is_dirty(cx))? {
                return Ok(true);
            }
            keeper.update_in(cx, |keeper, window, cx| {
                keeper.check_all(window, cx);
                let is_told = keeper.is_told(key);
                keeper.run(key, window, cx, async move |item, project, keeper, cx| {
                    let item = item.as_ref();
                    put_both_together(item, project, keeper, key, is_told, false, cx).await?;
                    // The page is gone before anything said about it is read.
                    Ok(None)
                });
            })?;
            wait_while_busy(&keeper, key, cx).await?;
            cx.update(|_, cx| !item.is_dirty(cx))
        })
    }

    fn take_the_other(&mut self, key: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.run(key, window, cx, async move |item, project, _, cx| {
            cx.update(|window, cx| item.reload(project, window, cx))?
                .await?;
            // Left as it is if something was typed at that very moment. It is asked again then.
            Ok(None)
        });
    }

    fn keep_this(&mut self, key: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.run(key, window, cx, async move |item, project, _, cx| {
            save(item.as_ref(), project, cx).await?;
            Ok(None)
        });
    }

    fn try_again(&mut self, key: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.run(key, window, cx, async move |item, project, _, cx| {
            match cx.update(|_, cx| trouble(item.as_ref(), cx))? {
                Some(Trouble::Gone) => save(item.as_ref(), project, cx).await?,
                Some(Trouble::Unsaved) => autosave(item.as_ref(), project, cx).await?,
                // Something else happened to the file since, which is told in its own words.
                Some(Trouble::Changed) | None => {}
            }
            Ok(None)
        });
    }

    /// It has every character, and is what other programs take a note to be in.
    fn save_as_utf8(&mut self, key: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.notes.get(&key).and_then(|note| note.item.upgrade());
        if let Some(item) = item
            && let Some(buffer) = note_buffer(item.as_ref(), cx)
        {
            buffer.update(cx, |buffer, _| {
                buffer.set_encoding(encoding_rs::UTF_8);
                buffer.set_has_bom(false);
            });
            self.withdraw_notice(key, cx);
            self.save_by_hand(item, SaveIntent::SaveWithoutFormat, window, cx);
        }
    }

    fn take_in_again(&mut self, key: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.run(key, window, cx, async move |item, project, _, cx| {
            let reload = cx.update(|window, cx| item.reload(project, window, cx))?;
            if let Err(error) = reload.await {
                // It is told again.
                log::error!("the page is still not the file: {error:#}");
            }
            Ok(None)
        });
    }
}

async fn put_both_together(
    item: &dyn ItemHandle,
    project: Entity<Project>,
    keeper: &WeakEntity<Keeper>,
    key: EntityId,
    is_told: bool,
    shows_the_place: bool,
    cx: &mut AsyncWindowContext,
) -> Result<Option<SharedString>> {
    if !is_told {
        // Asked for before it was certain that this is not our own saving.
        cx.background_executor().timer(AT_REST).await;
        if cx.update(|_, cx| trouble(item, cx))? != Some(Trouble::Changed) {
            save(item, project, cx).await?;
            return Ok(None);
        }
    }
    loop {
        let base = keeper.read_with(cx, |keeper, _| keeper.base(key))?;
        let versions = Versions::of(item, base, cx).await?;
        // Whoever has seen the line below the page has asked for both to be in the note.
        let (versions, asked) = match is_told {
            true => (versions, None),
            false => versions.ask(cx).await,
        };
        let kept = match versions.keep_page(cx).await {
            Ok(kept) => kept,
            Err(error) => {
                versions.did_not_ask(asked, cx).await;
                return Err(error);
            }
        };
        if !versions.are_latest(cx).await {
            versions.did_not_ask(asked, cx).await;
            continue;
        }
        let is_on_page = keeper.update_in(cx, |keeper, window, cx| {
            let is_on_page = keeper.put_on_page(key, &versions, cx);
            tell_all(kept, cx);
            if is_on_page
                && shows_the_place
                && let Some(place) = versions.joined.other_version_at
                && let Some(editor) = item.downcast::<Editor>()
            {
                show_place(&editor, place, window, cx);
            }
            is_on_page
        })?;
        if is_on_page {
            versions.save(item, project, asked, cx).await?;
            return cx.update(|_, cx| versions.message(item, cx));
        }
        versions.did_not_ask(asked, cx).await;
    }
}

async fn wait_while_busy(
    keeper: &WeakEntity<Keeper>,
    key: EntityId,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    while keeper.read_with(cx, |keeper, _| {
        keeper.notes.get(&key).is_some_and(|note| note.is_busy)
    })? {
        cx.background_executor().timer(LOOK_AGAIN).await;
    }
    Ok(())
}

/// Finds out what became of the two versions of a note. What can be put together without
/// asking is.
async fn look_at_change(
    keeper: &WeakEntity<Keeper>,
    key: EntityId,
    cx: &mut AsyncWindowContext,
) -> Option<Notice> {
    let mut started = cx.background_executor().now();
    let mut last_change = None;
    loop {
        cx.background_executor().timer(LOOK_AGAIN).await;
        // A slow disk can take longer over it than a change from elsewhere takes to come to rest.
        let saved = keeper.read_with(cx, |keeper, cx| {
            let note = keeper.notes.get(&key)?.path.clone();
            Some(kept::wait_until_saved(note, cx))
        });
        saved.ok()??.await;
        let (item, buffer, base, is_asked) = keeper
            .read_with(cx, |keeper, cx| {
                let item = keeper.note_in(key, Trouble::Changed, cx)?;
                let buffer = note_buffer(item.as_ref(), cx);
                Some((item, buffer, keeper.base(key), keeper.is_told(key)))
            })
            .ok()??;
        let before = cx.background_executor().now();
        let versions = match buffer {
            Some(_) => Versions::of(item.as_ref(), base, cx).await.log_err(),
            None => None,
        };
        // A file that had to be waited for is not one that never comes to rest.
        started += cx.background_executor().now() - before;
        if let Some(versions) = &versions
            && versions.are_the_same
        {
            versions.buffer.update(cx, |buffer, cx| {
                buffer.did_save(versions.version.clone(), versions.at, cx)
            });
            return None;
        }

        let at = versions.as_ref().and_then(|versions| versions.at);
        let now = cx.background_executor().now();
        let at_rest_since = match last_change {
            Some((last_at, since)) if last_at == at => since,
            _ => now,
        };
        last_change = Some((at, at_rest_since));
        // Git has put two versions into the file, and another program takes them apart in a moment.
        let is_between = versions
            .as_ref()
            .is_some_and(|versions| join::is_between_versions(&versions.theirs));
        let is_at_rest = now.duration_since(at_rest_since) >= AT_REST && !is_between;
        if !is_at_rest && now.duration_since(started) < PATIENCE {
            continue;
        }

        if let Some(versions) = versions.filter(|versions| versions.can_be_joined) {
            // Once there is a question it stands until it is answered.
            let (versions, asked) = match is_at_rest && !is_asked {
                true => versions.ask(cx).await,
                false => (versions, None),
            };
            if is_at_rest && !is_asked && (versions.joined.is_clean || asked.is_some()) {
                let kept = match versions.keep_page(cx).await {
                    Ok(kept) => kept,
                    Err(error) => {
                        versions.did_not_ask(asked, cx).await;
                        log::error!("two versions stay apart: {error:#}");
                        return Some(Notice::not_saved(&error));
                    }
                };
                if !versions.are_latest(cx).await {
                    versions.did_not_ask(asked, cx).await;
                    continue;
                }
                let not_on_page = keeper
                    .update_in(cx, |keeper, window, cx| {
                        let is_on_page = keeper.put_on_page(key, &versions, cx);
                        tell_all(kept, cx);
                        if !is_on_page {
                            return Some((versions, asked));
                        }
                        keeper.run(key, window, cx, async move |item, project, _, cx| {
                            versions.save(item.as_ref(), project, asked, cx).await?;
                            cx.update(|_, cx| versions.message(item.as_ref(), cx))
                        });
                        None
                    })
                    .ok()?;
                let (versions, asked) = not_on_page?;
                // Written on in the meantime.
                versions.did_not_ask(asked, cx).await;
                continue;
            }
            if let Some(kept) = versions.note_asked(cx).await.log_err() {
                cx.update(|_, cx| tell_all(kept, cx)).ok()?;
            }
            return Some(Notice::Changed {
                at,
                can_keep_both: true,
            });
        }
        return Some(Notice::Changed {
            at,
            can_keep_both: false,
        });
    }
}

/// An autosave that fails says nothing, and none is due for a page that came back with
/// something unsaved until the next letter is typed. So it is tried once more here.
async fn wait_for_autosave(
    keeper: &WeakEntity<Keeper>,
    key: EntityId,
    cx: &mut AsyncWindowContext,
) -> Option<Notice> {
    loop {
        let unsaved = |keeper: &Keeper, cx: &App| {
            let item = keeper.note_in(key, Trouble::Unsaved, cx)?;
            let version = note_buffer(item.as_ref(), cx)?.read(cx).version();
            let delay = autosave_delay(item.as_ref(), cx)?;
            Some((item, version, delay))
        };
        let (_, version, delay) = keeper.read_with(cx, unsaved).ok()??;
        cx.background_executor().timer(delay + AUTOSAVE_GRACE).await;
        let (item, version_now, _) = keeper.read_with(cx, unsaved).ok()??;
        if version != version_now {
            continue;
        }
        let project = keeper
            .read_with(cx, |keeper, cx| {
                keeper
                    .workspace
                    .read_with(cx, |workspace, _| workspace.project().clone())
            })
            .ok()?
            .ok()?;
        if let Err(error) = autosave(item.as_ref(), project, cx).await {
            log::error!("could not save a note: {error:#}");
            return Some(Notice::not_saved(&error));
        }
    }
}

async fn autosave(
    item: &dyn ItemHandle,
    project: Entity<Project>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    if cx.update(|_, cx| item.can_autosave(cx))? {
        return cx
            .update(|window, cx| Pane::autosave_item(item, project, window, cx))?
            .await;
    }
    // A note that has no file yet. Somebody else can have made one.
    cx.update(|_, cx| item.look_at_files(None, cx))?.await;
    if cx.update(|_, cx| trouble(item, cx))? == Some(Trouble::Unsaved) {
        save(item, project, cx).await?;
    }
    Ok(())
}

/// The page and the file at one moment, and what comes of putting them together.
struct Versions {
    buffer: Entity<Buffer>,
    /// Of the page.
    version: clock::Global,
    /// When the file was written.
    at: Option<MTime>,
    are_the_same: bool,
    can_be_joined: bool,
    ours: Arc<str>,
    theirs: Arc<str>,
    joined: Joined,
    /// If only a few paragraphs are the matter.
    apart: Option<Apart>,
    /// Those stay as they are here, and are asked about.
    is_asking: bool,
    /// What makes the joined text of the page.
    edits: Vec<(Range<usize>, Arc<str>)>,
    /// The blocks that the page did not have.
    new_in_other: Vec<String>,
    /// The other one was written in another window of this program.
    is_from_here: bool,
}

impl Versions {
    async fn of(
        item: &dyn ItemHandle,
        base: Option<Arc<HashSet<String>>>,
        cx: &mut AsyncWindowContext,
    ) -> Result<Self> {
        let (buffer, other) = loop {
            let (buffer, load) = cx.update(|_, cx| {
                let buffer = note_buffer(item, cx).context("not a text file")?;
                let file = File::from_dyn(buffer.read(cx).file()).context("has no file")?;
                let (worktree, path) = (file.worktree.clone(), file.path.clone());
                let load = worktree.update(cx, |worktree, cx| worktree.load_file(&path, cx));
                anyhow::Ok((buffer, load))
            })??;
            let other = load.await?;
            if let Some((store, _)) = cx.update(|_, cx| KeptVersions::store(cx))?
                && store.was_between_versions(&other.text.to_string()).await
            {
                continue;
            }
            break (buffer, other);
        };
        let (page, saved_version, can_be_joined) = buffer.read_with(cx, |buffer, cx| {
            (
                buffer.text_snapshot(),
                buffer.saved_version().clone(),
                can_be_joined(buffer, cx) && buffer.encoding() == other.encoding,
            )
        });
        let at = other.file.disk_state().mtime();
        let version = page.version().clone();
        let known = cx.update(|_, cx| kept::note_path(item, cx).zip(KeptVersions::store(cx)))?;
        let (ours, theirs, joined, apart, edits, new_in_other, is_from_here) = cx
            .background_spawn(async move {
                let ours = page.text();
                let theirs = other.text.to_string();
                let saved = page.rope_for_version(&saved_version).to_string();
                let base = base.as_ref().map(|read| Base { text: &saved, read });
                let joined = join::join(base, &ours, &theirs);
                let apart = base
                    .filter(|_| !joined.is_clean)
                    .and_then(|base| join::join_apart(base, &ours, &theirs));
                let edits = text_diff(&ours, &joined.text);
                let new_in_other = join::new_blocks(&ours, &theirs);
                let is_from_here = match known {
                    Some((note, (store, fs))) => {
                        let look = store.is_from_here(fs.as_ref(), &note, &saved, &theirs);
                        look.await
                    }
                    None => false,
                };
                (
                    ours.into(),
                    theirs.into(),
                    joined,
                    apart,
                    edits,
                    new_in_other,
                    is_from_here,
                )
            })
            .await;
        Ok(Self {
            buffer,
            version,
            at,
            are_the_same: ours == theirs,
            can_be_joined,
            ours,
            theirs,
            joined,
            apart,
            is_asking: false,
            edits,
            new_in_other,
            is_from_here,
        })
    }

    /// Instead of the line below the page: what both have changed stays as it is here, and the other
    /// version of it is written down. Resolves to what was asked before that. If it cannot be
    /// written down, or is more than a few paragraphs, everything stays as it was.
    async fn ask(mut self, cx: &mut AsyncWindowContext) -> (Self, Option<Questions>) {
        let Some(apart) = self.apart.take() else {
            return (self, None);
        };
        let known = cx.update(|_, cx| {
            // There has to be a page that can show it.
            let has_page = !editors_of(&self.buffer.downgrade(), cx).is_empty();
            let known = self.note_path(cx).zip(KeptVersions::store(cx));
            known.filter(|_| has_page)
        });
        let Some((note, (store, fs))) = known.ok().flatten() else {
            return (self, None);
        };
        let (ours, theirs) = (self.ours.clone(), self.theirs.clone());
        let written = self.at.map(|time| time.timestamp_for_user());
        let ask = cx.background_spawn(async move {
            let asking = Asking {
                note: &note,
                apart: &apart,
                ours: &ours,
                is_typed: true,
                theirs: &theirs,
                written,
            };
            let before = store.ask(fs.as_ref(), asking).await?;
            let edits = text_diff(&ours, &apart.text);
            anyhow::Ok((before, apart.text, edits))
        });
        match ask.await {
            Ok((before, text, edits)) => {
                self.joined.text = text;
                self.is_asking = true;
                self.edits = edits;
                (self, Some(before))
            }
            Err(error) => {
                log::error!("two versions of a paragraph stay apart: {error:#}");
                (self, None)
            }
        }
    }

    /// The page, or its file, is not what it was when this was asked.
    async fn did_not_ask(&self, asked: Option<Questions>, cx: &mut AsyncWindowContext) {
        let Some(before) = asked else {
            return;
        };
        let known = cx.update(|_, cx| self.note_path(cx).zip(KeptVersions::store(cx)));
        if let Some((note, (store, fs))) = known.ok().flatten() {
            let take_back = cx.background_spawn(async move {
                let take_back = store.did_not_ask(fs.as_ref(), &note, &before);
                take_back.await
            });
            take_back.await.log_err();
        }
    }

    async fn save(
        &self,
        item: &dyn ItemHandle,
        project: Entity<Project>,
        asked: Option<Questions>,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let saved = save(item, project, cx).await;
        if saved.is_err() {
            self.did_not_ask(asked, cx).await;
        }
        saved
    }

    /// Whether the file is still the one that was read. Asked right before it is written over.
    async fn are_latest(&self, cx: &mut AsyncWindowContext) -> bool {
        let refresh = self.buffer.update(cx, |buffer, cx| {
            let file = File::from_dyn(buffer.file())?;
            let (worktree, path) = (file.worktree.clone(), file.path.clone());
            worktree.update(cx, |worktree, cx| {
                Some(worktree.as_local()?.refresh_entry(path, None, cx))
            })
        });
        match refresh {
            Some(refresh) => refresh
                .await
                .is_ok_and(|entry| entry.is_none_or(|entry| entry.mtime == self.at)),
            None => true,
        }
    }

    fn note_path(&self, cx: &App) -> Option<PathBuf> {
        Some(self.buffer.read(cx).file()?.as_local()?.abs_path(cx))
    }

    /// What the page loses by the joining is kept first, and so is a version that it was asked about
    /// before this one.
    async fn keep_page(&self, cx: &mut AsyncWindowContext) -> Result<Vec<Kept>> {
        let (ours, joined) = (self.ours.clone(), self.joined.text.clone());
        let keep = cx.update(|_, cx| {
            let note = self.note_path(cx);
            kept::keep_before(note, Why::GaveWay, cx, move || (ours.to_string(), joined))
        })?;
        let mut kept = keep.await?.into_iter().collect::<Vec<_>>();
        kept.extend(self.note_asked(cx).await?);
        Ok(kept)
    }

    /// The student is asked about this version now.
    async fn note_asked(&self, cx: &mut AsyncWindowContext) -> Result<Option<Kept>> {
        let (ours, theirs) = (self.ours.clone(), self.theirs.clone());
        let ask = cx.update(|_, cx| {
            let (note, (store, fs)) = self.note_path(cx).zip(KeptVersions::store(cx))?;
            Some(cx.background_spawn(async move {
                let ask = store.ask_about(fs.as_ref(), &note, Some(&theirs), &ours);
                ask.await
            }))
        })?;
        match ask {
            Some(ask) => ask.await,
            None => Ok(None),
        }
    }

    fn put_on_page(&self, cx: &mut App) -> bool {
        self.buffer.update(cx, |buffer, cx| {
            if buffer.version() != self.version {
                return false;
            }
            if !self.edits.is_empty() {
                buffer.finalize_last_transaction();
                buffer.start_transaction();
                buffer.edit(self.edits.iter().cloned(), None, cx);
                buffer.end_transaction(cx);
                buffer.finalize_last_transaction();
                let (id, version) = (cx.entity_id(), buffer.version());
                markdown_live_preview::came_from_elsewhere(id, version, cx);
            }
            true
        })
    }

    fn message(&self, item: &dyn ItemHandle, cx: &App) -> Option<SharedString> {
        if self.edits.is_empty() {
            return None;
        }
        let name = note_name(item, cx);
        let undo = undo_name(item, cx);
        let message = if self.joined.is_clean {
            format!(
                "“{name}” was also changed somewhere else. Both changes are on this page now. \
                 {undo} takes the other one out."
            )
        } else if self.is_asking {
            format!(
                "“{name}” was also changed somewhere else. That is on this page now, but for a \
                 paragraph with two strokes beside it: there you choose. {undo} takes it out."
            )
        } else {
            format!(
                "Both versions are in “{name}” now. Where they differ, yours comes first. \
                 {undo} takes the other one out."
            )
        };
        Some(message.into())
    }
}

fn tell_all(kept: impl IntoIterator<Item = Kept>, cx: &mut App) {
    for kept in kept {
        KeptVersions::tell(kept, cx);
    }
}

async fn save(
    item: &dyn ItemHandle,
    project: Entity<Project>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let options = SaveOptions {
        format: false,
        force_format: false,
        autosave: false,
    };
    cx.update(|window, cx| item.save(options, project, window, cx))?
        .await
}

fn show_place(editor: &Entity<Editor>, place: usize, window: &mut Window, cx: &mut App) {
    let place = MultiBufferOffset(place);
    editor.update(cx, |editor, cx| {
        editor.change_selections(
            SelectionEffects::scroll(Autoscroll::center()),
            window,
            cx,
            |selections| selections.select_ranges([place..place]),
        )
    });
}

fn note_buffer(item: &dyn ItemHandle, cx: &App) -> Option<Entity<Buffer>> {
    item.downcast::<Editor>()?
        .read(cx)
        .buffer()
        .read(cx)
        .as_singleton()
}

fn note_key(item: &dyn ItemHandle, cx: &App) -> EntityId {
    note_buffer(item, cx).map_or_else(|| item.item_id(), |buffer| buffer.entity_id())
}

fn note_name(item: &dyn ItemHandle, cx: &App) -> SharedString {
    let name = item.tab_content_text(0, cx);
    [".md", ".qmd", ".markdown"]
        .iter()
        .find_map(|extension| name.strip_suffix(*extension))
        .map_or_else(|| name.clone(), |name| name.to_string().into())
}

/// Nothing on a page in reading mode can be undone before it is left.
fn undo_name(item: &dyn ItemHandle, cx: &App) -> &'static str {
    if item.is_page(cx) {
        "Out of reading mode, Undo"
    } else {
        "Undo"
    }
}

fn trouble(item: &dyn ItemHandle, cx: &App) -> Option<Trouble> {
    if !item.is_dirty(cx) || !item.can_save(cx) {
        return None;
    }
    let Some(buffer) = note_buffer(item, cx) else {
        return if item.has_deleted_file(cx) {
            Some(Trouble::Gone)
        } else {
            item.has_conflict(cx).then_some(Trouble::Changed)
        };
    };
    let buffer = buffer.read(cx);
    match buffer.file()?.disk_state() {
        DiskState::Deleted => Some(Trouble::Gone),
        // It had a file when it was last open.
        DiskState::New if buffer.saved_mtime().is_some() => Some(Trouble::Gone),
        DiskState::Present { .. } if buffer.has_conflict() || buffer.has_newer_file() => {
            Some(Trouble::Changed)
        }
        state => {
            // It has no entry in the project yet, which autosave asks for.
            let is_new_note = state == DiskState::New && can_be_joined(buffer, cx);
            ((is_new_note || item.can_autosave(cx)) && autosave_delay(item, cx).is_some())
                .then_some(Trouble::Unsaved)
        }
    }
}

fn autosave_delay(item: &dyn ItemHandle, cx: &App) -> Option<Duration> {
    match item.workspace_settings(cx).autosave {
        AutosaveSetting::AfterDelay { milliseconds } => Some(Duration::from_millis(milliseconds.0)),
        _ => None,
    }
}

fn file_time(buffer: &Buffer) -> Option<MTime> {
    buffer.file().and_then(|file| file.disk_state().mtime())
}

/// Whether the text that was last loaded or saved is what the file has.
fn is_in_step(buffer: &Buffer) -> bool {
    let mtime = file_time(buffer);
    mtime.is_some() && mtime == buffer.saved_mtime() && !buffer.has_conflict()
}

fn can_be_joined(buffer: &Buffer, cx: &App) -> bool {
    buffer.file().is_some_and(|file| file.is_local()) && is_markdown(buffer, cx)
}

/// By the name of the file: the path in the project of a note that was opened by itself is empty.
fn is_markdown(buffer: &Buffer, cx: &App) -> bool {
    buffer
        .file()
        .is_some_and(|file| suzuri_kept::is_markdown(Path::new(file.file_name(cx))))
}

fn toast_id(key: EntityId) -> NotificationId {
    struct Mended;

    NotificationId::composite::<Mended>(("note", key))
}

type Answer = (
    &'static str,
    fn(&mut Keeper, EntityId, &mut Window, &mut Context<Keeper>),
);

impl Notice {
    fn not_saved(error: &anyhow::Error) -> Self {
        Self::NotSaved {
            reason: reason(&error.root_cause().to_string()),
            has_old_encoding: error.root_cause().is::<DoesNotFit>(),
        }
    }

    fn message(&self, kind: &str) -> String {
        match self {
            Self::Changed { at, .. } => {
                let when = at.map_or_else(String::new, |at| {
                    format!(", {}", when(at.timestamp_for_user().into(), Local::now()))
                });
                format!("Not being saved: the {kind} was also changed somewhere else{when}.")
            }
            Self::Gone => format!("Not being saved: the {kind} was deleted somewhere else."),
            Self::NotSaved { reason, .. } => format!("Could not be saved: {reason}."),
            Self::NotTakenIn { reason } => format!(
                "The {kind} was changed somewhere else. The page stays as it is, as what is on it \
                 could not be kept: {reason}."
            ),
        }
    }

    fn answers(&self) -> Vec<Answer> {
        match self {
            Self::Changed { can_keep_both, .. } => {
                let keep: Answer = if *can_keep_both {
                    ("Keep both", |keeper, key, window, cx| {
                        keeper.keep_both(key, true, window, cx)
                    })
                } else {
                    ("Keep this one", Keeper::keep_this)
                };
                vec![keep, ("Take the other one", Keeper::take_the_other)]
            }
            Self::Gone => vec![("Keep it", Keeper::keep_this)],
            Self::NotSaved {
                has_old_encoding: true,
                ..
            } => vec![("Save as UTF-8", Keeper::save_as_utf8)],
            Self::NotSaved { .. } => vec![("Try again", Keeper::try_again)],
            Self::NotTakenIn { .. } => vec![("Try again", Keeper::take_in_again)],
        }
    }
}

/// The words of the system, without its number.
fn reason(error: &str) -> SharedString {
    let reason = error.split(" (os error").next().unwrap_or_default();
    reason.trim_end_matches('.').to_string().into()
}

/// One line below the panes. It is about the note in front, and cannot be closed, as that is not
/// being saved until there is an answer.
impl Render for Keeper {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let strip = self.strip(cx).map(IntoElement::into_any_element);
        let has_trouble = strip.is_some();
        div().children(strip).when(!has_trouble, |this| {
            this.children(self.kept_strip(window, cx))
        })
    }
}

impl Keeper {
    fn strip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let in_front = self.item_in_front(cx).map(|item| note_key(&*item, cx));
        let told = |key: &EntityId| self.notes.get(key)?.notice.as_ref();
        let mut others = self
            .notes
            .keys()
            .filter(|key| Some(**key) != in_front && told(key).is_some())
            .copied()
            .collect::<Vec<_>>();
        others.sort();

        let (key, message, answers) = match in_front.and_then(|key| Some((key, told(&key)?))) {
            Some((key, notice)) => {
                let is_note = self.notes[&key].item.upgrade().is_some_and(|item| {
                    note_buffer(item.as_ref(), cx)
                        .is_some_and(|buffer| is_markdown(buffer.read(cx), cx))
                });
                let mut message = notice.message(if is_note { "note" } else { "file" });
                match others.len() {
                    0 => {}
                    1 => message.push_str(" 1 more note is not being saved either."),
                    more => {
                        message.push_str(&format!(" {more} more notes are not being saved either."))
                    }
                }
                (key, message, notice.answers())
            }
            None => {
                let key = *others.first()?;
                let name = note_name(self.notes.get(&key)?.item.upgrade()?.as_ref(), cx);
                let message = match others.len() - 1 {
                    0 => format!("“{name}” is not being saved."),
                    more => format!("“{name}” and {more} more are not being saved."),
                };
                (key, message, vec![("Show it", Self::show_note as _)])
            }
        };

        let colors = cx.theme().colors();
        Some(
            h_flex()
                .debug_selector(|| "suzuri-not-being-saved".into())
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
                        .child(Label::new(message).size(LabelSize::Small)),
                )
                .children(answers.into_iter().enumerate().map(|(index, answer)| {
                    let (label, answer) = answer;
                    div()
                        .flex_none()
                        .debug_selector(|| format!("suzuri-answer-{label}"))
                        .child(
                            Button::new(label, label)
                                .label_size(LabelSize::Small)
                                .when(index == 0, |button| button.style(ButtonStyle::Filled))
                                .on_click(cx.listener(move |keeper, _, window, cx| {
                                    answer(keeper, key, window, cx)
                                })),
                        )
                })),
        )
    }

    fn item_in_front(&self, cx: &App) -> Option<Box<dyn ItemHandle>> {
        self.workspace.upgrade()?.read(cx).active_item(cx)
    }

    fn show_note(&mut self, key: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.notes.get(&key).and_then(|note| note.item.upgrade());
        if let Some(item) = item {
            self.workspace
                .update(cx, |workspace, cx| {
                    workspace.activate_item(item.as_ref(), true, true, window, cx)
                })
                .log_err();
        }
    }
}

/// The page gets lower by the height of the notice, which is not to push the line that is being
/// written out of it.
fn make_room_below_cursor(item: &dyn ItemHandle, cx: &mut App) {
    const NEAR_THE_END: f64 = 4.;

    let Some(editor) = item.downcast::<Editor>() else {
        return;
    };
    editor.update(cx, |editor, cx| {
        let Some(lines) = editor.visible_line_count().filter(|_| !editor.is_page()) else {
            return;
        };
        let map = editor.display_snapshot(cx);
        let top = map.visual_y_for_row(editor.scroll_position(cx).y);
        let row = editor.selections.newest_display(&map).head().row();
        let cursor = map.visual_y_for_row(f64::from(row.0)) - top;
        if (lines - NEAR_THE_END..lines).contains(&cursor) {
            editor.request_autoscroll(Autoscroll::fit(), cx);
        }
    });
}

fn when(time: DateTime<Local>, now: DateTime<Local>) -> String {
    let clock = time.format("%H:%M");
    match now
        .date_naive()
        .signed_duration_since(time.date_naive())
        .num_days()
    {
        0 => format!("today at {clock}"),
        1 => format!("yesterday at {clock}"),
        _ => time.format("on %-d %B").to_string(),
    }
}

#[cfg(test)]
mod tests;
