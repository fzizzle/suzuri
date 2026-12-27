//! Decide how far to measure from the destination using the new heights. Do not
//! advance by the old span of a block that might turn out to take one line.

use super::*;
use editor::{
    BlockSize, RowExt as _,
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
    editor: WeakEntity<Editor>,
    revision: u64,
    /// A settled box can leave the reserve without losing its total.
    reusable: bool,
    _wrap: Option<Subscription>,
    top: Pixels,
}

pub(super) struct Measured {
    rows: f64,
    body: Option<Body>,
    resource: Option<Status>,
}

impl Measured {
    fn new(
        id: CustomBlockId,
        size: BlockSize,
        parent: &VersionLink,
        resource: Option<Status>,
        cx: &mut App,
    ) -> Self {
        let body = size.body.and_then(|(editor, top)| {
            let child = editor.upgrade()?;
            let child = child.read(cx);
            let map = child.display_map.clone();
            let pending = is_parsing(child, cx);
            let addon = child.addon::<LivePreviewAddon>()?;
            let heights = &addon.heights;
            let reusable = !pending
                && !heights.has_live_inputs
                && heights.inputs.values().all(|input| {
                    input.cells.is_empty()
                        && input.page != Some(Status::Pending)
                        && input.link != Some(Status::Pending)
                        && !input.formulas.contains(&Status::Pending)
                });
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
                editor,
                top,
                revision: version.revision.get(),
                reusable: reusable && wrap.is_none(),
                _wrap: wrap,
            })
        });
        Self {
            rows: size.rows,
            resource,
            body,
        }
    }

    fn current(&self, cx: &App) -> bool {
        if self.resource == Some(Status::Pending) {
            return false;
        }
        self.body.as_ref().is_none_or(|body| {
            debug_assert!(f32::from(body.top).is_finite());
            body.editor.upgrade().map_or(body.reusable, |editor| {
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
    fn rows(&mut self, block: &Block, window: &mut Window, cx: &mut App) -> f64 {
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
        let rows = if let Some(rows) = self.sizes.get(&id).or_else(|| heights.given.get(&id)) {
            *rows
        } else if !input.live
            && let Some(measured) = heights.measured.get(&id).filter(|m| m.current(cx))
        {
            measured.rows
        } else {
            let live = input.live;
            heights.resource.set(None);
            let Some(size) = self.space.measure(self.editor, block, exact, window, cx) else {
                return f64::from(block.height());
            };
            let resource = self
                .editor
                .read(cx)
                .addon::<LivePreviewAddon>()
                .and_then(|addon| addon.heights.resource.take());
            let measured = Measured::new(id, size, &self.version, resource, cx);
            let rows = measured.rows;
            self.live |= live || !measured.current(cx);
            self.measured.insert(id, measured);
            rows
        };
        self.visited.insert(id);
        self.sizes.insert(id, rows);
        if exact { rows } else { rows.ceil() }
    }

    /// Take a screen at a time in each direction, including the block that
    /// crosses the edge. All row numbers belong to the same immutable map.
    fn around(&mut self, at: f64, screen: f64, window: &mut Window, cx: &mut App) {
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
            let rows = self.rows(block, window, cx);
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
                let rows = self.rows(block, window, cx);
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
        let screen = f64::from(viewport / space.line_height).max(1.);
        pass.around(scroll, screen, window, cx);
        if let Some(at) = destination {
            pass.around(at, screen, window, cx);
        }
        let started = Instant::now();
        waiting.retain(|id| !pass.visited.contains(id));
        while started.elapsed() < Duration::from_millis(3)
            && let Some(id) = waiting.pop()
        {
            if !pass.visited.contains(&id)
                && let Some(block) = map.block_for_id(BlockId::Custom(id))
            {
                pass.rows(&block, window, cx);
            }
        }
        if !waiting.is_empty() {
            window.request_animation_frame();
        }
    } else {
        for (_, block) in map.blocks_in_range(DisplayRow(0)..map.max_point().row().next_row()) {
            pass.rows(block, window, cx);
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

impl Heights {
    pub(crate) fn measured_rows(&self, id: CustomBlockId) -> Option<u32> {
        Some(self.measured.get(&id)?.rows.ceil() as u32)
    }

    #[cfg(test)]
    pub(crate) fn body_offset(&self, id: CustomBlockId) -> Option<Pixels> {
        Some(self.measured.get(&id)?.body.as_ref()?.top)
    }
}
