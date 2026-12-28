//! Sees to it that nothing written in a note is lost when another version of it comes along.
//!
//! A note is saved by giving its file a new text in one go ([`save`]), and what was in the file
//! until then is looked at. A text that has to give way to another one is kept first ([`Store`]),
//! as an ordinary file that can be found without Suzuri too.

pub mod join;
mod left_behind;
mod names;
mod own;
mod questions;
mod save;
mod store;
mod taking_apart;
#[cfg(test)]
mod tests;
mod unread;

pub use file_content::DoesNotFit;
pub use left_behind::clean_up;
pub use own::{Own, has_to_be_told};
pub use questions::{Asked, Asking, Question, Questions};
pub use save::{Expected, Format, IS_GONE, NewText, Saved, save};
pub use store::{Kept, Store, Why, base_digest};
pub use taking_apart::TakingApart;
pub use unread::Unread;

use anyhow::{Error, Result, bail};
use chrono::Local;
use collections::{HashMap, HashSet};
use fs::Fs;
use futures::{FutureExt as _, future::Shared};
use gpui::FutureExt as _;
use gpui::{App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global, Task};
use names::Home;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
pub use text::LineEnding;
use text::Rope;

/// An agent or a sync that is at work all day changes a note again and again.
const TIDIED_EVERY: Duration = Duration::from_secs(60 * 60);
const REPLACED_WITHIN: Duration = Duration::from_secs(2);
/// Two versions that git put into one file are taken apart by then if another program is at it, or
/// never will be. Of a sync of this program it is known ([`Store::taking_apart`]).
const TAKEN_APART: Duration = Duration::from_secs(30);

/// Tells every window what was kept.
pub struct KeptVersions {
    fs: Arc<dyn Fs>,
    store: Arc<Store>,
    /// What nobody was told of when the program ended.
    untold: Shared<Task<Vec<Kept>>>,
    /// The notes for which what their pages were given last was written in another window.
    followed_from_here: HashSet<PathBuf>,
    _tidying: Task<()>,
    /// A second rename must see every name from the first, even on a closed page.
    moving: Shared<Task<()>>,
    pages: HashMap<u64, Page>,
    recent: HashMap<PathBuf, (std::time::Instant, Vec<EntityId>, PathBuf, Page)>,
}

type Page = Shared<Task<Option<Home>>>;
type Move = (Option<EntityId>, PathBuf, PathBuf);

struct GlobalKeptVersions(Entity<KeptVersions>);

impl Global for GlobalKeptVersions {}

pub enum KeptEvent {
    /// A text was kept that nobody was told of yet.
    Kept(Kept),
    /// A note stays as it is on its page, because what is there could not be kept.
    NotTakenIn {
        note: PathBuf,
        error: String,
    },
    Unavailable,
    Swapped(HashMap<PathBuf, PathBuf>),
    /// The student knows of these.
    Told(Vec<Kept>),
    /// A note has another name now, or its old one again ([`Store::note_of`]).
    Renamed {
        folder: PathBuf,
        note: PathBuf,
    },
    /// Something else may be asked about this note now.
    Asked {
        note: PathBuf,
    },
}

impl EventEmitter<KeptEvent> for KeptVersions {}

async fn tidy(fs: &dyn Fs, store: &Store) {
    if let Err(error) = store.tidy(fs, Local::now()).await {
        log::error!("could not tidy up what is kept: {error:#}");
    }
}

impl KeptVersions {
    /// Before this is called, notes are saved as other files are.
    pub fn init(folder: PathBuf, fs: Arc<dyn Fs>, cx: &mut App) {
        let store = Arc::new(Store::new(folder));
        let untold = Task::ready(Vec::new()).shared();
        let this = cx.new(|_| Self {
            fs,
            store,
            untold,
            followed_from_here: HashSet::default(),
            _tidying: Task::ready(()),
            moving: Task::ready(()).shared(),
            pages: Default::default(),
            recent: Default::default(),
        });
        cx.set_global(GlobalKeptVersions(this));
    }

    pub fn global(cx: &App) -> Option<Entity<Self>> {
        Some(cx.try_global::<GlobalKeptVersions>()?.0.clone())
    }

    pub fn store(cx: &App) -> Option<(Arc<Store>, Arc<dyn Fs>)> {
        let this = Self::global(cx)?;
        let this = this.read(cx);
        Some((this.store.clone(), this.fs.clone()))
    }

    /// Looks for what was left when the program ended. Called once at the start.
    pub fn clean_up(&mut self, cx: &mut Context<Self>) {
        let (store, fs) = (self.store.clone(), self.fs.clone());
        let untold = cx.background_spawn(async move {
            let mut pending = clean_up(fs.as_ref(), &store).await.unwrap_or_else(|error| {
                log::error!("could not look for what was left behind: {error:#}");
                Vec::new()
            });
            tidy(fs.as_ref(), &store).await;
            match store.all_untold(fs.as_ref()).await {
                Ok(untold) => pending.extend(untold),
                Err(error) => log::error!("could not look through what is kept: {error:#}"),
            }
            pending
        });
        self.untold = untold.shared();

        let (store, fs) = (self.store.clone(), self.fs.clone());
        let executor = cx.background_executor().clone();
        self._tidying = cx.background_spawn(async move {
            loop {
                executor.timer(TIDIED_EVERY).await;
                tidy(fs.as_ref(), &store).await;
            }
        });
    }

    pub fn untold(&self) -> Shared<Task<Vec<Kept>>> {
        self.untold.clone()
    }

    fn emit(event: KeptEvent, cx: &mut App) {
        if let Some(this) = Self::global(cx) {
            this.update(cx, |_, cx| cx.emit(event));
        }
    }

    pub fn tell(kept: Kept, cx: &mut App) {
        Self::emit(KeptEvent::Kept(kept), cx)
    }
    pub fn unavailable(cx: &mut App) {
        Self::emit(KeptEvent::Unavailable, cx)
    }
    pub fn tell_asked(note: PathBuf, cx: &mut App) {
        Self::emit(KeptEvent::Asked { note }, cx)
    }
    pub fn tell_not_taken_in(note: PathBuf, error: &Error, cx: &mut App) {
        let error = error.root_cause().to_string();
        Self::emit(KeptEvent::NotTakenIn { note, error }, cx)
    }

    /// A page is to show `new`, the text that its file has now. Before that, what goes from the page
    /// is kept, and so is another version that was asked about, if it is gone by this. If that fails
    /// the page is to stay as it is, and the windows are told.
    pub fn keep_before_reload(
        note: PathBuf,
        page: Rope,
        new: String,
        cx: &App,
    ) -> Task<Result<Vec<Kept>>> {
        let Some((store, fs)) = Self::store(cx).filter(|_| is_note(&note)) else {
            return Task::ready(Ok(Vec::new()));
        };
        let executor = cx.background_executor().clone();
        let keep = cx.background_spawn({
            let note = note.clone();
            async move {
                let (fs, page) = (fs.as_ref(), page.to_string());
                let mut new = new;
                LineEnding::normalize(&mut new);
                if join::is_between_versions(&new) {
                    // What comes of it is the next text, for which this one is given up.
                    store.until_taken_apart().await;
                    executor.timer(TAKEN_APART).await;
                    // Also if nobody has reported that one yet.
                    let file = fs.load_bytes(&note).await.unwrap_or_default();
                    if !join::is_between_versions(&String::from_utf8_lossy(&file)) {
                        return Ok(None);
                    }
                }
                let is_from_here = store.is_from_here(fs, &note, &page, &new).await;
                let gone = store.keep_before(fs, &note, &page, &new, Why::GaveWay);
                let mut kept = Vec::from_iter(gone.await?);
                match store.ask_about(fs, &note, None, &new).await {
                    Ok(asked_about) => kept.extend(asked_about),
                    // It stays noted down, and is looked at again.
                    Err(error) => log::error!("{:?} is not kept yet: {error:#}", note),
                }
                if let Err(error) = store.questions_in(fs, &note, &new).await {
                    log::error!("what is asked about {note:?} is not up to date: {error:#}");
                }
                if let Err(error) = store.take_in(fs, &note, &new).await {
                    log::error!("the text of {note:?} will not be known later: {error:#}");
                }
                Ok(Some((kept, is_from_here)))
            }
        });
        cx.spawn(async move |cx| {
            let (kept, is_from_here) = match keep.await {
                Ok(Some(done)) => done,
                Ok(None) => bail!("{note:?} has another text by now"),
                Err(error) => {
                    cx.update(|cx| Self::tell_not_taken_in(note, &error, cx));
                    return Err(error);
                }
            };
            cx.update(|cx| {
                let this = Self::global(cx)?;
                this.update(cx, |this, _| match is_from_here {
                    true => this.followed_from_here.insert(note),
                    false => this.followed_from_here.remove(&note),
                });
                Some(())
            });
            Ok(kept)
        })
    }

    /// Whether the text that the page of `note` was given last was written in another window of this
    /// program.
    pub fn has_followed_from_here(note: &Path, cx: &App) -> bool {
        Self::global(cx).is_some_and(|this| this.read(cx).followed_from_here.contains(note))
    }

    /// A page carries the home it saw, even when the file watcher reports late.
    pub fn observe<T: 'static>(page: &Entity<T>, name: PathBuf, cx: &mut App) {
        if let Some(this) = Self::global(cx).filter(|_| is_note(&name)) {
            this.update(cx, |this, cx| {
                let (store, fs) = (this.store.clone(), this.fs.clone());
                let moving = this.moving.clone();
                let read = cx.background_spawn(async move {
                    // The history that belongs to this name can still have another one.
                    moving.await;
                    let fs = fs.as_ref();
                    let _lock = store.naming(fs).await.ok()?;
                    store.on_open(fs, &name).await.ok()?.into_iter().next()
                });
                let id = page.entity_id().as_u64();
                if this.pages.insert(id, read.shared()).is_none() {
                    cx.observe_release(page, move |this, _, _| {
                        this.pages.remove(&id);
                    })
                    .detach();
                }
            });
        }
    }

    pub fn moved(moves: impl IntoIterator<Item = Move>, cx: &mut App) {
        if let Some(this) = Self::global(cx) {
            this.update(cx, |this, cx| this.follow(moves, cx));
        }
    }

    pub fn comes_back(name: &Path, cx: &mut App) -> Option<Vec<EntityId>> {
        Self::global(cx)?.update(cx, |this, cx| {
            let (until, pages, from, _) = this.recent.remove(name)?;
            if cx.background_executor().now() >= until {
                return None;
            }
            this.follow([(pages.first().copied(), from, name.into())], cx);
            Some(pages)
        })
    }

    fn follow(&mut self, moves: impl IntoIterator<Item = Move>, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.recent.retain(|_, (until, ..)| *until > now);
        let mut batch = Vec::new();
        let mut leaving = HashMap::default();
        for (page, old, new) in moves {
            if old == new || !is_note(&old) {
                continue;
            }
            let slot = page.and_then(|id| self.pages.get_mut(&id.as_u64()));
            if let Some((_, pages, to, next)) = self.recent.get_mut(&old)
                && *to == new
            {
                pages.extend(page);
                if let Some(slot) = slot {
                    *slot = next.clone();
                }
                continue;
            }
            let (send, read) = futures::channel::oneshot::channel();
            let next = cx.background_spawn(async move { read.await.ok() }).shared();
            let before = slot.map(|t| std::mem::replace(t, next.clone()));
            let until = now + REPLACED_WITHIN;
            let report = (until, Vec::from_iter(page), new.clone(), next);
            self.recent.insert(old.clone(), report);
            leaving.insert(old.clone(), new.clone());
            batch.push((before, old, new, send));
        }
        if batch.is_empty() {
            return;
        }
        let linked = leaving.values().any(|to| leaving.contains_key(to));
        if linked {
            cx.emit(KeptEvent::Swapped(leaving.clone()));
        } else {
            batch.sort_by_key(|(before, ..)| before.is_none());
        }
        let (store, fs) = (self.store.clone(), self.fs.clone());
        let previous = self.moving.clone();
        let moving = cx.spawn(async move |_, cx| {
            previous.await;
            let fs = fs.as_ref();
            let mut sources = Vec::new();
            for (before, old, new, send) in batch {
                let seen = futures::future::OptionFuture::from(before).await.flatten();
                sources.push((seen, old, new, send));
            }
            let moved = async {
                let mut lock = Some(store.naming(fs).await?);
                let homes = store.all_homes(fs).await?;
                for (seen, old, new, send) in sources {
                    // A chain or swap must finish before any of its names can be used again.
                    let _turn = if linked {
                        None
                    } else {
                        Some(match lock.take() {
                            Some(first) => first,
                            None => store.naming(fs).await?,
                        })
                    };
                    let open = seen.is_some();
                    let from = seen.unwrap_or_else(|| Store::at(&homes, &old).remove(0));
                    if from.name != old {
                        send.send(from).ok();
                        continue;
                    }
                    let displace = !leaving.contains_key(&new);
                    let to = Store::at(&homes, &new);
                    if !open && !store.known(fs, &from).await && !store.known(fs, &to[0]).await {
                        continue;
                    }
                    let target = store.with_homes(to);
                    let result = target.bind(fs, Some(&from), &new, displace).await;
                    if result.is_err() {
                        cx.update(Self::unavailable);
                    }
                    let home = store.read_home(fs, from.folder.clone()).await;
                    if home.name != new {
                        send.send(from).ok();
                        continue;
                    }
                    let folder = store.folder_of(&home);
                    send.send(home).ok();
                    cx.update(|cx| {
                        for k in result.into_iter().flatten() {
                            Self::tell(k, cx);
                        }
                        Self::emit(KeptEvent::Renamed { folder, note: new }, cx);
                    });
                }
                anyhow::Ok(())
            }
            .await;
            if moved.is_err() {
                cx.update(Self::unavailable);
            }
        });
        self.moving = moving.shared();
    }

    pub fn for_save(
        &mut self,
        page: u64,
        note: PathBuf,
        new: bool,
        cx: &App,
    ) -> Task<Result<(Store, bool, Vec<Kept>)>> {
        if new {
            self.recent.remove(&note);
        }
        let seen = self.pages.get(&page).cloned();
        // The note that had this name before takes its history along first.
        let moving = new.then(|| self.moving.clone());
        let executor = cx.background_executor().clone();
        let (store, fs) = (self.store.clone(), self.fs.clone());
        cx.background_spawn(async move {
            let fs = fs.as_ref();
            let mut kept = Vec::new();
            let check = async {
                let (seen, _lock) = async {
                    let seen = futures::future::OptionFuture::from(seen.filter(|_| !new)).await;
                    futures::future::OptionFuture::from(moving).await;
                    anyhow::Ok((seen.flatten(), store.naming(fs).await?))
                }
                .with_timeout(Duration::from_secs(1), &executor)
                .await??;
                if new || seen.as_ref().is_some_and(|home| home.name != note) {
                    kept = store.bind(fs, seen.as_ref(), &note, true).await?;
                }
                anyhow::Ok((seen, store.homes(fs, &note).await?))
            }
            .await;
            let Ok((seen, homes)) = check else {
                return Ok(((*store).clone(), false, kept));
            };
            if seen.is_some_and(|home| home.folder != homes[0].folder) {
                bail!("This name belongs to another note. Try again or Save As.");
            }
            Ok((store.with_homes(homes), true, kept))
        })
    }

    /// The marks are taken from the files, so that nobody is told again after a restart.
    pub fn mark_told(&self, kept: Vec<Kept>, cx: &mut Context<Self>) {
        cx.emit(KeptEvent::Told(kept.clone()));
        let (store, fs) = (self.store.clone(), self.fs.clone());
        cx.background_spawn(async move {
            for kept in kept {
                if let Err(error) = store.mark_told(fs.as_ref(), &kept).await {
                    log::error!("{:?} will be told of again: {error:#}", kept.path);
                }
            }
        })
        .detach();
    }
}

/// The note of which `path` is a second file. Sync programs make one when a note was changed on two
/// computers.
pub fn note_of_second_file(path: &Path) -> Option<PathBuf> {
    if !is_note(path) {
        return None;
    }
    let name = path.file_stem()?.to_str()?;
    // Syncthing, and then Dropbox, Nextcloud and their like.
    let note = match name.split_once(".sync-conflict-") {
        Some((note, _)) => note,
        None => {
            let (note, why) = name.strip_suffix(')')?.rsplit_once(" (")?;
            let why = why.to_lowercase();
            (why.contains("conflicted copy") || why.contains("case conflict")).then_some(note)?
        }
    };
    let extension = path.extension()?.to_str()?;
    Some(path.with_file_name(format!("{note}.{extension}")))
}

/// A note, or the file with the names of its formulas.
pub fn is_note(path: &Path) -> bool {
    is_markdown(path)
        || path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("study"))
}

/// Study files need the same protection, but cannot be joined as Markdown paragraphs.
pub fn is_markdown(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["md", "markdown", "qmd"]
            .iter()
            .any(|note| extension.eq_ignore_ascii_case(note))
    })
}
