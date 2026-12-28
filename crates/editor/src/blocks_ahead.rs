//! SUZURI: measure the blocks of an add-on before the editor computes its scroll limits.
//! Only the owner knows which blocks can be measured without drawing and when the result expires.

use crate::{
    Editor, EditorStyle, GutterDimensions,
    display_map::{
        Block, BlockContext, BlockId, CustomBlockId, DisplaySnapshot, EditorMargins,
        ToDisplayPoint as _,
    },
};
use collections::HashMap;
use gpui::{
    AnyElement, App, AvailableSpace, Context, Entity, IntoElement, ParentElement as _, Pixels,
    Size, Styled as _, TextStyleRefinement, WeakEntity, Window, div, size,
};
use multi_buffer::Anchor;
use std::{any::TypeId, ops::Range};

/// True if the editor needs a fresh snapshot before scrolling. Run outside
/// an editor update so the widgets can read the editor they belong to.
pub type BeforeLayout = fn(&Entity<Editor>, BlockSpace<'_>, &mut Window, &mut App) -> bool;

#[derive(Clone, Copy)]
pub struct BlockSpace<'a> {
    /// A body grows to fit all its text and therefore has no viewport yet.
    pub viewport: Option<Pixels>,
    pub margins: EditorMargins,
    pub line_height: Pixels,
    pub em_width: Pixels,
    pub style: &'a EditorStyle,
}

impl EditorMargins {
    pub(crate) fn for_width(
        viewport_width: Pixels,
        mut gutter: GutterDimensions,
        page_margin: Option<Pixels>,
        right: Pixels,
        em: Pixels,
    ) -> Self {
        if let Some(margin) = page_margin {
            gutter.margin = margin;
        }
        Self {
            viewport_width,
            gutter,
            right: page_margin.unwrap_or(right),
            extended_right: page_margin.unwrap_or(em * 2. + right),
        }
    }

    pub fn text_width(&self) -> Pixels {
        self.viewport_width - self.gutter.width - self.gutter.margin - self.extended_right
    }
}

impl BlockSpace<'_> {
    pub(crate) fn prepare(
        self,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let prepare = editor
            .read(cx)
            .addons
            .values()
            .find_map(|addon| addon.before_layout());
        prepare.is_some_and(|prepare| prepare(editor, self, window, cx))
    }

    /// A mark in a line can change the wrapping of its body. Use the same
    /// line layout as drawing, including a list's space after its checkbox.
    pub fn prepare_lines(
        self,
        editor: &Entity<Editor>,
        owner: TypeId,
        font_changed: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        use crate::display_map::ChunkRendererId;
        use collections::HashSet;
        let map = editor.update(cx, |editor, cx| editor.snapshot(window, cx));
        let mut rows = HashSet::default();
        let mut marks = HashSet::default();
        for mark in map.fold_snapshot().marks_to_measure(owner, font_changed) {
            rows.insert(mark.range.start.to_display_point(&map).row());
            marks.insert(mark.id);
        }
        let mut widths = Vec::new();
        window.with_id("before-wrap", |window| {
            for row in rows {
                if map.is_block_line(row) {
                    continue;
                }
                let wrapped = map
                    .row_infos(row)
                    .next()
                    .is_none_or(|info| info.buffer_row.is_none());
                let line = crate::element::layout_line(
                    row,
                    &map,
                    self.style,
                    self.margins.text_width(),
                    |_| wrapped,
                    window,
                    cx,
                );
                widths.extend(line.renderer_widths().filter(
                    |(id, _)| matches!(id, ChunkRendererId::Fold(id) if marks.contains(id)),
                ));
            }
        });
        !widths.is_empty()
            && editor.update(cx, |editor, cx| editor.update_renderer_widths(widths, cx))
    }

    /// The enclosing block already knows the width of its auto-height editor.
    /// Once the layout engine asks for its height it is too late to lay out children.
    pub fn prepare_body(body: &Entity<Editor>, width: Pixels, window: &mut Window, cx: &mut App) {
        let style = body.read(cx).create_style(cx);
        let font = window.text_system().resolve_font(&style.text.font());
        let size = style.text.font_size.to_pixels(window.rem_size());
        let Ok(em_width) = window.text_system().em_width(font, size) else {
            return;
        };
        let margins = body.update(cx, |editor, cx| {
            editor.set_style(style.clone(), window, cx);
            let snapshot = editor.snapshot(window, cx);
            let gutter = snapshot.gutter_dimensions(font, size, &style, window, cx);
            let page = snapshot.page_column.map(|column| column.side_margin(width));
            let margins = EditorMargins::for_width(width, gutter, page, Pixels::ZERO, em_width);
            editor.set_wrap_width(Some(margins.text_width()), cx);
            margins
        });
        let space = BlockSpace {
            viewport: None,
            margins,
            line_height: style.text.line_height_in_pixels(window.rem_size()),
            em_width,
            style: &style,
        };
        let text = TextStyleRefinement {
            font_size: Some(style.text.font_size),
            line_height: Some(style.text.line_height),
            ..Default::default()
        };
        window.with_text_style(Some(text), |window| space.prepare(body, window, cx));
    }
}

#[derive(Default)]
pub(crate) struct BlocksAhead {
    is_measuring: bool,
    body: Option<WeakEntity<Editor>>,
}

/// The height in rows and, for a container, the editor that measured its contents.
pub struct BlockSize {
    pub rows: f64,
    pub body: Option<WeakEntity<Editor>>,
}

/// The one sum for a height in rows, whoever adds it up. The screen only has whole pixels, so the
/// same height is the same number, at any scale of the screen.
pub fn block_rows(height: Pixels, line_height: Pixels, scale_factor: f32, exact: bool) -> f64 {
    let scale = f64::from(scale_factor);
    let pixels = (f64::from(height) * scale).round();
    // A row without any height would count as a whole one.
    let rows = (pixels / (f64::from(line_height) * scale)).max(0.001);
    if exact {
        rows
    } else {
        f64::from(block_span(rows))
    }
}

/// Even a block drawn at its exact height occupies whole rows in the display map.
pub(crate) fn block_span(rows: f64) -> u32 {
    (rows.ceil() as u32).max(1)
}

impl DisplaySnapshot {
    pub fn uses_exact_heights(&self) -> bool {
        self.exact_block_heights().is_some()
    }

    /// The height that the page has for a block, in rows.
    pub fn rows_of(&self, block: &Block) -> f64 {
        let exact = match block {
            Block::Custom(custom) => self.exact_block_heights().and_then(|it| it.get(&custom.id)),
            _ => None,
        };
        exact.copied().unwrap_or(f64::from(block.height()))
    }
}

impl BlockSpace<'_> {
    /// Lay out a widget without prepainting it or consuming input. A Flex widget
    /// fills its pane and its owner positions it relative to the text margin.
    pub fn measure(
        self,
        editor: &Entity<Editor>,
        block: &Block,
        exact: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<BlockSize> {
        let Block::Custom(custom) = block else {
            return None;
        };
        editor.update(cx, |editor, _| editor.blocks_ahead.is_measuring = true);
        let width = self.margins.viewport_width;
        let (_, rows) = window.with_id("before-scroll", |window| {
            let child = custom.render(&mut BlockContext {
                window,
                app: cx,
                anchor_x: self.margins.gutter.full_width(),
                margins: &self.margins,
                line_height: self.line_height,
                em_width: self.em_width,
                block_id: BlockId::Custom(custom.id),
                height: block.height(),
                selected: false,
                max_width: width - self.margins.gutter.width,
                editor_style: self.style,
                indent_guide_padding: Pixels::ZERO,
            });
            let mut element = div().size_full().child(child).into_any_element();
            layout(
                &mut element,
                width.into(),
                self.line_height,
                exact,
                window,
                cx,
            )
        });
        let body = editor.update(cx, |editor, _| {
            editor.blocks_ahead.is_measuring = false;
            editor.blocks_ahead.body.take()
        });
        Some(BlockSize { rows, body })
    }
}

/// The same intrinsic size and whole-row alignment in measurement and drawing.
pub(crate) fn layout(
    element: &mut AnyElement,
    width: AvailableSpace,
    line_height: Pixels,
    exact: bool,
    window: &mut Window,
    cx: &mut App,
) -> (Size<Pixels>, f64) {
    let natural = element.layout_as_root(size(width, AvailableSpace::MinContent), window, cx);
    let rows = block_rows(natural.height, line_height, window.scale_factor(), exact);
    // The second layout centres the content. At a fractional scale its box can snap a
    // fraction of a pixel past the last row. Counting that box would add a whole row.
    let height = line_height * rows as f32;
    let size = if exact || natural.height == height {
        natural
    } else {
        element.layout_as_root(size(width, height.into()), window, cx)
    };
    (size, rows)
}

impl Editor {
    /// Tells how high custom blocks will be when they are drawn, in rows. An editor that rounds its
    /// blocks to whole rows rounds these up as well. A block that turns out to be of another height
    /// gets that when it is drawn, and keeps it until another height is told between two frames.
    pub fn set_block_heights_ahead(
        &mut self,
        mut heights: HashMap<CustomBlockId, f64>,
        cx: &mut Context<Self>,
    ) -> bool {
        heights.retain(|id, _| !self.settling.drawn.contains_key(id));
        let is_changed = self
            .display_map
            .update(cx, |map, cx| map.set_block_heights_ahead(heights, cx));
        if is_changed {
            cx.notify();
        }
        is_changed
    }

    /// The point of a requested jump, without taking it from autoscroll.
    pub fn block_destination(&self, map: &DisplaySnapshot) -> Option<f64> {
        use crate::scroll::Autoscroll;
        let anchor = match self.scroll_manager.autoscroll_request {
            Some((Autoscroll::Strategy(_, Some(anchor)), _)) => anchor,
            Some(_) => self.selections.newest_anchor().head(),
            None => {
                if let Some(line) = self.scroll_manager.held_line {
                    return Some(line.scroll_top(map));
                }
                self.opened_text()?.text
            }
        };
        anchor
            .is_valid(map.buffer_snapshot())
            .then(|| f64::from(anchor.to_display_point(map).row().0))
    }

    /// The child identifies itself while its containing block is measured.
    pub fn measuring_body(&mut self, body: WeakEntity<Editor>) {
        if self.blocks_ahead.is_measuring {
            self.blocks_ahead.body = Some(body);
        }
    }

    /// Tells how wide concealments will be when they are drawn. Those of `owner` with one of these
    /// ranges get the width, and lines are wrapped anew where it is another than was known.
    pub fn set_concealment_widths(
        &mut self,
        owner: TypeId,
        widths: &[(Range<Anchor>, Pixels)],
        cx: &mut Context<Self>,
    ) {
        let is_changed = self
            .display_map
            .update(cx, |map, cx| map.set_concealment_widths(owner, widths, cx));
        if is_changed {
            cx.notify();
        }
    }

    /// The width that lines are wrapped to, or `None` before the text was laid out.
    pub fn wrap_width(&self, cx: &App) -> Option<Pixels> {
        self.display_map.read(cx).wrap_width(cx)
    }

    /// Whether the block that is being rendered is only measured, not drawn.
    pub fn is_measuring_ahead(&self) -> bool {
        self.blocks_ahead.is_measuring
    }
}
