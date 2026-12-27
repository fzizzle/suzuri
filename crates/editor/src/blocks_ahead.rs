//! SUZURI: the heights of blocks before they are drawn. The editor learns how high a block is when
//! it comes on the screen, and until then has a guess, which puts everything below it in the wrong
//! place. Whoever made the block can say how high it will be
//! ([`Editor::set_block_heights_ahead`]), or have the editor lay it out while nobody sees it
//! ([`Editor::measure_blocks_ahead`]).
//!
//! The same goes for what is drawn in place of a piece of a line, whose width decides where the
//! line is wrapped ([`Editor::set_concealment_widths`]).
//!
//! What is on the screen stays there: the scroll position is a place in the text.

use std::{any::TypeId, cmp::Reverse, ops::Range, time::Duration};

use collections::{HashMap, HashSet};
use gpui::{App, Context, Entity, Pixels, TextStyleRefinement, Window};
use multi_buffer::Anchor;

use crate::{
    Editor, EditorStyle, GutterDimensions,
    display_map::{CustomBlockId, EditorMargins},
    scroll::ScrollAnchor,
};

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

/// How long a frame may go on laying out blocks nobody sees. It always does one.
pub(crate) const TIME_PER_FRAME: Duration = Duration::from_millis(3);
/// The page has come to rest when it was in the same place for so many frames.
const STILL_FRAMES: usize = 3;

#[derive(Default)]
pub(crate) struct BlocksAhead {
    /// While they are measured, the next one last.
    waiting: Vec<CustomBlockId>,
    scrolled_to: Option<ScrollAnchor>,
    still_frames: usize,
    is_measuring: bool,
}

/// What a frame that is being laid out does about the blocks that wait.
pub(crate) enum Ahead {
    Nothing,
    /// The page is moving. They are for a later frame.
    Wait,
    Measure,
}

impl BlocksAhead {
    pub(crate) fn on_frame(&mut self, scrolled_to: ScrollAnchor) -> Ahead {
        if self.waiting.is_empty() {
            return Ahead::Nothing;
        }
        if self.scrolled_to == Some(scrolled_to) {
            self.still_frames += 1;
        } else {
            self.scrolled_to = Some(scrolled_to);
            self.still_frames = 0;
        }
        if self.still_frames < STILL_FRAMES {
            Ahead::Wait
        } else {
            Ahead::Measure
        }
    }

    /// The blocks to measure now, the next one last. `distance` is how far a block is from what is
    /// on the screen, or `None` for one that is drawn or gone.
    pub(crate) fn begin(&mut self, distance: impl Fn(CustomBlockId) -> Option<u32>) {
        self.waiting.retain(|block| distance(*block).is_some());
        self.waiting
            .sort_by_cached_key(|block| Reverse(distance(*block)));
        self.is_measuring = true;
    }

    pub(crate) fn next(&mut self) -> Option<CustomBlockId> {
        self.waiting.pop()
    }

    /// Returns whether some are left.
    pub(crate) fn finish(&mut self) -> bool {
        self.is_measuring = false;
        !self.waiting.is_empty()
    }
}

impl Editor {
    /// Tells how high custom blocks will be when they are drawn, in rows. An editor that rounds its
    /// blocks to whole rows rounds these up as well. A block that turns out to be of another height
    /// gets that when it is drawn.
    pub fn set_block_heights_ahead(
        &mut self,
        heights: HashMap<CustomBlockId, f64>,
        cx: &mut Context<Self>,
    ) {
        let is_changed = self
            .display_map
            .update(cx, |map, cx| map.set_block_heights_ahead(heights, cx));
        if is_changed {
            cx.notify();
        }
    }

    /// Lays blocks out while the page is at rest, a few in each frame and the nearest first, to
    /// know their heights before they come on the screen. It ends when all are measured.
    pub fn measure_blocks_ahead(
        &mut self,
        blocks: impl IntoIterator<Item = CustomBlockId>,
        cx: &mut Context<Self>,
    ) {
        let waiting = &mut self.blocks_ahead.waiting;
        let already = waiting.iter().copied().collect::<HashSet<_>>();
        let before = waiting.len();
        waiting.extend(blocks.into_iter().filter(|block| !already.contains(block)));
        if waiting.len() > before {
            cx.notify();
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
