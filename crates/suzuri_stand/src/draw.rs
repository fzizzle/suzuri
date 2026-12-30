//! Draws the stand: the question small at the top, one step in large type, its
//! result on a thin ledge, and at the side what the step needs.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::Instant,
};

use editor::{Editor, TextOverlayContext};
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, Entity, Font, FontStyle, FontWeight, Hsla,
    ImageSource, Img, InteractiveElement as _, IntoElement as _, MouseButton, ObjectFit,
    ParentElement as _, Pixels, Point, Rgba, SharedString, Size, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Transformation, Window, canvas, div, img, point,
    prelude::FluentBuilder as _, px, relative, size,
};
use markdown_live_preview::{
    AskMeLater, FormulaText, TextColumn, ToggleSheet, bounds_of, cached_display_formula,
    display_formula, hint_words, on_a_click, paint_figure, picture_source,
    reading::{
        ToggleReadingMode, is_reading,
        measures::{Measures, formula_scale},
    },
    text_column,
};
use theme::ActiveTheme as _;
use ui::{h_flex, v_flex};

use crate::{
    Close, CoverAgain, GoBack, GoOn, TheStand,
    fit::{Fit, LEAST, Leaf, measure},
    motion::{Tween, UNSEEN, part},
    needs::{Need, NeedContent, NeedKey},
    stand::{Look, Shows, Stand, StepMotion, UP_FROM, Walk},
    steps::{Clue, Piece, PieceKind, Step},
};

pub(crate) const KEY_CONTEXT: &str = "SuzuriStand";

type Places = Rc<RefCell<HashMap<NeedKey, Bounds<Pixels>>>>;

/// A piece of the note, ready to be drawn.
pub(crate) enum Drawn {
    Text(FormulaText),
    Formula(SharedString),
    Table(Vec<Vec<FormulaText>>),
    Code(SharedString),
    /// With the name of its file, if it is a picture.
    Figure(Option<String>),
    /// A formula that the book keeps as a picture.
    Picture(ImageSource),
}

impl Drawn {
    pub fn new(piece: &Piece) -> Self {
        match &piece.kind {
            PieceKind::Text(text) => Self::Text(FormulaText::from_markdown(text)),
            PieceKind::Formula(latex) => Self::Formula(latex.clone().into()),
            PieceKind::Table(rows) => Self::table(rows),
            PieceKind::Code(code) => Self::Code(code.clone().into()),
            PieceKind::Figure(figure) => Self::Figure(figure.picture.clone()),
        }
    }

    fn table(rows: &[Vec<String>]) -> Self {
        let cells = |row: &Vec<String>| {
            row.iter()
                .map(|cell| FormulaText::from_markdown(cell))
                .collect()
        };
        Self::Table(rows.iter().map(cells).collect())
    }

    pub fn formulas<'a>(
        &'a self,
        texts: &mut Vec<&'a FormulaText>,
        display: &mut Vec<SharedString>,
    ) {
        match self {
            Self::Text(text) => texts.push(text),
            Self::Formula(latex) => display.push(latex.clone()),
            Self::Table(rows) => texts.extend(rows.iter().flatten()),
            Self::Code(_) | Self::Figure(_) | Self::Picture(_) => {}
        }
    }
}

pub(crate) struct DrawnClue {
    title: FormulaText,
    body: Vec<Drawn>,
}

pub(crate) struct DrawnNeed {
    pub key: NeedKey,
    pub with_result: bool,
    content: Vec<Drawn>,
    caption: FormulaText,
    /// What comes next has the same caption, which stands under both where one is below the other.
    pub shares_caption: bool,
}

/// What a step says, ready to be drawn.
pub(crate) struct StepTexts {
    pub ask: FormulaText,
    /// It has the number of the one before it.
    pub goes_on: bool,
    title: FormulaText,
    pub say: Vec<Drawn>,
    pub clue: Option<DrawnClue>,
    pub worked: Vec<Drawn>,
    /// Of each piece of `worked`, whether it leads on to the next, which then belongs on
    /// the same leaf.
    pub leads_on: Vec<bool>,
    pub needs: Vec<DrawnNeed>,
}

impl StepTexts {
    pub fn new(step: &Step) -> Self {
        let title = if step.title.is_empty() {
            &step.label
        } else {
            &step.title
        };
        let clue = |clue: &Clue| DrawnClue {
            title: FormulaText::from_markdown(&clue.title),
            body: clue.body.iter().map(Drawn::new).collect(),
        };
        Self {
            ask: FormulaText::from_markdown(&step.ask),
            goes_on: step.goes_on,
            title: FormulaText::from_markdown(title),
            say: step.say.iter().map(Drawn::new).collect(),
            clue: step.clue.as_ref().map(clue),
            worked: step.worked.iter().map(Drawn::new).collect(),
            leads_on: step
                .worked
                .iter()
                .map(|piece| {
                    matches!(&piece.kind, PieceKind::Text(text) if text.trim_end().ends_with(':'))
                })
                .collect(),
            needs: Vec::new(),
        }
    }

    pub fn set_needs(&mut self, needs: Vec<Need>, picture: impl Fn(&Path) -> ImageSource) {
        let shares = |pair: &[Need]| {
            pair[0].caption == pair[1].caption && pair[0].with_result == pair[1].with_result
        };
        let shares_caption = needs.windows(2).map(shares).collect::<Vec<_>>();
        self.needs = needs
            .into_iter()
            .zip(shares_caption.into_iter().chain([false]))
            .map(|(need, shares_caption)| DrawnNeed {
                shares_caption,
                key: need.key,
                with_result: need.with_result,
                content: match need.content {
                    NeedContent::Formula(latex) => vec![Drawn::Formula(latex.into())],
                    NeedContent::Lines(lines) => lines
                        .iter()
                        .map(|line| Drawn::Text(FormulaText::from_markdown(line)))
                        .collect(),
                    NeedContent::Table(rows) => vec![Drawn::table(&rows)],
                    NeedContent::Picture(file) => vec![Drawn::Picture(picture(&file))],
                },
                caption: FormulaText::from_markdown(&need.caption),
            })
            .collect();
    }

    pub fn formulas<'a>(
        &'a self,
        texts: &mut Vec<&'a FormulaText>,
        display: &mut Vec<SharedString>,
    ) {
        texts.extend([&self.ask, &self.title]);
        let clue = self.clue.iter();
        for piece in self
            .say
            .iter()
            .chain(clue.flat_map(|clue| &clue.body))
            .chain(&self.worked)
            .chain(self.needs.iter().flat_map(|need| &need.content))
        {
            piece.formulas(texts, display);
        }
        texts.extend(self.clue.iter().map(|clue| &clue.title));
        texts.extend(self.needs.iter().map(|need| &need.caption));
    }
}

/// Draws words and formulas in the font of the note.
pub(crate) struct Pen<'a> {
    column: TextColumn,
    pub font: Font,
    /// The width of a space in shares of the size of the text.
    space: f32,
    pictures: &'a HashMap<String, PathBuf>,
    /// The editor of the note, whose pictures the stand shares.
    note: &'a Entity<Editor>,
    pub unit: Pixels,
    /// The size of the text of the page. Nothing to be read on the stand is smaller.
    pub smallest: Pixels,
    ink: Hsla,
    pub quiet: Hsla,
    line: Hsla,
    clue: Hsla,
    on_ledge: Option<Places>,
    at_side: Option<Places>,
    /// What a step needs stands in one column.
    pub is_wide: bool,
}

impl<'a> Pen<'a> {
    pub fn new(
        column: TextColumn,
        pictures: &'a HashMap<String, PathBuf>,
        note: &'a Entity<Editor>,
        unit: Pixels,
        window: &Window,
        cx: &App,
    ) -> Self {
        let font = column.font(cx);
        let font_id = window.text_system().resolve_font(&font);
        let space = window.text_system().layout_width(font_id, px(100.), ' ') / px(100.);
        let colors = cx.theme().colors();
        Self {
            column,
            font,
            space,
            pictures,
            note,
            unit,
            smallest: Measures::new(cx).text_size(),
            ink: colors.text,
            quiet: colors.text_muted,
            line: colors.border,
            clue: cx.theme().status().warning,
            on_ledge: None,
            at_side: None,
            is_wide: false,
        }
    }

    pub fn text(
        &self,
        text: &FormulaText,
        font_size: Pixels,
        font: &Font,
        color: Hsla,
        window: &Window,
        cx: &App,
    ) -> gpui::Div {
        let words = text.render(
            self.column,
            font,
            font_size,
            color,
            font_size * self.space,
            window,
            cx,
        );
        div()
            .font(font.clone())
            .text_size(font_size)
            .line_height(relative(1.42))
            .text_color(color)
            .child(words)
    }

    fn italic(&self) -> Font {
        Font {
            style: FontStyle::Italic,
            ..self.font.clone()
        }
    }

    fn piece(
        &self,
        piece: &Drawn,
        letters: Pixels,
        text_size: Pixels,
        width: Option<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Div {
        match piece {
            Drawn::Text(text) => self.text(text, text_size, &self.font, self.ink, window, cx),
            Drawn::Formula(latex) => {
                // Narrower than its room it is made smaller by itself, but not below what
                // can be read. Wider than that it is pushed sideways.
                let least = self.smallest * LEAST;
                let scale = formula_scale(&self.font, cx);
                let widest = cached_display_formula(latex, cx)
                    .map(|formula| least * (formula.width_em * scale));
                let formula = div().child(display_formula(latex, self.column, self.ink));
                match width.zip(widest) {
                    Some((width, widest)) if widest > width => {
                        sideways(latex.clone(), width, formula.w(widest).text_size(least))
                    }
                    _ => formula
                        .text_size(letters)
                        .when_some(width, |this, width| this.w(width)),
                }
            }
            Drawn::Table(rows) => {
                let table = self.table(rows, text_size, window, cx);
                let Some(width) = width else {
                    return table;
                };
                let natural = measure(table.into_any_element(), None, window, cx).width;
                let scale = (width / natural.max(px(1.))).min(1.);
                let size = (text_size * scale).max(self.smallest);
                let table = self.table(rows, size, window, cx);
                let narrowest = natural * (size / text_size);
                if narrowest <= width + px(1.) {
                    return table;
                }
                let first = rows
                    .iter()
                    .flatten()
                    .map(FormulaText::word_count)
                    .sum::<usize>();
                let name = format!("table-{first}-{}", rows.len());
                sideways(name.into(), width, table.w(narrowest))
            }
            Drawn::Code(code) => div()
                .font_family(theme::theme_settings(cx).buffer_font(cx).family.clone())
                .text_size((text_size * 0.8).max(self.smallest))
                .line_height(relative(1.4))
                .text_color(self.ink)
                .child(code.clone()),
            Drawn::Picture(source) => {
                let widest = self.unit * 360.;
                let width = width.map_or(widest, |width| width.min(widest));
                div().child(book_picture(source.clone(), size(width, self.unit * 100.)))
            }
            Drawn::Figure(picture) => {
                match picture.as_ref().and_then(|name| self.pictures.get(name)) {
                    Some(path) => {
                        let widest = self.unit * 480.;
                        let width = width.map_or(widest, |width| width.min(widest));
                        let room = size(width, self.unit * 280.);
                        div().child(self.whole_picture(path, room, cx))
                    }
                    None => div()
                        .font(self.italic())
                        .text_size(text_size)
                        .text_color(self.quiet)
                        .child("The drawing is in the note."),
                }
            }
        }
    }

    fn table(
        &self,
        rows: &[Vec<FormulaText>],
        text_size: Pixels,
        window: &Window,
        cx: &App,
    ) -> gpui::Div {
        let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let cells = rows
            .iter()
            .enumerate()
            .flat_map(|(row, cells)| (0..columns).map(move |column| (row, cells.get(column))));
        div()
            .grid()
            .grid_cols_max_content(columns as u16)
            .children(cells.map(|(row, cell)| {
                let cell =
                    cell.map(|cell| self.text(cell, text_size, &self.font, self.ink, window, cx));
                h_flex()
                    .py(text_size * 0.2)
                    .pr(text_size * 1.2)
                    .when(row == 0, |this| this.border_b_1().border_color(self.line))
                    .children(cell)
            }))
    }

    /// The title of a step, and as much of what it says as `leaf` shows.
    pub fn head(
        &self,
        texts: &StepTexts,
        title_size: Pixels,
        text_size: Pixels,
        leaf: &Leaf,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let title = self
            .text(&texts.title, title_size, &self.font, self.ink, window, cx)
            .line_height(relative(1.12))
            .pt(title_size * 0.22)
            .mb(self.unit * 10.);
        let say = texts
            .say
            .get(leaf.say.clone())
            .unwrap_or_default()
            .iter()
            .map(|piece| self.piece(piece, text_size, text_size, None, window, cx))
            .collect::<Vec<_>>();
        let say = v_flex().gap(text_size * 0.4).children(say);
        // Where something of the result follows on this leaf, the mark is under that.
        let is_said = leaf.worked.is_empty();
        let say = match leaf.window.filter(|_| is_said) {
            Some(piece_window) => seen_through(say, piece_window),
            None => say,
        };
        let has_more = leaf.has_more && is_said && !leaf.say.is_empty();
        let mark = has_more.then(|| self.more(text_size, window, cx));
        v_flex()
            .child(title)
            .child(
                v_flex()
                    .debug_selector(|| "stand-say".into())
                    .gap(text_size * 0.4)
                    .child(say)
                    .children(mark),
            )
            .into_any_element()
    }

    /// Stands where a step goes on at the next turn, so that nothing is missing unnoticed.
    fn more(&self, text_size: Pixels, window: &Window, cx: &App) -> gpui::Div {
        let mark = FormulaText::from_markdown("…");
        self.text(&mark, text_size, &self.font, self.quiet, window, cx)
            .debug_selector(|| "stand-more".into())
    }

    /// Of `worked`, what `leaf` shows.
    pub fn result(
        &self,
        step: usize,
        worked: &[Drawn],
        leaf: &Leaf,
        letters: Pixels,
        text_size: Pixels,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let mut pieces = Vec::new();
        for index in leaf.worked.clone() {
            let Some(piece) = worked.get(index) else {
                continue;
            };
            let drawn = self
                .piece(piece, letters, text_size, Some(width), window, cx)
                .debug_selector(|| format!("stand-piece-{}", index + 1));
            let places = self
                .on_ledge
                .clone()
                .filter(|_| matches!(piece, Drawn::Formula(_)));
            pieces.push(noted(drawn, NeedKey::Found(step, index), places));
        }
        let shown = v_flex().items_start().gap(text_size * 0.5).children(pieces);
        let shown = match leaf.window.filter(|_| !leaf.worked.is_empty()) {
            Some(piece_window) => seen_through(shown, piece_window),
            None => shown,
        };
        let has_more = leaf.has_more && !leaf.worked.is_empty();
        let mark = has_more.then(|| self.more(text_size, window, cx));
        v_flex()
            .items_start()
            .gap(text_size * 0.5)
            .child(shown)
            .children(mark)
            .into_any_element()
    }

    pub fn clue(
        &self,
        clue: &DrawnClue,
        font_size: Pixels,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let bold = Font {
            weight: FontWeight::SEMIBOLD,
            ..self.font.clone()
        };
        let title = |window: &mut Window, cx: &mut App| {
            self.text(&clue.title, font_size, &bold, self.clue, window, cx)
        };
        let title_width = measure(title(window, cx).into_any_element(), None, window, cx).width;
        let has_title = !clue.title.is_empty();
        // Beside its title, unless that is a line of its own.
        let is_beside = has_title && title_width < width * 0.4;
        let gap = font_size * 0.5;
        let body_width = if is_beside {
            width - title_width - gap
        } else {
            width
        };
        let body = clue
            .body
            .iter()
            .map(|piece| self.piece(piece, font_size, font_size, Some(body_width), window, cx))
            .collect::<Vec<_>>();
        let body = v_flex().w(body_width).gap(font_size * 0.3).children(body);
        let title = has_title.then(|| title(window, cx));
        if is_beside {
            let title = title.map(|title| title.flex_none().w(title_width + px(1.)));
            h_flex()
                .items_start()
                .gap(gap - px(1.))
                .children(title)
                .child(body)
                .into_any_element()
        } else {
            v_flex().children(title).child(body).into_any_element()
        }
    }

    pub fn shows_caption(&self, need: &DrawnNeed) -> bool {
        !need.caption.is_empty() && !(self.is_wide && need.shares_caption)
    }

    /// With `None` for its width it is as wide as it likes.
    pub fn need(
        &self,
        need: &DrawnNeed,
        font_size: Pixels,
        width: Option<Pixels>,
        content_shows: f32,
        caption_shows: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let content = need
            .content
            .iter()
            .map(|piece| self.piece(piece, font_size, font_size * 0.88, width, window, cx))
            .collect::<Vec<_>>();
        let caption_size = (font_size * 0.69).max(self.smallest);
        let caption = self.text(
            &need.caption,
            caption_size,
            &self.italic(),
            self.quiet,
            window,
            cx,
        );
        let content = v_flex()
            .gap(font_size * 0.3)
            .opacity(content_shows)
            .children(content);
        v_flex()
            .child(noted(content, need.key.clone(), self.at_side.clone()))
            .when(self.shows_caption(need), |this| {
                this.child(
                    caption
                        .opacity(caption_shows)
                        .max_w(self.unit * 300.)
                        .mt(self.unit * 7.),
                )
            })
            .into_any_element()
    }

    /// As large as `room` allows. An image that knows only its own ratio would grow out of
    /// it at the foot.
    fn whole_picture(&self, path: &Path, room: Size<Pixels>, cx: &App) -> Img {
        img(picture_source(self.note, path, cx))
            .debug_selector(|| "stand-picture".into())
            .w(room.width)
            .h(room.height)
            .aspect_ratio(room.width / room.height)
            .object_fit(ObjectFit::Contain)
            // As on the page, in the light of the lamp.
            .paint_as(Rc::new(paint_figure))
    }
}

/// `inner` in a room that is narrower than it, to be pushed sideways.
fn sideways(name: SharedString, width: Pixels, inner: gpui::Div) -> gpui::Div {
    div().w(width).child(
        div()
            .id(name)
            .debug_selector(|| "stand-sideways".into())
            .w(width)
            .overflow_x_scroll()
            .child(inner),
    )
}

/// `shown` moved up by the first of `piece_window`, and as high as the second.
fn seen_through(shown: gpui::Div, (moved, height): (Pixels, Pixels)) -> gpui::Div {
    div()
        .debug_selector(|| "stand-window".into())
        .h(height)
        .overflow_hidden()
        .child(shown.mt(-moved))
}

/// A formula of the book, in the colours that the page gives its drawings.
fn book_picture(source: ImageSource, room: Size<Pixels>) -> Img {
    img(source)
        .debug_selector(|| "stand-need-picture".into())
        .w(room.width)
        .h(room.height)
        .aspect_ratio(room.width / room.height)
        .object_fit(ObjectFit::Contain)
        .paint_as(Rc::new(paint_figure))
}

/// Keeps where `element` is drawn.
fn noted(element: gpui::Div, key: NeedKey, places: Option<Places>) -> gpui::Div {
    let Some(places) = places else {
        return element;
    };
    element.relative().child(
        canvas(
            move |bounds, _, _| {
                places.borrow_mut().insert(key, bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    )
}

fn between(from: Pixels, to: Pixels, way: f32) -> Pixels {
    from + (to - from) * way
}

fn mixed(from: Hsla, to: Hsla, way: f32) -> Hsla {
    let (from, to) = (Rgba::from(from), Rgba::from(to));
    let mix = |from: f32, to: f32| from + (to - from) * way;
    Rgba {
        r: mix(from.r, to.r),
        g: mix(from.g, to.g),
        b: mix(from.b, to.b),
        a: mix(from.a, to.a),
    }
    .into()
}

impl Stand {
    pub fn draw(
        &mut self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<markdown_live_preview::LayerElements> {
        if !is_reading(editor.read(cx)) {
            cx.defer_in(window, |stand, window, cx| stand.put_away(window, cx));
            return None;
        }
        let now = cx.background_executor().now();
        let mut room = page.text_bounds.size;
        let foot = window.rem_size() * 1.5;
        room.height = (room.height - foot).max(px(0.));
        let origin = page.text_bounds.origin;
        let column = text_column(page, editor, window, cx);
        self.refit(room, column, editor, window, cx);
        // In a larger window a step takes fewer turns.
        let last = self.leaves(self.at.step, self.at.shows).saturating_sub(1);
        self.at.leaf = self.at.leaf.min(last);
        self.settle(now, cx);
        let fit = self.fit.as_ref()?;
        let mut pen = Pen::new(column, &self.pictures, editor, fit.unit, window, cx);
        pen.on_ledge = Some(self.on_ledge.clone());
        pen.at_side = Some(self.at_side.clone());
        pen.is_wide = fit.is_wide;

        // How much is seen of all that is not the look. A figure on the page
        // has the page to itself.
        let side = self.motion.side.at(now);
        let look_place = self.look_place(fit, &pen, room, window, cx);
        // What has no room beside the step has the stand to itself, as the page does.
        let is_alone = matches!(self.look, Some(Look::Page(_)))
            || look_place.as_ref().is_some_and(|place| place.is_alone);
        let rest = if is_alone { side } else { 1. };
        let mut things = Vec::new();
        things.extend(self.draw_ask(fit, &pen, now, rest, window, cx));
        things.extend(self.draw_steps(fit, &pen, room, origin, now, rest, window, cx));
        things.push(self.draw_ledge(fit, room, origin, now, rest, cx));
        things.extend(self.draw_needs(fit, &pen, now, side, window, cx));
        things.extend(self.draw_walks(origin, now, side, cx));
        things.extend(self.draw_look(&pen, look_place, now, window, cx));

        let hole = match &self.look {
            Some(Look::Page(thing)) => bounds_of(editor, thing, cx)
                .map(|bounds| Bounds::new(bounds.origin - origin, bounds.size)),
            _ => None,
        };
        let page_shows = self.motion.page.at(now);
        let is_closing = self.closing.is_some();
        let cover = Hsla {
            a: if is_closing { 1. } else { page_shows },
            ..cx.theme().colors().editor_background
        };
        let look = self.motion.look.at(now);
        if self.moves(now) {
            window.request_animation_frame();
        }

        let stand = cx.weak_entity();
        let on = move |window: &mut Window, cx: &mut App| {
            stand
                .update(cx, |stand, cx| stand.click(false, window, cx))
                .ok();
        };
        let stand = cx.weak_entity();
        let close = move |window: &mut Window, cx: &mut App| {
            stand.update(cx, |stand, cx| stand.close(window, cx)).ok();
        };
        let key = |name| ui::text_for_keystroke(&Default::default(), name, cx);
        let finished = self.next_place().is_none();
        let back = self.at.step > 0 || self.at.shows != Shows::Task || self.at.leaf > 0;
        // In a narrow window there is no room for both.
        let held = self.held().filter(|_| fit.is_wide || !back);
        // With both Back and Hold, the full return instruction needs about 41 rem in all.
        let short = !fit.is_wide
            || (finished && back && held.is_some() && room.width < window.rem_size() * 42.);
        let space = key("space");
        let (name, words) = match (finished, short) {
            (true, true) => ("stand-finish", format!("Click or {space} to return.")),
            (true, false) => (
                "stand-finish",
                format!("Click or press {space} to return to the note."),
            ),
            (false, true) => ("stand-on", format!("Click or {space} to go on.")),
            (false, false) => ("stand-on", format!("Click or press {space} to go on.")),
        };
        let stand = cx.weak_entity();
        let go_back = move |_: &mut Window, cx: &mut App| {
            stand.update(cx, |stand, cx| stand.go_back(cx)).ok();
        };
        let hint = h_flex()
            .when(is_closing, |this| this.opacity(page_shows))
            .w_full()
            .h(foot)
            .justify_center()
            .text_sm()
            .gap_2()
            .child(hint_words(name, words, cx, on.clone()))
            .when(back, |hint| {
                let words = format!("{} goes back.", key("left"));
                hint.child(hint_words("stand-back", words, cx, go_back.clone()))
            })
            .children(held.map(|held| {
                let color = cx.theme().colors().text;
                div()
                    .id("stand-held")
                    .debug_selector(|| "stand-held".into())
                    .text_color(cx.theme().colors().text_muted)
                    .hover(move |style| style.text_color(color))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|stand, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            stand.point_at_look(window, cx);
                        }),
                    )
                    .child(format!("Hold {space} for {held}."))
            }))
            .child(hint_words(
                "stand-close",
                format!("{} closes.", key("escape")),
                cx,
                close.clone(),
            ));
        let stand = cx.weak_entity();
        let clue = self.at.shows == Shows::Task && self.texts[self.at.step].clue.is_some();
        let menu = ui::right_click_menu("stand-menu").menu(move |window, cx| {
            ui::ContextMenu::build(window, cx, |menu, _, _| {
                let show = stand.clone();
                menu.when(!finished, |menu| menu.entry("Next", None, on.clone()))
                    .when(back, |menu| menu.entry("Back", None, go_back.clone()))
                    .when(clue, |menu| {
                        menu.entry("Clue", None, move |window, cx| {
                            show.update(cx, |stand, cx| stand.click(true, window, cx))
                                .ok();
                        })
                    })
                    .entry("Close", None, close.clone())
            })
        });
        let surface = div()
            .id("suzuri-stand")
            .debug_selector(|| "stand".into())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|stand, _: &GoOn, window, cx| {
                stand.space_down(window, cx);
            }))
            .on_action(cx.listener(|stand, _: &GoBack, _, cx| stand.go_back(cx)))
            .on_action(cx.listener(|stand, _: &CoverAgain, window, cx| {
                stand.tab(window, cx);
            }))
            .on_action(cx.listener(|stand, _: &Close, window, cx| {
                if let Some(editor) = stand.editor.upgrade()
                    && markdown_live_preview::dismiss_above(
                        &editor,
                        markdown_live_preview::LayerOwner::Stand,
                        window,
                        cx,
                    )
                {
                    return;
                }
                stand.close(window, cx)
            }))
            .on_action(cx.listener(|stand, _: &TheStand, window, cx| {
                stand.close(window, cx);
            }))
            // The page is still in the path of a key while the stand has focus.
            .on_action(|_: &ToggleSheet, _, _| {})
            .on_action(|_: &AskMeLater, _, _| {})
            .on_action(|_: &ToggleReadingMode, _, _| {})
            .on_key_up(cx.listener(|stand, event, window, cx| {
                stand.key_up(event, window, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|stand, _, window, cx| stand.mouse_up(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|stand, _, window, cx| stand.mouse_up(window, cx)),
            )
            .cursor(CursorStyle::Arrow)
            .w_full()
            .h(page.text_bounds.size.height)
            .relative()
            .overflow_hidden()
            .when(is_closing, |this| this.opacity(page_shows))
            // The focused element also receives clicks from Enter and Space.
            .child(
                div()
                    .id("stand-page")
                    .size_full()
                    .on_click(on_a_click(cx.listener(|stand, _, window, cx| {
                        stand.click(false, window, cx);
                    })))
                    .children(covers(hole, page.text_bounds.size, cover, look))
                    .child(div().relative().w_full().h(room.height).children(things)),
            );
        Some(markdown_live_preview::LayerElements {
            foot: Some(hint.into_any_element()),
            over_page: Some(
                div()
                    .size_full()
                    .occlude()
                    .child(menu.trigger(move |open, _, _| {
                        // A press beside the menu belongs to it, even over the hint at the foot.
                        surface.when(open, |page| {
                            page.child(gpui::deferred(div().absolute().inset_0().occlude()))
                        })
                    }))
                    .into_any_element(),
            ),
        })
    }

    fn draw_ask(
        &self,
        fit: &Fit,
        pen: &Pen,
        now: Instant,
        rest: f32,
        window: &Window,
        cx: &App,
    ) -> [AnyElement; 2] {
        let (top, font_size) = (fit.ask_top(), fit.ask_size);
        let quiet =
            part(self.motion.page.at(now), 0.3, 1.) * (1. - 0.58 * self.motion.look.at(now)) * rest;
        // The question and the count go with the heading below them. The next ones wait, as the
        // next heading does, until the one before has gone.
        let is_seen = |step: &StepMotion| step.head.at(now) >= UNSEEN;
        let heads = &self.motion.steps;
        let at = match heads.iter().position(is_seen) {
            Some(before) if !is_seen(&heads[self.at.step]) => before,
            _ => self.at.step,
        };
        // As the note counts them.
        let steps = |texts: &[StepTexts]| texts.iter().filter(|step| !step.goes_on).count();
        let step = steps(&self.texts[..=at]);
        let count = format!("Step {step} of {}", steps(&self.texts));
        let count = div()
            .debug_selector(|| "stand-count".into())
            .absolute()
            .top(top)
            .map(|this| {
                if fit.is_wide {
                    this.left(fit.side)
                } else {
                    this.right(fit.left)
                }
            })
            .font(pen.italic())
            .text_size(font_size)
            .line_height(relative(1.42))
            .text_color(pen.quiet)
            .opacity(quiet)
            .child(count);
        let ask = &self.texts[at].ask;
        let ask = pen
            .text(ask, font_size, &pen.font, pen.quiet, window, cx)
            .debug_selector(|| "stand-ask".into())
            .absolute()
            .top(top)
            .left(fit.left)
            .w(fit.ask_width)
            .opacity(quiet);
        [ask.into_any_element(), count.into_any_element()]
    }

    fn draw_steps(
        &self,
        fit: &Fit,
        pen: &Pen,
        room: Size<Pixels>,
        origin: Point<Pixels>,
        now: Instant,
        rest: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut things = Vec::new();
        for (index, motion) in self.motion.steps.iter().enumerate() {
            let (texts, sizes) = (&self.texts[index], &fit.steps[index]);
            let shown = |tween: &Tween| Some(tween.at(now)).filter(|shows| *shows >= UNSEEN);
            let leaf = |leaves: &[Leaf], index: usize| {
                let leaf = leaves.get(index).or_else(|| leaves.last());
                leaf.cloned().unwrap_or_default()
            };
            let said = leaf(&sizes.say_leaves, motion.say_leaf);
            let of_result = leaf(&sizes.result_leaves, motion.result_leaf);
            // A new leaf of the step at work comes in quietly.
            let turns = if index == self.at.step {
                self.motion.leaf.at(now)
            } else {
                1.
            };
            if let Some(shows) = shown(&motion.head) {
                let own = point(fit.left, sizes.head_top);
                // The first one comes from half the way to its place on the page.
                let was_at = self.head_was_at.filter(|_| index == self.entry.step);
                let from = was_at.map_or(point(px(0.), fit.unit * 26.), |place| {
                    let way = (place - origin - own) * 0.5;
                    let most = px(180.);
                    // The side is not its own.
                    let right = if fit.is_wide {
                        (fit.side - fit.left - fit.head_width(room)).min(most)
                    } else {
                        most
                    };
                    point(way.x.clamp(-most, right), way.y.clamp(-most, most))
                });
                let place = own + from * (1. - shows);
                let head_leaf = if motion.is_result { &of_result } else { &said };
                let head = pen.head(
                    texts,
                    sizes.title_size,
                    sizes.text_size,
                    head_leaf,
                    window,
                    cx,
                );
                things.push(
                    div()
                        .debug_selector(|| format!("stand-step-{}", index + 1))
                        .absolute()
                        .left(place.x)
                        .top(place.y)
                        .w(fit.head_width(room))
                        .opacity(part(shows, 0., 0.7) * rest)
                        .child(head)
                        .into_any_element(),
                );
            }
            if let Some(shows) = shown(&motion.result) {
                let is_away =
                    |walk: &Walk| matches!(walk.key, NeedKey::Found(from, _) if from == index);
                // What is on its way over is not here too.
                let away = self.motion.walks.iter().any(is_away);
                let result = pen.result(
                    index,
                    &texts.worked,
                    &of_result,
                    sizes.letters,
                    sizes.text_size,
                    sizes.result_width,
                    window,
                    cx,
                );
                things.push(
                    div()
                        .debug_selector(|| match away {
                            true => "stand-result-on-its-way".into(),
                            false => "stand-result".into(),
                        })
                        .absolute()
                        .left(fit.left)
                        .bottom(
                            room.height - fit.ledge + fit.above_ledge()
                                - fit.unit * 10. * (1. - shows),
                        )
                        .w(sizes.result_width)
                        .opacity(if away { 0. } else { shows * rest * turns })
                        .child(result)
                        .into_any_element(),
                );
            }
            if let Some((shows, clue)) = shown(&motion.clue).zip(texts.clue.as_ref()) {
                let width = room.width - fit.left * 2.;
                let clue = pen.clue(clue, sizes.clue_size, width, window, cx);
                // In a narrow window the look stands here.
                let rest = if fit.is_wide {
                    rest
                } else {
                    self.motion.side.at(now)
                };
                // A clue that is longer than the foot of the window is scrolled.
                let foot = (room.height - fit.clue_top() - fit.unit * 8.).max(px(0.));
                let clue = div()
                    .id(("stand-clue-text", index))
                    .max_h(foot)
                    .overflow_y_scroll()
                    .child(clue);
                things.push(
                    div()
                        .debug_selector(|| "stand-clue".into())
                        .absolute()
                        .left(fit.left)
                        .top(fit.clue_top() + fit.unit * 8. * (1. - shows))
                        .w(width)
                        .opacity(shows * rest)
                        .child(clue)
                        .into_any_element(),
                );
            }
        }
        things
    }

    /// The ledge comes out of the edge of the sheet, or up from below.
    fn draw_ledge(
        &self,
        fit: &Fit,
        room: Size<Pixels>,
        origin: Point<Pixels>,
        now: Instant,
        rest: f32,
        cx: &App,
    ) -> AnyElement {
        let shows = self.motion.ledge.at(now);
        let from = self
            .sheet_was_at
            .map(|sheet| sheet - origin.y)
            .filter(|sheet| *sheet >= px(0.) && *sheet <= room.height)
            .unwrap_or(room.height);
        div()
            .debug_selector(|| "stand-ledge".into())
            .absolute()
            .top(between(from, fit.ledge, shows))
            .left(fit.left)
            .right(fit.left)
            .h(px(1.))
            .bg(cx.theme().colors().border)
            .opacity(part(shows, 0., 0.5) * rest)
            .into_any_element()
    }

    fn draw_needs(
        &self,
        fit: &Fit,
        pen: &Pen,
        now: Instant,
        side: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut things = Vec::new();
        for motion in &self.motion.needs {
            let shows = motion.show.at(now) * side;
            let place = motion.place.filter(|_| shows >= UNSEEN);
            let Some(([left, top], (step, index))) = place.zip(self.find_need(&motion.key)) else {
                continue;
            };
            let sizes = &fit.steps[step];
            let width = sizes.needs[index].1;
            let walk = self.motion.walks.iter().find(|walk| walk.key == motion.key);
            // The formula itself is on its way.
            let (content, caption) =
                walk.map_or((1., 1.), |walk| (0., part(walk.gone.at(now), 0.65, 0.95)));
            let need = &self.texts[step].needs[index];
            let need = pen.need(
                need,
                sizes.need_size,
                Some(width),
                content,
                caption,
                window,
                cx,
            );
            things.push(
                div()
                    .debug_selector(|| match walk {
                        Some(_) => "stand-need-on-its-way".into(),
                        None => format!("stand-need-{}", index + 1),
                    })
                    .absolute()
                    .left(px(left.at(now)))
                    .top(px(top.at(now)))
                    .w(width)
                    .opacity(shows)
                    .child(need)
                    .into_any_element(),
            );
        }
        things
    }

    /// Results on their way: first along the ledge and then up.
    fn draw_walks(
        &self,
        origin: Point<Pixels>,
        now: Instant,
        side: f32,
        cx: &App,
    ) -> Vec<AnyElement> {
        let mut things = Vec::new();
        for walk in &self.motion.walks {
            let NeedKey::Found(step, piece) = walk.key else {
                continue;
            };
            let Some(Drawn::Formula(latex)) = self.texts[step].worked.get(piece) else {
                continue;
            };
            let Some(formula) = cached_display_formula(latex, cx) else {
                continue;
            };
            // It begins at the left edge of the room it has.
            let bounds = |places: &Places| {
                let bounds = *places.borrow().get(&walk.key)?;
                let width = bounds.size.height * (formula.width_em / formula.height_em.max(0.01));
                Some(Bounds::new(
                    bounds.origin - origin,
                    size(width.min(bounds.size.width), bounds.size.height),
                ))
            };
            let Some(from) = bounds(&self.on_ledge) else {
                continue;
            };
            let to = bounds(&self.at_side).unwrap_or(from);
            let gone = walk.gone.at(now);
            let (along, up) = (part(gone, 0., 0.56), part(gone, UP_FROM, 0.78));
            let scale = between(from.size.width, to.size.width, along) / from.size.width;
            let height = from.size.height * scale;
            let center = point(
                between(from.left(), to.left(), along) + from.size.width * scale / 2.,
                between(from.bottom(), to.bottom(), up) - height / 2.,
            );
            let lit = part(gone, 0., 0.15) * (1. - part(gone, 0.75, 1.));
            let need = self.motion.needs.iter().find(|need| need.key == walk.key);
            let shows = if walk.gone.target() == 1. {
                need.map_or(1., |need| need.show.at(now))
            } else {
                1.
            };
            let colors = cx.theme().colors();
            let place = Bounds::new(
                point(
                    center.x - from.size.width * scale / 2.,
                    center.y - height / 2.,
                ),
                size(from.size.width * scale, height),
            );
            things.push(
                div()
                    .debug_selector(|| "stand-walk".into())
                    .absolute()
                    .left(place.left())
                    .top(place.top())
                    .w(place.size.width)
                    .h(place.size.height)
                    .into_any_element(),
            );
            things.push(
                formula
                    .ink
                    .element(mixed(colors.text, colors.text_accent, lit), cx)
                    .with_transformation(Transformation::scale(size(scale, scale)))
                    .absolute()
                    .left(center.x - from.size.width / 2.)
                    .top(center.y - from.size.height / 2.)
                    .w(from.size.width)
                    .h(from.size.height)
                    .opacity(shows * side)
                    .into_any_element(),
            );
        }
        things
    }

    fn question_pieces(
        &self,
        pen: &Pen,
        font_size: Pixels,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let pieces = self
            .question
            .iter()
            .map(|piece| pen.piece(piece, font_size, font_size, Some(width), window, cx))
            .collect::<Vec<_>>();
        v_flex()
            .gap(font_size * 0.4)
            .children(pieces)
            .into_any_element()
    }

    /// Where a look stands beside the step, how far down it may go, and its letters.
    fn beside(&self, fit: &Fit, room: Size<Pixels>) -> (Point<Pixels>, Size<Pixels>, Pixels) {
        let (place, end, font_size) = if fit.is_wide {
            let end = if self.at.shows == Shows::Result {
                fit.steps[self.at.step].side_end
            } else {
                fit.ledge - fit.unit * 16.
            };
            (point(fit.side, fit.needs_top()), end, fit.unit * 22.)
        } else {
            let end = room.height - fit.unit * 16.;
            (point(fit.left, fit.clue_top()), end, fit.unit * 18.)
        };
        let right = if fit.is_wide {
            fit.unit * 60.
        } else {
            fit.left
        };
        let width = room.width - place.x - right;
        let height = (end - place.y).max(px(1.));
        (place, size(width, height), font_size)
    }

    /// Where the drawing or the whole question stands: beside the step if there is room for
    /// it there, and else in the place of the step.
    fn look_place(
        &self,
        fit: &Fit,
        pen: &Pen,
        room: Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<LookPlace> {
        let is_question = match self.look.as_ref()? {
            Look::Question => true,
            Look::Picture(_) => false,
            Look::Page(_) => return None,
        };
        let (place, beside, full_size) = self.beside(fit, room);
        let top = point(fit.left, fit.ask_top());
        let width = (room.width - fit.left * 2.).min(fit.unit * 820.);
        let alone = size(width, room.height - top.y - fit.unit * 16.);
        if !is_question {
            // Lower than this a drawing is too small to be made out.
            let is_alone = beside.height < fit.unit * 240.;
            return Some(LookPlace {
                place: if is_alone { top } else { place },
                size: if is_alone { alone } else { beside },
                font_size: full_size,
                is_alone,
            });
        }
        let mut fitting = |area: Size<Pixels>| {
            [1., 0.92, LEAST].into_iter().find_map(|scale| {
                let font_size = (full_size * scale).max(pen.smallest);
                let question = self.question_pieces(pen, font_size, area.width, window, cx);
                let height = measure(question, Some(area.width), window, cx).height;
                (height <= area.height).then_some(font_size)
            })
        };
        if let Some(font_size) = fitting(beside) {
            return Some(LookPlace {
                place,
                size: beside,
                font_size,
                is_alone: false,
            });
        }
        // Higher than the window even so, it is scrolled.
        let least = (full_size * LEAST).max(pen.smallest);
        Some(LookPlace {
            place: top,
            size: alone,
            font_size: fitting(alone).unwrap_or(least),
            is_alone: true,
        })
    }

    fn draw_look(
        &self,
        pen: &Pen,
        look_place: Option<LookPlace>,
        now: Instant,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let shows = self.motion.look.at(now);
        let look = self.look.as_ref().filter(|_| shows >= UNSEEN)?;
        let LookPlace {
            place,
            size: area,
            font_size,
            is_alone,
        } = look_place?;
        let look = match look {
            Look::Page(_) => return None,
            Look::Picture(path) => {
                let room = if is_alone {
                    area
                } else {
                    size(
                        area.width.min(pen.unit * 374.),
                        area.height.min(pen.unit * 330.),
                    )
                };
                let name = path.file_name().unwrap_or_default();
                div()
                    .debug_selector(|| format!("stand-look-at-{}", name.display()))
                    .child(pen.whole_picture(path, room, cx))
                    .into_any_element()
            }
            Look::Question => {
                let pieces = self.question_pieces(pen, font_size, area.width, window, cx);
                div()
                    .id("stand-question")
                    .max_h(area.height)
                    .overflow_y_scroll()
                    .child(pieces)
                    .into_any_element()
            }
        };
        Some(
            div()
                .debug_selector(|| "stand-look".into())
                .absolute()
                .left(place.x)
                .top(place.y)
                .w(area.width)
                .opacity(shows)
                .child(look)
                .into_any_element(),
        )
    }
}

struct LookPlace {
    place: Point<Pixels>,
    size: Size<Pixels>,
    font_size: Pixels,
    /// It is in the place of the step.
    is_alone: bool,
}

/// The page under the stand is covered, but for `hole`.
fn covers(
    hole: Option<Bounds<Pixels>>,
    room: Size<Pixels>,
    color: Hsla,
    open: f32,
) -> Vec<AnyElement> {
    let part = |left: Pixels, top: Pixels, right: Pixels, bottom: Pixels, color: Hsla| {
        div()
            .absolute()
            .left(left)
            .top(top)
            .w((right - left).max(px(0.)))
            .h((bottom - top).max(px(0.)))
            .bg(color)
            .into_any_element()
    };
    let (none, width, height) = (px(0.), room.width, room.height);
    let Some(hole) = hole else {
        return vec![part(none, none, width, height, color)];
    };
    let seen = Hsla {
        a: color.a * (1. - open),
        ..color
    };
    vec![
        part(none, none, width, hole.top(), color),
        part(none, hole.top(), hole.left(), hole.bottom(), color),
        part(hole.left(), hole.top(), hole.right(), hole.bottom(), seen),
        part(hole.right(), hole.top(), width, hole.bottom(), color),
        part(none, hole.bottom(), width, height, color),
    ]
}
