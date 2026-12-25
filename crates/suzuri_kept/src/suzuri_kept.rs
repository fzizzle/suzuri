//! Sees to it that nothing written in a note is lost when another version of it comes along.
//!
//! A note is saved by giving its file a new text in one go ([`save`]), and what was in the file
//! until then is looked at. A text that has to give way to another one is kept first ([`Store`]),
//! as an ordinary file that can be found without Suzuri too.

pub mod join;
mod left_behind;
mod save;
mod store;
#[cfg(test)]
mod tests;

pub use left_behind::clean_up;
pub use save::{Expected, Format, IS_GONE, NewText, Saved, save};
pub use store::{Kept, Store, Why};

use fs::Fs;
use futures::{FutureExt as _, future::Shared};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Tells every window what was kept.
pub struct KeptVersions {
    store: Arc<Store>,
    /// What nobody was told of when the program ended.
    untold: Shared<Task<Vec<Kept>>>,
}

struct GlobalKeptVersions(Entity<KeptVersions>);

impl Global for GlobalKeptVersions {}

pub enum KeptEvent {
    /// A text was kept that nobody was told of yet.
    Kept(Kept),
    /// The student knows of what was kept of this note.
    Told(PathBuf),
}

impl EventEmitter<KeptEvent> for KeptVersions {}

impl KeptVersions {
    /// Before this is called, notes are saved as other files are.
    pub fn init(folder: PathBuf, cx: &mut App) {
        let store = Arc::new(Store::new(folder));
        let untold = Task::ready(Vec::new()).shared();
        let this = cx.new(|_| Self { store, untold });
        cx.set_global(GlobalKeptVersions(this));
    }

    pub fn global(cx: &App) -> Option<Entity<Self>> {
        Some(cx.try_global::<GlobalKeptVersions>()?.0.clone())
    }

    pub fn store(cx: &App) -> Option<Arc<Store>> {
        Some(Self::global(cx)?.read(cx).store.clone())
    }

    /// Looks for what was left when the program ended. Called once at the start.
    pub fn clean_up(&mut self, fs: Arc<dyn Fs>, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let untold = cx.background_spawn(async move {
            if let Err(error) = clean_up(fs.as_ref(), &store).await {
                log::error!("could not look for what was left behind: {error:#}");
            }
            store.all_untold(fs.as_ref()).await.unwrap_or_else(|error| {
                log::error!("could not look through what is kept: {error:#}");
                Vec::new()
            })
        });
        self.untold = untold.shared();
    }

    pub fn untold(&self) -> Shared<Task<Vec<Kept>>> {
        self.untold.clone()
    }

    pub fn tell(kept: Kept, cx: &mut App) {
        if let Some(this) = Self::global(cx) {
            this.update(cx, |_, cx| cx.emit(KeptEvent::Kept(kept)));
        }
    }

    /// The marks are taken from the files, so that nobody is told again after a restart.
    pub fn mark_told(&self, fs: Arc<dyn Fs>, kept: Vec<Kept>, cx: &mut Context<Self>) {
        let Some(note) = kept.first().map(|kept| kept.note.clone()) else {
            return;
        };
        cx.emit(KeptEvent::Told(note));
        let store = self.store.clone();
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

/// A note, or the file with the names of its formulas.
pub fn is_note(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["md", "markdown", "study"]
            .iter()
            .any(|note| extension.eq_ignore_ascii_case(note))
    })
}
