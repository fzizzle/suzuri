//! The diagrams of a note: where they are, how high their blocks are, and how
//! the cursor gets from the text onto them and back.
//!
//! A picture is replaced by the page beside it only after that page was read
//! and found to have drawings, which happens in the background once the picture
//! is drawn.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use collections::{HashMap, HashSet};
use editor::{
    DisplayPoint, Editor,
    display_map::{BlockId, CustomBlockId, DisplayRow, RenderBlock},
};
use gpui::{
    Action, AnyElement, App, AppContext as _, Context, Entity, Focusable as _, MouseButton, Size,
    Subscription, Task, WeakEntity, Window, point, px, size,
};
use language::{Bias, SelectionGoal};
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use project::{Fs, UpdatedEntriesSet};
use text::Point;
use ui::prelude::*;

use super::{
    diagram::Canvas,
    lines::{PageLine, PageSource},
    slider::ROW_HEIGHT,
    store::{DiagramState, DiagramStore, PageShape, ShownPage},
    view::{DiagramView, InSight, PageTarget},
    wish::PageWish,
};
use crate::{
    LivePreviewAddon,
    blocks::AppliedBlock,
    callout_block::{BodyMapping, callout_parent, range_in_callout_parent},
    column::TextRoom,
    comments,
    links::buffer_base_directory,
    markers::{BlockRenderKind, MarkerSet},
    note_files::{self, Lookup},
    page,
    pdf_page::{TextMetrics, UNKNOWN_METRICS},
    pictures::image_destination,
    reading::{
        self,
        page::{Look, room_above},
    },
    recompute, reveal_source_on_mouse_down,
};

/// Close to most drawings, for a page that is still to be read.
const UNKNOWN_CANVAS: Canvas = Canvas {
    x: 0.,
    y: 0.,
    width: 680.,
    height: 420.,
};

/// A line of a note whose page is known, as a block shows it.
#[derive(Clone)]
pub(crate) struct PageBlock {
    target: PageTarget,
    replaces_picture: bool,
    wish: PageWish,
    /// Someone may be writing in its line, which is shown above it.
    is_revealed: bool,
    indent_columns: u32,
}

impl PageBlock {
    /// `None` if the block shows no page, or one whose file is not there.
    pub(crate) fn new(
        kind: &BlockRenderKind,
        file: Option<&Lookup>,
        is_revealed: bool,
        indent_columns: u32,
    ) -> Option<Self> {
        let BlockRenderKind::SliderPage(line) = kind else {
            return None;
        };
        let target = match (&line.source, file) {
            (PageSource::Web(address), _) => PageTarget::Web(address.clone()),
            (PageSource::File(_), Some(Lookup::Found(page))) => PageTarget::File(page.clone()),
            (PageSource::BesidePicture(_), Some(Lookup::Found(picture))) => {
                PageTarget::File(page_beside(picture))
            }
            _ => return None,
        };
        Some(Self {
            target,
            replaces_picture: matches!(line.source, PageSource::BesidePicture(_)),
            wish: line.wish,
            is_revealed,
            indent_columns,
        })
    }

    fn of(block: &AppliedBlock) -> Option<Self> {
        Self::new(
            &block.kind,
            block.image_file.as_ref(),
            block.below,
            block.indent_columns,
        )
    }
}

fn page_beside(picture: &Path) -> PathBuf {
    picture.with_extension("html")
}

/// The picture of an SVG file.
fn as_svg(file: Option<&Lookup>) -> Option<&Path> {
    let Some(Lookup::Found(path)) = file else {
        return None;
    };
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
        .then_some(path)
}

/// How many places a line has been moved away from are remembered, so that undo
/// finds its diagram.
const MAX_EARLIER_RANGES: usize = 16;

/// A place in the note that shows a page.
struct Place {
    /// Its line in the note, or that of the embed it is in.
    range: Range<Anchor>,
    /// Where that was before the line was taken out and put in elsewhere.
    earlier_ranges: Vec<Range<Anchor>>,
    /// Where it is in the embed, and in what that is in.
    in_embed: Vec<usize>,
    target: PageTarget,
    view: Entity<DiagramView>,
}

impl Place {
    /// Lines that are taken out leave nothing of their range. Undo gives it
    /// back.
    fn is_taken_out(&self, snapshot: &MultiBufferSnapshot) -> bool {
        self.range.start.to_offset(snapshot) == self.range.end.to_offset(snapshot)
    }

    fn move_to(&mut self, range: Range<Anchor>) {
        self.earlier_ranges
            .push(std::mem::replace(&mut self.range, range));
        if self.earlier_ranges.len() > MAX_EARLIER_RANGES {
            self.earlier_ranges.remove(0);
        }
    }
}

/// What became of looking for a page beside a picture. One with drawings is in
/// [`NoteDiagrams::pages_for_pictures`] instead.
enum Neighbor {
    Looking {
        _task: Task<()>,
    },
    Reading {
        page: ShownPage,
        _changes: Subscription,
    },
    /// It is not there, or has no drawings.
    Unusable,
}

/// The diagrams of a note. The editors that draw its callouts and embedded
/// notes share it.
pub(crate) struct NoteDiagrams {
    fs: Option<Arc<dyn Fs>>,
    places: Vec<Place>,
    editors: HashMap<WeakEntity<Editor>, TextMetrics>,
    /// The editors with a diagram of which it is not known yet how large their
    /// text is.
    unmeasured_editors: HashSet<WeakEntity<Editor>>,
    /// Hears of the shapes of pages.
    shapes: Option<Subscription>,
    /// The editors in which an SVG picture has been drawn.
    editors_with_pictures: HashSet<WeakEntity<Editor>>,
    neighbors: HashMap<PathBuf, Neighbor>,
    /// The pages with drawings that were found beside pictures, and which
    /// editors have been told to show them instead. Once is enough: one that
    /// goes on drawing the picture has a reason to.
    pages_for_pictures: HashMap<PathBuf, HashSet<WeakEntity<Editor>>>,
    is_resize_scheduled: bool,
    pub(super) is_choosing_player: bool,
    /// How often the note had been edited when it was opened.
    first_edit_count: usize,
    #[cfg(test)]
    pub(crate) look_count: usize,
}

impl NoteDiagrams {
    pub(crate) fn new(fs: Option<Arc<dyn Fs>>, edit_count: usize, cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self {
            fs,
            places: Vec::new(),
            editors: HashMap::default(),
            unmeasured_editors: HashSet::default(),
            shapes: None,
            editors_with_pictures: HashSet::default(),
            neighbors: HashMap::default(),
            pages_for_pictures: HashMap::default(),
            is_resize_scheduled: false,
            is_choosing_player: false,
            first_edit_count: edit_count,
            #[cfg(test)]
            look_count: 0,
        })
    }

    pub(crate) fn store(&self, cx: &mut Context<Self>) -> Option<Entity<DiagramStore>> {
        Some(DiagramStore::global(self.fs.as_ref()?, cx))
    }

    /// The height to give a block that is being made. If it is not known for
    /// certain, it is found out before the block comes into sight, where the
    /// text would move.
    pub(crate) fn rows(
        &mut self,
        editor: &WeakEntity<Editor>,
        block: Option<&PageBlock>,
        cx: &mut Context<Self>,
    ) -> u32 {
        if let Some(PageBlock {
            target: PageTarget::File(page),
            ..
        }) = block
            && let Some(store) = self.store(cx)
        {
            let is_measured = self.editors.contains_key(editor);
            if !is_measured {
                self.unmeasured_editors.insert(editor.clone());
            }
            if !is_measured || store.read(cx).shape(page).is_none() {
                self.shapes.get_or_insert_with(|| {
                    cx.observe(&store, |this, _, cx| this.schedule_resize(cx))
                });
                store.update(cx, |store, cx| store.find_shape(page, cx));
            }
        }
        self.present_rows(editor, block, 0., cx)
    }

    /// The height a block needs as far as is known, or that of the line of text
    /// that stands in for a page without a diagram. `above` is the room above it, in rows.
    fn present_rows(
        &self,
        editor: &WeakEntity<Editor>,
        block: Option<&PageBlock>,
        above: f32,
        cx: &mut Context<Self>,
    ) -> u32 {
        let metrics = self.editors.get(editor).copied().unwrap_or(UNKNOWN_METRICS);
        block
            .and_then(|block| self.diagram_size(block, &metrics, cx))
            .map_or((1. + above).ceil() as u32, |size| {
                rows_for(size.height, above, px(metrics.line_height))
            })
    }

    /// `None` for the quiet line.
    fn diagram_size(
        &self,
        block: &PageBlock,
        metrics: &TextMetrics,
        cx: &mut Context<Self>,
    ) -> Option<Size<Pixels>> {
        let PageTarget::File(path) = &block.target else {
            return None;
        };
        let (canvas, has_slider) = match self.store(cx)?.read(cx).shape(path) {
            Some(PageShape::Diagram { canvas, has_slider }) => (canvas, has_slider),
            Some(PageShape::Unusable) => return None,
            None => (UNKNOWN_CANVAS, true),
        };
        let available = metrics.text_width - metrics.em_width * block.indent_columns as f32;
        let width = block
            .wish
            .width
            .unwrap_or(canvas.width)
            .min(canvas.width)
            .min(available)
            .round()
            .max(1.);
        let height = width * (canvas.height / canvas.width);
        let row = if has_slider { ROW_HEIGHT } else { 0. };
        Some(size(px(width), px((height + row).ceil())))
    }

    /// The view of a place, which stays the same however often the note is
    /// edited and its blocks are made anew.
    fn view(
        &mut self,
        editor: &WeakEntity<Editor>,
        range: &Range<Anchor>,
        block: &PageBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<DiagramView> {
        let (note, range_in_note, in_embed) = place_in_note(editor, range, cx);
        let snapshot = note
            .upgrade()
            .map(|note| note.read(cx).buffer().read(cx).snapshot(cx));
        let is_unedited = snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.edit_count() == self.first_edit_count);
        let known = snapshot.and_then(|snapshot| {
            self.known_place(&block.target, &range_in_note, &in_embed, &snapshot)
        });
        if let Some(place) = known {
            place.view.update(cx, |view, cx| {
                view.move_to(editor.clone(), range.clone());
                if !block.is_revealed {
                    view.set_wish(block.wish, cx);
                }
            });
            return place.view.clone();
        }
        let diagrams = cx.weak_entity();
        // In a line that was there already nobody is writing yet.
        let wish = if is_unedited || !block.is_revealed {
            block.wish
        } else {
            PageWish::default()
        };
        let view = cx.new(|cx| {
            DiagramView::new(
                block.target.clone(),
                block.replaces_picture,
                wish,
                editor.clone(),
                range.clone(),
                diagrams,
                window,
                cx,
            )
        });
        self.places.push(Place {
            range: range_in_note,
            earlier_ranges: Vec::new(),
            in_embed,
            target: block.target.clone(),
            view: view.clone(),
        });
        view
    }

    pub(super) fn all_views(&self) -> Vec<Entity<DiagramView>> {
        self.places.iter().map(|place| place.view.clone()).collect()
    }

    /// The place these lines have been so far, from now on found at `range`.
    fn known_place(
        &mut self,
        target: &PageTarget,
        range: &Range<Anchor>,
        in_embed: &[usize],
        snapshot: &MultiBufferSnapshot,
    ) -> Option<&Place> {
        let start = range.start.to_offset(snapshot);
        let start_row = range.start.to_point(snapshot).row;
        let starts_here = |range: &Range<Anchor>| {
            range.start.to_offset(snapshot) == start && range.end.to_offset(snapshot) > start
        };
        let find = |is_it: &dyn Fn(&Place) -> bool| {
            self.places.iter().position(|place| {
                place.target == *target && place.in_embed == in_embed && is_it(place)
            })
        };
        if let Some(index) = find(&|place| starts_here(&place.range)) {
            let place = self.places.get_mut(index)?;
            // What was put in after it, such as a copy, is not part of it.
            place.range.end = range.end;
            return Some(place);
        }
        // A line was put in before it, where its range began.
        let index = find(&|place| {
            place.range.start.to_offset(snapshot) < start
                && start < place.range.end.to_offset(snapshot)
        })
        .or_else(|| {
            find(&|place| {
                place.is_taken_out(snapshot) && place.earlier_ranges.iter().any(starts_here)
            })
        })
        // The editor moves a line by taking it out and putting it in again.
        .or_else(|| {
            find(&|place| {
                place.is_taken_out(snapshot)
                    && place.range.start.to_point(snapshot).row.abs_diff(start_row) <= 1
            })
        })?;
        let place = self.places.get_mut(index)?;
        place.move_to(range.clone());
        Some(place)
    }

    /// Has the blocks get the height they turned out to need, once whatever is
    /// going on is over. Left to find out while laying out a frame, an editor
    /// gives up when block after block shrinks, and lets the text move.
    fn schedule_resize(&mut self, cx: &mut Context<Self>) {
        if self.is_resize_scheduled {
            return;
        }
        self.is_resize_scheduled = true;
        let diagrams = cx.weak_entity();
        cx.defer(move |cx| {
            let Ok(editors) = diagrams.update(cx, |diagrams, _| {
                diagrams.is_resize_scheduled = false;
                diagrams
                    .editors
                    .retain(|editor, _| editor.upgrade().is_some());
                diagrams
                    .unmeasured_editors
                    .retain(|editor| editor.upgrade().is_some());
                diagrams
                    .editors
                    .keys()
                    .chain(&diagrams.unmeasured_editors)
                    .cloned()
                    .collect::<Vec<_>>()
            }) else {
                return;
            };
            for editor in editors.iter().filter_map(|editor| editor.upgrade()) {
                cx.with_window(editor.entity_id(), |window, cx| {
                    editor.update(cx, |editor, cx| resize_blocks(editor, window, cx));
                });
            }
        });
    }

    // --- Pages beside pictures ---

    /// Looks for a page beside a picture that is being drawn, once.
    pub(crate) fn look_beside(
        &mut self,
        editor: &WeakEntity<Editor>,
        picture: &Path,
        cx: &mut Context<Self>,
    ) {
        let page = page_beside(picture);
        if let Some(told) = self.pages_for_pictures.get_mut(&page) {
            // The callout that draws it was made before the picture's file was
            // found.
            if told.insert(editor.clone()) {
                recompute_later([editor.clone()], cx);
            }
            return;
        }
        self.editors_with_pictures.insert(editor.clone());
        if self.neighbors.contains_key(&page) {
            return;
        }
        let Some(fs) = self.fs.clone() else {
            return;
        };
        #[cfg(test)]
        {
            self.look_count += 1;
        }
        let look = cx.spawn({
            let page = page.clone();
            async move |this, cx| {
                let is_there = cx
                    .background_spawn({
                        let page = page.clone();
                        async move { fs.is_file(&page).await }
                    })
                    .await;
                this.update(cx, |this, cx| {
                    if is_there {
                        this.read_neighbor(page, cx);
                    } else {
                        this.neighbors.insert(page, Neighbor::Unusable);
                    }
                })
                // The note was closed.
                .ok();
            }
        });
        self.neighbors
            .insert(page, Neighbor::Looking { _task: look });
    }

    fn read_neighbor(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(store) = self.store(cx) else {
            return;
        };
        let page = store.update(cx, |store, cx| store.show(&path, cx));
        let changes = cx.observe(page.page(), {
            let path = path.clone();
            move |this, _, cx| this.neighbor_changed(&path, cx)
        });
        self.neighbors.insert(
            path.clone(),
            Neighbor::Reading {
                page,
                _changes: changes,
            },
        );
        self.neighbor_changed(&path, cx);
    }

    fn neighbor_changed(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(Neighbor::Reading { page, .. }) = self.neighbors.get(path) else {
            return;
        };
        match page.page().read(cx).state() {
            DiagramState::Reading => {}
            DiagramState::Ready(_) => {
                self.neighbors.remove(path);
                let editors = std::mem::take(&mut self.editors_with_pictures);
                self.pages_for_pictures
                    .insert(path.to_path_buf(), editors.clone());
                recompute_later(editors, cx);
            }
            DiagramState::Unusable => {
                self.neighbors
                    .insert(path.to_path_buf(), Neighbor::Unusable);
            }
        }
    }

    /// The page has no drawings anymore.
    pub(crate) fn show_picture_again(&mut self, page: &Path, cx: &mut Context<Self>) {
        if self.pages_for_pictures.remove(page).is_some() {
            self.neighbors
                .insert(page.to_path_buf(), Neighbor::Unusable);
            recompute_later(self.editors.keys().cloned(), cx);
        }
    }
}

/// Once whatever is going on in the editors is over.
fn recompute_later(editors: impl IntoIterator<Item = WeakEntity<Editor>>, cx: &mut App) {
    let editors = editors.into_iter().collect::<Vec<_>>();
    cx.defer(move |cx| {
        for editor in editors.iter().filter_map(|editor| editor.upgrade()) {
            editor.update(cx, recompute);
        }
    });
}

/// `above` is the room above it, in rows.
fn rows_for(height: Pixels, above: f32, line_height: Pixels) -> u32 {
    ((height / line_height + above).ceil() as u32).max(1)
}

/// The size of the text in an editor none of whose diagrams has been drawn. The
/// text may be narrower than this, which shows when one is.
fn estimated_metrics(editor: &Editor, cx: &App) -> Option<TextMetrics> {
    let mut size = editor.last_bounds()?.size;
    if let Some(column) = editor.page_column(cx) {
        size.width = column.text_width(size.width);
    }
    let line_count = editor.visible_line_count().filter(|count| *count > 0.)?;
    Some(TextMetrics {
        text_width: f32::from(size.width),
        em_width: 0.,
        line_height: f32::from(size.height) / line_count as f32,
    })
}

fn resize_blocks(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let diagrams = addon.diagrams.clone();
    let blocks = addon
        .applied_blocks
        .iter()
        .filter_map(|block| {
            let above = room_above(editor, block.block_id);
            Some((block.block_id, PageBlock::of(block)?, above))
        })
        .collect::<Vec<_>>();
    let weak_editor = cx.weak_entity();
    let estimated_metrics = estimated_metrics(editor, cx);
    let snapshot = editor.display_snapshot(cx);
    let heights = diagrams.update(cx, |diagrams, cx| {
        if let Some(metrics) = estimated_metrics {
            diagrams.unmeasured_editors.remove(&weak_editor);
            diagrams
                .editors
                .entry(weak_editor.clone())
                .or_insert(metrics);
        }
        blocks
            .into_iter()
            .filter_map(|(id, block, above)| {
                let height = snapshot.block_for_id(BlockId::Custom(id))?.height();
                let rows = diagrams.present_rows(&weak_editor, Some(&block), above, cx);
                (rows != height).then_some((id, rows))
            })
            .collect::<HashMap<_, _>>()
    });
    if heights.is_empty() {
        return;
    }
    // Where the top of the window is in a block, what is seen of the block is
    // its end, and that is what has to stay where it is, with the text below.
    let position = editor.scroll_position(cx);
    let cut_block = heights.keys().copied().find_map(|id| {
        let rows = block_rows(editor, id, cx)?;
        let is_cut = (rows.start as f64) < position.y && position.y < rows.end as f64;
        // The rows of a page are not all as high as a line.
        let height_seen =
            snapshot.visual_y_for_row(rows.end as f64) - snapshot.visual_y_for_row(position.y);
        is_cut.then_some((id, height_seen))
    });
    editor.resize_blocks(heights, None, cx);
    if let Some((id, height_seen)) = cut_block
        && let Some(rows) = block_rows(editor, id, cx)
    {
        let snapshot = editor.display_snapshot(cx);
        let top = snapshot.visual_y_for_row(rows.end as f64) - height_seen;
        let top = snapshot.row_for_visual_y(top.max(0.));
        editor.set_scroll_position(point(position.x, top), window, cx);
    }
}

/// The editor of the note, the lines in it that `range` is drawn for, and, if
/// that is an embed, where in the embed it is.
fn place_in_note(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    cx: &App,
) -> (WeakEntity<Editor>, Range<Anchor>, Vec<usize>) {
    let mut editor = editor.clone();
    let mut range = range.clone();
    let mut offsets = Vec::new();
    let mut is_embedded = false;
    while let Some((outer, outer_range)) = range_in_callout_parent(&editor, &range, cx) {
        is_embedded |= callout_parent(&editor, cx)
            .is_some_and(|parent| matches!(parent.mapping, BodyMapping::Embed));
        if let Some(editor) = editor.upgrade() {
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            offsets.push(range.start.to_offset(&snapshot).0);
        }
        editor = outer;
        range = outer_range;
    }
    // Elsewhere the lines in the note say it all, and stay right when the
    // callout is edited.
    if !is_embedded {
        offsets.clear();
    }
    (editor, range, offsets)
}

/// Turns the pictures that have a page with drawings beside them into that
/// page. Only for pages that were found and read before, so that parsing a note
/// never waits for the disk.
pub(crate) fn replace_pictures(
    markers: &mut MarkerSet,
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let diagrams = addon.diagrams.clone();
    if diagrams.read(cx).pages_for_pictures.is_empty() {
        return;
    }
    let directory = buffer_base_directory(editor, cx);
    let project = editor.project().cloned();
    let weak_editor = cx.weak_entity();
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let hidden = markers.hidden_offsets(&snapshot);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.image_files.start_in(directory);
    for block in markers.blocks.iter_mut().chain(&mut markers.pictures) {
        let BlockRenderKind::Image {
            wish, destination, ..
        } = &block.kind
        else {
            continue;
        };
        // One without an address has a label, which the note gives the address
        // for elsewhere.
        let source = if destination.is_none() {
            let start = block.range.start.to_offset(&snapshot);
            let text = snapshot
                .text_for_range(start..block.range.end.to_offset(&snapshot))
                .collect::<String>();
            let text = comments::without_ranges(&text, start.0, &hidden);
            format!("{text}\n\n{}", markers.definitions)
        } else {
            String::new()
        };
        let Some(destination) = image_destination(destination.as_deref(), &source) else {
            continue;
        };
        let file = addon
            .image_files
            .find(&destination, project.as_ref(), weak_editor.clone(), cx);
        let has_page = as_svg(file.as_ref()).is_some_and(|picture| {
            let pages = &diagrams.read(cx).pages_for_pictures;
            pages.contains_key(&page_beside(picture))
        });
        if has_page {
            block.kind = BlockRenderKind::SliderPage(PageLine::beside_picture(&destination, *wish));
        }
    }
}

/// Has a page looked for beside an SVG picture when the picture is drawn.
pub(crate) fn look_beside_picture(
    render: RenderBlock,
    file: Option<&Lookup>,
    diagrams: &Entity<NoteDiagrams>,
    editor: WeakEntity<Editor>,
) -> RenderBlock {
    let Some(picture) = as_svg(file).map(Path::to_path_buf) else {
        return render;
    };
    let diagrams = diagrams.clone();
    Arc::new(move |block_cx| {
        diagrams.update(block_cx.app, |diagrams, cx| {
            diagrams.look_beside(&editor, &picture, cx)
        });
        render(block_cx)
    })
}

/// A page may have appeared beside a picture, or have been given drawings.
pub(crate) fn files_changed(
    editor: &mut Editor,
    changes: &UpdatedEntriesSet,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let diagrams = addon.diagrams.clone();
    if diagrams.read(cx).neighbors.is_empty()
        || !changes
            .iter()
            .any(|(path, ..)| path.extension() == Some("html"))
    {
        return;
    }
    diagrams.update(cx, |diagrams, _| {
        diagrams
            .neighbors
            .retain(|_, neighbor| !matches!(neighbor, Neighbor::Unusable));
    });
    cx.notify();
}

pub(crate) fn render_page_block(
    diagrams: Entity<NoteDiagrams>,
    line: &PageLine,
    block: Option<PageBlock>,
    is_missing: bool,
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    indent_columns: u32,
) -> RenderBlock {
    let (PageSource::File(name) | PageSource::BesidePicture(name) | PageSource::Web(name)) =
        &line.source;
    let name = SharedString::from(name.clone());
    let view = OnceLock::new();
    Arc::new(move |block_cx| {
        let metrics = TextMetrics::of(&editor, block_cx);
        let line_height = block_cx.line_height;
        let room = TextRoom::of(&editor, indent_columns, block_cx);
        let (content, height): (AnyElement, Pixels) = match &block {
            Some(block) => {
                let view = view.get_or_init(|| {
                    diagrams.update(block_cx.app, |diagrams, cx| {
                        diagrams.view(&editor, &range, block, block_cx.window, cx)
                    })
                });
                let in_sight = block_cx.window.use_keyed_state(
                    ("mdlp-diagram", view.entity_id()),
                    block_cx.app,
                    |_, cx| InSight::new(view, cx),
                );
                view.update(block_cx.app, |view, cx| {
                    view.come_into_sight(in_sight.entity_id(), cx)
                });
                let diagram_size = diagrams.update(block_cx.app, |diagrams, cx| {
                    diagrams.editors.insert(editor.clone(), metrics);
                    diagrams.diagram_size(block, &metrics, cx)
                });
                let size = diagram_size.unwrap_or(size(room.width, line_height));
                let content = div()
                    .w(size.width)
                    .h(size.height)
                    .debug_selector(|| {
                        let name = Path::new(name.as_ref()).file_stem().unwrap_or_default();
                        format!("mdlp-page-{}", name.to_string_lossy())
                    })
                    // Not `cached`, which would do nothing: a pane is such a
                    // view, and GPUI draws all of one anew if any of it has
                    // changed. The view itself keeps the outlines it built.
                    .child(view.clone());
                (content.into_any_element(), size.height)
            }
            None => {
                let muted = block_cx.app.theme().colors().text_muted;
                let name = note_files::render_absent_image(&name, is_missing, muted);
                (name, line_height)
            }
        };
        let content = page::placed_ink(&editor, content, block_cx.block_id, block_cx.app);
        let is_page = Look::of_weak(&editor, block_cx.app).is_reading();
        let rows = rows_for(height, 0., line_height);
        if !is_page && rows != block_cx.height {
            diagrams.update(block_cx.app, |diagrams, cx| diagrams.schedule_resize(cx));
        }
        // A page gives the block the height of what is in it, and room above. Elsewhere it takes
        // whole rows, a pixel less, so that rounding cannot make it a row taller.
        let whole_rows = |rows: u32| line_height * rows as f32 - px(1.);
        div()
            .when(!is_page, |this| this.h(whole_rows(block_cx.height)))
            // In its own rows, so that it stays where it is when the block gets its height.
            .child(
                room.in_the_middle(content)
                    .h(if is_page { height } else { whole_rows(rows) }),
            )
            .on_mouse_down(
                MouseButton::Left,
                reveal_source_on_mouse_down(editor.clone(), range.start),
            )
            .into_any_element()
    })
}

// --- From the text and back ---

/// Has ↓ and ↑ step onto a diagram next to the cursor's row.
pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> [Subscription; 2] {
    use zed_actions::editor::{MoveDown, MoveUp};
    [
        step_onto_with::<MoveDown>(true, editor, cx),
        step_onto_with::<MoveUp>(false, editor, cx),
    ]
}

fn step_onto_with<A: Action>(
    onward: bool,
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<A>(move |_, window, cx| {
        let is_on_diagram = weak_editor
            .upgrade()
            .is_some_and(|editor| step_from_cursor(&editor, onward, window, cx));
        if !is_on_diagram {
            cx.propagate();
        }
    })
}

fn step_from_cursor(
    editor: &Entity<Editor>,
    onward: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let cursor = editor.update(cx, |editor, cx| {
        let has_diagrams = editor
            .addon::<LivePreviewAddon>()
            .is_some_and(|addon| addon.applied_blocks.iter().any(|block| is_page(block)));
        if !has_diagrams
            || editor.selections.count() != 1
            || !editor.focus_handle(cx).is_focused(window)
        {
            return None;
        }
        let snapshot = editor.display_snapshot(cx);
        let selection = editor.selections.newest_display(&snapshot);
        let row = selection.is_empty().then(|| selection.head().row().0)?;
        let next_row = if onward { row + 1 } else { row.checked_sub(1)? };
        let page = page_at(editor, next_row, onward, cx)?;
        let column = match selection.goal {
            SelectionGoal::HorizontalPosition(x) => px(x as f32),
            _ => {
                let layout = editor.text_layout_details(window, cx);
                snapshot.x_for_display_point(selection.head(), &layout)
            }
        };
        Some((page, column))
    });
    let Some((page, column)) = cursor else {
        return false;
    };
    step_onto(editor, page, Some(column), window, cx);
    true
}

fn is_page(block: &AppliedBlock) -> bool {
    matches!(block.kind, BlockRenderKind::SliderPage(_))
}

/// A block of the note itself that shows a page.
struct PageInNote {
    rows: Range<u32>,
    range: Range<Anchor>,
    block: PageBlock,
}

/// The page that starts on `row`, or on the way back ends there.
fn page_at(
    note: &mut Editor,
    row: u32,
    onward: bool,
    cx: &mut Context<Editor>,
) -> Option<PageInNote> {
    let pages = note
        .addon::<LivePreviewAddon>()?
        .applied_blocks
        .iter()
        .filter_map(|block| Some((block.block_id, block.range.clone(), PageBlock::of(block)?)))
        .collect::<Vec<_>>();
    pages.into_iter().find_map(|(id, range, block)| {
        let rows = block_rows(note, id, cx)?;
        let edge = if onward {
            rows.start
        } else {
            rows.end.checked_sub(1)?
        };
        (edge == row).then_some(PageInNote { rows, range, block })
    })
}

/// Gives the keys to a diagram. `column` is where the cursor came from, as a
/// distance from the left side of the text.
fn step_onto(
    note: &Entity<Editor>,
    page: PageInNote,
    column: Option<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let diagrams = note.update(cx, |note, cx| {
        bring_into_sight(note, page.rows, window, cx);
        crate::reading::uncover(note, page.range.clone(), cx);
        let addon = note.addon::<LivePreviewAddon>()?;
        Some(addon.diagrams.clone())
    });
    let Some(diagrams) = diagrams else {
        return;
    };
    let editor = note.downgrade();
    let view = diagrams.update(cx, |diagrams, cx| {
        diagrams.view(&editor, &page.range, &page.block, window, cx)
    });
    view.update(cx, |view, cx| view.step_onto(column, window, cx));
}

fn block_rows(
    editor: &mut Editor,
    id: CustomBlockId,
    cx: &mut Context<Editor>,
) -> Option<Range<u32>> {
    let start = editor.row_for_block(id, cx)?.0;
    let height = editor
        .display_snapshot(cx)
        .block_for_id(BlockId::Custom(id))?
        .height();
    Some(start..start + height)
}

fn bring_into_sight(
    editor: &mut Editor,
    rows: Range<u32>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let Some(visible) = editor.visible_line_count() else {
        return;
    };
    let position = editor.scroll_position(cx);
    // The top is what counts if not all of it fits.
    let top = position
        .y
        .max(rows.end as f64 - visible)
        .min(rows.start as f64);
    if top != position.y {
        editor.set_scroll_position(point(position.x, top), window, cx);
    }
}

/// Where the keys go from a diagram.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Way {
    /// Whatever comes before it, be it another diagram or text.
    Back,
    Onward,
    /// The text after it, past all other diagrams.
    ToText,
}

impl Way {
    /// Whether a note being read moves on or back. There is no cursor to put anywhere, so for its
    /// text it can stay as it is.
    fn on_page(self) -> Option<bool> {
        match self {
            Self::Back => Some(false),
            Self::Onward => Some(true),
            Self::ToText => None,
        }
    }
}

/// Before the note takes the keys: a diagram that has them would later take them back.
pub(crate) fn leave_focused(note: &Editor, window: &Window, cx: &mut App) {
    let Some(addon) = note.addon::<LivePreviewAddon>() else {
        return;
    };
    let views = addon.diagrams.read(cx).places.iter();
    let views = views.map(|place| place.view.clone()).collect::<Vec<_>>();
    for view in views {
        view.update(cx, |view, _| view.leave_if_focused(window));
    }
}

/// Goes from the diagram that is at `range` in the note to another, or puts the
/// cursor in the text, at `column` if it came from one.
pub(crate) fn leave(
    note: &Entity<Editor>,
    range: &Range<Anchor>,
    way: Way,
    column: Option<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if note.update(cx, |note, cx| {
        reading::leave_widget(note, way.on_page(), window, cx)
    }) {
        return;
    }
    let onward = way != Way::Back;
    let (next_row, next_page) = note.update(cx, |note, cx| {
        let mut next_row = row_beside(note, range, onward, cx);
        let mut next_page = next_row.and_then(|row| page_at(note, row, onward, cx));
        while way == Way::ToText
            && let Some(page) = next_page.take()
        {
            next_row = row_beside(note, &page.range, onward, cx);
            next_page = next_row.and_then(|row| page_at(note, row, onward, cx));
        }
        (next_row, next_page)
    });
    if let Some(page) = next_page {
        step_onto(note, page, column, window, cx);
        return;
    }
    note.update(cx, |note, cx| {
        let display_snapshot = note.display_snapshot(cx);
        let snapshot = display_snapshot.buffer_snapshot();
        let position = match next_row {
            Some(row) => {
                let row = DisplayRow(row);
                let column = column.map_or(0, |x| {
                    let layout = note.text_layout_details(window, cx);
                    display_snapshot.display_column_for_x(row, x, &layout)
                });
                display_snapshot
                    .clip_point(DisplayPoint::new(row, column), Bias::Left)
                    .to_point(&display_snapshot)
            }
            // At an end of the note there is only its own line.
            None if onward => {
                let row = range.end.to_point(snapshot).row;
                Point::new(row, snapshot.line_len(MultiBufferRow(row)))
            }
            None => range.start.to_point(snapshot),
        };
        let goal = column.map_or(SelectionGoal::None, |x| {
            SelectionGoal::HorizontalPosition(x.into())
        });
        note.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([position..position]);
            // The end of a line that is a diagram has no place on the screen.
            if next_row.is_some() {
                selections.move_cursors_with(&mut |_, cursor, _| (cursor, goal));
            }
        });
        window.focus(&note.focus_handle(cx), cx);
    });
}

/// The row after or before the diagram that is at `range`, or the callout it is
/// in. `None` at that end of the note.
fn row_beside(
    note: &mut Editor,
    range: &Range<Anchor>,
    onward: bool,
    cx: &mut Context<Editor>,
) -> Option<u32> {
    let snapshot = note.buffer().read(cx).snapshot(cx);
    let start = range.start.to_offset(&snapshot);
    let id = note
        .addon::<LivePreviewAddon>()?
        .applied_blocks
        .iter()
        .find(|block| {
            block.range.start.to_offset(&snapshot) <= start
                && start <= block.range.end.to_offset(&snapshot)
        })?
        .block_id;
    let rows = block_rows(note, id, cx)?;
    if onward {
        let last_row = note.display_snapshot(cx).max_point().row().0;
        (rows.end <= last_row).then_some(rows.end)
    } else {
        rows.start.checked_sub(1)
    }
}

#[cfg(test)]
impl NoteDiagrams {
    /// From the top of the note to the bottom, callouts included.
    pub(crate) fn views(&self, editor: &Entity<Editor>, cx: &App) -> Vec<Entity<DiagramView>> {
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let mut places = self.places.iter().collect::<Vec<_>>();
        places.sort_by_key(|place| {
            (
                place.range.start.to_offset(&snapshot),
                place.in_embed.clone(),
            )
        });
        places.iter().map(|place| place.view.clone()).collect()
    }
}
