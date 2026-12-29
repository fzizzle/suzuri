//! Decide how far to measure from the destination using the new heights. Do not
//! advance by the old span of a block that might turn out to take one line.

use super::*;
use editor::{
    RowExt as _,
    display_map::{Block, BlockId, DisplayRow, DisplaySnapshot},
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Instant,
};

/// A change in one editor also changes the size of its enclosing block. The
/// links are weak so the cache cannot keep an evicted body editor alive.
#[derive(Default)]
pub(super) struct Version {
    revision: Cell<u64>,
    awaiting_parse: Cell<bool>,
    parent: RefCell<Option<Container>>,
    dirty: RefCell<HashSet<CustomBlockId>>,
}

struct Container {
    version: Weak<Version>,
    block: CustomBlockId,
}

impl Version {
    pub(super) fn reparsed(&self) {
        // A synchronous parse can announce itself just after the first layout
        // has already used its result. Only a genuinely pending parse is new.
        if self.awaiting_parse.replace(false) {
            self.changed();
        }
    }

    pub(super) fn changed(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
        if let Some(container) = self.parent.borrow().as_ref()
            && let Some(parent) = container.version.upgrade()
            && parent.dirty.borrow_mut().insert(container.block)
        {
            parent.changed();
        }
    }
}

struct Body {
    top: Pixels,
    editor: WeakEntity<Editor>,
    revision: u64,
    /// The height holds without the editor.
    is_final: bool,
    _wrap: Option<Subscription>,
}

pub(super) struct Measured {
    body: Option<Body>,
    pub(super) rows: HashMap<Option<usize>, Range<Pixels>>,
    resource: Option<Status>,
}

impl Measured {
    fn new(
        id: CustomBlockId,
        body: Option<(WeakEntity<Editor>, Pixels)>,
        parent: &VersionLink,
        resource: Option<Status>,
        cx: &mut App,
    ) -> Self {
        let body = body.and_then(|(editor, top)| {
            let child = editor.upgrade()?;
            let child = child.read(cx);
            let map = child.display_map.clone();
            let pending = is_parsing(child, cx);
            let addon = child.addon::<LivePreviewAddon>()?;
            let heights = &addon.heights;
            let is_final = !heights.has_live_inputs && is_settled(child, cx);
            let outer = addon.callout.as_ref()?.editor.entity_id();
            let version = heights.version.clone();
            version.awaiting_parse.set(pending);
            version.parent.replace(Some(Container {
                version: Rc::downgrade(parent),
                block: id,
            }));
            let wrap = map.read(cx).is_rewrapping(cx).then(|| {
                let mut waiting = true;
                let version = Rc::downgrade(&version);
                App::observe(cx, &map, move |map, cx| {
                    if waiting
                        && !map.read(cx).is_rewrapping(cx)
                        && let Some(version) = version.upgrade()
                    {
                        waiting = false;
                        version.changed();
                        cx.notify(outer);
                    }
                })
            });
            Some(Body {
                top,
                editor,
                revision: version.revision.get(),
                is_final,
                _wrap: wrap,
            })
        });
        // What the box has told of itself while it was measured is in this height.
        parent.dirty.borrow_mut().remove(&id);
        Self {
            resource,
            body,
            rows: HashMap::default(),
        }
    }

    pub(super) fn body(&self) -> Option<(Entity<Editor>, Pixels)> {
        let body = self.body.as_ref()?;
        Some((body.editor.upgrade()?, body.top))
    }

    pub(super) fn is_final(&self) -> bool {
        self.body.as_ref().is_none_or(|body| body.is_final)
    }

    fn current(&self, needs_body: bool, cx: &App) -> bool {
        if self.resource == Some(Status::Pending) {
            return false;
        }
        self.body.as_ref().is_none_or(|body| {
            // An evicted editor can still tell us how tall its box is. At
            // the target we need its new row map as well as that height.
            body.editor
                .upgrade()
                .map_or(body.is_final && !needs_body, |editor| {
                    editor
                        .read(cx)
                        .addon::<LivePreviewAddon>()
                        .is_some_and(|addon| {
                            let child = &addon.heights;
                            child.version.revision.get() == body.revision && !child.has_live_inputs
                        })
                })
        })
    }
}

pub(super) type VersionLink = Rc<Version>;

/// A block id lasts exactly as long as its BlockInputs, apart from an open
/// formula and the boxes around it. The latter are measured while editing.
#[derive(PartialEq)]
pub(super) struct Inputs {
    pub(super) above: f32,
    pub(super) left: Pixels,
    pub(super) live: bool,
    pub(super) distant: bool,
    /// In the same order as the block's keys. Replacing one pending result
    /// with a failure can change the size, even if another key still waits.
    pub(super) formulas: Vec<Status>,
    pub(super) cells: Vec<gpui::EntityId>,
    pub(super) page: Option<Status>,
    pub(super) link: Option<Status>,
    /// An embedded section of the current note can keep its block as it changes.
    pub(super) section: Option<gpui::SharedString>,
}

struct Pass<'a> {
    editor: &'a Entity<Editor>,
    space: BlockSpace<'a>,
    map: &'a DisplaySnapshot,
    version: VersionLink,
    sizes: HashMap<CustomBlockId, f64>,
    measured: HashMap<CustomBlockId, Measured>,
    visited: HashSet<CustomBlockId>,
    live: bool,
}

impl Pass<'_> {
    fn rows(&mut self, block: &Block, needs_body: bool, window: &mut Window, cx: &mut App) -> f64 {
        let BlockId::Custom(id) = block.id() else {
            return f64::from(block.height());
        };
        let Some(addon) = self.editor.read(cx).addon::<LivePreviewAddon>() else {
            return f64::from(block.height());
        };
        let heights = &addon.heights;
        let Some(input) = heights.inputs.get(&id) else {
            return f64::from(block.height());
        };
        let exact = self.map.uses_exact_heights();
        let is_known = self.sizes.contains_key(&id)
            || heights.given.contains_key(&id)
            || !input.live
                && heights
                    .measured
                    .get(&id)
                    .is_some_and(|it| it.current(needs_body, cx));
        let is_table = matches!(self.editor.read(cx).addon::<LivePreviewAddon>().and_then(|a| a.applied_blocks.iter().find(|b| b.block_id == id)).map(|b| &b.kind), Some(BlockRenderKind::Table(_)));
        if is_table { eprintln!("DBG Pass::rows table id={:?} known={} live={} measured={} blockheight={}", id, is_known, input.live, heights.measured.contains_key(&id), block.height()); }
        if !is_known {
            let live = input.live;
            heights.resource.set(None);
            heights.table.borrow_mut().clear();
            heights.open_row.set(None);
            let Some(size) = self.space.measure(self.editor, block, exact, window, cx) else {
                return f64::from(block.height());
            };
            let resource = self
                .editor
                .read(cx)
                .addon::<LivePreviewAddon>()
                .and_then(|addon| addon.heights.resource.take());
            let mut measured = Measured::new(id, size.body, &self.version, resource, cx);
            if let Some(addon) = self.editor.read(cx).addon::<LivePreviewAddon>() {
                if let Some(row) = addon.heights.open_row.take() {
                    measured.rows.insert(None, row);
                }
                let origin = window.pixel_snap(window.element_offset().y);
                for (index, layout) in addon.heights.table.borrow_mut().drain(..) {
                    let bounds = window.layout_bounds(layout);
                    measured
                        .rows
                        .insert(index, (bounds.top() - origin)..(bounds.bottom() - origin));
                }
            }
            self.live |= live || !measured.current(false, cx);
            if is_table { eprintln!("DBG Pass::rows table measured id={:?} rows={} ({} px) live={}", id, size.rows, f32::from(self.space.line_height), live); }
            self.measured.insert(id, measured);
            self.sizes.insert(id, size.rows);
        }
        if needs_body
            && let Some(addon) = self.editor.read(cx).addon::<LivePreviewAddon>()
            && let Some(body) = self
                .measured
                .get(&id)
                .or_else(|| addon.heights.measured.get(&id))
                .and_then(|it| it.body.as_ref())
        {
            addon.body_cache.lock().at_target(body.editor.entity_id());
        }
        self.visited.insert(id);
        self.sizes
            .get(&id)
            .copied()
            .unwrap_or_else(|| self.map.rows_of(block))
    }

    /// Take a screen at a time in each direction, including the block that
    /// crosses the edge. All row numbers belong to the same immutable map.
    fn around(&mut self, at: f64, screen: f64, target: bool, window: &mut Window, cx: &mut App) {
        let map = self.map;
        let end = map.max_point().row().0 + 1;
        let line = (at.floor() as u32).min(end);
        let y = |row: u32| map.visual_y_for_row(f64::from(row));
        let mut left = screen * 2. + (screen - y(line)).max(0.);
        let mut last = line;
        for (start, block) in map.blocks_in_range(DisplayRow(line)..DisplayRow(end)) {
            left -= y(start.0.max(last)) - y(last);
            if left < 0. {
                return self.above(line, screen, window, cx);
            }
            let rows = self.rows(block, target && start.0 <= line, window, cx);
            if start.0 >= line {
                left -= rows;
            }
            last = start.0 + block.height();
        }
        let missing = (left - (y(end) - y(last))).max(0.);
        self.above(line, screen + missing, window, cx);
    }

    fn above(&mut self, mut end: u32, mut left: f64, window: &mut Window, cx: &mut App) {
        let map = self.map;
        let y = |row: u32| map.visual_y_for_row(f64::from(row));
        while end > 0 && left >= 0. {
            let start = (map.row_for_visual_y((y(end) - left).max(0.)).floor() as u32).min(end - 1);
            let blocks = map
                .blocks_in_range(DisplayRow(start)..DisplayRow(end))
                .collect::<Vec<_>>();
            for (row, block) in blocks.into_iter().rev() {
                let bottom = row.0 + block.height();
                left -= y(end) - y(bottom.min(end));
                if left < 0. {
                    return;
                }
                let rows = self.rows(block, false, window, cx);
                if bottom <= end {
                    left -= rows;
                }
                end = row.0;
            }
            if end > start {
                left -= y(end) - y(start);
                end = start;
            }
        }
    }
}

pub(super) fn prepare(
    editor: &Entity<Editor>,
    space: BlockSpace,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let (map, scroll, destination, mut waiting, sizes, version) =
        editor.update(cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            let scroll = editor.scroll_position(cx).y;
            let destination = editor.block_destination(&map);
            let addon = editor.addon_mut::<LivePreviewAddon>().expect("a note");
            let heights = &mut addon.heights;
            for id in heights.version.dirty.take() {
                if heights.measured.remove(&id).is_some()
                    && heights.inputs.get(&id).is_some_and(|input| input.distant)
                {
                    heights.waiting.push(id);
                }
            }
            (
                map,
                scroll,
                destination,
                std::mem::take(&mut heights.waiting),
                std::mem::take(&mut heights.install),
                heights.version.clone(),
            )
        });
    let mut pass = Pass {
        editor,
        space,
        map: &map,
        version,
        sizes,
        visited: HashSet::default(),
        measured: HashMap::default(),
        live: false,
    };
    if let Some(viewport) = space.viewport {
        let screen = f64::from(viewport.height / space.line_height).max(1.);
        pass.around(scroll, screen, false, window, cx);
        if let Some(at) = destination {
            pass.around(at, screen, true, window, cx);
        }
        let started = Instant::now();
        waiting.retain(|id| !pass.visited.contains(id));
        while started.elapsed() < Duration::from_millis(3)
            && let Some(id) = waiting.pop()
        {
            if !pass.visited.contains(&id)
                && let Some(block) = map.block_for_id(BlockId::Custom(id))
            {
                pass.rows(&block, false, window, cx);
            }
        }
        if !waiting.is_empty() {
            window.request_animation_frame();
        }
    } else {
        for (_, block) in map.blocks_in_range(DisplayRow(0)..map.max_point().row().next_row()) {
            pass.rows(block, false, window, cx);
        }
        waiting.clear();
    }
    editor.update(cx, |editor, cx| {
        let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
            return false;
        };
        let heights = &mut addon.heights;
        heights.measured.extend(pass.measured);
        heights.has_live_inputs = pass.live;
        heights.waiting = waiting;
        !pass.sizes.is_empty() && editor.set_block_heights_ahead(pass.sizes, cx)
    })
}
