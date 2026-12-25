//! Draws the sheet as paper with the typed line on it. The page under it does not move, but for
//! going up with the paper when that is moved and has no room.

use std::{
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use editor::{
    Editor, TextOverlayContext,
    actions::{Backtab, Cancel, Newline, NewlineAbove, NewlineBelow, Tab},
};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, ElementInputHandler, Entity, Focusable as _, Hsla,
    InputHandler, InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _,
    Pixels, Point, ShapedLine, SharedString, Styled as _, TextAlign, TextRun, TransformationMatrix,
    UTF16Selection, WeakEntity, Window, canvas, div, fill, point, px, size,
};
use markdown_live_preview::{
    LayerElements, PageLayer, Thing, ThingKind, ToggleSheet, bounds_of, formula_em, text_column,
    text_font,
};
use multi_buffer::{MultiBufferOffset, ToOffset as _};
use theme::ActiveTheme as _;
use util::ResultExt as _;
use zed_actions::editor::{MoveDown, MoveUp};

use crate::{
    Lines, Paper,
    typeset::{Caret, Typeset},
};

/// How far the paper goes beyond the text on both sides.
const BESIDE_TEXT: Pixels = px(44.);
/// What stays free between a long line and the side of the paper.
const SIDE: Pixels = px(16.);
/// From the edge of the paper to what the letters stand on, in em.
const FIRST_LINE_EM: f32 = 2.6;
/// The least of the paper that shows under that, in em.
const UNDER_LINE_EM: f32 = 2.2;
/// What stays free over the edge, in em.
const OVER_EDGE_EM: f32 = 0.45;
/// Half of an `=` with the space before it.
const BEFORE_RELATION_EM: f32 = 0.67;

const MOVE: Duration = Duration::from_millis(380);
const LEAVE: Duration = Duration::from_millis(420);

/// Where the edge of the paper was drawn.
#[derive(Clone, Copy)]
pub(crate) struct Edge {
    from_top_of_note: Pixels,
    in_window: Pixels,
    /// Whether the line under it was in sight.
    pub has_room: bool,
}

/// The paper on its way.
pub(crate) struct Glide {
    start: Instant,
    kind: GlideKind,
    /// Where the page was scrolled to, once it has to go up for the paper to have room.
    scroll: Option<f64>,
    /// The page can still turn out to be longer than it was when the paper arrived, so the room
    /// is looked at in a few of the frames after that as well.
    looks_left: u8,
}

#[derive(Clone, Copy)]
enum GlideKind {
    Appearing,
    From(Edge),
    /// Down out of the window.
    Leaving,
}

impl Glide {
    fn new(kind: GlideKind, cx: &App) -> Self {
        Self {
            start: cx.background_executor().now(),
            kind,
            scroll: None,
            looks_left: 3,
        }
    }

    pub(crate) fn appearing(cx: &App) -> Self {
        Self::new(GlideKind::Appearing, cx)
    }

    pub(crate) fn leaving(cx: &App) -> Self {
        Self::new(GlideKind::Leaving, cx)
    }

    /// From where the paper is drawn now, which may be on the way to somewhere.
    pub(crate) fn from_edge(edge: Option<Edge>, cx: &App) -> Self {
        Self::new(edge.map_or(GlideKind::Appearing, GlideKind::From), cx)
    }

    /// For a line that is typed on while the page is scrolled away from it.
    pub(crate) fn back_into_sight(&self, edge: Option<Edge>, cx: &App) -> Option<Self> {
        let edge = edge.filter(|edge| !edge.has_room && self.progress(cx) == 1.)?;
        Some(Self::from_edge(Some(edge), cx))
    }

    /// How far along it is, from 0 to 1.
    fn progress(&self, cx: &App) -> f32 {
        if cx.reduce_motion() {
            return 1.;
        }
        let length = match self.kind {
            GlideKind::Leaving => LEAVE,
            _ => MOVE,
        };
        let elapsed = cx.background_executor().now() - self.start;
        (elapsed.as_secs_f32() / length.as_secs_f32()).min(1.)
    }
}

/// Quick at first, and then it settles.
fn settling(progress: f32) -> f32 {
    1. - (1. - progress).powi(4)
}

pub(crate) struct PaperLayer(WeakEntity<Lines>);

impl PaperLayer {
    pub(crate) fn new(lines: WeakEntity<Lines>) -> Rc<dyn PageLayer> {
        Rc::new(Self(lines))
    }
}

impl PageLayer for PaperLayer {
    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        let Some(lines) = self.0.upgrade() else {
            return LayerElements::default();
        };
        let paper = draw_paper(&lines, page, editor, window, cx);
        let first_letter = lines
            .read(cx)
            .takes_letters()
            .then(|| first_letter(lines, editor.clone()));
        let over_page = (paper.is_some() || first_letter.is_some()).then(|| {
            div()
                .size_full()
                .relative()
                .children(first_letter)
                .children(paper)
                .into_any_element()
        });
        LayerElements {
            over_page,
            foot: None,
        }
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.0
            .update(cx, |lines, cx| lines.lift(window, cx))
            .unwrap_or(false)
    }
}

fn draw_paper(
    lines: &Entity<Lines>,
    page: &TextOverlayContext,
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let (is_up, old_pictures) = lines.update(cx, |lines, _| {
        let is_up = lines.paper.is_some();
        let paper = lines.paper.as_mut().or(lines.leaving.as_mut())?;
        Some((is_up, std::mem::take(&mut paper.old_pictures)))
    })?;
    if !old_pictures.is_empty() {
        window.drop_svgs(&old_pictures);
    }

    let em = formula_em(editor, cx);
    let column = text_column(page, editor, window, cx);
    let area = page.text_bounds;
    let column_left = area.left() + column.left;
    let middle = column_left + column.width / 2.;
    let left = (column_left - BESIDE_TEXT).max(area.left());
    let right = (column_left + column.width + BESIDE_TEXT).min(area.right());

    let edge = if is_up {
        let edge = edge_of_page(lines, page, editor, cx)? + em * OVER_EDGE_EM;
        let (edge, scroll_to) = glide_to(lines, edge, em, page, editor, cx);
        if let Some(scroll_to) = scroll_to {
            scroll_on_next_frame(editor, scroll_to, window);
        }
        edge
    } else {
        // The page is whole again under it.
        let paper = lines.read(cx).leaving.as_ref()?;
        let progress = paper.glide.progress(cx);
        if progress == 1. {
            let lines = lines.downgrade();
            window.on_next_frame(move |_, cx| {
                lines.update(cx, |lines, cx| lines.slid_away(cx)).ok();
            });
            return None;
        }
        let from = paper.edge?.in_window;
        from + (area.size.height - from) * progress.powi(2)
    };

    let lines_now = lines.read(cx);
    let paper = lines_now.paper.as_ref().or(lines_now.leaving.as_ref())?;
    let progress = paper.glide.progress(cx);
    if progress < 1. {
        window.request_animation_frame();
    }
    let opacity = match paper.glide.kind {
        GlideKind::Appearing => (progress * 2.5).min(1.),
        _ => 1.,
    };

    // The formula can open for the cursor as the paper leaves. The line stays where it was.
    let relation = paper.relation.filter(|_| is_up);
    let axis = relation.map(|relation| {
        let is_drawn = paper.is_out || paper.formula.row.is_some_and(|row| row > 0);
        let drawn = is_drawn.then(|| drawn_formula(paper, editor, cx)).flatten();
        let (left, width) = match drawn {
            Some(drawn) => (drawn.left(), drawn.size.width),
            None => {
                // As the formula will be drawn: in the middle, and smaller if it has no room.
                let font = window.text_system().resolve_font(&column.font(cx));
                let font_size = window.text_style().font_size.to_pixels(window.rem_size());
                let beside = window.text_system().em_layout_width(font, font_size);
                let width = (em * relation.width_em).min(column.width - beside * 2.);
                (middle - width / 2., width)
            }
        };
        left + width * (relation.at_em / relation.width_em)
    });
    let axis = if is_up { axis } else { paper.axis };
    lines.update(cx, |lines, _| {
        if let Some(paper) = &mut lines.paper {
            paper.axis = axis;
        }
    });
    let lines_now = lines.read(cx);
    let paper = lines_now.paper.as_ref().or(lines_now.leaving.as_ref())?;

    let place = Place {
        axis,
        middle,
        room: left + SIDE..right - SIDE,
        baseline: area.top() + edge,
        em,
    };
    let line = LineOnPaper::new(paper, &place, editor, window, cx);
    let waiting = paper
        .waiting
        .clone()
        .filter(|_| {
            // Beside words it would be one more sign of them.
            let is_formula = paper.typeset.is_some() || paper.text.is_empty();
            is_formula
                && !paper.is_out
                && line.relation.is_none()
                && paper.relation.is_some_and(|relation| relation.is_equals)
        })
        .zip(axis)
        .and_then(|(sign, axis)| {
            let left = axis - em * sign.relation_em?;
            let top = line.baseline - em * sign.height_em;
            Some((sign, point(left, top)))
        });

    let typed = paper.line.clone();
    let (selection, is_caret_shown) = typed.update(cx, |typed, cx| {
        let snapshot = typed.buffer().read(cx).snapshot(cx);
        let selection = typed.selections.newest_anchor();
        let head = selection.head().to_offset(&snapshot).0;
        let start = selection.start.to_offset(&snapshot).0;
        let end = selection.end.to_offset(&snapshot).0;
        ((head, start..end), typed.show_local_cursors(window, cx))
    });
    let (head, selected) = selection;
    let selected = line.bounds_of(selected);
    let (caret, scale) = line.caret(head);
    let caret_em = line.em * scale;
    let caret_bounds = Bounds::new(
        point(caret, line.baseline_of_caret(head) - caret_em * 0.8),
        size(px(2.), caret_em * 1.05),
    );

    let colors = cx.theme().colors();
    let ink = colors.editor_foreground;
    let background = colors.editor_background.blend(ink.opacity(0.035));
    let edge_color = colors.editor_background.blend(ink.opacity(0.14));
    let player = cx.theme().players().local();
    let origin = point(left, area.top() + edge);
    let bounds = Bounds::new(
        origin,
        size(right - left, (area.size.height - edge).max(px(0.))),
    );

    #[cfg(test)]
    lines.update(cx, |lines, _| {
        if let Some(paper) = &mut lines.paper {
            paper.drawn = Some(line.clone());
        }
    });

    let marks = canvas(|_, _, _| {}, {
        let line = line.clone();
        move |_, _, window, cx| {
            if let Some((sign, origin)) = waiting {
                paint_picture(&sign, origin, em, ink.opacity(0.3), window, cx);
            }
            if let Some(selected) = selected {
                window.paint_quad(fill(selected, player.selection));
            }
            line.paint(ink, window, cx);
            if is_up && is_caret_shown {
                window.paint_quad(fill(caret_bounds, player.cursor).corner_radii(px(1.)));
            }
        }
    });
    let sheet = div()
        .absolute()
        .left(bounds.left() - area.left())
        .top(edge)
        .w(bounds.size.width)
        .h(bounds.size.height)
        .overflow_hidden()
        .bg(background)
        .border_t_1()
        .border_color(edge_color)
        .opacity(opacity)
        .debug_selector(|| "suzuri-lines-paper".into())
        .child(marks.absolute().inset_0());
    if !is_up {
        return Some(sheet.into_any_element());
    }
    let sheet = with_keys(sheet, lines);
    Some(
        sheet
            .cursor_text()
            .block_mouse_except_scroll()
            .on_mouse_down(MouseButton::Left, {
                let typed = typed.clone();
                move |event, window, cx| {
                    let place = line.place_at(event.position);
                    window.focus(&typed.focus_handle(cx), cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    typed.update(cx, |typed, cx| {
                        typed.change_selections(Default::default(), window, cx, |selections| {
                            let place = MultiBufferOffset(place);
                            selections.select_ranges([place..place]);
                        });
                    });
                }
            })
            // It has the text, the keys and the input method. What it draws is not to be seen.
            .child(
                div()
                    .absolute()
                    .left(caret_bounds.left() - bounds.left())
                    .top(caret_bounds.top() - bounds.top())
                    .w(px(40.))
                    .h(caret_bounds.size.height)
                    .overflow_hidden()
                    .opacity(0.)
                    .child(typed),
            )
            .into_any_element(),
    )
}

/// Keys that say something else to a line on paper than to a line of text. None of them may go
/// on to the note.
fn with_keys(sheet: gpui::Div, lines: &Entity<Lines>) -> gpui::Div {
    macro_rules! key {
        ($sheet:expr, $action:ty, $does:expr) => {{
            let lines = lines.downgrade();
            $sheet.capture_action(move |_: &$action, window, cx| {
                cx.stop_propagation();
                let does: fn(&mut Lines, &mut Window, &mut gpui::Context<Lines>) = $does;
                lines.update(cx, |lines, cx| does(lines, window, cx)).ok();
            })
        }};
    }
    let lift = |lines: &mut Lines, window: &mut Window, cx: &mut gpui::Context<Lines>| {
        lines.lift(window, cx);
    };
    let sheet = key!(sheet, Newline, Lines::enter);
    let sheet = key!(sheet, NewlineAbove, Lines::enter);
    let sheet = key!(sheet, NewlineBelow, Lines::enter);
    let sheet = key!(sheet, menu::Confirm, Lines::enter);
    let sheet = key!(sheet, MoveDown, Lines::down);
    let sheet = key!(sheet, MoveUp, Lines::up);
    let sheet = key!(sheet, Tab, |_, _, _| {});
    let sheet = key!(sheet, Backtab, |_, _, _| {});
    let sheet = key!(sheet, Cancel, lift);
    let sheet = key!(sheet, menu::Cancel, lift);
    key!(sheet, ToggleSheet, lift)
}

/// The end of what shows of the page, from the top of the text area.
fn edge_of_page(
    lines: &Entity<Lines>,
    page: &TextOverlayContext,
    editor: &Entity<Editor>,
    cx: &App,
) -> Option<Pixels> {
    let text = editor.read(cx).drawn_text()?;
    let snapshot = text.snapshot();
    let lines = lines.read(cx);
    let paper = lines.paper.as_ref()?;
    // A derivation with rows still covered has the room of all of them.
    let is_half_out = lines.covered_from.is_some_and(|covered| {
        let buffer = snapshot.buffer_snapshot();
        let covered = covered.to_offset(buffer);
        let range = &paper.formula.range;
        paper.formula.row.is_some()
            && range.start.to_offset(buffer) < covered
            && covered < range.end.to_offset(buffer)
    });
    if is_half_out && let Some(drawn) = drawn_formula(paper, editor, cx) {
        return Some(drawn.bottom() - page.text_bounds.top() + page.line_height * 0.25);
    }
    let end = f64::from(snapshot.max_point().row().0) + 1.;
    Some(snapshot.visual_viewport_y(end, page.top_row, page.line_height))
}

fn drawn_formula(paper: &Paper, editor: &Entity<Editor>, cx: &App) -> Option<Bounds<Pixels>> {
    let formula = Thing {
        range: paper.formula.range.clone(),
        kind: ThingKind::Formula,
    };
    bounds_of(editor, &formula, cx)
}

/// Where the edge is in this frame, on its way to `edge`, and where the page has to be scrolled
/// to for the paper to have room.
fn glide_to(
    lines: &Entity<Lines>,
    edge: Pixels,
    em: Pixels,
    page: &TextOverlayContext,
    editor: &Entity<Editor>,
    cx: &mut App,
) -> (Pixels, Option<f64>) {
    let Some(text) = editor.read(cx).drawn_text() else {
        return (edge, None);
    };
    let snapshot = text.snapshot();
    let scrolled = snapshot.visual_y_for_row(page.top_row);
    let above = page.line_height * scrolled as f32;
    lines.update(cx, |lines, cx| {
        let Some(paper) = &mut lines.paper else {
            return (edge, None);
        };
        let progress = paper.glide.progress(cx);
        let along = settling(progress);
        let is_looking = progress < 1. || paper.glide.looks_left > 0;
        if progress == 1. {
            paper.glide.looks_left = paper.glide.looks_left.saturating_sub(1);
        }

        let needed = em * (FIRST_LINE_EM + UNDER_LINE_EM);
        let missing = (edge + needed - page.text_bounds.size.height)
            // The end of the page stays in sight, however low the window is.
            .min(edge - page.line_height * 2.);
        let has_room = missing <= px(0.5);
        let is_missing = is_looking && !has_room;
        let scroll_to = is_missing.then(|| {
            let from = *paper.glide.scroll.get_or_insert(scrolled);
            let to = scrolled + f64::from(missing / page.line_height);
            snapshot.row_for_visual_y(from + (to - from) * f64::from(along))
        });

        let shown = match paper.glide.kind {
            GlideKind::From(from) => edge + (from.from_top_of_note - above - edge) * (1. - along),
            GlideKind::Appearing => edge + em * (1. - along),
            GlideKind::Leaving => edge,
        };
        paper.edge = Some(Edge {
            from_top_of_note: shown + above,
            in_window: shown,
            has_room,
        });
        (shown, scroll_to)
    })
}

fn scroll_on_next_frame(editor: &Entity<Editor>, row: f64, window: &Window) {
    let editor = editor.downgrade();
    window.on_next_frame(move |window, cx| {
        editor
            .update(cx, |editor, cx| {
                let mut position = editor.scroll_position(cx);
                position.y = row;
                editor.set_scroll_position(position, window, cx);
            })
            .ok();
    });
}

/// Where a line goes on the paper, in the window.
struct Place {
    /// The middle of the sign the worked line is lined up by.
    axis: Option<Pixels>,
    middle: Pixels,
    room: Range<Pixels>,
    /// The edge of the paper. What the line stands on is counted from there.
    baseline: Pixels,
    em: Pixels,
}

#[derive(Clone)]
pub(crate) struct LineOnPaper {
    pub left: Pixels,
    #[cfg(test)]
    pub width: Pixels,
    /// The middle of the sign it is lined up by, from its left.
    pub relation: Option<Pixels>,
    baseline: Pixels,
    /// As the line is drawn, which is smaller when it has no room.
    em: Pixels,
    letters: Letters,
}

#[derive(Clone)]
enum Letters {
    Typeset(Rc<Typeset>),
    AsTyped(ShapedLine),
}

impl LineOnPaper {
    fn new(
        paper: &Paper,
        place: &Place,
        editor: &Entity<Editor>,
        window: &Window,
        cx: &App,
    ) -> Self {
        let room = place.room.end - place.room.start;
        let fit = |width: Pixels| (room / width.max(px(1.))).min(1.);
        let (letters, em, width, relation) = match &paper.typeset {
            Some(typeset) => {
                let em = place.em * fit(place.em * typeset.width_em);
                let relation = typeset.relation_em.map(|relation| em * relation);
                let width = em * typeset.width_em;
                (Letters::Typeset(typeset.clone()), em, width, relation)
            }
            None => {
                let (font, _) = text_font(editor, cx);
                let run = TextRun {
                    len: paper.text.len(),
                    font,
                    color: cx.theme().colors().editor_foreground,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shape = |em: Pixels| {
                    let text = SharedString::from(paper.text.clone());
                    let runs = std::slice::from_ref(&run);
                    window.text_system().shape_line(text, em, runs, None)
                };
                let mut em = place.em;
                let mut line = shape(em);
                if line.width() > room {
                    em *= fit(line.width());
                    line = shape(em);
                }
                let relation = paper
                    .text
                    .find('=')
                    .map(|at| (line.x_for_index(at) + line.x_for_index(at + 1)) / 2.);
                let width = line.width();
                (Letters::AsTyped(line), em, width, relation)
            }
        };
        let left = match (place.axis, relation) {
            (Some(axis), Some(relation)) => axis - relation,
            (Some(axis), None) => axis - place.em * BEFORE_RELATION_EM - width,
            (None, _) => place.middle - width / 2.,
        };
        // A line that has no room there moves over.
        let left = left.min(place.room.end - width).max(place.room.start);
        // A tall line keeps clear of the edge.
        let height = match &letters {
            Letters::Typeset(typeset) => em * typeset.height_em,
            Letters::AsTyped(_) => em,
        };
        let under_edge = (place.em * FIRST_LINE_EM).max(height + place.em * 0.7);
        Self {
            left,
            #[cfg(test)]
            width,
            relation,
            baseline: place.baseline + under_edge,
            em,
            letters,
        }
    }

    fn top(&self) -> Pixels {
        match &self.letters {
            Letters::Typeset(typeset) => self.baseline - self.em * typeset.height_em,
            Letters::AsTyped(_) => self.baseline - self.em,
        }
    }

    fn caret_in(&self, at: usize) -> Option<Caret> {
        match &self.letters {
            Letters::Typeset(typeset) => Some(typeset.caret(at)),
            Letters::AsTyped(_) => None,
        }
    }

    /// Where the caret stands from the left of the window, and the size of the letter beside it.
    fn caret(&self, at: usize) -> (Pixels, f32) {
        match &self.letters {
            Letters::Typeset(typeset) => {
                let caret = typeset.caret(at);
                (self.left + self.em * caret.x_em, caret.scale)
            }
            Letters::AsTyped(line) => (self.left + line.x_for_index(at), 1.),
        }
    }

    fn baseline_of_caret(&self, at: usize) -> Pixels {
        self.caret_in(at).map_or(self.baseline, |caret| {
            self.top() + self.em * caret.baseline_em
        })
    }

    fn place_at(&self, position: Point<Pixels>) -> usize {
        match &self.letters {
            Letters::Typeset(typeset) => typeset.place_at(
                (position.x - self.left) / self.em,
                (position.y - self.top()) / self.em,
            ),
            Letters::AsTyped(line) => line.closest_index_for_x(position.x - self.left),
        }
    }

    /// What is selected, as it is drawn.
    fn bounds_of(&self, typed: Range<usize>) -> Option<Bounds<Pixels>> {
        if typed.is_empty() {
            return None;
        }
        let (left, right, top, bottom) = match &self.letters {
            Letters::Typeset(typeset) => {
                let bounds = typeset.bounds_of(typed)?;
                (
                    self.left + self.em * bounds.left(),
                    self.left + self.em * bounds.right(),
                    self.top() + self.em * bounds.top(),
                    self.top() + self.em * bounds.bottom(),
                )
            }
            Letters::AsTyped(line) => (
                self.left + line.x_for_index(typed.start),
                self.left + line.x_for_index(typed.end),
                self.baseline - self.em * 0.8,
                self.baseline + self.em * 0.2,
            ),
        };
        let around = self.em * 0.12;
        Some(Bounds::from_corners(
            point(left - around, top - around),
            point(right + around, bottom + around),
        ))
    }

    fn paint(&self, color: Hsla, window: &mut Window, cx: &mut App) {
        match &self.letters {
            Letters::Typeset(typeset) => {
                let origin = point(self.left, self.top());
                paint_picture(typeset, origin, self.em, color, window, cx);
            }
            Letters::AsTyped(line) => {
                // So that the letters stand on the same line as those of a formula.
                let height = self.em * 1.4;
                let ascent = line.ascent + (height - line.ascent - line.descent) / 2.;
                let origin = point(self.left, self.baseline - ascent);
                line.paint(origin, height, TextAlign::Left, None, window, cx)
                    .log_err();
            }
        }
    }
}

fn paint_picture(
    typeset: &Typeset,
    origin: Point<Pixels>,
    em: Pixels,
    color: Hsla,
    window: &mut Window,
    cx: &App,
) {
    let height = em * (typeset.height_em + typeset.depth_em);
    let bounds = Bounds::new(origin, size(em * typeset.width_em, height));
    window
        .paint_svg(
            bounds,
            typeset.path.clone(),
            Some(typeset.svg.as_bytes()),
            TransformationMatrix::default(),
            color,
            cx,
        )
        .log_err();
}

/// Has letters go to the line while the note has the keys. That is so for the first one, and
/// after a click on the page.
fn first_letter(lines: Entity<Lines>, note: Entity<Editor>) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let focus_handle = note.focus_handle(cx);
            let handler = FirstLetter {
                note,
                bounds,
                lines,
            };
            window.handle_input(&focus_handle, handler, cx);
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

struct FirstLetter {
    note: Entity<Editor>,
    bounds: Bounds<Pixels>,
    lines: Entity<Lines>,
}

impl FirstLetter {
    /// What has the text that is typed now: the note, until there is a line.
    fn text(&self, cx: &App) -> ElementInputHandler<Editor> {
        let line = self.lines.read(cx).paper.as_ref();
        let text = line.map_or(&self.note, |paper| &paper.line);
        ElementInputHandler::new(self.bounds, text.clone())
    }

    /// `None` while the keys mean something else, as in Vim's normal mode.
    fn line(&self, window: &mut Window, cx: &mut App) -> Option<ElementInputHandler<Editor>> {
        if !self.note.read(cx).input_enabled() {
            return None;
        }
        let line = self
            .lines
            .update(cx, |lines, cx| lines.line_to_type_in(window, cx))?;
        Some(ElementInputHandler::new(self.bounds, line))
    }
}

impl InputHandler for FirstLetter {
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        // No line begins with a space.
        let is_blank = text.trim().is_empty();
        if is_blank && self.lines.read(cx).typed() == Some("") {
            return;
        }
        let begins = !is_blank || self.lines.read(cx).typed().is_some();
        if begins && let Some(mut line) = self.line(window, cx) {
            // A range is one of the note's text, or of what is being composed, which the line
            // knows by itself.
            line.replace_text_in_range(None, text, window, cx);
        } else {
            self.text(cx).replace_text_in_range(range, text, window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(mut line) = self.line(window, cx) {
            line.replace_and_mark_text_in_range(None, text, selected, window, cx);
        } else {
            self.text(cx)
                .replace_and_mark_text_in_range(range, text, selected, window, cx);
        }
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut App) {
        self.text(cx).paste(item, window, cx);
    }

    fn selected_text_range(
        &mut self,
        ignore_disabled_input: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        self.text(cx)
            .selected_text_range(ignore_disabled_input, window, cx)
    }

    fn marked_text_range(&mut self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.text(cx).marked_text_range(window, cx)
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        self.text(cx)
            .text_for_range(range, adjusted_range, window, cx)
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        self.text(cx).unmark_text(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        self.text(cx).bounds_for_range(range, window, cx)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        self.text(cx).character_index_for_point(point, window, cx)
    }

    fn accepts_text_input(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.text(cx).accepts_text_input(window, cx)
    }

    fn prefers_ime_for_printable_keys(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.text(cx).prefers_ime_for_printable_keys(window, cx)
    }
}
