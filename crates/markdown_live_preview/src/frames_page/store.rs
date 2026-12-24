//! The diagrams that are being shown. A page is read in the background when it
//! is first asked for, once for everyone who shows it, read again when its file
//! changes, and let go of when nobody has shown it for a while.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use collections::HashMap;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{App, AppContext as _, AsyncApp, Context, Entity, Global, Task, WeakEntity};
use project::{FS_WATCH_LATENCY, Fs};

use super::{
    diagram::{Canvas, Diagram},
    reading::{MAX_BYTES, Unusable, read_diagram},
};

/// Enough to scroll away and back without a page being read again.
const KEPT_UNSEEN: Duration = Duration::from_secs(30);
/// A file caught halfway through being written is whole after this.
const SECOND_LOOK: Duration = Duration::from_millis(500);

/// Before reading the pages of a note that are not in sight: enough for the note
/// to be drawn, and for those in sight to be read by whoever shows them.
const BEFORE_LOOKING_AHEAD: Duration = Duration::from_millis(200);

#[derive(Clone, Debug)]
pub(crate) enum DiagramState {
    Reading,
    Ready(Arc<Diagram>),
    /// See [`super::reading::Unusable`] for the reasons.
    Unusable,
}

/// What is remembered of a page after it was let go of, to give it its height
/// before it is read again. Observe the store to hear of new ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PageShape {
    Diagram { canvas: Canvas, has_slider: bool },
    Unusable,
}

impl PageShape {
    fn of(page: &Result<Diagram, Unusable>) -> Self {
        match page {
            Ok(diagram) => Self::Diagram {
                canvas: diagram.canvas,
                has_slider: diagram.setting_count() > 1,
            },
            Err(_) => Self::Unusable,
        }
    }
}

/// A page that is being shown. Observe it to hear when its state changes.
pub(crate) struct DiagramPage {
    state: DiagramState,
}

impl DiagramPage {
    pub(crate) fn state(&self) -> &DiagramState {
        &self.state
    }
}

/// Keeps a page for as long as it is shown. To be dropped when the page is out
/// of sight.
pub(crate) struct ShownPage {
    page: Entity<DiagramPage>,
    path: PathBuf,
    unseen: mpsc::UnboundedSender<PathBuf>,
}

impl ShownPage {
    pub(crate) fn page(&self) -> &Entity<DiagramPage> {
        &self.page
    }
}

impl Drop for ShownPage {
    fn drop(&mut self) {
        // It fails only once the store itself is gone, and with it the page.
        self.unseen.unbounded_send(self.path.clone()).ok();
    }
}

struct Kept {
    page: Entity<DiagramPage>,
    shown_count: usize,
    /// Lets go of the page when its time is up.
    leaving: Option<Task<()>>,
    _reading: Task<()>,
}

pub(crate) struct DiagramStore {
    fs: Arc<dyn Fs>,
    kept: HashMap<PathBuf, Kept>,
    shapes: HashMap<PathBuf, PageShape>,
    /// The pages whose shape is wanted before they are in sight.
    awaited_shapes: VecDeque<PathBuf>,
    is_looking_ahead: bool,
    unseen: mpsc::UnboundedSender<PathBuf>,
    _unseen: Task<()>,
}

struct GlobalDiagramStore(Entity<DiagramStore>);

impl Global for GlobalDiagramStore {}

impl DiagramStore {
    /// The one that every note in the app shares.
    pub(crate) fn global(fs: &Arc<dyn Fs>, cx: &mut App) -> Entity<Self> {
        if let Some(store) = cx.try_global::<GlobalDiagramStore>() {
            return store.0.clone();
        }
        let store = Self::new(fs.clone(), cx);
        cx.set_global(GlobalDiagramStore(store.clone()));
        store
    }

    pub(crate) fn new(fs: Arc<dyn Fs>, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            let (unseen, mut paths) = mpsc::unbounded();
            Self {
                fs,
                kept: HashMap::default(),
                shapes: HashMap::default(),
                awaited_shapes: VecDeque::new(),
                is_looking_ahead: false,
                unseen,
                _unseen: cx.spawn(async move |this: WeakEntity<Self>, cx| {
                    while let Some(path) = paths.next().await {
                        if this.update(cx, |this, cx| this.hide(path, cx)).is_err() {
                            return;
                        }
                    }
                }),
            }
        })
    }

    pub(crate) fn show(&mut self, path: &Path, cx: &mut Context<Self>) -> ShownPage {
        let fs = self.fs.clone();
        let kept = self.kept.entry(path.to_path_buf()).or_insert_with(|| {
            let page = cx.new(|_| DiagramPage {
                state: DiagramState::Reading,
            });
            let reading = cx.spawn({
                let page = page.downgrade();
                let path = path.to_path_buf();
                async move |store, cx| follow(store, page, fs, path, cx).await
            });
            Kept {
                page,
                shown_count: 0,
                leaving: None,
                _reading: reading,
            }
        });
        kept.shown_count += 1;
        kept.leaving = None;
        ShownPage {
            page: kept.page.clone(),
            path: path.to_path_buf(),
            unseen: self.unseen.clone(),
        }
    }

    /// What the page looked like when it was last read.
    pub(crate) fn shape(&self, path: &Path) -> Option<PageShape> {
        self.shapes.get(path).copied()
    }

    /// Reads a page that is not in sight only to remember its shape. One page
    /// after the other, and none that somebody has read by then. Tells the
    /// observers in any case.
    pub(crate) fn find_shape(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.awaited_shapes.iter().any(|awaited| awaited == path) {
            self.awaited_shapes.push_back(path.to_path_buf());
        }
        if std::mem::replace(&mut self.is_looking_ahead, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BEFORE_LOOKING_AHEAD).await;
            while let Ok(Some((path, fs))) = this.update(cx, Self::next_awaited) {
                let shape = cx
                    .background_spawn({
                        let path = path.clone();
                        async move { PageShape::of(&read_file(fs, path).await) }
                    })
                    .await;
                let remembered = this.update(cx, |this, cx| {
                    this.shapes.entry(path).or_insert(shape);
                    cx.notify();
                });
                if remembered.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn next_awaited(&mut self, cx: &mut Context<Self>) -> Option<(PathBuf, Arc<dyn Fs>)> {
        while let Some(path) = self.awaited_shapes.pop_front() {
            if !self.shapes.contains_key(&path) {
                return Some((path, self.fs.clone()));
            }
        }
        self.is_looking_ahead = false;
        cx.notify();
        None
    }

    fn remember_shape(&mut self, path: &Path, shape: PageShape, cx: &mut Context<Self>) {
        if self.shapes.insert(path.to_path_buf(), shape) != Some(shape) {
            cx.notify();
        }
    }

    pub(crate) fn fs(&self) -> &Arc<dyn Fs> {
        &self.fs
    }

    fn hide(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(kept) = self.kept.get_mut(&path) else {
            return;
        };
        kept.shown_count = kept.shown_count.saturating_sub(1);
        if kept.shown_count > 0 {
            return;
        }
        kept.leaving = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            cx.background_executor().timer(KEPT_UNSEEN).await;
            this.update(cx, |this, _| this.kept.remove(&path)).ok();
        }));
    }

    #[cfg(test)]
    pub(crate) fn kept_count(&self) -> usize {
        self.kept.len()
    }
}

/// Reads the page, and again after every change to its file.
async fn follow(
    store: WeakEntity<DiagramStore>,
    page: WeakEntity<DiagramPage>,
    fs: Arc<dyn Fs>,
    path: PathBuf,
    cx: &mut AsyncApp,
) {
    loop {
        // Anew after each change: the file may have been replaced, and the old
        // one is what was being watched. Before it is read, so that no change
        // is missed.
        let (mut events, _watcher) = cx
            .background_spawn({
                let fs = fs.clone();
                let path = path.clone();
                async move { fs.watch(&path, FS_WATCH_LATENCY).await }
            })
            .await;
        let mut read = cx
            .background_spawn(read_file(fs.clone(), path.clone()))
            .await;
        let Ok(was_ready) =
            page.read_with(cx, |page, _| matches!(page.state, DiagramState::Ready(_)))
        else {
            return;
        };
        if read.is_err() && was_ready {
            cx.background_executor().timer(SECOND_LOOK).await;
            read = cx
                .background_spawn(read_file(fs.clone(), path.clone()))
                .await;
        }
        let shape = PageShape::of(&read);
        let remembered = store.update(cx, |store, cx| store.remember_shape(&path, shape, cx));
        if remembered.is_err() {
            return;
        }
        let updated = page.update(cx, |page, cx| {
            page.state = match read {
                Ok(diagram) => DiagramState::Ready(Arc::new(diagram)),
                Err(reason) => {
                    if reason != Unusable::NoFrames {
                        log::warn!("{}: {reason}", path.display());
                    }
                    DiagramState::Unusable
                }
            };
            cx.notify();
        });
        if updated.is_err() || events.next().await.is_none() {
            return;
        }
    }
}

async fn read_file(fs: Arc<dyn Fs>, path: PathBuf) -> Result<Diagram, Unusable> {
    read_diagram(&load_page(&fs, &path).await?)
}

/// The bytes of a page, if they are not too many.
pub(super) async fn load_page(fs: &Arc<dyn Fs>, path: &Path) -> Result<Vec<u8>, Unusable> {
    let unreadable = |error: anyhow::Error| Unusable::Unreadable(format!("{error:#}").into());
    let metadata = fs
        .metadata(path)
        .await
        .map_err(unreadable)?
        .ok_or_else(|| Unusable::Unreadable("it is not there".into()))?;
    if metadata.is_dir || metadata.is_fifo {
        return Err(Unusable::Unreadable("it is not a file".into()));
    }
    if metadata.len > MAX_BYTES as u64 {
        return Err(Unusable::TooLarge);
    }
    fs.load_bytes(path).await.map_err(unreadable)
}

#[cfg(test)]
pub(crate) fn has_store(cx: &App) -> bool {
    cx.has_global::<GlobalDiagramStore>()
}

#[cfg(test)]
pub(crate) fn kept_pages(cx: &App) -> usize {
    cx.try_global::<GlobalDiagramStore>()
        .map_or(0, |store| store.0.read(cx).kept_count())
}
