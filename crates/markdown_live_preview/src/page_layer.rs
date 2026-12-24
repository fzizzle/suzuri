//! Lets another crate draw over a note, together with the question strip. The
//! editor has room for one overlay, and Escape has to reach the topmost thing
//! first, so both go through here.

use editor::{SoftWrap, TextOverlayContext, scroll::Autoscroll};
use gpui::{Bounds, canvas, px};

use super::*;
use question_strip::DrawnStrip;
use reading::{is_reading, measures::Measures, page::Look};

/// What a layer draws, each laid out with the whole text area to itself.
#[derive(Default)]
pub struct LayerElements {
    /// Starts at the top left of the text area, under the question strip.
    pub over_page: Option<AnyElement>,
    /// Stands at the foot of the text area, on the question asked again when
    /// there is one.
    pub foot: Option<AnyElement>,
}

/// Something drawn over a note that moves none of its text.
pub trait PageLayer: 'static {
    /// Called on every layout of the note. Must not notify.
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

/// Hangs a layer on a note in place of the one it had, or takes that away with
/// `None`, together with the formulas it asked for. What draws the body of a
/// callout is not a note and gets none.
pub fn set_page_layer(
    editor: &mut Editor,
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
        addon.layer_formulas.clear();
    }
    addon.page_layer = layer;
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
}

/// The font of a note's text as it is now, and its size.
pub fn text_font(editor: &Entity<Editor>, cx: &App) -> (Font, Pixels) {
    let look = Look::of(editor.read(cx));
    (look.font(cx), look.text_size(cx))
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
    // The editor wraps lines two characters short of its edge.
    let mut width = page.text_bounds.size.width - page.margin - em * 2.;
    if let SoftWrap::Bounded(columns) = editor.soft_wrap_mode(cx) {
        width = width.min(em * columns as f32);
    }
    if look.is_reading() {
        width = width.min(Measures::new(cx).column_width());
    }
    TextColumn {
        left: page.margin,
        width: width.max(px(0.)),
        look,
    }
}

/// How much of the foot of the page was under a layer or a question asked again when it was
/// drawn last.
pub(crate) fn covered_foot(editor: &Editor) -> Pixels {
    editor
        .addon::<LivePreviewAddon>()
        .map_or(px(0.), |addon| addon.covered_foot.get())
}

fn layer(editor: &Editor) -> Option<Rc<dyn PageLayer>> {
    editor.addon::<LivePreviewAddon>()?.page_layer.clone()
}

/// Call it before the listeners of what is drawn under a layer are registered.
pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<editor::actions::Cancel>(move |_, window, cx| {
        let layer = weak_editor.read_with(cx, |editor, _| layer(editor));
        let Some(layer) = layer.ok().flatten() else {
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
        let is_done = is_done_before_layer
            .ok()
            .flatten()
            .unwrap_or_else(|| layer.dismiss(window, cx));
        if !is_done {
            cx.propagate();
        }
    })
}

/// The overlay of a note: the question strip, with the layer if there is one.
pub(crate) fn draw(
    editor: &Entity<Editor>,
    strip: Option<DrawnStrip>,
    page: &TextOverlayContext,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let LayerElements { over_page, foot } = match layer(editor.read(cx)) {
        Some(layer) => layer.draw(page, editor, window, cx),
        None => LayerElements::default(),
    };
    let (top, foot) = match (strip, foot) {
        (Some(DrawnStrip::Top(strip)), foot) => (Some(strip), foot),
        (Some(DrawnStrip::Foot(strip)), None) => (None, Some(strip)),
        (Some(DrawnStrip::Foot(strip)), Some(foot)) => {
            let foot = v_flex().child(foot).child(div().flex_none().child(strip));
            (None, Some(foot.into_any_element()))
        }
        (None, foot) => (None, foot),
    };
    let covered = editor
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .covered_foot
        .clone();
    let covered_before = covered.replace(px(0.));
    let foot = foot.map(|foot| {
        let weak_editor = editor.downgrade();
        let cursor_row = page.cursor_y.zip(page.cursor_end);
        let page_height = page.text_bounds.size.height;
        at_the_foot(foot, move |height, window, cx| {
            covered.set(height);
            // Only when it is the foot that has come to the cursor: who has scrolled the cursor
            // under it, or away, is not pulled back, not even when the foot grows.
            let foot_before = page_height - covered_before;
            let foot = page_height - height;
            let hides_cursor = height > covered_before
                && cursor_row.is_some_and(|(start, end)| {
                    foot_before - start > px(0.5) && end - foot > px(0.5)
                });
            if hides_cursor {
                weak_editor
                    .update(cx, |_, cx| cx.defer_in(window, keep_cursor_above_foot))
                    // The editor was closed.
                    .ok();
            }
        })
    });
    let mut elements = [over_page, top, foot]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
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

fn keep_cursor_above_foot(editor: &mut Editor, _: &mut Window, cx: &mut Context<Editor>) {
    // Nobody sees the cursor of a page.
    if !is_reading(editor) {
        editor.request_autoscroll(Autoscroll::fit(), cx);
    }
}

/// `on_measured` is told how high the element is.
fn at_the_foot(
    element: AnyElement,
    on_measured: impl FnOnce(Pixels, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let measure = canvas(
        move |bounds, window, cx| on_measured(bounds.size.height, window, cx),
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
