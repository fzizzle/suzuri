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
    StyleRefinement, Subscription, Task, WeakEntity, Window, point, px, size,
};
use language::Bias;
use multi_buffer::{Anchor, MultiBufferRow, ToOffset as _, ToPoint as _};
use project::{Fs, UpdatedEntriesSet};
use text::Point;
use ui::prelude::*;

use super::{
    diagram::Canvas,
    lines::{PageLine, PageSource},
    store::{DiagramState, DiagramStore, PageShape, ShownPage},
    view::{CAPTION_HEIGHT, DiagramView, InSight, PageTarget, SLIDER_HEIGHT},
};
use crate::{
    AppliedBlock, BlockRenderKind, BodyMapping, LivePreviewAddon, MarkerSet, buffer_base_directory,
    callout_parent,
    column::TextRoom,
    note_files::{self, Lookup},
    pdf_page::{TextMetrics, UNKNOWN_METRICS},
    range_in_callout_parent, reading, recompute, reveal_source_on_mouse_down,
};

/// Close to most drawings, for a page that was never read.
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
    display_width: Option<f32>,
    indent_columns: u32,
}

impl PageBlock {
    /// `None` if the block shows no page, or one whose file is not there.
    pub(crate) fn new(
        kind: &BlockRenderKind,
        file: Option<&Lookup>,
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
            display_width: line.display_width,
            indent_columns,
        })
    }

    fn of(block: &AppliedBlock) -> Option<Self> {
        Self::new(&block.kind, block.image_file.as_ref(), block.indent_columns)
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

/// A place in the note that shows a page.
struct Place {
    /// Its line in the note, or that of the embed it is in.
    range: Range<Anchor>,
    /// Where it is in the embed, and in what that is in.
    in_embed: Vec<usize>,
    target: PageTarget,
    view: Entity<DiagramView>,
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
    /// The editors in which an SVG picture has been drawn.
    editors_with_pictures: HashSet<WeakEntity<Editor>>,
    neighbors: HashMap<PathBuf, Neighbor>,
    pages_for_pictures: HashSet<PathBuf>,
    is_resize_scheduled: bool,
}

impl NoteDiagrams {
    pub(crate) fn new(fs: Option<Arc<dyn Fs>>, cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self {
            fs,
            places: Vec::new(),
            editors: HashMap::default(),
            editors_with_pictures: HashSet::default(),
            neighbors: HashMap::default(),
            pages_for_pictures: HashSet::default(),
            is_resize_scheduled: false,
        })
    }

    pub(crate) fn store(&self, cx: &mut Context<Self>) -> Option<Entity<DiagramStore>> {
        Some(DiagramStore::global(self.fs.as_ref()?, cx))
    }

    /// The height to give a block, or that of the line of text that stands in
    /// for a page without a diagram.
    pub(crate) fn rows(
        &self,
        editor: &WeakEntity<Editor>,
        block: Option<&PageBlock>,
        cx: &mut Context<Self>,
    ) -> u32 {
        let metrics = self.editors.get(editor).copied().unwrap_or(UNKNOWN_METRICS);
        block
            .and_then(|block| self.diagram_size(block, &metrics, cx))
            .map_or(1, |size| rows_for(size.height, px(metrics.line_height)))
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
        let (canvas, has_caption) = match self.store(cx)?.read(cx).shape(path) {
            Some(PageShape::Diagram {
                canvas,
                has_caption,
            }) => (canvas, has_caption),
            Some(PageShape::Unusable) => return None,
            None => (UNKNOWN_CANVAS, false),
        };
        let available = metrics.text_width - metrics.em_width * block.indent_columns as f32;
        let width = block
            .display_width
            .unwrap_or(canvas.width)
            .min(canvas.width)
            .min(available)
            .round()
            .max(1.);
        let height = width * (canvas.height / canvas.width) + SLIDER_HEIGHT;
        let caption = if has_caption { CAPTION_HEIGHT } else { 0. };
        Some(size(px(width), px((height + caption).ceil())))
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
        let known = snapshot.and_then(|snapshot| {
            let start = range_in_note.start.to_offset(&snapshot);
            self.places.iter().find(|place| {
                place.target == block.target
                    && place.in_embed == in_embed
                    && place.range.start.to_offset(&snapshot) == start
                    // What was deleted has shrunk to where something else may
                    // be now. Undo gives it back.
                    && place.range.end.to_offset(&snapshot) > start
            })
        });
        if let Some(place) = known {
            place.view.update(cx, |view, _| {
                view.move_to(editor.clone(), range.clone());
            });
            return place.view.clone();
        }
        let diagrams = cx.weak_entity();
        let view = cx.new(|cx| {
            DiagramView::new(
                block.target.clone(),
                block.replaces_picture,
                editor.clone(),
                range.clone(),
                diagrams,
                window,
                cx,
            )
        });
        self.places.push(Place {
            range: range_in_note,
            in_embed,
            target: block.target.clone(),
            view: view.clone(),
        });
        view
    }

    /// Has the blocks that turned out to be too high get their real height once
    /// the frame is over. Left to find out while laying it out, an editor gives
    /// up when block after block shrinks.
    fn schedule_resize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_resize_scheduled {
            return;
        }
        self.is_resize_scheduled = true;
        let diagrams = cx.weak_entity();
        window.defer(cx, move |_, cx| {
            let Ok(editors) = diagrams.update(cx, |diagrams, _| {
                diagrams.is_resize_scheduled = false;
                diagrams
                    .editors
                    .retain(|editor, _| editor.upgrade().is_some());
                diagrams.editors.keys().cloned().collect::<Vec<_>>()
            }) else {
                return;
            };
            for editor in editors.iter().filter_map(|editor| editor.upgrade()) {
                editor.update(cx, resize_blocks);
            }
        });
    }

    // --- Pages beside pictures ---

    /// Looks for a page beside a picture that is being drawn, once.
    fn look_beside(&mut self, editor: &WeakEntity<Editor>, picture: &Path, cx: &mut Context<Self>) {
        let page = page_beside(picture);
        if self.pages_for_pictures.contains(&page) {
            // The callout that draws it was made before the picture's file was
            // found.
            recompute_later([editor.clone()], cx);
            return;
        }
        self.editors_with_pictures.insert(editor.clone());
        if self.neighbors.contains_key(&page) {
            return;
        }
        let Some(fs) = self.fs.clone() else {
            return;
        };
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
                self.pages_for_pictures.insert(path.to_path_buf());
                recompute_later(self.editors_with_pictures.drain(), cx);
            }
            DiagramState::Unusable => {
                self.neighbors
                    .insert(path.to_path_buf(), Neighbor::Unusable);
            }
        }
    }

    /// The page has no drawings anymore.
    pub(crate) fn show_picture_again(&mut self, page: &Path, cx: &mut Context<Self>) {
        if self.pages_for_pictures.remove(page) {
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

fn rows_for(height: Pixels, line_height: Pixels) -> u32 {
    ((height / line_height).ceil() as u32).max(1)
}

fn resize_blocks(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let diagrams = addon.diagrams.clone();
    let blocks = addon
        .applied_blocks
        .iter()
        .filter_map(|block| Some((block.block_id, PageBlock::of(block)?)))
        .collect::<Vec<_>>();
    let weak_editor = cx.weak_entity();
    let snapshot = editor.display_snapshot(cx);
    let heights = diagrams.update(cx, |diagrams, cx| {
        blocks
            .into_iter()
            .filter_map(|(id, block)| {
                let height = snapshot.block_for_id(BlockId::Custom(id))?.height();
                let rows = diagrams.rows(&weak_editor, Some(&block), cx);
                (rows != height).then_some((id, rows))
            })
            .collect::<HashMap<_, _>>()
    });
    if !heights.is_empty() {
        editor.resize_blocks(heights, None, cx);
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
    let directory = buffer_base_directory(editor, cx);
    let project = editor.project().cloned();
    let weak_editor = cx.weak_entity();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let pages = &addon.diagrams.read(cx).pages_for_pictures;
    if pages.is_empty() {
        return;
    }
    let pages = pages.clone();
    addon.image_files.start_in(directory);
    for block in &mut markers.blocks {
        let BlockRenderKind::Image {
            display_width,
            destination: Some(destination),
            ..
        } = &block.kind
        else {
            continue;
        };
        let file = addon
            .image_files
            .find(destination, project.as_ref(), weak_editor.clone(), cx);
        if as_svg(file.as_ref()).is_some_and(|picture| pages.contains(&page_beside(picture))) {
            block.kind =
                BlockRenderKind::SliderPage(PageLine::beside_picture(destination, *display_width));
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
                    // Typing next to it, or a cursor that blinks, draws the
                    // note again but not this.
                    .child(
                        view.clone()
                            .cached(StyleRefinement::default().w(size.width).h(size.height)),
                    );
                (content.into_any_element(), size.height)
            }
            None => {
                let muted = block_cx.app.theme().colors().text_muted;
                let name = note_files::render_absent_image(&name, is_missing, muted);
                (name, line_height)
            }
        };
        let rows = rows_for(height, line_height);
        let is_too_high = rows < block_cx.height;
        if is_too_high {
            diagrams.update(block_cx.app, |diagrams, cx| {
                diagrams.schedule_resize(block_cx.window, cx)
            });
        }
        // A pixel less, so that rounding cannot make it a row taller.
        let whole_rows = |rows: u32| line_height * rows as f32 - px(1.);
        // On a page being read a block takes the room it needs.
        let height = if reading::is_read(&editor, block_cx.app) {
            height.min(whole_rows(rows))
        } else {
            whole_rows(rows)
        };
        div()
            .when(is_too_high, |this| this.h(whole_rows(block_cx.height)))
            // In its own rows, so that it stays where it is when the block gets its height.
            .child(room.in_the_middle(content).h(height))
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
    let row = editor.update(cx, |editor, cx| {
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
        selection.is_empty().then(|| selection.head().row())
    });
    let Some(row) = row else {
        return false;
    };
    let next = if onward {
        Some(row.0 + 1)
    } else {
        row.0.checked_sub(1)
    };
    next.is_some_and(|row| step_onto(editor, DisplayRow(row), onward, window, cx))
}

fn is_page(block: &AppliedBlock) -> bool {
    matches!(block.kind, BlockRenderKind::SliderPage(_))
}

/// Gives the focus to the diagram that starts on `row`, or on the way back ends
/// there. Returns false if there is none.
fn step_onto(
    note: &Entity<Editor>,
    row: DisplayRow,
    onward: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let found = note.update(cx, |note, cx| {
        let addon = note.addon::<LivePreviewAddon>()?;
        let diagrams = addon.diagrams.clone();
        let pages = addon
            .applied_blocks
            .iter()
            .filter_map(|block| Some((block.block_id, block.range.clone(), PageBlock::of(block)?)))
            .collect::<Vec<_>>();
        let (rows, range, block) = pages.into_iter().find_map(|(id, range, block)| {
            let rows = block_rows(note, id, cx)?;
            let edge = if onward { rows.start } else { rows.end - 1 };
            (edge == row.0).then_some((rows, range, block))
        })?;
        bring_into_sight(note, rows, window, cx);
        Some((diagrams, range, block))
    });
    let Some((diagrams, range, block)) = found else {
        return false;
    };
    let editor = note.downgrade();
    let view = diagrams.update(cx, |diagrams, cx| {
        diagrams.view(&editor, &range, &block, window, cx)
    });
    view.update(cx, |view, cx| view.take_focus(window, cx));
    true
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

/// Goes from a diagram to what is after it or before it: another diagram, or
/// the text. `range` is its place in the note.
pub(crate) fn leave(
    note: &Entity<Editor>,
    range: &Range<Anchor>,
    onward: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if note.update(cx, |note, cx| {
        reading::leave_widget(note, onward, window, cx)
    }) {
        return;
    }
    let next_row = note.update(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let start = range.start.to_offset(&snapshot);
        // The diagram itself, or the callout it is in.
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
        let last_row = note.display_snapshot(cx).max_point().row().0;
        if onward {
            (rows.end <= last_row).then_some(DisplayRow(rows.end))
        } else {
            rows.start.checked_sub(1).map(DisplayRow)
        }
    });
    if next_row.is_some_and(|row| step_onto(note, row, onward, window, cx)) {
        return;
    }
    note.update(cx, |note, cx| {
        let display_snapshot = note.display_snapshot(cx);
        let snapshot = display_snapshot.buffer_snapshot();
        let position = match next_row {
            Some(row) => display_snapshot
                .clip_point(DisplayPoint::new(row, 0), Bias::Left)
                .to_point(&display_snapshot),
            // At an end of the note there is only its own line.
            None if onward => {
                let row = range.end.to_point(snapshot).row;
                Point::new(row, snapshot.line_len(MultiBufferRow(row)))
            }
            None => range.start.to_point(snapshot),
        };
        note.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([position..position]);
        });
        window.focus(&note.focus_handle(cx), cx);
    });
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
