//! Pages of PDF files in a note: `![[sheet.pdf#page=3]]` draws the page, and a
//! link to `sheet.pdf#page=3` opens the file there.
//!
//! A note can embed dozens of pages, and each one drawn is many megabytes. So
//! a page is only drawn once its block is, one at a time in the background,
//! and few pages are kept once they are off the screen.
//!
//! `![[sheet.pdf]]` names all of a file. It shows one page, and the line under it, or the arrows
//! while reading, lead to the others. The note does not say which page that is: it begins at the
//! first one when it is opened again.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::Context as _;
use collections::HashMap;
use editor::{
    Editor,
    display_map::{BlockContext, RenderBlock},
};
use futures::StreamExt as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, AsyncWindowContext, Context, Entity,
    MouseButton, RenderImage, Size, Task, WeakEntity, Window,
};
use multi_buffer::Anchor;
use pdf_viewer::{NoSuchPage, PageImage, PdfPageTarget, lamp_pictures};
use project::{FS_WATCH_LATENCY, Fs, PathChange, UpdatedEntriesSet, Worktree};
use ui::prelude::*;
use workspace::{ItemHandle, Workspace};

use super::{
    BlockRenderKind, LivePreviewAddon,
    column::TextRoom,
    note_editor,
    note_files::{self, Lookup, OpenIn},
    page, reading, reveal_source_on_mouse_down,
};

/// Close to the size A4 has on paper, so that a page can be read without
/// filling a wide window.
const DEFAULT_PAGE_WIDTH: f32 = 800.;
const MAX_PIXEL_WIDTH: f32 = 2000.;
const A4_ASPECT: f32 = 297. / 210.;
/// Enough to scroll back a page or two without waiting for it.
const MAX_OFF_SCREEN_BYTES: usize = 32 * 1024 * 1024;
/// How long the width or the file must stay the same before a page that
/// already has a picture is drawn again.
const REDRAW_DELAY: Duration = Duration::from_millis(200);

/// Splits what a link names into a PDF file and a page, counted from 0:
/// `a.pdf#page=3&width=2` is page 2 of `a.pdf`. `None` if it is not a PDF.
pub(crate) fn pdf_target(target: &str) -> Option<(&str, usize)> {
    let (file, page_index, _) = pdf_embed_target(target)?;
    Some((file, page_index))
}

/// Like [`pdf_target`], and also reports whether the embed named the whole file
/// (no `#page=` parameter) rather than a single page.
pub(crate) fn pdf_embed_target(target: &str) -> Option<(&str, usize, bool)> {
    let target = target.split_once('|').map_or(target, |(target, _)| target);
    let (file, fragment) = target.split_once('#').unwrap_or((target, ""));
    let file = file.trim();
    if !pdf_viewer::is_pdf_path(Path::new(file)) {
        return None;
    }
    let explicit_page = fragment
        .split('&')
        .find_map(|parameter| parameter.trim().strip_prefix("page="));
    let page_number = explicit_page
        .and_then(|number| number.parse::<usize>().ok())
        .unwrap_or(1);
    Some((file, page_number.saturating_sub(1), explicit_page.is_none()))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PageKey {
    path: PathBuf,
    index: usize,
}

/// A page whose file was found, as one of a note's blocks shows it.
#[derive(Clone)]
pub(crate) struct PageBlock {
    page: PageKey,
    whole_file: bool,
    display_width: Option<f32>,
    indent_columns: u32,
}

impl PageBlock {
    pub(crate) fn new(
        kind: &BlockRenderKind,
        file: Option<&Lookup>,
        indent_columns: u32,
    ) -> Option<Self> {
        let BlockRenderKind::PdfPage {
            page_index,
            whole_file,
            display_width,
            ..
        } = kind
        else {
            return None;
        };
        let Some(Lookup::Found(path)) = file else {
            return None;
        };
        Some(Self {
            page: PageKey {
                path: path.clone(),
                index: *page_index,
            },
            whole_file: *whole_file,
            display_width: *display_width,
            indent_columns,
        })
    }
}

/// What the height of an editor's pages depends on, in pixels.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TextMetrics {
    pub(crate) text_width: f32,
    pub(crate) em_width: f32,
    pub(crate) line_height: f32,
}

impl TextMetrics {
    pub(crate) fn of(editor: &WeakEntity<Editor>, block_cx: &BlockContext) -> Self {
        Self {
            text_width: f32::from(TextRoom::of(editor, 0, block_cx).width),
            em_width: f32::from(block_cx.em_width),
            line_height: f32::from(block_cx.line_height),
        }
    }
}

/// For an editor that has not been drawn yet. Its blocks are given their real
/// height right after its first frame.
pub(crate) const UNKNOWN_METRICS: TextMetrics = TextMetrics {
    text_width: DEFAULT_PAGE_WIDTH,
    em_width: 0.,
    line_height: 24.,
};

struct Page {
    /// Height over width.
    aspect: Option<f32>,
    picture: Option<Picture>,
    /// What to say instead of drawing the page.
    problem: Option<SharedString>,
    /// The file has changed since it was last read, or was never read.
    outdated: bool,
    last_frame: usize,
}

struct Picture {
    image: Arc<RenderImage>,
    /// The width asked for, which a page too tall to draw at it falls short of.
    pixel_width: u32,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            aspect: None,
            picture: None,
            problem: None,
            outdated: true,
            last_frame: 0,
        }
    }
}

impl Page {
    fn needs_drawing(&self, pixel_width: u32) -> bool {
        self.outdated
            || self.problem.is_none()
                && self
                    .picture
                    .as_ref()
                    .is_none_or(|picture| picture.pixel_width != pixel_width)
    }
}

/// Which page a whole PDF shows, once its pages were turned.
#[derive(Default)]
struct Turned {
    shown: usize,
    next: Option<NextPage>,
}

/// The page that comes in the place of the shown one as soon as it is drawn, so that there is
/// never an empty one.
struct NextPage {
    index: usize,
    /// Where the pages were turned.
    note: WeakEntity<Editor>,
    window: AnyWindowHandle,
}

/// The pages a note shows. The editors that draw its callouts and embedded
/// notes share it.
#[derive(Default)]
pub(crate) struct PageStore {
    pages: HashMap<PageKey, Page>,
    /// The aspect of the last page drawn from each file, which its other pages
    /// most likely have too.
    aspects: HashMap<PathBuf, f32>,
    /// The number of pages last seen in each PDF file.
    page_counts: HashMap<PathBuf, usize>,
    /// The same file twice in a note shows the same page.
    turned: HashMap<PathBuf, Turned>,
    /// The pages the current frame has asked for so far, and how many pixels
    /// wide.
    asked: Vec<(PageKey, u32)>,
    /// The same for the last complete frame, from top to bottom.
    on_screen: Vec<(PageKey, u32)>,
    frame: usize,
    drawing: Option<Task<()>>,
    editors: HashMap<WeakEntity<Editor>, TextMetrics>,
    /// The editors whose metrics the current frame found to have changed, and
    /// what they were before it.
    remeasured: HashMap<WeakEntity<Editor>, Option<TextMetrics>>,
    fs: Option<Arc<dyn Fs>>,
    /// One for each file with a page that has been on the screen.
    watches: HashMap<PathBuf, Task<()>>,
}

impl PageStore {
    pub(crate) fn new(fs: Option<Arc<dyn Fs>>, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            // An image keeps its place in the window's textures until it is
            // dropped explicitly.
            cx.on_release(|store: &mut Self, cx| {
                for picture in store
                    .pages
                    .values_mut()
                    .filter_map(|page| page.picture.take())
                {
                    cx.drop_image(picture.image, None);
                }
            })
            .detach();
            Self {
                fs,
                ..Self::default()
            }
        })
    }

    /// The height to give a page's block, or that of the line of text that
    /// stands in for a page that cannot be drawn.
    pub(crate) fn rows(&self, editor: &WeakEntity<Editor>, block: Option<&PageBlock>) -> u32 {
        let Some(block) = block else {
            return 1;
        };
        let has_problem = self
            .pages
            .get(&self.shown(block))
            .is_some_and(|page| page.problem.is_some());
        if has_problem {
            return 1;
        }
        let line_height = self.metrics(editor).line_height;
        let height = f32::from(self.page_size(editor, block).height);
        let page_rows = ((height / line_height).ceil() as u32).max(1);
        page_rows + u32::from(self.page_note(block).is_some())
    }

    /// The page that a block shows now.
    fn shown(&self, block: &PageBlock) -> PageKey {
        let turned = self
            .turned
            .get(&block.page.path)
            .filter(|_| block.whole_file);
        PageKey {
            path: block.page.path.clone(),
            index: turned.map_or(block.page.index, |turned| turned.shown),
        }
    }

    /// The number of the shown page and how many there are, for the quiet line under a whole PDF
    /// that has more than one page. It takes a row of the note.
    fn page_note(&self, block: &PageBlock) -> Option<(usize, usize)> {
        if !block.whole_file {
            return None;
        }
        let page_count = *self.page_counts.get(&block.page.path)?;
        (page_count > 1).then(|| (self.shown(block).index + 1, page_count))
    }

    fn set_page_count(&mut self, path: &Path, page_count: usize) {
        self.page_counts.insert(path.to_path_buf(), page_count);
        if let Some(turned) = self.turned.get_mut(path) {
            let last = page_count.saturating_sub(1);
            turned.shown = turned.shown.min(last);
            turned.next.take_if(|next| next.index > last);
        }
    }

    /// Asks for the page after or before the one that is shown, or that is on its way.
    fn turn(&mut self, path: &Path, forward: bool, note: WeakEntity<Editor>, window: &Window) {
        let Some(page_count) = self.page_counts.get(path) else {
            return;
        };
        let last = page_count.saturating_sub(1);
        let turned = self.turned.entry(path.to_path_buf()).or_default();
        let from = turned.next.as_ref().map_or(turned.shown, |next| next.index);
        let index = if forward {
            (from + 1).min(last)
        } else {
            from.saturating_sub(1)
        };
        turned.next = (index != turned.shown).then(|| NextPage {
            index,
            note,
            window: window.window_handle(),
        });
    }

    /// Shows the pages that were asked for and are drawn by now. In the place of one that can not
    /// be drawn, the page that is there stays.
    fn show_next_pages(&mut self) -> Vec<(PathBuf, NextPage)> {
        let mut shown = Vec::new();
        for (path, turned) in &mut self.turned {
            let next = turned.next.take_if(|next| {
                let key = PageKey {
                    path: path.clone(),
                    index: next.index,
                };
                // What was wrong with it before the file changed does not count.
                self.pages.get(&key).is_some_and(|page| {
                    page.picture.is_some() || page.problem.is_some() && !page.outdated
                })
            });
            let Some(next) = next else {
                continue;
            };
            let key = PageKey {
                path: path.clone(),
                index: next.index,
            };
            if self
                .pages
                .get(&key)
                .is_some_and(|page| page.problem.is_none())
            {
                turned.shown = next.index;
                shown.push((key.path, next));
            }
        }
        shown
    }

    fn metrics(&self, editor: &WeakEntity<Editor>) -> TextMetrics {
        self.editors.get(editor).copied().unwrap_or(UNKNOWN_METRICS)
    }

    fn page_size(&self, editor: &WeakEntity<Editor>, block: &PageBlock) -> Size<Pixels> {
        let metrics = self.metrics(editor);
        let available = metrics.text_width - metrics.em_width * block.indent_columns as f32;
        let width = block
            .display_width
            .unwrap_or(DEFAULT_PAGE_WIDTH)
            .min(available)
            .round()
            .max(1.);
        let aspect = self
            .pages
            .get(&self.shown(block))
            .and_then(|page| page.aspect)
            .or_else(|| self.aspects.get(&block.page.path).copied())
            .unwrap_or(A4_ASPECT);
        gpui::size(px(width), px((width * aspect).round().max(1.)))
    }

    /// Notes that a page is part of the current frame, to be drawn after it.
    fn ask(
        &mut self,
        editor: &WeakEntity<Editor>,
        metrics: TextMetrics,
        block: &PageBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Size<Pixels> {
        let previous = self.editors.insert(editor.clone(), metrics);
        if previous != Some(metrics) {
            self.remeasured.entry(editor.clone()).or_insert(previous);
        }
        let size = self.page_size(editor, block);
        let pixel_width = (f32::from(size.width) * window.scale_factor())
            .ceil()
            .min(MAX_PIXEL_WIDTH) as u32;
        if self.asked.is_empty() {
            // A frame may lay the same block out more than once.
            let store = cx.weak_entity();
            window.defer(cx, move |window, cx| finish_frame(&store, window, cx));
        }
        // A page shown twice is drawn once, for the larger of the two.
        let shown = self.shown(block);
        let next = self
            .turned
            .get(&shown.path)
            .filter(|_| block.whole_file)
            .and_then(|turned| turned.next.as_ref())
            .map(|next| PageKey {
                path: shown.path.clone(),
                index: next.index,
            });
        for wanted in std::iter::once(shown).chain(next) {
            match self.asked.iter_mut().find(|(page, _)| *page == wanted) {
                Some((_, asked_width)) => *asked_width = pixel_width.max(*asked_width),
                None => self.asked.push((wanted, pixel_width)),
            }
        }
        size
    }

    /// Has the pages on the screen drawn again whenever their file changes. The
    /// project does not say so for a file next to a note opened on its own, nor
    /// for one in a folder that git ignores.
    fn watch_files(&mut self, cx: &mut Context<Self>) {
        let Some(fs) = &self.fs else {
            return;
        };
        for (PageKey { path, .. }, _) in &self.on_screen {
            if self.watches.contains_key(path) {
                continue;
            }
            let watch = cx.spawn({
                let fs = fs.clone();
                let path = path.clone();
                async move |this, cx| {
                    let mut has_changed = false;
                    loop {
                        // Anew after each change: the file may have been
                        // replaced, and the old one is what was being watched.
                        let (mut events, _watcher) = cx
                            .background_spawn({
                                let fs = fs.clone();
                                let path = path.clone();
                                async move { fs.watch(&path, FS_WATCH_LATENCY).await }
                            })
                            .await;
                        if has_changed {
                            let Ok(editors) = this.update(cx, |this, _| this.mark_outdated(&path))
                            else {
                                return;
                            };
                            for editor in editors {
                                editor.update(cx, |_, cx| cx.notify()).ok();
                            }
                        }
                        if events.next().await.is_none() {
                            return;
                        }
                        has_changed = true;
                    }
                }
            });
            self.watches.insert(path.clone(), watch);
        }
    }

    /// Returns the editors to draw for the pages of `path` to be drawn again.
    fn mark_outdated(&mut self, path: &Path) -> Vec<WeakEntity<Editor>> {
        for (key, page) in &mut self.pages {
            page.outdated |= key.path == path;
        }
        self.editors.keys().cloned().collect()
    }

    fn draw_next(&mut self, cx: &mut Context<Self>) {
        if self.drawing.is_some() {
            return;
        }
        let waiting = || {
            self.on_screen.iter().filter_map(|(key, pixel_width)| {
                let page = self.pages.get(key)?;
                page.needs_drawing(*pixel_width)
                    .then(|| (key, *pixel_width, page.picture.is_some()))
            })
        };
        let Some((key, pixel_width, has_picture)) = waiting()
            .find(|(.., has_picture)| !has_picture)
            .or_else(|| waiting().next())
        else {
            return;
        };
        let key = key.clone();
        self.drawing = Some(cx.spawn(async move |this, cx| {
            if has_picture {
                cx.background_executor().timer(REDRAW_DELAY).await;
            }
            let begins = this.update(cx, |this, cx| this.begin(&key, pixel_width, cx));
            if !begins.unwrap_or(false) {
                return;
            }
            let drawn = cx
                .background_spawn({
                    let key = key.clone();
                    async move {
                        let pdf = std::fs::read(&key.path)
                            .with_context(|| format!("failed to read {}", key.path.display()))?;
                        pdf_viewer::render_page_image(&pdf, key.index, pixel_width)
                    }
                })
                .await;
            if let Some(store) = this.upgrade() {
                cx.update(|cx| finish_page(&store, key, pixel_width, drawn, cx));
            }
        }));
    }

    /// Whether the page is still wanted at this width. If not, whatever is
    /// wanted now is drawn instead.
    fn begin(&mut self, key: &PageKey, pixel_width: u32, cx: &mut Context<Self>) -> bool {
        let is_wanted = self
            .on_screen
            .iter()
            .any(|(page, wanted_width)| page == key && *wanted_width == pixel_width);
        match self.pages.get_mut(key) {
            Some(page) if is_wanted => {
                page.outdated = false;
                true
            }
            _ => {
                self.drawing = None;
                self.draw_next(cx);
                false
            }
        }
    }

    /// Stores what came of drawing a page, and returns the image it replaces.
    fn place(
        &mut self,
        key: PageKey,
        pixel_width: u32,
        drawn: anyhow::Result<PageImage>,
    ) -> Option<Arc<RenderImage>> {
        let page = self.pages.entry(key.clone()).or_default();
        let error = match drawn {
            Ok(drawn) => {
                let aspect = drawn.height / drawn.width;
                page.aspect = Some(aspect);
                page.problem = None;
                let replaced = page.picture.replace(Picture {
                    image: drawn.image,
                    pixel_width,
                });
                self.set_page_count(&key.path, drawn.page_count);
                self.aspects.insert(key.path, aspect);
                return replaced.map(|picture| picture.image);
            }
            Err(error) => error,
        };

        let name = key
            .path
            .file_name()
            .unwrap_or(key.path.as_os_str())
            .to_string_lossy();
        if let Some(NoSuchPage { page_count, .. }) = error.downcast_ref() {
            let pages = if *page_count == 1 { "page" } else { "pages" };
            let page_number = key.index + 1;
            page.problem =
                Some(format!("{name} has {page_count} {pages}, no page {page_number}").into());
            let replaced = page.picture.take().map(|picture| picture.image);
            self.set_page_count(&key.path, *page_count);
            return replaced;
        }
        log::warn!("could not draw a page: {error:#}");
        match &mut page.picture {
            // Most likely the file was caught halfway through being written.
            // The rest of it arrives as another change.
            Some(picture) => picture.pixel_width = pixel_width,
            None => page.problem = Some(format!("{name} could not be drawn").into()),
        }
        None
    }

    /// Takes the pictures that have been off the screen for longest, down to
    /// what is worth keeping.
    fn take_unused_images(&mut self) -> Vec<Arc<RenderImage>> {
        let on_screen = &self.on_screen;
        let mut off_screen = self
            .pages
            .iter_mut()
            .filter(|(key, page)| {
                page.picture.is_some() && !on_screen.iter().any(|(shown, _)| shown == *key)
            })
            .map(|(_, page)| page)
            .collect::<Vec<_>>();
        off_screen.sort_by_key(|page| std::cmp::Reverse(page.last_frame));
        let mut kept_bytes = 0;
        off_screen
            .into_iter()
            .filter_map(|page| {
                kept_bytes += image_bytes(&page.picture.as_ref()?.image);
                if kept_bytes <= MAX_OFF_SCREEN_BYTES {
                    return None;
                }
                page.picture.take().map(|picture| picture.image)
            })
            .collect()
    }
}

fn image_bytes(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

/// Runs once every block of a frame has been laid out.
fn finish_frame(store: &WeakEntity<PageStore>, window: &mut Window, cx: &mut App) {
    let Some(store) = store.upgrade() else {
        return;
    };
    let (remeasured, unused_images) = store.update(cx, |store, cx| {
        store.on_screen = std::mem::take(&mut store.asked);
        store.frame += 1;
        for (key, _) in &store.on_screen {
            store.pages.entry(key.clone()).or_default().last_frame = store.frame;
        }
        store.editors.retain(|editor, _| editor.upgrade().is_some());
        store.watch_files(cx);
        store.draw_next(cx);
        // An editor that settles on the metrics it had, after trying others,
        // must not be drawn again for it: the next frame would do the same.
        let remeasured = std::mem::take(&mut store.remeasured)
            .into_iter()
            .filter(|(editor, previous)| store.editors.get(editor) != previous.as_ref())
            .map(|(editor, _)| editor)
            .collect::<Vec<_>>();
        (remeasured, store.take_unused_images())
    });
    for image in unused_images {
        cx.drop_image(image, Some(window));
    }
    resize_blocks(remeasured, cx);
}

fn finish_page(
    store: &Entity<PageStore>,
    key: PageKey,
    pixel_width: u32,
    drawn: anyhow::Result<PageImage>,
    cx: &mut App,
) {
    let (images, editors) = store.update(cx, |store, cx| {
        store.drawing = None;
        let mut images = store.take_unused_images();
        images.extend(store.place(key, pixel_width, drawn));
        store.draw_next(cx);
        (images, store.editors.keys().cloned().collect::<Vec<_>>())
    });
    for image in images {
        cx.drop_image(image, None);
    }
    show_next_pages(store, cx);
    resize_blocks(editors, cx);
}

/// Turns the pages of a whole PDF. `note` is the editor of the note it is in.
fn turn_page(
    store: Entity<PageStore>,
    path: PathBuf,
    forward: bool,
    note: WeakEntity<Editor>,
    window: &mut Window,
    cx: &mut App,
) {
    // The editor can be in an update, as with a key.
    window.defer(cx, move |window, cx| {
        store.update(cx, |store, _| store.turn(&path, forward, note, window));
        show_next_pages(&store, cx);
        // Those that are not drawn yet are asked for by the next frame.
        let editors = store.read(cx).editors.keys().cloned().collect::<Vec<_>>();
        resize_blocks(editors, cx);
    });
}

/// Has the page that the arrows turn while reading go on, if there is one in sight.
pub(crate) fn turn_page_in_sight(
    editor: &mut Editor,
    forward: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let store = addon.pdf_pages.clone();
    let path = page::Page::of(cx.entity_id(), editor, cx).and_then(|page| {
        let store = store.read(cx);
        page.pdfs_in_sight()
            .into_iter()
            .filter(|pdf| {
                store
                    .page_counts
                    .get(&pdf.path)
                    .is_some_and(|count| *count > 1)
            })
            .max_by_key(|pdf| pdf.visible_height)
            .map(|pdf| pdf.path)
    });
    if let Some(path) = path {
        turn_page(store, path, forward, cx.weak_entity(), window, cx);
    }
}

fn show_next_pages(store: &Entity<PageStore>, cx: &mut App) {
    for (path, next) in store.update(cx, |store, _| store.show_next_pages()) {
        // The window can be in an update, and the blocks do not have their new height yet.
        cx.defer(move |cx| {
            next.window
                .update(cx, |_, window, cx| {
                    next.note
                        .update(cx, |note, cx| show_top(note, &path, window, cx))
                        .ok();
                })
                .ok();
        });
    }
}

/// A page that was turned at its foot goes on at the top of the next one.
fn show_top(note: &mut Editor, path: &Path, window: &mut Window, cx: &mut Context<Editor>) {
    let hidden = page::Page::of(cx.entity_id(), note, cx).and_then(|page| {
        let mut pdfs = page.pdfs_in_sight().into_iter();
        pdfs.find(|pdf| pdf.path == path)
            .map(|pdf| pdf.hidden_above)
    });
    if let Some(hidden) = hidden.filter(|hidden| *hidden > px(0.)) {
        reading::go_back_by(note, hidden, window, cx);
    }
}

/// Gives the pages of `editors` the height they are now known to need, and
/// draws them again. Left to find out while laying out a frame, an editor
/// gives up when page after page turns out to be shorter than its block.
fn resize_blocks(editors: impl IntoIterator<Item = WeakEntity<Editor>>, cx: &mut App) {
    for editor in editors.into_iter().filter_map(|editor| editor.upgrade()) {
        editor.update(cx, |editor, cx| {
            let weak_editor = cx.weak_entity();
            let Some(addon) = editor.addon::<LivePreviewAddon>() else {
                return;
            };
            let store = addon.pdf_pages.read(cx);
            let heights = addon
                .applied_blocks
                .iter()
                .filter_map(|block| {
                    let page = PageBlock::new(
                        &block.kind,
                        block.image_file.as_ref(),
                        block.indent_columns,
                    )?;
                    Some((block.block_id, store.rows(&weak_editor, Some(&page))))
                })
                .collect();
            editor.resize_blocks(heights, None, cx);
        });
    }
}

/// Looks the files up again when a PDF has come or gone. A change to one that
/// stays where it is reaches its pages through [`PageStore::watch_files`].
pub(crate) fn files_changed(
    editor: &mut Editor,
    worktree: &Entity<Worktree>,
    changes: &UpdatedEntriesSet,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    if addon.pdf_pages.read(cx).pages.is_empty() {
        return;
    }
    let worktree = worktree.read(cx);
    let has_moved = changes.iter().any(|(path, _, change)| {
        !matches!(change, PathChange::Loaded | PathChange::Updated)
            // A file opened on its own has an empty path in its worktree.
            && pdf_viewer::is_pdf_path(&worktree.absolutize(path))
    });
    if has_moved {
        note_files::refresh(editor, cx);
    }
}

pub(crate) fn render_page_block(
    store: Entity<PageStore>,
    block: Option<PageBlock>,
    file_name: SharedString,
    is_missing: bool,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    indent_columns: u32,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let metrics = TextMetrics::of(&editor, block_cx);
        let room = TextRoom::of(&editor, indent_columns, block_cx);
        let content = match &block {
            Some(block) => render_page(&store, block, &editor, metrics, block_cx),
            None => {
                let muted = block_cx.app.theme().colors().text_muted;
                note_files::render_absent_image(&file_name, is_missing, muted)
            }
        };
        let is_remeasured = store.read(block_cx.app).remeasured.contains_key(&editor);
        // A pixel less, so that rounding cannot make a block a row taller.
        let whole_rows = |rows: u32| block_cx.line_height * rows as f32 - px(1.);
        let content = page::placed_ink(&editor, content, block_cx.block_id, block_cx.app);
        let content = room.in_the_middle(content);
        let content = if is_remeasured {
            // Blocks that turn out shorter stay as they are until the frame is
            // over, see `resize_blocks`.
            let rows = store.read(block_cx.app).rows(&editor, block.as_ref());
            div()
                .min_h(whole_rows(block_cx.height))
                .child(content.h(whole_rows(rows)))
        } else {
            content
        };
        content
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor.clone(), range.start),
            )
            .into_any_element()
    })
}

fn render_page(
    store: &Entity<PageStore>,
    block: &PageBlock,
    editor: &WeakEntity<Editor>,
    metrics: TextMetrics,
    block_cx: &mut BlockContext,
) -> AnyElement {
    let size = store.update(block_cx.app, |store, cx| {
        store.ask(editor, metrics, block, block_cx.window, cx)
    });
    let (page, image, problem, page_note) = {
        let store = store.read(block_cx.app);
        let shown = store.shown(block);
        let (image, problem) = store
            .pages
            .get(&shown)
            .map(|page| {
                let image = page.picture.as_ref().map(|picture| picture.image.clone());
                (image, page.problem.clone())
            })
            .unwrap_or_default();
        (shown, image, problem, store.page_note(block))
    };
    let colors = block_cx.app.theme().colors();
    let muted = colors.text_muted;
    let text = colors.text;
    if let Some(problem) = problem {
        return div()
            .debug_selector(|| "mdlp-pdf-problem".into())
            .text_color(muted)
            .child(problem)
            .into_any_element();
    }

    let open_editor = editor.clone();
    let path = page.path.clone();
    let paper = lamp_pictures::paper(block_cx.app);
    let rim = lamp_pictures::rim(block_cx.app, colors.border_variant);
    let shown = image.map(|image| lamp_pictures::show(&image, block_cx.app));
    let page_element = div()
        .id(block_cx.block_id)
        .debug_selector(|| format!("mdlp-pdf-page-{}", page.index + 1))
        .relative()
        .w(size.width)
        .h(size.height)
        .bg(paper)
        .cursor_pointer()
        .when_some(shown, |this, shown| {
            let page = gpui::img(shown.image).w(size.width).h(size.height);
            this.child(page.opacity(shown.opacity))
        })
        // Over the page, so that the page keeps the size it was drawn for.
        .child(div().absolute().inset_0().border_1().border_color(rim))
        // A click opens the page, so it must not move the cursor here as well.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(move |_, window, cx| {
            let editor = note_editor(&open_editor, cx);
            let Some(workspace) = editor
                .read_with(cx, |editor, _| editor.workspace())
                .ok()
                .flatten()
            else {
                return;
            };
            let page = page.clone();
            window
                .spawn(cx, async move |cx| {
                    open_page(&workspace, page.path, page.index, OpenIn::Place, cx).await
                })
                .detach_and_log_err(cx);
        });
    let Some((number, page_count)) = page_note else {
        return page_element.into_any_element();
    };
    // They keep their places at the first and at the last page, where one leads nowhere.
    let turn = |words: &'static str, selector: &'static str, forward: bool, leads_on: bool| {
        let store = store.clone();
        let editor = editor.clone();
        let path = path.clone();
        div()
            .id((ElementId::from(block_cx.block_id), selector))
            .debug_selector(move || selector.into())
            .child(words)
            // Neither may the empty place move the cursor or show the source.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .map(|this| {
                if !leads_on {
                    return this.opacity(0.);
                }
                this.cursor_pointer()
                    .hover(move |style| style.text_color(text))
                    .on_click(move |_, window, cx| {
                        let note = note_editor(&editor, cx);
                        turn_page(store.clone(), path.clone(), forward, note, window, cx);
                    })
            })
    };
    let back = turn("\u{2190} back", "mdlp-pdf-back", false, number > 1);
    let next = turn("next \u{2192}", "mdlp-pdf-next", true, number < page_count);
    v_flex()
        .items_center()
        .child(page_element)
        .child(
            div()
                .debug_selector(|| "mdlp-pdf-pages-note".into())
                .h(block_cx.line_height)
                .line_height(block_cx.line_height)
                .flex()
                .items_center()
                .gap_3()
                .text_xs()
                .text_color(muted)
                .child(back)
                .child(
                    div()
                        .debug_selector(|| "mdlp-pdf-pages-words".into())
                        .child(format!("page {number} of {page_count}")),
                )
                .child(next),
        )
        .into_any_element()
}

async fn open_page(
    workspace: &Entity<Workspace>,
    path: PathBuf,
    page_index: usize,
    place: OpenIn,
    cx: &mut AsyncWindowContext,
) -> anyhow::Result<()> {
    let item = workspace
        .update_in(cx, |workspace, window, cx| {
            note_files::open_file(workspace, path, place, window, cx)
        })?
        .await?;
    cx.update(|window, cx| show_page(item.as_ref(), page_index, window, cx))
}

pub(crate) fn show_page(
    item: &dyn ItemHandle,
    page_index: usize,
    window: &mut Window,
    cx: &mut App,
) {
    item.navigate(Arc::new(PdfPageTarget { page_index }), window, cx);
}

/// Opens the PDF a wikilink names. Unlike a note it may be in no project, as
/// next to a note opened on its own.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_wikilinked_page(
    file: &str,
    page_index: usize,
    place: OpenIn,
    note_directory: Option<PathBuf>,
    workspace: Entity<Workspace>,
    editor: WeakEntity<Editor>,
    window: &mut Window,
    cx: &mut App,
) {
    let project = workspace.read(cx).project().clone();
    let path = note_files::find_file_for_click(
        vec![file.to_string()],
        note_directory,
        project,
        editor,
        cx,
    );
    let file = file.to_string();
    window
        .spawn(cx, async move |cx| {
            let Some(path) = path.await else {
                workspace.update(cx, |workspace, cx| {
                    workspace.show_toast(
                        workspace::Toast::new(
                            workspace::notifications::NotificationId::Named(
                                "markdown-live-preview-wikilink".into(),
                            ),
                            format!("No file named \u{201c}{file}\u{201d}."),
                        )
                        .autohide(),
                        cx,
                    );
                });
                return anyhow::Ok(());
            };
            open_page(&workspace, path, page_index, place, cx).await
        })
        .detach_and_log_err(cx);
}

#[cfg(test)]
impl PageStore {
    pub(crate) fn set_fs(&mut self, fs: Arc<dyn Fs>) {
        self.fs = Some(fs);
    }

    /// The numbers of the pages that have a picture, and how large it is.
    pub(crate) fn pictures(&self) -> Vec<(usize, Size<gpui::DevicePixels>)> {
        let mut pictures = self
            .pages
            .iter()
            .filter_map(|(key, page)| Some((key.index + 1, page.picture.as_ref()?.image.size(0))))
            .collect::<Vec<_>>();
        pictures.sort_by_key(|(page_number, _)| *page_number);
        pictures
    }

    pub(crate) fn problems(&self) -> Vec<SharedString> {
        self.pages
            .values()
            .filter_map(|page| page.problem.clone())
            .collect()
    }
}
