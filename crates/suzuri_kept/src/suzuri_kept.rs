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
use collections::HashSet;
use fs::Fs;
use futures::{FutureExt as _, future::Shared};
use gpui::{App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global, Task};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
pub use text::LineEnding;
use text::Rope;
use uuid::Uuid;

/// An agent or a sync that is at work all day changes a note again and again.
const TIDIED_EVERY: Duration = Duration::from_secs(60 * 60);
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
}

struct GlobalKeptVersions(Entity<KeptVersions>);

impl Global for GlobalKeptVersions {}

pub enum KeptEvent {
    /// A text was kept that nobody was told of yet.
    Kept(Kept),
    /// A note stays as it is on its page, because what is there could not be kept.
    NotTakenIn { note: PathBuf, error: String },
    /// The student knows of these.
    Told(Vec<Kept>),
    /// A note has another name now, or its old one again ([`Store::note_of`]).
    Renamed,
    /// Something else may be asked about this note now.
    Asked { note: PathBuf },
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

    pub fn tell(kept: Kept, cx: &mut App) {
        if let Some(this) = Self::global(cx) {
            this.update(cx, |_, cx| cx.emit(KeptEvent::Kept(kept)));
        }
    }

    pub fn tell_asked(note: PathBuf, cx: &mut App) {
        if let Some(this) = Self::global(cx) {
            this.update(cx, |_, cx| cx.emit(KeptEvent::Asked { note }));
        }
    }

    pub fn tell_not_taken_in(note: PathBuf, error: &Error, cx: &mut App) {
        let error = error.root_cause().to_string();
        if let Some(this) = Self::global(cx) {
            this.update(cx, |_, cx| cx.emit(KeptEvent::NotTakenIn { note, error }));
        }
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

    /// The page of a note has another name now, as its file has. All that is kept of the note is its
    /// own under that name from now on.
    pub fn renamed(page: EntityId, old: &Path, new: &Path, cx: &mut App) {
        Self::has_name(page, old, new, false, cx);
    }

    /// The same for a page that was saved under another name, as its file was gone. A new file at the
    /// old name is another note.
    pub fn saved_as(page: EntityId, old: &Path, new: &Path, cx: &mut App) {
        Self::has_name(page, old, new, true, cx);
    }

    fn has_name(page: EntityId, old: &Path, new: &Path, is_certain: bool, cx: &mut App) {
        if is_note(old)
            && let Some((store, _)) = Self::store(cx)
            && let Some(turn) = store.renamed(page.as_u64(), old, new, is_certain)
        {
            Self::settle(turn, cx);
        }
    }

    /// A new file has come to `path`. If a note had this name until a moment ago, that is still the
    /// note, as a sync program can put a file aside and lay another in its place. Gives the
    /// name in between, which its page has.
    pub fn comes_back(path: &Path, cx: &mut App) -> Option<PathBuf> {
        let (name, turn) = Self::store(cx)?.0.comes_back(path)?;
        Self::settle(turn, cx);
        Some(name)
    }

    fn settle(turn: Uuid, cx: &mut App) {
        let Some((this, (store, fs))) = Self::global(cx).zip(Self::store(cx)) else {
            return;
        };
        this.update(cx, |_, cx| cx.emit(KeptEvent::Renamed));
        cx.spawn(async move |cx| {
            if let Err(error) = store.write_down_renamings(fs.as_ref()).await {
                log::error!("the next start will not know of a new name: {error:#}");
            }
            cx.background_executor().timer(names::SOON).await;
            let left = async {
                let Some(note) = store.settle(fs.as_ref(), turn).await? else {
                    return Ok(Vec::new());
                };
                store.take_over(fs.as_ref(), &note).await
            };
            match left.await {
                Ok(kept) => cx.update(|cx| {
                    for kept in kept {
                        Self::tell(kept, cx);
                    }
                }),
                Err(error) => log::error!("a new name is not certain yet: {error:#}"),
            }
        })
        .detach();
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
