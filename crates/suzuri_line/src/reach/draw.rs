//! A thing beside the line it was asked for. The question stands in the margin, and the note stays
//! as it is. A page of the formula book or of the sheet takes the larger part of the window: the
//! note is laid out once more in the narrow rest, with the line at its height, and in a narrow
//! window only the line stays, over the page. The text of the note is not moved.

use editor::{Editor, TextOverlayContext};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Div, Entity, FontStyle, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, SharedString, Size, Styled as _, Window, div,
    img, linear_color_stop, linear_gradient, px, size, svg,
};
use markdown_live_preview::{
    FormulaText, LayerElements, PageLayer, PieceInk, TextColumn, bounds_of, text_column,
    thing_containing,
};
use theme::ActiveTheme as _;
use ui::prelude::FluentBuilder as _;

use super::{
    pages::{BookPage, Line, NotePage, Piece, PieceKind},
    typeset::{Row, Typeset},
    within::{Question, Sheet, Thing, WithinReach},
};

/// How much of the page is left of what is only around the line.
const DIMMED: f32 = 0.42;
/// Narrower windows have the page under the line, and not beside it.
const NARROW: Pixels = px(900.);
/// Of the window, for the note beside a page.
const NOTE_SHARE: f32 = 0.405;
const NOTE_LEFT: Pixels = px(44.);
const NOTE_RIGHT: Pixels = px(32.);
const PAGE_MARGIN: Pixels = px(46.);
const WIDEST_PAGE: Pixels = px(720.);
const WIDEST_UNDER: Pixels = px(620.);
const UNDER_MARGIN: Pixels = px(32.);
/// From the top of a narrow window to the line, and from the line to the page and into it.
const OVER_LINE: Pixels = px(32.);
const UNDER_LINE: Pixels = px(22.);

/// Beside the text, as what a line leans on.
const LEAST_ROOM: Pixels = px(170.);
const WIDEST_QUESTION: Pixels = px(236.);
const TO_QUESTION: Pixels = px(34.);
const EDGE: Pixels = px(18.);
const QUESTION_SIZE: f32 = 0.8;
const QUESTION_LINE: f32 = 1.42;

/// A small mark at the left of the line says where one is.
const MARK: Size<Pixels> = size(px(2.), px(26.));
const TO_MARK: Pixels = px(20.);

/// The second row of a broken formula begins further in. In em of the formula.
const INDENT: f32 = 1.1;
const BETWEEN_ROWS: f32 = 0.42;

/// What a part of a formula is called, beside the text, and its bracket.
const NAME_SIZE: f32 = 0.76;
const NAME_LINE: f32 = 1.25;
const BRACKET: Pixels = px(5.);
const TO_BRACKET: Pixels = px(5.);
const TO_NAME: Pixels = px(4.);
const BETWEEN_NAMES: Pixels = px(14.);

/// At the upper and lower edge of a page its lines go out.
const FADE: Pixels = px(26.);

/// How wide what is drawn becomes in a window of this size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measures {
    page: Size<Pixels>,
    is_narrow: bool,
    /// Where the page beside the note begins.
    split: Pixels,
    note_width: Pixels,
    pub page_width: Pixels,
}

impl Measures {
    pub fn new(page: Size<Pixels>) -> Self {
        let is_narrow = page.width < NARROW;
        let split = if is_narrow {
            px(0.)
        } else {
            (page.width * NOTE_SHARE).clamp(px(470.), px(620.)).round()
        };
        let (margin, widest) = if is_narrow {
            (UNDER_MARGIN, WIDEST_UNDER)
        } else {
            (PAGE_MARGIN, WIDEST_PAGE)
        };
        let page_width = (page.width - split - margin * 2.).min(widest).max(px(120.));
        Self {
            page,
            is_narrow,
            split,
            note_width: if is_narrow {
                page_width
            } else {
                split - NOTE_LEFT - NOTE_RIGHT
            },
            page_width: page_width.round(),
        }
    }

    fn page_left(&self) -> Pixels {
        (self.split + (self.page.width - self.split - self.page_width) / 2.).round()
    }

    fn note_left(&self) -> Pixels {
        if self.is_narrow {
            self.page_left()
        } else {
            NOTE_LEFT
        }
    }
}

#[derive(Clone, Copy)]
struct Colors {
    paper: Hsla,
    raised: Hsla,
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
    border: Hsla,
    parts: [Hsla; 4],
}

impl Colors {
    fn new(cx: &App) -> Self {
        let colors = cx.theme().colors();
        let accents = &cx.theme().accents().0;
        let accent = |index: usize| {
            let color = accents.get(index % accents.len().max(1));
            color.copied().unwrap_or(colors.text)
        };
        let opaque = |color: Hsla| Hsla { a: 1., ..color };
        Self {
            paper: opaque(colors.editor_background),
            raised: opaque(colors.surface_background),
            text: colors.text,
            muted: colors.text_muted,
            accent: colors.text_accent,
            border: colors.border_variant,
            // Blue, red, green and violet in Suzuri's themes.
            parts: [accent(0), accent(4), accent(1), accent(3)],
        }
    }

    fn part(&self, part: Option<usize>) -> Hsla {
        part.map_or(self.text, |part| self.parts[part % self.parts.len()])
    }
}

/// Draws what is shown over the note it belongs to.
pub struct ReachLayer(pub Entity<WithinReach>);

impl PageLayer for ReachLayer {
    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        LayerElements {
            over_page: self.over_page(page, editor, window, cx),
            foot: None,
        }
    }

    fn dismiss(&self, _: &mut Window, cx: &mut App) -> bool {
        self.0.update(cx, |reach, cx| {
            let was_shown = reach.shown().is_some();
            reach.show(None, cx);
            was_shown
        })
    }
}

impl ReachLayer {
    fn over_page(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let reach = self.0.read(cx);
        let shown = reach.shown()?;
        let (note, question) = (reach.note.clone()?, reach.question.clone());
        let (book, sheet) = (reach.book.clone(), reach.sheet(cx));
        let place = thing_containing(editor, reach.line.clone()?, cx);
        // From the top left of the page, as everything here.
        let line = place
            .and_then(|place| bounds_of(editor, &place, cx))
            .map(|line| Bounds::new(line.origin - page.text_bounds.origin, line.size));
        let scene = Scene {
            measures: Measures::new(page.text_bounds.size),
            column: text_column(page, editor, window, cx),
            colors: Colors::new(cx),
            line,
        };
        let drawn = match shown {
            Thing::Question => {
                let question = question?;
                scene.question(&question, line?, window, cx)
            }
            Thing::Book => {
                let book = book?;
                let own = match (&book.line, &note.line) {
                    (Some(line), Line::Formula(_)) => Some(line),
                    _ => None,
                };
                scene.beside(&note, own, window, cx, |scene, top, window, cx| {
                    scene.book(&book, top, window, cx)
                })
            }
            Thing::Sheet => {
                let sheet = sheet?;
                scene.beside(&note, None, window, cx, |scene, top, window, cx| {
                    scene.sheet(&sheet, top, window, cx)
                })
            }
        };
        Some(
            div()
                .debug_selector(move || format!("within-reach-{shown:?}").to_lowercase())
                .relative()
                .size_full()
                .overflow_hidden()
                .occlude()
                .child(drawn)
                .into_any_element(),
        )
    }
}

struct Scene {
    measures: Measures,
    column: TextColumn,
    colors: Colors,
    /// Where the line of the note is, if it is in sight.
    line: Option<Bounds<Pixels>>,
}

/// Something that was laid out, with its height.
struct Laid {
    element: AnyElement,
    height: Pixels,
}

/// Where the line is beside a page.
#[derive(Clone, Copy)]
struct Beside {
    /// The top of the line.
    top: Pixels,
    /// How high its first row is.
    height: Pixels,
}

impl Scene {
    fn in_width(&self, width: Pixels) -> TextColumn {
        let mut column = self.column;
        column.width = width;
        column
    }

    fn ink(&self, color: Hsla) -> PieceInk {
        PieceInk {
            text: color,
            light: color,
            is_italic: false,
        }
    }

    // --- The question ---

    fn question(
        &self,
        question: &Question,
        line: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let page = self.measures.page;
        let paper = self.colors.paper.opacity(1. - DIMMED);
        let veil = |top: Pixels, bottom: Pixels| {
            let height = (bottom - top).max(px(0.));
            div()
                .absolute()
                .left_0()
                .top(top)
                .w_full()
                .h(height)
                .bg(paper)
        };
        let text_right = self.column.left + self.column.width;
        let left = text_right.max(line.right()) + TO_QUESTION;
        let room = page.width - left - EDGE;
        let all = div()
            .size_full()
            .child(veil(px(0.), line.top() - px(6.)))
            .child(veil(line.bottom() + px(6.), page.height))
            .child(self.mark(line.left(), line.top(), line.size.height));
        if room < LEAST_ROOM {
            // At the foot, or at the top if the line is there itself.
            let card = |window: &mut Window, cx: &mut App| {
                let width = self.column.width.min(page.width - self.column.left - EDGE);
                self.question_text(question, width, window, cx)
            };
            let height = height_of(card(window, cx), self.column.width, window, cx);
            let height = height + EDGE + UNDER_LINE;
            let is_at_foot = line.bottom() + EDGE < page.height - height;
            return all
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .w_full()
                        .h(height)
                        .bg(self.colors.paper)
                        .border_color(self.colors.border)
                        .map(|this| match is_at_foot {
                            true => this.bottom_0().border_t_1(),
                            false => this.top_0().border_b_1(),
                        })
                        .pt(EDGE)
                        .pl(self.column.left)
                        .child(card(window, cx)),
                )
                .into_any_element();
        }
        let width = room.min(WIDEST_QUESTION);
        let height = height_of(
            self.question_text(question, width, window, cx),
            width,
            window,
            cx,
        );
        let top = line
            .top()
            .min(page.height - height - EDGE)
            .max(EDGE * 2.)
            .round();
        // It comes from further up in the note.
        let rope = div()
            .absolute()
            .left(left)
            .top_0()
            .w(px(1.))
            .h(top - px(8.))
            .bg(self.colors.muted.opacity(0.6));
        all.child(rope)
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top)
                    .child(self.question_text(question, width, window, cx)),
            )
            .into_any_element()
    }

    fn question_text(
        &self,
        question: &Question,
        width: Pixels,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let text_size = self.column.text_size(cx) * QUESTION_SIZE;
        let color = self.colors.text;
        div()
            .w(width)
            .child(self.small(&question.text, text_size, QUESTION_LINE, color, window, cx))
            .child(
                div()
                    .mt(px(8.))
                    .child(self.whence("the question, above".into(), cx)),
            )
            .into_any_element()
    }

    /// Words with formulas in the font of the note, but smaller.
    fn small(
        &self,
        text: &FormulaText,
        text_size: Pixels,
        line_height: f32,
        color: Hsla,
        window: &Window,
        cx: &App,
    ) -> Div {
        let font = self.column.font(cx);
        let font_id = window.text_system().resolve_font(&font);
        let space = window.text_system().layout_width(font_id, text_size, ' ');
        div()
            .font(font.clone())
            .text_size(text_size)
            .line_height((text_size * line_height).round())
            .text_color(color)
            .child(text.render(self.column, &font, text_size, color, space, window, cx))
    }

    /// Where a thing comes from.
    fn whence(&self, text: SharedString, cx: &App) -> Div {
        let mut font = self.column.font(cx);
        font.style = FontStyle::Italic;
        div()
            .font(font)
            .text_size(self.column.text_size(cx) * 0.7)
            .line_height(gpui::relative(1.4))
            .text_color(self.colors.muted)
            .whitespace_nowrap()
            .child(text)
    }

    fn mark(&self, left: Pixels, top: Pixels, height: Pixels) -> Div {
        let mark_height = MARK.height.min(height);
        div()
            .debug_selector(|| "within-reach-mark".into())
            .absolute()
            .left((left - TO_MARK).max(px(4.)))
            .top(top + (height - mark_height) / 2.)
            .w(MARK.width)
            .h(mark_height)
            .rounded(px(1.))
            .bg(self.colors.accent)
    }

    // --- A page beside the note, or under its line ---

    fn beside(
        &self,
        note: &NotePage,
        own: Option<&Typeset>,
        window: &mut Window,
        cx: &mut App,
        page: impl FnOnce(&Self, Beside, &mut Window, &mut App) -> AnyElement,
    ) -> AnyElement {
        let measures = self.measures;
        let column = self.in_width(measures.note_width);
        // In the parts of the book, if it has them.
        let typeset = own.or(match &note.line {
            Line::Formula(typeset) => Some(typeset),
            Line::Piece(_) => None,
        });
        let lit = |window: &Window, cx: &App| match (typeset, note.line.piece()) {
            (Some(typeset), _) => {
                let formula = self.formula(typeset, measures.note_width, cx);
                (formula.element, formula.first_row, formula.left)
            }
            (None, piece) => {
                let ink = self.ink(self.colors.text);
                let drawn = piece.map(|piece| piece.render(column, ink, window, cx));
                let drawn = div().children(drawn).into_any_element();
                (drawn, column.line_height(cx), px(0.))
            }
        };
        let (line, first_row, _) = lit(window, cx);
        let height = height_of(line, measures.note_width, window, cx);
        let (line, _, inset) = lit(window, cx);
        let left = measures.note_left();

        let top = if measures.is_narrow {
            OVER_LINE
        } else {
            // At the edge of the window it comes in, so that all of it is seen.
            let own_top = self
                .line
                .map_or(measures.page.height * 0.4, |line| line.top());
            let lowest = (measures.page.height - height - FADE).max(FADE);
            own_top.clamp(FADE, lowest).round()
        };
        let at = Beside {
            top,
            height: first_row,
        };
        let line = div()
            .absolute()
            .left(left)
            .top(top)
            .w(measures.note_width)
            .child(line);
        let mark = self.mark(left + inset, top, first_row);

        if measures.is_narrow {
            let split = (top + height + UNDER_LINE).round();
            let at = Beside {
                top: UNDER_LINE,
                height: first_row,
            };
            return div()
                .size_full()
                .bg(self.colors.paper)
                .child(line)
                .child(mark)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(split)
                        .w_full()
                        .h((measures.page.height - split).max(px(0.)))
                        .overflow_hidden()
                        .border_t_1()
                        .border_color(self.colors.border)
                        .child(page(self, at, window, cx)),
                )
                .into_any_element();
        }

        let above = self.stack(&note.above, column, window, cx);
        let below = self.stack(&note.below, column, window, cx);
        let first_gap = note.above.last().map(|_| column.text_size(cx));
        let shelf = div()
            .absolute()
            .left_0()
            .top_0()
            .w(measures.split)
            .h_full()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left(left)
                    .bottom(measures.page.height - top + first_gap.unwrap_or_default())
                    .w(measures.note_width)
                    .child(above),
            )
            .child(line)
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top + height)
                    .w(measures.note_width)
                    .child(below),
            )
            .children(self.fades(self.colors.paper))
            .child(mark);
        div()
            .size_full()
            .bg(self.colors.paper)
            .child(shelf)
            .child(
                div()
                    .absolute()
                    .left(measures.split)
                    .top_0()
                    .right_0()
                    .h_full()
                    .overflow_hidden()
                    .border_l_1()
                    .border_color(self.colors.border)
                    .child(page(self, at, window, cx)),
            )
            .into_any_element()
    }

    /// Lines of a page that are cut by its edge look like a mistake.
    fn fades(&self, paper: Hsla) -> [Div; 2] {
        let clear = paper.opacity(0.);
        let fade = |angle: f32| {
            let from = linear_color_stop(paper, 0.);
            let to = linear_color_stop(clear, 1.);
            div()
                .absolute()
                .left_0()
                .w_full()
                .h(FADE)
                .bg(linear_gradient(angle, from, to))
        };
        [fade(180.).top_0(), fade(0.).bottom_0()]
    }

    /// Blocks of a page under each other, with the space of the note between them.
    fn stack<'a>(
        &self,
        pieces: impl IntoIterator<Item = &'a Piece>,
        column: TextColumn,
        window: &Window,
        cx: &App,
    ) -> Div {
        let text_size = column.text_size(cx);
        div()
            .w(column.width)
            .flex()
            .flex_col()
            .children(pieces.into_iter().map(|piece| {
                let above = match piece.kind {
                    PieceKind::Heading(1 | 2, _) => 1.7,
                    PieceKind::Heading(..) => 1.4,
                    PieceKind::Item => 0.25,
                    PieceKind::Formula | PieceKind::Text => 1.,
                };
                let above = text_size * above;
                let ink = self.ink(self.colors.text);
                let drawn = piece.piece.render(column, ink, window, cx);
                let drawn = match &piece.kind {
                    PieceKind::Heading(level, Some(number)) => {
                        let (size, line_height) = column.heading_size(*level, cx);
                        div()
                            .flex()
                            .items_start()
                            .gap(size * 0.45)
                            .child(
                                div()
                                    .flex_none()
                                    .font(column.font(cx))
                                    .text_size(size)
                                    .line_height(line_height)
                                    .text_color(self.colors.muted)
                                    .child(number.clone()),
                            )
                            .child(div().min_w_0().child(drawn))
                            .into_any_element()
                    }
                    _ => drawn,
                };
                div()
                    .flex_none()
                    .pt(above)
                    .when(!piece.is_lit, |this| this.opacity(DIMMED))
                    .child(drawn)
            }))
    }

    // --- A formula that may be broken ---

    fn formula(&self, typeset: &Typeset, width: Pixels, cx: &App) -> DrawnFormula {
        let em = self.column.formula_em(cx);
        let is_whole = typeset.broken.is_none() || em * typeset.whole.width <= width;
        let rows = match &typeset.broken {
            Some([first, second]) if !is_whole => vec![(first, 0.), (second, INDENT)],
            _ => vec![(&typeset.whole, 0.)],
        };
        let widest = rows
            .iter()
            .map(|(row, indent)| row.width + indent)
            .fold(0.1, f32::max);
        let em = em.min(width / widest);
        // As in the note, a short formula stands in the middle.
        let left = if is_whole {
            ((width - em * widest) / 2.).max(px(0.)).round()
        } else {
            px(0.)
        };
        let mut top = px(0.);
        let mut places = Vec::new();
        for (row, indent) in rows {
            places.push(RowPlace {
                left: left + em * indent,
                top,
                row: row.clone(),
            });
            top += em * (row.height + BETWEEN_ROWS);
        }
        let height = top - em * BETWEEN_ROWS;
        let first_row = places.first().map_or(height, |place| em * place.row.height);
        let element = div()
            .relative()
            .w(width)
            .h(height)
            .children(places.iter().map(|place| self.row(place, em)))
            .into_any_element();
        DrawnFormula {
            element,
            places,
            em,
            left,
            first_row,
            height,
        }
    }

    fn row(&self, place: &RowPlace, em: Pixels) -> Div {
        let (width, height) = (em * place.row.width, em * place.row.height);
        div()
            .absolute()
            .left(place.left)
            .top(place.top)
            .w(width)
            .h(height)
            .children(place.row.drawings.iter().map(|(drawing, part)| {
                svg()
                    .data(drawing)
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(width)
                    .h(height)
                    .text_color(self.colors.part(*part))
            }))
    }

    // --- The formula book ---

    fn book(&self, book: &BookPage, line: Beside, window: &mut Window, cx: &mut App) -> AnyElement {
        let measures = self.measures;
        let column = self.in_width(measures.page_width);
        let (place, over) = match &book.place {
            Line::Formula(typeset) => self.named_formula(book, typeset, window, cx),
            Line::Piece(piece) => {
                let ink = self.ink(self.colors.text);
                let drawn = |window: &Window, cx: &App| piece.render(column, ink, window, cx);
                let height = height_of(drawn(window, cx), column.width, window, cx);
                let laid = Laid {
                    element: drawn(window, cx),
                    height,
                };
                (laid, px(0.))
            }
        };
        // With little room the page begins with the name of the place.
        let above = |window: &Window, cx: &App| {
            let pieces = book.above.iter();
            let pieces = pieces.filter(|piece| piece.is_lit || !measures.is_narrow);
            self.stack(pieces, column, window, cx)
        };
        let gap = column.text_size(cx) * if over > px(0.) { 0.5 } else { 0.8 };
        let above_height = height_of(
            above(window, cx).into_any_element(),
            column.width,
            window,
            cx,
        ) + gap;
        let top = if measures.is_narrow {
            let room = measures.page.height * 0.6;
            let first_gap = column.text_size(cx) * 1.4;
            if above_height + place.height < room {
                above_height - first_gap + line.top
            } else {
                line.top + EDGE
            }
        } else {
            // The same formula at the same height, but never at the very edge, where neither its
            // name nor what comes after it could be read.
            let page = measures.page.height;
            let highest = (above_height + EDGE).min(page * 0.4) + over;
            let lowest = (page * 0.55).max(highest);
            line.top.clamp(highest, lowest) - over
        };
        let top = top.round();
        let left = measures.page_left() - measures.split;
        let below = self.stack(&book.below, column, window, cx);
        let whence = div()
            .absolute()
            .right(measures.page.width - measures.page_left() - measures.page_width)
            .top(top)
            .child(self.whence(book.whence.clone(), cx));
        div()
            .size_full()
            .relative()
            .bg(self.colors.paper)
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top - above_height)
                    .w(column.width)
                    .child(above(window, cx)),
            )
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(column.width)
                    .child(place.element),
            )
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top + place.height)
                    .w(column.width)
                    .child(below),
            )
            .children(self.fades(self.colors.paper))
            .child(whence)
            .into_any_element()
    }

    /// The formula of the book with a bracket for each of its parts, and what that is called. And
    /// how far under the top of it the formula itself begins.
    fn named_formula(
        &self,
        book: &BookPage,
        typeset: &Typeset,
        window: &mut Window,
        cx: &mut App,
    ) -> (Laid, Pixels) {
        let width = self.measures.page_width;
        let formula = self.formula(typeset, width, cx);
        // In the book it stands at the left, where the names have room.
        let shift = formula.left;
        let text_size = self.column.text_size(cx) * NAME_SIZE;
        let name_height = (text_size * NAME_LINE).round();
        let mut named = Vec::new();
        for (index, place) in formula.places.iter().enumerate() {
            for span in &place.row.spans {
                let left = place.left - shift + formula.em * span.left;
                named.push(NamedSpan {
                    part: span.part,
                    row: index,
                    is_over: span.is_before,
                    left,
                    right: left + formula.em * (span.right - span.left),
                });
            }
        }
        // Names that do not fit beside each other go under each other.
        let mut ends: [Vec<Pixels>; 2] = Default::default();
        let mut names = Vec::new();
        for span in named {
            let Some(text) = book.parts.get(span.part) else {
                continue;
            };
            let color = self.colors.part(Some(span.part));
            let drawn = |window: &Window, cx: &App| {
                self.small(text, text_size, NAME_LINE, color, window, cx)
                    .whitespace_nowrap()
            };
            let name_width = width_of(drawn(window, cx).into_any_element(), window, cx);
            let left = span.left.min(width - name_width).max(px(0.));
            let ends = &mut ends[usize::from(span.is_over)];
            let level = ends
                .iter()
                .position(|end| *end + BETWEEN_NAMES <= left)
                .unwrap_or(ends.len());
            if level == ends.len() {
                ends.push(px(0.));
            }
            ends[level] = left + name_width;
            names.push((span, left, level, drawn(window, cx)));
        }
        let around = |levels: usize| {
            if levels == 0 {
                px(0.)
            } else {
                TO_BRACKET + BRACKET + TO_NAME + name_height * levels as f32
            }
        };
        let (under, over) = (around(ends[0].len()), around(ends[1].len()));
        let height = over + formula.height + under;
        let mut all = div().relative().w(width).h(height).child(
            div()
                .absolute()
                .left(-shift)
                .top(over)
                .child(formula.element),
        );
        for (span, left, level, name) in names {
            let level = name_height * level as f32;
            let color = self.colors.part(Some(span.part));
            let row_end = formula
                .places
                .get(span.row)
                .map_or(formula.height, |place| {
                    place.top + formula.em * place.row.height
                });
            let bracket = div()
                .absolute()
                .left(span.left)
                .w(span.right - span.left)
                .h(BRACKET)
                .border_color(color.opacity(0.7))
                .border_l_1()
                .border_r_1();
            let name = div().absolute().left(left).child(name);
            all = if span.is_over {
                let bracket_top = over - TO_BRACKET - BRACKET;
                all.child(bracket.top(bracket_top).border_t_1())
                    .child(name.top(bracket_top - TO_NAME - name_height - level))
            } else {
                let bracket_top = over + row_end + TO_BRACKET;
                all.child(bracket.top(bracket_top).border_b_1())
                    .child(name.top(bracket_top + BRACKET + TO_NAME + level))
            };
        }
        let laid = Laid {
            element: all.into_any_element(),
            height,
        };
        (laid, over)
    }

    // --- The exercise sheet ---

    fn sheet(&self, sheet: &Sheet, line: Beside, window: &mut Window, cx: &mut App) -> AnyElement {
        let measures = self.measures;
        let place = &sheet.place;
        let scale = measures.page_width / (place.right - place.left).max(1.);
        let exercise = scale * (place.end - place.top);
        let height = scale * (place.bottom - place.top);
        let whence = SharedString::from(format!("Exercise sheet, page {}", place.page + 1));
        let whence_width = width_of(
            self.whence(whence.clone(), cx).into_any_element(),
            window,
            cx,
        );
        let whence_height = self.column.text_size(cx) * 0.7 * 1.4;
        // It stands beside the heading, or over it if that is too long.
        let heading_end = scale * (place.heading_right - place.left);
        let is_beside = heading_end + EDGE + whence_width < measures.page_width;
        let over = if is_beside {
            px(0.)
        } else {
            whence_height + px(6.)
        };
        let top = if measures.is_narrow {
            line.top + over
        } else {
            // The middle of the exercise is at the line, as long as its heading can be read.
            let middle = (line.top + line.height / 2.)
                .clamp(measures.page.height * 0.44, measures.page.height * 0.5);
            (middle - exercise / 2.).max(EDGE + over)
        };
        let top = top.round();
        let whence_top = if is_beside {
            top + scale * (place.heading - place.top) - whence_height / 2.
        } else {
            top - over
        };
        let left = measures.page_left() - measures.split;
        div()
            .size_full()
            .relative()
            .bg(self.colors.raised)
            .child(
                img(sheet.picture.image.clone())
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(measures.page_width)
                    .h(height),
            )
            // The next exercise is there, but it is not the one.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(top + exercise)
                    .w_full()
                    .h((height - exercise).max(px(0.)))
                    .bg(self.colors.raised.opacity(1. - DIMMED)),
            )
            .children(self.fades(self.colors.raised).into_iter().skip(1))
            .child(
                div()
                    .absolute()
                    .left(left + measures.page_width - whence_width)
                    .top(whence_top)
                    .child(self.whence(whence, cx)),
            )
            .into_any_element()
    }
}

struct DrawnFormula {
    element: AnyElement,
    places: Vec<RowPlace>,
    em: Pixels,
    /// Where it begins.
    left: Pixels,
    first_row: Pixels,
    height: Pixels,
}

struct RowPlace {
    left: Pixels,
    top: Pixels,
    row: Row,
}

struct NamedSpan {
    part: usize,
    row: usize,
    is_over: bool,
    left: Pixels,
    right: Pixels,
}

fn height_of(mut element: AnyElement, width: Pixels, window: &mut Window, cx: &mut App) -> Pixels {
    let available = size(width.into(), AvailableSpace::MinContent);
    element.layout_as_root(available, window, cx).height
}

fn width_of(mut element: AnyElement, window: &mut Window, cx: &mut App) -> Pixels {
    let available = size(AvailableSpace::MaxContent, AvailableSpace::MinContent);
    element.layout_as_root(available, window, cx).width
}
