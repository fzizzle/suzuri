//! Lets other crates draw over a note, together with the question strip. The
//! editor has room for one overlay, and Escape has to reach the topmost thing
//! first, so all of them go through here.

use editor::{SoftWrap, TextOverlayContext};
use gpui::{Bounds, canvas, px};

use super::*;
use question_strip::DrawnStrip;
use reading::{measures::Measures, page::Look};

/// Whose layer it is. Each owner has one place on a note, and the layers lie
/// over each other in this order, the lowest first.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum LayerOwner {
    /// The look at a formula while a note is studied.
    Study,
    /// The voice mode, on top.
    Voice,
}

/// The layers of a note, each in the place of its owner.
#[derive(Clone, Default)]
pub(crate) struct PageLayers([Option<Rc<dyn PageLayer>>; 2]);

impl PageLayers {
    pub(crate) fn is_none(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }

    fn lowest_first(&self) -> impl DoubleEndedIterator<Item = &Rc<dyn PageLayer>> {
        self.0.iter().flatten()
    }
}

/// What a layer draws, each laid out with the whole text area to itself.
#[derive(Default)]
pub struct LayerElements {
    /// Starts at the top left of the text area, under the question strip.
    pub over_page: Option<AnyElement>,
    /// Stands at the foot of the text area, on the question asked again when
    /// there is one, and on the feet of the layers above this one.
    pub foot: Option<AnyElement>,
}

/// Something drawn over a note that moves none of its text.
pub trait PageLayer: 'static {
    /// Called on every layout of the note, with a page that ends where a question asked again
    /// begins. The feet of other layers are not taken off it. Must not notify.
    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements;

    /// Escape was pressed. Returns whether that put something away.
    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool;
}

/// Hangs a layer on a note in place of the one its owner had, or takes that away
/// with `None`, together with the formulas it asked for. The layers of other
/// owners stay. What draws the body of a callout is not a note and gets none.
pub fn set_page_layer(
    editor: &mut Editor,
    owner: LayerOwner,
    layer: Option<Rc<dyn PageLayer>>,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| addon.callout.is_none())
    else {
        return;
    };
    if layer.is_none() {
        addon.layer_formulas.retain(|(of, _)| *of != owner);
    }
    addon.page_layer.0[owner as usize] = layer;
    cx.notify();
}

/// Where the lines of a note are drawn, and what they look like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextColumn {
    /// From the left of the text area to where a line starts.
    pub left: Pixels,
    /// The width that text is wrapped to.
    pub width: Pixels,
    pub(crate) look: Look,
}

impl TextColumn {
    /// The font of the note, which on a page is another one than in writing.
    pub fn font(&self, cx: &App) -> Font {
        self.look.font(cx)
    }

    pub fn text_size(&self, cx: &App) -> Pixels {
        self.look.text_size(cx)
    }

    /// The height of a line of its text.
    pub fn line_height(&self, cx: &App) -> Pixels {
        (self.look.text_size(cx) * self.look.line_height(cx)).round()
    }

    /// An em of a formula on a line of its own. It is smaller than that of the text if the letters
    /// of the text are smaller for their size.
    pub fn formula_em(&self, cx: &App) -> Pixels {
        self.look.text_size(cx) * self.look.formula_scale(cx)
    }

    /// The size of the letters of a heading, and the height of its lines.
    pub fn heading_size(&self, level: u8, cx: &App) -> (Pixels, Pixels) {
        let heading = self.look.heading(level, cx);
        (heading.font_size, heading.content_line_height)
    }
}

/// The font of a note's text as it is now, and its size.
pub fn text_font(editor: &Entity<Editor>, cx: &App) -> (Font, Pixels) {
    let look = Look::of(editor.read(cx));
    (look.font(cx), look.text_size(cx))
}

/// The column of a note as it was drawn last, for what is drawn over it from outside. Its `left`
/// is from the left edge of the window.
pub fn drawn_column(editor: &Entity<Editor>, window: &Window, cx: &App) -> Option<TextColumn> {
    let editor = editor.read(cx);
    let look = Look::of(editor);
    let drawn = editor.drawn_text()?;
    let font_size = look.text_size(cx);
    let font_id = window.text_system().resolve_font(&look.font(cx));
    let em = window.text_system().em_layout_width(font_id, font_size);
    let left = drawn.text_left();
    let to_the_edge = drawn.bounds().right() - left;
    let width = match editor.page_column(cx) {
        Some(column) => column.text_width(drawn.bounds().size.width),
        None => match editor.soft_wrap_mode(cx) {
            SoftWrap::Bounded(columns) => (to_the_edge - em * 2.).min(em * columns as f32),
            _ => to_the_edge - em * 2.,
        },
    };
    Some(TextColumn {
        left,
        width: width.max(px(0.)),
        look,
    })
}

/// The column that a note would have in the middle of a page with nothing on it.
pub fn empty_column(page: Bounds<Pixels>, cx: &App) -> TextColumn {
    let width = Measures::new(cx)
        .column()
        .text_width(page.size.width)
        .max(px(0.));
    TextColumn {
        left: page.left() + (page.size.width - width) / 2.,
        width,
        look: Look::Reading,
    }
}

/// The column of the note's own text, in the text style `window` has now.
pub fn text_column(
    page: &TextOverlayContext,
    editor: &Entity<Editor>,
    window: &Window,
    cx: &App,
) -> TextColumn {
    let editor = editor.read(cx);
    let look = Look::of(editor);
    let font_size = window.text_style().font_size.to_pixels(window.rem_size());
    let font_id = window.text_system().resolve_font(&look.font(cx));
    let em = window.text_system().em_layout_width(font_id, font_size);
    let in_the_middle = editor.page_column(cx).zip(editor.last_bounds());
    let width = if let Some((column, bounds)) = in_the_middle {
        column.text_width(bounds.size.width)
    } else {
        // The editor wraps lines two characters short of its edge.
        let width = page.text_bounds.size.width - page.margin - em * 2.;
        match editor.soft_wrap_mode(cx) {
            SoftWrap::Bounded(columns) => width.min(em * columns as f32),
            _ => width,
        }
    };
    TextColumn {
        left: page.margin,
        width: width.max(px(0.)),
        look,
    }
}

/// How much of the foot of the page was under layers and a question asked again when it was
/// drawn last.
pub(crate) fn covered_foot(editor: &Editor) -> Pixels {
    editor
        .addon::<LivePreviewAddon>()
        .map_or(px(0.), |addon| addon.covered_foot.get())
}

fn layers(editor: &Editor) -> PageLayers {
    editor
        .addon::<LivePreviewAddon>()
        .map_or_else(PageLayers::default, |addon| addon.page_layer.clone())
}

/// Call it before the listeners of what is drawn under a layer are registered.
pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<editor::actions::Cancel>(move |_, window, cx| {
        let layers = weak_editor.read_with(cx, |editor, _| layers(editor));
        let Some(layers) = layers.ok().filter(|layers| !layers.is_none()) else {
            cx.propagate();
            return;
        };
        // As with the question asked again, Escape is first of all for what the
        // reader is in the middle of.
        let is_done_before_layer = weak_editor.update(cx, |editor, cx| {
            if editor.dismiss_menus_and_popups(true, window, cx) {
                cx.notify();
                return Some(true);
            }
            reading::is_selecting(editor, cx).then_some(false)
        });
        // One press puts away one thing, so the topmost layer that has
        // something is the only one to hear of it.
        let is_done = is_done_before_layer.ok().flatten().unwrap_or_else(|| {
            layers
                .lowest_first()
                .rev()
                .any(|layer| layer.dismiss(window, cx))
        });
        if !is_done {
            cx.propagate();
        }
    })
}

/// The overlay of a note: the question strip, with the layers if there are any.
pub(crate) fn draw(
    editor: &Entity<Editor>,
    strip: Option<DrawnStrip>,
    page: &TextOverlayContext,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let mut over_page = Vec::new();
    let mut feet = Vec::new();
    let layers = layers(editor.read(cx));
    if !layers.is_none() {
        let mut text_bounds = page.text_bounds;
        if let Some(DrawnStrip::Foot(_, height)) = &strip {
            text_bounds.size.height = (text_bounds.size.height - *height).max(px(0.));
        }
        let above_strip = TextOverlayContext {
            text_bounds,
            margin: page.margin,
            line_height: page.line_height,
            top_row: page.top_row,
            cursor_y: page.cursor_y,
        };
        for layer in layers.lowest_first() {
            let drawn = layer.draw(&above_strip, editor, window, cx);
            over_page.extend(drawn.over_page);
            feet.extend(drawn.foot);
        }
    }
    let mut top = None;
    match strip {
        Some(DrawnStrip::Top(strip)) => top = Some(strip),
        Some(DrawnStrip::Foot(strip, _)) if feet.is_empty() => feet.push(strip),
        Some(DrawnStrip::Foot(strip, _)) => {
            feet.push(div().flex_none().child(strip).into_any_element());
        }
        None => {}
    }
    let foot = if feet.len() > 1 {
        Some(v_flex().children(feet).into_any_element())
    } else {
        feet.pop()
    };
    let covered = editor
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .covered_foot
        .clone();
    covered.set(px(0.));
    let foot = foot.map(|foot| at_the_foot(foot, covered));
    let mut elements = over_page;
    elements.extend(top);
    elements.extend(foot);
    if elements.len() > 1 {
        return Some(
            Layers {
                bounds: page.text_bounds,
                elements,
            }
            .into_any_element(),
        );
    }
    elements.pop()
}

/// `covered` is told how high the element is.
fn at_the_foot(element: AnyElement, covered: Rc<Cell<Pixels>>) -> AnyElement {
    let measure = canvas(
        move |bounds, _, _| covered.set(bounds.size.height),
        |_, _, _, _| {},
    );
    v_flex()
        .size_full()
        .justify_end()
        .child(
            div()
                .relative()
                .w_full()
                .child(element)
                .child(measure.absolute().inset_0()),
        )
        .into_any_element()
}

/// Elements on top of each other, each laid out as if it were alone. A flex
/// box would lay out the pinned question again, which is already measured.
struct Layers {
    bounds: Bounds<Pixels>,
    elements: Vec<AnyElement>,
}

impl gpui::Element for Layers {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = self.bounds.size.width.into();
        style.size.height = self.bounds.size.height.into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        for element in &mut self.elements {
            element.prepaint_as_root(self.bounds.origin, self.bounds.size.into(), window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for element in &mut self.elements {
            element.paint(window, cx);
        }
    }
}
