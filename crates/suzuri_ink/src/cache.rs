//! Caching and background rendering of page-adapted SVG drawings.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Duration;

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{
    App, AppContext as _, Entity, EntityId, Global, ImageCacheError, ImageId, RenderImage,
    SvgRenderer, Task, WeakEntity, Window,
};

use crate::{Ground, PageColors, fit};

/// Same file-size ceiling as GPUI's `read_local_image` (128 MiB).
const MAX_LOCAL_IMAGE_BYTES: u64 = 128 * 1024 * 1024;

/// How long same-side colour changes (e.g. a moving lamp) must rest before
/// a new drawing is rendered.
const SAME_SIDE_DEBOUNCE: Duration = Duration::from_millis(120);

/// Tracks which `PageColors` each `Ground::Page` rendered image was made for.
#[derive(Default)]
struct MadeFor(HashMap<ImageId, PageColors>);

impl Global for MadeFor {}

/// Returns the page colours `image` was fitted for, if it sits directly on the
/// page (`Ground::Page`). Returns `None` for pictures with their own sheet or
/// pictures not produced by [`DrawingCache`].
pub fn made_for(image: ImageId, cx: &App) -> Option<PageColors> {
    cx.try_global::<MadeFor>()
        .and_then(|map| map.0.get(&image).copied())
}

/// Coordinates whether active [`DrawingCache`] entities retain the last picture
/// of the opposite dark/light side (for example while the lamp is open).
#[derive(Default)]
struct KeepBoth {
    enabled: bool,
    caches: Vec<WeakEntity<DrawingCache>>,
}

impl Global for KeepBoth {}

fn keep_both_enabled(cx: &App) -> bool {
    cx.try_global::<KeepBoth>().is_some_and(|kb| kb.enabled)
}

/// Tells all live [`DrawingCache`] entities whether to keep the last picture
/// of the opposite dark/light side alongside the current one. When turned off,
/// opposite-side pictures are released immediately.
pub fn set_keep_both(keep: bool, cx: &mut App) {
    let state = cx.default_global::<KeepBoth>();
    if state.enabled == keep {
        return;
    }
    state.enabled = keep;
    if !keep {
        let caches = std::mem::take(&mut state.caches);
        let mut live = Vec::with_capacity(caches.len());
        for weak in caches {
            if let Some(entity) = weak.upgrade() {
                entity.update(cx, |cache, cx| cache.drop_other_sides(cx));
                live.push(weak);
            }
        }
        cx.default_global::<KeepBoth>().caches = live;
    }
}

#[derive(Clone)]
struct Rendered {
    page: PageColors,
    result: Result<Arc<RenderImage>, ImageCacheError>,
}

struct Pending {
    page: PageColors,
    generation: u64,
    waiters: HashSet<EntityId>,
    _task: Task<()>,
}

struct Entry {
    /// Of a drawing that is in no file: gone when nothing draws it any more.
    written: Option<Weak<Written>>,
    bytes: Option<Arc<[u8]>>,
    stale: bool,
    current: Option<Rendered>,
    other_side: Option<Rendered>,
    pending: Option<Pending>,
    next_generation: u64,
}

impl Entry {
    fn new() -> Self {
        Self {
            written: None,
            bytes: None,
            stale: false,
            current: None,
            other_side: None,
            pending: None,
            next_generation: 0,
        }
    }
}

/// A drawing that is in no file. Its pictures are kept for as long as this is.
#[derive(Clone)]
pub struct WrittenDrawing(Arc<Written>);

struct Written {
    /// Stands for a path among the files, which are all named from the root.
    key: Arc<Path>,
    svg: Arc<[u8]>,
}

impl WrittenDrawing {
    /// `svg` is what the file would hold.
    pub fn new(svg: &[u8]) -> Self {
        let mut hasher = DefaultHasher::new();
        svg.hash(&mut hasher);
        let key = format!("written-{:016x}.svg", hasher.finish());
        Self(Arc::new(Written {
            key: Arc::from(Path::new(&key)),
            svg: Arc::from(svg),
        }))
    }
}

struct RenderOutcome {
    bytes: Option<Arc<[u8]>>,
    result: Result<(Arc<RenderImage>, Ground), ImageCacheError>,
}

/// Per-file cache of SVG drawings fitted and rasterised for the current page.
pub struct DrawingCache {
    this: WeakEntity<Self>,
    entries: HashMap<Arc<Path>, Entry>,
    retired: Vec<Rendered>,
    #[cfg(test)]
    render_count: Arc<AtomicUsize>,
}

impl DrawingCache {
    /// Creates a new drawing cache entity whose images are released when it is
    /// dropped.
    pub fn new(cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|cx| Self {
            this: cx.weak_entity(),
            entries: HashMap::new(),
            retired: Vec::new(),
            #[cfg(test)]
            render_count: Arc::new(AtomicUsize::new(0)),
        });
        let keep_both = cx.default_global::<KeepBoth>();
        keep_both.caches.retain(|weak| weak.upgrade().is_some());
        keep_both.caches.push(entity.downgrade());

        cx.observe_release(&entity, |cache, cx| {
            cache.release_all(cx);
        })
        .detach();
        entity
    }

    /// A new cache that has what `other` shows now, each on the page it is shown on.
    pub fn with_those_of(other: &Entity<Self>, cx: &mut App) -> Entity<Self> {
        let shown = other.read(cx).entries.iter();
        let entries = shown
            .filter(|(_, entry)| !entry.stale)
            .filter_map(|(file, entry)| {
                let own = Entry {
                    written: entry.written.clone(),
                    bytes: entry.bytes.clone(),
                    current: Some(entry.current.clone()?),
                    ..Entry::new()
                };
                Some((file.clone(), own))
            })
            .collect::<HashMap<_, _>>();
        let cache = Self::new(cx);
        cache.update(cx, |cache, _| cache.entries = entries);
        cache
    }

    /// Returns the newest rendered drawing for `file` on `page`, scheduling a
    /// background render when `page` differs or the file was forgotten.
    ///
    /// Called on every frame: when the cached picture already matches `page`,
    /// performs only a map lookup and a `PageColors` comparison.
    pub fn load(
        &mut self,
        file: &Arc<Path>,
        page: PageColors,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        if !self.retired.is_empty() {
            self.flush_retired(Some(window), cx);
        }

        let Some(entry) = self.entries.get_mut(file) else {
            let mut entry = Entry::new();
            self.start_task(file, &mut entry, page, Duration::ZERO, window, cx);
            self.entries.insert(Arc::clone(file), entry);
            return None;
        };

        if !entry.stale {
            if let Some(current) = &entry.current
                && current.page == page
            {
                if entry.pending.is_some() {
                    entry.pending = None;
                }
                return Some(current.result.clone());
            }

            if let Some(other) = &entry.other_side {
                if other.page == page {
                    std::mem::swap(&mut entry.current, &mut entry.other_side);
                    entry.pending = None;
                    if !keep_both_enabled(cx)
                        && let Some(old) = entry.other_side.take()
                    {
                        retire_rendered(old, Some(window), cx);
                    }
                    return entry.current.as_ref().map(|r| r.result.clone());
                }
                if other.page.is_dark() == page.is_dark()
                    && entry
                        .current
                        .as_ref()
                        .is_some_and(|c| c.page.is_dark() != page.is_dark())
                {
                    std::mem::swap(&mut entry.current, &mut entry.other_side);
                }
            }
        }

        // Also for a file that changed: `forget` dropped the older task, so this
        // one reads the file as it is now.
        if let Some(pending) = &mut entry.pending
            && pending.page == page
        {
            pending.waiters.insert(window.current_view());
            return entry.current.as_ref().map(|r| r.result.clone());
        }

        let side_changed = entry
            .current
            .as_ref()
            .is_none_or(|current| current.page.is_dark() != page.is_dark());
        let same_side_already_pending = entry
            .pending
            .as_ref()
            .is_some_and(|pending| pending.page.is_dark() == page.is_dark());
        let delay = if entry.stale || (side_changed && !same_side_already_pending) {
            Duration::ZERO
        } else {
            SAME_SIDE_DEBOUNCE
        };

        let mut entry_mut = self.entries.remove(file);
        if let Some(entry) = &mut entry_mut {
            self.start_task(file, entry, page, delay, window, cx);
        }
        if let Some(entry) = entry_mut {
            let result = entry.current.as_ref().map(|r| r.result.clone());
            self.entries.insert(Arc::clone(file), entry);
            return result;
        }
        None
    }

    /// [`Self::load`] for a drawing that is in no file.
    pub fn load_written(
        &mut self,
        drawing: &WrittenDrawing,
        page: PageColors,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let WrittenDrawing(written) = drawing;
        if !self.entries.contains_key(&written.key) {
            self.retire_unwritten();
        }
        let entry = self.entries.entry(Arc::clone(&written.key));
        let entry = entry.or_insert_with(|| {
            let mut entry = Entry::new();
            entry.bytes = Some(Arc::clone(&written.svg));
            entry
        });
        let is_kept = |written: &Weak<Written>| written.strong_count() > 0;
        if !entry.written.as_ref().is_some_and(is_kept) {
            entry.written = Some(Arc::downgrade(written));
        }
        self.load(&written.key, page, window, cx)
    }

    /// Lets go of the written drawings that nothing draws any more.
    fn retire_unwritten(&mut self) {
        let retired = &mut self.retired;
        self.entries.retain(|_, entry| {
            let is_kept = entry
                .written
                .as_ref()
                .is_none_or(|written| written.strong_count() > 0);
            if !is_kept {
                retired.extend(entry.current.take());
                retired.extend(entry.other_side.take());
            }
            is_kept
        });
    }

    /// Whether a drawing that was asked for is still on its way.
    pub fn is_loading(&self) -> bool {
        self.entries.values().any(|entry| entry.pending.is_some())
    }

    /// While a changed file loads, `load` still returns the previous picture.
    pub fn is_stale(&self, file: &Path) -> bool {
        self.entries.get(file).is_some_and(|entry| entry.stale)
    }

    /// Marks `file` as stale so the next [`Self::load`] re-reads its bytes from
    /// disk. The previously rendered picture stays in place until the new one
    /// is ready.
    pub fn forget(&mut self, file: &Path) {
        if let Some(entry) = self.entries.get_mut(file) {
            entry.stale = true;
            entry.bytes = None;
            entry.pending = None;
            entry.next_generation = entry.next_generation.wrapping_add(1);
            if let Some(other) = entry.other_side.take() {
                self.retired.push(other);
            }
        }
    }

    fn start_task(
        &self,
        file: &Arc<Path>,
        entry: &mut Entry,
        page: PageColors,
        delay: Duration,
        window: &Window,
        cx: &mut App,
    ) {
        let mut waiters = entry
            .pending
            .take()
            .map(|pending| pending.waiters)
            .unwrap_or_default();
        waiters.insert(window.current_view());

        entry.next_generation = entry.next_generation.wrapping_add(1);
        let generation = entry.next_generation;

        let existing_bytes = if entry.stale {
            None
        } else {
            entry.bytes.clone()
        };
        let file_for_bg = Arc::clone(file);
        let file_for_finish = Arc::clone(file);
        let renderer = cx.svg_renderer();
        let this = self.this.clone();
        #[cfg(test)]
        let render_count = Arc::clone(&self.render_count);

        let task = cx.spawn(async move |cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let bg = cx.background_executor().spawn(async move {
                #[cfg(test)]
                {
                    render_count.fetch_add(1, Ordering::SeqCst);
                }
                render_drawing(&file_for_bg, existing_bytes, page, &renderer)
            });
            let outcome = bg.await;
            let _ = this.update(cx, |cache, cx| {
                cache.finish_load(&file_for_finish, page, generation, outcome, cx);
            });
        });

        entry.pending = Some(Pending {
            page,
            generation,
            waiters,
            _task: task,
        });
    }

    fn finish_load(
        &mut self,
        file: &Path,
        page: PageColors,
        generation: u64,
        outcome: RenderOutcome,
        cx: &mut App,
    ) {
        self.flush_retired(None, cx);

        let Some(entry) = self.entries.get_mut(file) else {
            return;
        };
        let is_current_wish = entry
            .pending
            .as_ref()
            .is_some_and(|pending| pending.generation == generation);
        if !is_current_wish {
            // A late outcome for old colours is thrown away.
            return;
        }
        let waiters = entry
            .pending
            .take()
            .map(|pending| pending.waiters)
            .unwrap_or_default();

        if let Some(bytes) = outcome.bytes {
            entry.bytes = Some(bytes);
        }
        let was_stale = entry.stale;
        entry.stale = false;

        let result = match outcome.result {
            Ok((image, ground)) => {
                if ground == Ground::Page {
                    cx.default_global::<MadeFor>().0.insert(image.id, page);
                }
                Ok(image)
            }
            Err(err) => Err(err),
        };

        let old_current = entry.current.replace(Rendered { page, result });
        if let Some(old) = old_current {
            if !was_stale
                && keep_both_enabled(cx)
                && old.page.is_dark() != page.is_dark()
                && old.result.is_ok()
            {
                if let Some(prev_other) = entry.other_side.replace(old) {
                    retire_rendered(prev_other, None, cx);
                }
            } else {
                retire_rendered(old, None, cx);
            }
        }
        if was_stale && let Some(old_other) = entry.other_side.take() {
            retire_rendered(old_other, None, cx);
        }

        for view in waiters {
            cx.notify(view);
        }
    }

    fn drop_other_sides(&mut self, cx: &mut App) {
        self.flush_retired(None, cx);
        for entry in self.entries.values_mut() {
            if let Some(other) = entry.other_side.take() {
                retire_rendered(other, None, cx);
            }
        }
    }

    fn flush_retired(&mut self, mut window: Option<&mut Window>, cx: &mut App) {
        for rendered in std::mem::take(&mut self.retired) {
            retire_rendered(rendered, window.as_deref_mut(), cx);
        }
    }

    fn release_all(&mut self, cx: &mut App) {
        self.flush_retired(None, cx);
        for (_, entry) in std::mem::take(&mut self.entries) {
            if let Some(current) = entry.current {
                retire_rendered(current, None, cx);
            }
            if let Some(other) = entry.other_side {
                retire_rendered(other, None, cx);
            }
        }
    }

    #[cfg(test)]
    fn render_count(&self) -> usize {
        self.render_count.load(Ordering::SeqCst)
    }
}

fn retire_rendered(rendered: Rendered, window: Option<&mut Window>, cx: &mut App) {
    if let Ok(image) = rendered.result {
        if cx.has_global::<MadeFor>() {
            cx.global_mut::<MadeFor>().0.remove(&image.id);
        }
        cx.drop_image(image, window);
    }
}

fn render_drawing(
    path: &Path,
    existing_bytes: Option<Arc<[u8]>>,
    page: PageColors,
    renderer: &SvgRenderer,
) -> RenderOutcome {
    let bytes = match existing_bytes {
        Some(bytes) => bytes,
        None => match read_local_svg(path, MAX_LOCAL_IMAGE_BYTES) {
            Ok(bytes) => Arc::from(bytes),
            Err(err) => {
                return RenderOutcome {
                    bytes: None,
                    result: Err(err),
                };
            }
        },
    };

    let fitted = fit(&bytes, &page, renderer);
    let result = renderer
        .render_single_frame(&fitted.svg, 1.0)
        .map(|image| {
            let image = if fitted.ground == Ground::Page && page.is_dark() {
                keep_edge_ink(&image).map(Arc::new).unwrap_or(image)
            } else {
                image
            };
            (image, fitted.ground)
        })
        .map_err(ImageCacheError::from);

    RenderOutcome {
        bytes: Some(bytes),
        result,
    }
}

// The screen filters straight BGRA before blending. Half a light line and
// half transparent black would halve the ink as well as its coverage.
// Carry the ink one pixel past its edge, keeping that pixel transparent.
fn keep_edge_ink(image: &RenderImage) -> Option<RenderImage> {
    let source = image.as_bytes(0)?;
    let stride = usize::try_from(i32::from(image.size(0).width)).ok()? * 4;
    let mut pixels = source.to_vec();
    for (index, ink) in source.chunks_exact(4).enumerate() {
        if ink[3] == 0 {
            continue;
        }
        let at = index * 4;
        let x = at % stride;
        let mut extend = |next: usize| {
            if source[next + 3] == 0 {
                pixels[next..next + 3].copy_from_slice(&ink[..3]);
            }
        };
        if x > 0 {
            extend(at - 4);
        }
        if x + 4 < stride {
            extend(at + 4);
        }
        if at >= stride {
            extend(at - stride);
        }
        if at + stride < source.len() {
            extend(at + stride);
        }
    }
    image.with_pixels(pixels)
}

fn read_local_svg(path: &Path, max_bytes: u64) -> Result<Vec<u8>, ImageCacheError> {
    let too_large = || {
        io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!(
                "drawing file {} exceeds the limit of {max_bytes} bytes",
                path.display()
            ),
        )
    };

    // Check file type before opening so a named pipe (FIFO) can never block.
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("drawing path {} is not a regular file", path.display()),
        )
        .into());
    }
    if metadata.len() > max_bytes {
        return Err(too_large().into());
    }

    let file = fs::File::open(path)?;
    let capacity = usize::try_from(metadata.len()).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_large().into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        Context, ImageSource, IntoElement, Render, TestAppContext, VisualTestContext, img, rgb,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    const SAMPLE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80">
  <line x1="10" y1="40" x2="110" y2="40" stroke="#1b1b2b" stroke-width="4"/>
</svg>"##;

    const UPDATED_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80">
  <line x1="10" y1="20" x2="110" y2="20" stroke="#d94040" stroke-width="6"/>
  <line x1="10" y1="60" x2="110" y2="60" stroke="#d94040" stroke-width="6"/>
</svg>"##;

    fn dark_page(ground: u32) -> PageColors {
        PageColors {
            ground: rgb(ground).into(),
            ink: rgb(0xe4e3ec).into(),
            strength: 1.0,
            is_print: false,
        }
    }

    fn light_page(ground: u32) -> PageColors {
        PageColors {
            ground: rgb(ground).into(),
            ink: rgb(0x1b1b2b).into(),
            strength: 1.0,
            is_print: false,
        }
    }

    #[test]
    fn thin_rules_keep_their_ink_when_the_page_is_dark() {
        let renderer = SvgRenderer::new(Arc::new(assets::Assets));
        let drawing = br##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40">
            <path stroke="#898999" fill="none" stroke-width="1" d="M5 10H40 M50 4V36"/>
            <text x="5" y="28" fill="#898999">12</text>
        </svg>"##;
        let sample = |page: PageColors, x: usize, y: usize| {
            let (image, ground) = render_drawing(
                Path::new("rule.svg"),
                Some(Arc::from(&drawing[..])),
                page,
                &renderer,
            )
            .result
            .expect("drawing");
            assert_eq!(ground, Ground::Page);
            let pixels = image.as_bytes(0).expect("frame");
            let width = i32::from(image.size(0).width) as usize;
            assert_eq!(width, 120);
            // The screen samples halfway between the rows and columns
            // of the double-size image before blending it over the page.
            let mut bgra = [0.; 4];
            for dy in 0..2 {
                for dx in 0..2 {
                    let at = 4 * ((2 * y + dy) * width + 2 * x + dx);
                    for i in 0..4 {
                        bgra[i] += f32::from(pixels[at + i]) / 4.;
                    }
                }
            }
            let [b, g, r, a] = bgra;
            assert!(
                (a - 127.5).abs() < 1.,
                "the line still covers half the pixel"
            );
            let ink = crate::color::rgb_to_hsla(r as u8, g as u8, b as u8);
            let seen = crate::color::blend_over(ink, a / 255., page.ground);
            crate::contrast(seen, page.ground)
        };
        for (x, y) in [(25, 9), (50, 20)] {
            let dark = sample(dark_page(0x1c1d28), x, y);
            let light = sample(light_page(0xeeeff8), x, y);
            assert!(
                dark >= 2. && dark >= 0.85 * light,
                "dark {dark}, light {light}"
            );
        }
    }

    struct ProbeView {
        cache: Entity<DrawingCache>,
        file: Arc<Path>,
        page: PageColors,
        last_result: Rc<RefCell<Option<Result<Arc<RenderImage>, ImageCacheError>>>>,
    }

    impl Render for ProbeView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let cache = self.cache.clone();
            let file = Arc::clone(&self.file);
            let page = self.page;
            let last_result = Rc::clone(&self.last_result);
            img(ImageSource::from(
                move |window: &mut Window, cx: &mut App| {
                    let res = cache.update(cx, |cache, cx| cache.load(&file, page, window, cx));
                    *last_result.borrow_mut() = res.clone();
                    res
                },
            ))
        }
    }

    fn setup_view(
        cx: &mut TestAppContext,
        file: Arc<Path>,
        page: PageColors,
    ) -> (
        Entity<DrawingCache>,
        Entity<ProbeView>,
        &mut VisualTestContext,
        Rc<RefCell<Option<Result<Arc<RenderImage>, ImageCacheError>>>>,
    ) {
        let cache = cx.update(DrawingCache::new);
        let last_result = Rc::new(RefCell::new(None));
        let cache_clone = cache.clone();
        let last_clone = Rc::clone(&last_result);
        let (view, vcx) = cx.add_window_view(move |_window, _cx| ProbeView {
            cache: cache_clone,
            file,
            page,
            last_result: last_clone,
        });
        (cache, view, vcx, last_result)
    }

    fn draw_page(
        view: &Entity<ProbeView>,
        vcx: &mut VisualTestContext,
        page: PageColors,
        last_result: &Rc<RefCell<Option<Result<Arc<RenderImage>, ImageCacheError>>>>,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        vcx.update(|_window, cx| {
            view.update(cx, |v, cx| {
                v.page = page;
                cx.notify();
            });
        });
        vcx.refresh().expect("refresh");
        last_result.borrow().clone()
    }

    #[gpui::test]
    fn a_late_drawing_wakes_its_page_once(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let file: Arc<Path> = dir.path().join("late.svg").into();
        fs::write(&file, SAMPLE_SVG).unwrap();
        let cache = cx.update(DrawingCache::new);
        let last_result = Rc::new(RefCell::new(None));
        let times = Rc::new(std::cell::Cell::new(0));
        let view = cx.update(|cx| {
            let view = cx.new(|_| ProbeView {
                cache: cache.clone(),
                file,
                page: dark_page(0x121314),
                last_result: last_result.clone(),
            });
            let times = times.clone();
            cx.observe(&view, move |_, _| times.set(times.get() + 1))
                .detach();
            view
        });
        let cx = cx.add_empty_window();
        cx.executor().set_block_on_ticks(0..=0);
        let draw = |cx: &mut VisualTestContext| {
            cx.draw(
                gpui::Point::default(),
                gpui::size(gpui::px(200.), gpui::px(120.)),
                |_, _| view.clone().into_any_element(),
            );
        };
        draw(cx);
        assert!(last_result.borrow().is_none());
        assert!(cx.read(|cx| cache.read(cx).is_loading()));
        draw(cx);
        cx.run_until_parked();
        assert_eq!(times.get(), 1);
        draw(cx);
        assert!(matches!(&*last_result.borrow(), Some(Ok(_))));
        assert_eq!(cx.read(|cx| cache.read(cx).render_count()), 1);
    }

    #[gpui::test]
    async fn a_picture_is_made_once_for_a_page(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path: Arc<Path> = dir.path().join("diagram.svg").into();
        fs::write(&path, SAMPLE_SVG).expect("write svg");

        let page = dark_page(0x121314);
        let (cache, view, vcx, last_result) = setup_view(cx, Arc::clone(&path), page);

        draw_page(&view, vcx, page, &last_result);
        vcx.run_until_parked();
        let first = draw_page(&view, vcx, page, &last_result)
            .expect("loaded")
            .expect("ok");

        for _ in 0..100 {
            let loaded = draw_page(&view, vcx, page, &last_result)
                .expect("loaded")
                .expect("ok");
            assert_eq!(loaded.id, first.id);
        }

        let renders = vcx.read(|cx| cache.read(cx).render_count());
        assert_eq!(renders, 1);
        vcx.read(|cx| assert_eq!(made_for(first.id, cx), Some(page)));
    }

    #[gpui::test]
    async fn a_moving_lamp_waits_until_it_rests(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path: Arc<Path> = dir.path().join("lamp.svg").into();
        fs::write(&path, SAMPLE_SVG).expect("write svg");

        let start = dark_page(0x121314);
        let (cache, view, vcx, last_result) = setup_view(cx, Arc::clone(&path), start);

        draw_page(&view, vcx, start, &last_result);
        vcx.run_until_parked();
        let initial = draw_page(&view, vcx, start, &last_result)
            .expect("initial loaded")
            .expect("ok");
        assert_eq!(vcx.read(|cx| cache.read(cx).render_count()), 1);

        let mut last_ground = start;
        for step in 1..=30u32 {
            vcx.executor().advance_clock(Duration::from_millis(16));
            last_ground = dark_page(0x121314 + step * 0x010101);
            let shown = draw_page(&view, vcx, last_ground, &last_result)
                .expect("old picture stays while lamp moves")
                .expect("ok");
            assert_eq!(shown.id, initial.id);
        }

        // Still only the initial render before the lamp rests for 120 ms.
        assert_eq!(vcx.read(|cx| cache.read(cx).render_count()), 1);

        vcx.executor().advance_clock(SAME_SIDE_DEBOUNCE);
        vcx.run_until_parked();

        assert_eq!(vcx.read(|cx| cache.read(cx).render_count()), 2);
        let settled = draw_page(&view, vcx, last_ground, &last_result)
            .expect("settled loaded")
            .expect("ok");
        assert_ne!(settled.id, initial.id);
        vcx.read(|cx| {
            assert_eq!(made_for(settled.id, cx), Some(last_ground));
            assert_eq!(made_for(initial.id, cx), None);
        });
    }

    #[gpui::test]
    async fn the_old_picture_stays_until_the_new_one_is_there(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path: Arc<Path> = dir.path().join("steady.svg").into();
        fs::write(&path, SAMPLE_SVG).expect("write svg");

        let dark = dark_page(0x121314);
        let light = light_page(0xffffff);
        let (_cache, view, vcx, last_result) = setup_view(cx, Arc::clone(&path), dark);

        draw_page(&view, vcx, dark, &last_result);
        vcx.run_until_parked();
        let first = draw_page(&view, vcx, dark, &last_result)
            .expect("first loaded")
            .expect("ok");

        // Switch theme from dark to light: never None, same size before and after.
        let during_switch = draw_page(&view, vcx, light, &last_result)
            .expect("never None after the first")
            .expect("ok");
        assert_eq!(during_switch.id, first.id);
        assert_eq!(during_switch.size(0), first.size(0));

        vcx.run_until_parked();
        let after_switch = draw_page(&view, vcx, light, &last_result)
            .expect("light loaded")
            .expect("ok");
        assert_ne!(after_switch.id, first.id);
        assert_eq!(after_switch.size(0), first.size(0));
        vcx.read(|cx| assert_eq!(made_for(after_switch.id, cx), Some(light)));
    }

    #[gpui::test]
    async fn a_late_picture_for_the_old_page_is_dropped(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path: Arc<Path> = dir.path().join("late.svg").into();
        fs::write(&path, SAMPLE_SVG).expect("write svg");

        let dark = dark_page(0x121314);
        let light = light_page(0xffffff);
        let (cache, view, vcx, last_result) = setup_view(cx, Arc::clone(&path), dark);

        draw_page(&view, vcx, dark, &last_result);
        vcx.run_until_parked();
        let dark_img = draw_page(&view, vcx, dark, &last_result)
            .expect("dark loaded")
            .expect("ok");

        // Start a task for `light`, then switch back to `dark` before it finishes:
        // the old wish is cancelled/ignored and `dark_img` remains current.
        draw_page(&view, vcx, light, &last_result);
        draw_page(&view, vcx, dark, &last_result);
        vcx.run_until_parked();

        let still_dark = draw_page(&view, vcx, dark, &last_result)
            .expect("still dark")
            .expect("ok");
        assert_eq!(still_dark.id, dark_img.id);

        // Also deliver a late RenderOutcome with an obsolete generation directly:
        // it must be ignored and must not enter `made_for`.
        let renderer = vcx.read(|cx| cx.svg_renderer());
        let late_outcome = render_drawing(&path, None, light, &renderer);
        let late_id = match &late_outcome.result {
            Ok((img, _)) => img.id,
            Err(err) => panic!("render failed: {err:?}"),
        };
        vcx.update(|_window, cx| {
            cache.update(cx, |cache, cx| {
                cache.finish_load(&path, light, 0, late_outcome, cx);
            });
        });

        let after_late = draw_page(&view, vcx, dark, &last_result)
            .expect("dark unaffected")
            .expect("ok");
        assert_eq!(after_late.id, dark_img.id);
        vcx.read(|cx| {
            assert_eq!(made_for(late_id, cx), None);
            assert_eq!(made_for(dark_img.id, cx), Some(dark));
        });
    }

    #[gpui::test]
    async fn a_file_that_changed_is_read_again(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path: Arc<Path> = dir.path().join("changing.svg").into();
        fs::write(&path, SAMPLE_SVG).expect("write initial svg");

        let page = dark_page(0x121314);
        let (cache, view, vcx, last_result) = setup_view(cx, Arc::clone(&path), page);

        draw_page(&view, vcx, page, &last_result);
        vcx.run_until_parked();
        let before = draw_page(&view, vcx, page, &last_result)
            .expect("loaded")
            .expect("ok");
        let before_bytes = before.as_bytes(0).expect("pixels").to_vec();

        fs::write(&path, UPDATED_SVG).expect("write updated svg");
        vcx.update(|_window, cx| {
            cache.update(cx, |cache, _cx| cache.forget(&path));
        });

        // Old picture stays until the new one is ready.
        let while_reloading = draw_page(&view, vcx, page, &last_result)
            .expect("old stays while reloading")
            .expect("ok");
        assert_eq!(while_reloading.id, before.id);

        vcx.run_until_parked();
        let after = draw_page(&view, vcx, page, &last_result)
            .expect("reloaded")
            .expect("ok");
        assert_ne!(after.id, before.id);
        assert_ne!(after.as_bytes(0).expect("pixels"), before_bytes.as_slice());
        vcx.read(|cx| {
            assert_eq!(made_for(after.id, cx), Some(page));
            assert_eq!(made_for(before.id, cx), None);
        });
    }

    #[gpui::test]
    async fn a_changed_file_is_drawn_once_however_many_frames_pass(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path: Arc<Path> = dir.path().join("busy.svg").into();
        fs::write(&path, SAMPLE_SVG).expect("write initial svg");

        let page = dark_page(0x121314);
        let (cache, view, vcx, last_result) = setup_view(cx, Arc::clone(&path), page);
        draw_page(&view, vcx, page, &last_result);
        vcx.run_until_parked();
        let renders_before = vcx.read(|cx| cache.read(cx).render_count());
        let started = |cx: &App| cache.read(cx).entries[&path].next_generation;

        fs::write(&path, UPDATED_SVG).expect("write updated svg");
        vcx.update(|_window, cx| {
            cache.update(cx, |cache, _cx| cache.forget(&path));
        });
        // The page is painted again and again before the new drawing is there.
        // A new task each time would end a slow drawing before it is done.
        draw_page(&view, vcx, page, &last_result);
        let after_one_frame = vcx.read(started);
        for _ in 0..10 {
            draw_page(&view, vcx, page, &last_result);
        }
        assert_eq!(vcx.read(started), after_one_frame);
        vcx.run_until_parked();

        let renders = vcx.read(|cx| cache.read(cx).render_count()) - renders_before;
        assert_eq!(renders, 1);
    }

    #[cfg(unix)]
    #[allow(clippy::disallowed_methods, reason = "a test may wait for mkfifo")]
    #[gpui::test]
    async fn a_pipe_is_refused(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let fifo_path = dir.path().join("trap.svg");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .expect("mkfifo runs");
        assert!(status.success(), "mkfifo failed");

        let path: Arc<Path> = fifo_path.into();
        let page = dark_page(0x121314);
        let (_cache, view, vcx, last_result) = setup_view(cx, Arc::clone(&path), page);

        draw_page(&view, vcx, page, &last_result);
        vcx.run_until_parked();
        let result = draw_page(&view, vcx, page, &last_result).expect("completed");
        match result {
            Err(ImageCacheError::Io(err)) => {
                assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
            }
            other => panic!("expected InvalidInput error for pipe, got {other:?}"),
        }
    }

    #[gpui::test]
    async fn keep_both_retains_opposite_side_until_lamp_closes(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path: Arc<Path> = dir.path().join("both.svg").into();
        fs::write(&path, SAMPLE_SVG).expect("write svg");

        let dark = dark_page(0x121314);
        let light = light_page(0xffffff);
        let (cache, view, vcx, last_result) = setup_view(cx, Arc::clone(&path), dark);

        vcx.update(|_window, cx| set_keep_both(true, cx));
        draw_page(&view, vcx, dark, &last_result);
        vcx.run_until_parked();
        let dark_img = draw_page(&view, vcx, dark, &last_result)
            .expect("dark")
            .expect("ok");

        draw_page(&view, vcx, light, &last_result);
        vcx.run_until_parked();
        let light_img = draw_page(&view, vcx, light, &last_result)
            .expect("light")
            .expect("ok");

        // Both sides are kept while keep_both is true.
        vcx.read(|cx| {
            assert_eq!(made_for(dark_img.id, cx), Some(dark));
            assert_eq!(made_for(light_img.id, cx), Some(light));
        });

        // Switching back to dark reuses the retained image with zero extra renders.
        let renders_before = vcx.read(|cx| cache.read(cx).render_count());
        let reused = draw_page(&view, vcx, dark, &last_result)
            .expect("reused dark")
            .expect("ok");
        assert_eq!(reused.id, dark_img.id);
        assert_eq!(vcx.read(|cx| cache.read(cx).render_count()), renders_before);

        // Turning off keep_both drops the opposite side immediately.
        vcx.update(|_window, cx| set_keep_both(false, cx));
        vcx.read(|cx| {
            assert_eq!(made_for(dark_img.id, cx), Some(dark));
            assert_eq!(made_for(light_img.id, cx), None);
        });
    }

    struct WrittenView {
        cache: Entity<DrawingCache>,
        drawing: WrittenDrawing,
        result: Rc<RefCell<Option<Result<Arc<RenderImage>, ImageCacheError>>>>,
    }

    impl Render for WrittenView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let (cache, drawing) = (self.cache.clone(), self.drawing.clone());
            let result = Rc::clone(&self.result);
            img(ImageSource::from(
                move |window: &mut Window, cx: &mut App| {
                    let page = dark_page(0x121314);
                    let loaded = cache.update(cx, |cache, cx| {
                        cache.load_written(&drawing, page, window, cx)
                    });
                    *result.borrow_mut() = loaded.clone();
                    loaded
                },
            ))
        }
    }

    #[gpui::test]
    async fn a_written_drawing_runs_nothing_and_reads_nothing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside = dir.path().join("outside.svg");
        fs::write(&outside, SAMPLE_SVG).expect("write svg");
        let more = format!(
            r#"<script>document.write("x")</script>
               <image href="{0}" width="120" height="80"/>
               <image href="file://{0}" width="120" height="80"/>
               <image href="https://example.invalid/a.png" width="120" height="80"/></svg>"#,
            outside.display()
        );
        let plain = WrittenDrawing::new(UPDATED_SVG.as_bytes());
        let other = WrittenDrawing::new(UPDATED_SVG.replace("</svg>", &more).as_bytes());

        let cache = cx.update(DrawingCache::new);
        let result = Rc::new(RefCell::new(None));
        let (view, vcx) = cx.add_window_view({
            let (cache, result) = (cache.clone(), Rc::clone(&result));
            move |_, _| WrittenView {
                cache,
                drawing: plain,
                result,
            }
        });
        let drawn = |vcx: &mut VisualTestContext| {
            for _ in 0..2 {
                vcx.refresh().expect("refresh");
                vcx.run_until_parked();
            }
            let result = result.borrow().clone();
            result.expect("it is drawn").expect("it can be read")
        };
        let first = drawn(vcx);
        assert!(vcx.read(|cx| made_for(first.id, cx)).is_some());

        // The first one is let go with what drew it.
        view.update(vcx, |view, cx| {
            view.drawing = other;
            cx.notify();
        });
        let second = drawn(vcx);
        assert_eq!(first.as_bytes(0), second.as_bytes(0));
        assert_eq!(vcx.read(|cx| cache.read(cx).entries.len()), 1);
        assert!(vcx.read(|cx| made_for(first.id, cx)).is_none());
    }
}
