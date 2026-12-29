//! A thing beside the line it was asked for. The question stands in the margin, and the note stays
//! as it is. A page of the formula book or of the sheet takes the larger part of the window: the
//! note is laid out once more in the narrow rest, with the line at its height, and in a narrow
//! window only the line stays, over the page. The text of the note is not moved: what moves is a
//! second drawing of the line.

mod book;
mod column;
mod question;
mod sheet;

use std::{ops::Range, time::Duration};

use editor::TextOverlayContext;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Div, Entity, FontStyle, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, Point, SharedString, Size, Styled as _, Window,
    div, point, px, size,
};
use markdown_live_preview::{
    FormulaText, PageExcerpt, PieceInk, TextColumn, picture_source, text_column,
};
use theme::ActiveTheme as _;
use ui::prelude::FluentBuilder as _;

use self::column::{DrawnFormula, RowPlace};
use super::{
    hold::OnPage,
    moving::{Shares, both, part, soft},
    pages::{Line, NotePage, Piece, is_hidden},
    typeset::Typeset,
    within::{Thing, WithinReach},
};
use crate::line::hidden_in_view;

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

/// A small mark at the left of the line says where one is.
const MARK: Size<Pixels> = size(px(2.), px(26.));
const TO_MARK: Pixels = px(20.);
/// To the edge of the window.
const EDGE: Pixels = px(18.);
/// At the upper and lower edge of a page its lines go out.
const FADE: Pixels = px(26.);
/// A page that comes in stays that far away from the line.
const TO_PAGE: Pixels = px(24.);
const TO_PAGE_UNDER: Pixels = px(14.);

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

struct Scene {
    measures: Measures,
    column: TextColumn,
    colors: Colors,
    shares: Shares,
}

/// Something that was laid out, with its height.
struct Laid {
    element: AnyElement,
    height: Pixels,
}

/// The part of the window that a page beside the note has.
#[derive(Clone, Copy)]
struct Area {
    size: Size<Pixels>,
    /// Where what is on the page begins.
    left: Pixels,
    /// The first row of the line beside it.
    line: Pixels,
    line_height: Pixels,
}

/// A row of the line on its way.
struct Moving {
    place: RowPlace,
    origin: Point<Pixels>,
    em: Pixels,
    /// The em that its pictures are made for.
    made_for: Pixels,
}

/// Draws what is shown of `reach`, coming or going, over the page of its note.
pub fn draw(
    entity: &Entity<WithinReach>,
    page: &TextOverlayContext,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let now = cx.background_executor().now();
    let reach = entity.read(cx);
    let (shown, shares) = (reach.shown, reach.moves.at(now));
    if shown.is_none() && shares == Shares::default() {
        return None;
    }
    let is_moving = now < reach.moves.end()
        || [Thing::Book, Thing::Sheet]
            .iter()
            .any(|thing| reach.scrolled(*thing).is_moving(now));
    let editor = reach.editor.upgrade()?;
    let (note, question) = (reach.note.clone()?, reach.question.clone());
    // What comes over it lets it go at once.
    let (book, sheet) = (
        reach.book.clone().filter(|_| shares.book > 0.),
        reach.sheet(cx).filter(|_| shares.sheet > 0.),
    );
    let is_covered = shares.sheet >= 1. && sheet.is_some();
    let question_name = reach.question_name.clone();
    let scrolls = [Thing::Book, Thing::Sheet].map(|thing| reach.scrolled(thing));
    // From the top left of the page, as everything here.
    let line = reach
        .on_page(cx)?
        .moved(point(px(0.), px(0.)) - page.text_bounds.origin);
    let scene = Scene {
        measures: Measures::new(page.text_bounds.size),
        column: text_column(page, &editor, window, cx),
        colors: Colors::new(cx),
        shares,
    };
    // In the parts of the book, if it has them.
    let own = reach.book.as_ref().and_then(|book| book.line.as_ref());
    let own = match &note.line {
        Line::Formula(typeset) => Some(own.unwrap_or(typeset).clone()),
        Line::Piece(_) => None,
    };
    let book_scrolled = scrolls[0];

    let prepared = reach
        .book
        .clone()
        .filter(|_| reach.held.contains(&Thing::Book));
    let needs_shelf =
        !scene.measures.is_narrow && (prepared.is_some() || reach.held.contains(&Thing::Sheet));
    let hidden = hidden_in_view(&editor, cx);
    let path = crate::reader::path_of(&editor, cx)?;
    let mut prepare = |piece: &Piece, path: &std::path::Path, width| {
        piece.body.get_or_init(|| {
            let source = piece.source.clone();
            PageExcerpt::prepare(&editor, path, source, piece.excerpt, width, window, cx)
        });
    };
    if needs_shelf {
        for piece in note
            .above
            .iter()
            .chain(&note.below)
            .filter(|piece| !is_hidden(&hidden, &piece.range))
        {
            prepare(piece, &path, scene.measures.note_width);
        }
    }
    if let Some(book) = prepared {
        for piece in book
            .above
            .iter()
            .filter(|piece| !scene.measures.is_narrow || piece.excerpt.lit)
            .chain(&book.below)
        {
            prepare(piece, &book.path, scene.measures.page_width);
        }
    }
    let question = question.filter(|question| !is_hidden(&hidden, &question.range));
    let mut all = div().relative().size_full().overflow_hidden();
    let pose = scene.pose(&note, own.as_ref(), &line, window, cx);
    if shares.aside > 0. {
        all = all.children(scene.cover(&line));
        if !scene.measures.is_narrow {
            all = all.child(scene.shelf(&note, &hidden, &pose, window, cx));
        }
    }
    let mut thing_at = None;
    if let Some(question) = question.filter(|_| shares.question > 0. && !is_covered) {
        let (drawn, place) = scene.question(&question, line.bounds, window, cx);
        thing_at = (shown == Some(Thing::Question)).then_some(place);
        all = all.child(drawn);
    }
    if shares.aside > 0. {
        all = all.child(scene.line(&note, &pose, window, cx));
    }
    all = all.child(scene.mark(&pose));

    let mut scrolled = scrolls;
    for (index, share) in [shares.book, shares.sheet].into_iter().enumerate() {
        let bounds = scene.page_bounds(share, &pose);
        let area = scene.area(&pose);
        let (name, drawn) = if index == 0 {
            let Some(book) = book.as_ref().filter(|_| !is_covered) else {
                continue;
            };
            let picture = book
                .drawing
                .as_ref()
                .map(|file| picture_source(&editor, file, cx));
            let drawn = scene.book(book, picture, area, book_scrolled, now, window, cx);
            ("within-reach-book", drawn)
        } else {
            let Some(sheet) = &sheet else { continue };
            let name = question_name.as_deref();
            let drawn = scene.sheet(sheet, name, area, scrolls[1], now, window, cx);
            ("within-reach-sheet", drawn)
        };
        scrolled[index] = drawn.1;
        if shown == Some([Thing::Book, Thing::Sheet][index]) {
            thing_at = Some(bounds);
        }
        all = all.child(
            div()
                .debug_selector(move || name.into())
                .absolute()
                .left(bounds.left())
                .top(bounds.top())
                .w(bounds.size.width)
                .h(bounds.size.height)
                .overflow_hidden()
                .border_color(scene.colors.border)
                .map(|this| match scene.measures.is_narrow {
                    true => this.border_t_1(),
                    false => this.border_l_1(),
                })
                .child(drawn.0),
        );
    }
    let is_page = matches!(shown, Some(Thing::Book | Thing::Sheet));
    let all = all.when(is_page, |this| {
        let entity = entity.clone();
        let line_height = scene.column.line_height(cx);
        // The wheel moves the page that is shown, wherever the pointer is.
        this.occlude().on_scroll(move |event, _, cx| {
            let distance = -event.delta.pixel_delta(line_height).y;
            entity.update(cx, |reach, cx| {
                reach.scroll_by(distance, Duration::ZERO, cx)
            });
            cx.stop_propagation();
        })
    });

    let reach = entity.read(cx);
    for (thing, scrolled) in [Thing::Book, Thing::Sheet].into_iter().zip(scrolled) {
        reach.set_scrolled(thing, scrolled);
    }
    let origin = page.text_bounds.origin;
    let thing_at = thing_at.map(|place| Bounds::new(place.origin + origin, place.size));
    reach.thing_at.set(thing_at.unwrap_or_default());
    if is_moving {
        window.request_animation_frame();
    }
    Some(all.into_any_element())
}

/// Where the line is now, and where it is once a page is beside it.
struct Pose {
    rows: Vec<Moving>,
    /// Of what moves, or of the text in its new setting.
    left: Pixels,
    right: Pixels,
    top: Pixels,
    bottom: Pixels,
    /// The middle of its first row, and how high that is.
    middle: Pixels,
    first_row: Pixels,
    side: Side,
}

/// The line beside a page.
#[derive(Clone, Copy)]
struct Side {
    top: Pixels,
    height: Pixels,
    first_row: Pixels,
    width: Pixels,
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

    // --- The line, which goes to its narrow place ---

    fn pose(
        &self,
        note: &NotePage,
        own: Option<&Typeset>,
        line: &OnPage,
        window: &mut Window,
        cx: &mut App,
    ) -> Pose {
        let measures = self.measures;
        let aside = self.shares.aside;
        let (left_inset, right_inset) = if measures.is_narrow {
            (px(0.), px(0.))
        } else {
            self.insets(&note.around, window, cx)
        };
        let width = measures.note_width - left_inset - right_inset;
        let side_left = measures.note_left() + left_inset;
        let top_of = |own_middle: Pixels, height: Pixels, first_row: Pixels| {
            if measures.is_narrow {
                return OVER_LINE;
            }
            // At the edge of the window it comes in, so that all of it is seen.
            let lowest = (measures.page.height - height - FADE).max(FADE);
            (own_middle - first_row / 2.).clamp(FADE, lowest).round()
        };
        let (over, along) = if measures.is_narrow {
            (both(aside), both(aside))
        } else {
            (both(part(aside, 0.08, 0.58)), both(part(aside, 0.42, 1.)))
        };
        let between = |from: Pixels, to: Pixels, share: f32| from + (to - from) * share;

        let Some(typeset) = own.filter(|_| line.is_formula) else {
            let height = height_of(self.text_line(note, width, window, cx), width, window, cx);
            let first_row = self.column.line_height(cx).min(height);
            let own_middle = line.bounds.top() + first_row.min(line.bounds.size.height) / 2.;
            let side = Side {
                top: top_of(own_middle, height, first_row),
                height,
                first_row,
                width,
            };
            let share = if measures.is_narrow {
                along
            } else {
                both(part(aside, 0.33, 0.9))
            };
            let left = between(line.bounds.left(), side_left, share);
            let top = between(own_middle - first_row / 2., side.top, share);
            return Pose {
                rows: Vec::new(),
                left,
                right: left + width,
                top,
                bottom: top + height,
                middle: top + first_row / 2.,
                first_row,
                side,
            };
        };
        let formula = self.formula(typeset, width, cx);
        let picture = line.bounds;
        let own_em = picture.size.width / typeset.page_width.max(0.1);
        let own_top = |place: &RowPlace| picture.top() + own_em * place.row.top;
        let own_middle = formula
            .places
            .first()
            .map_or(line.bounds.center().y, |place| {
                own_top(place) + own_em * place.row.height / 2.
            });
        let DrawnFormula {
            places,
            em,
            first_row,
            height,
            ..
        } = formula;
        let side = Side {
            top: top_of(own_middle, height, first_row),
            height,
            first_row,
            width,
        };
        let made_for = if along > 0. { em } else { own_em };
        let em = between(own_em, em, along);
        let rows = places.into_iter().enumerate().map(|(index, place)| {
            let left = picture.left() + own_em * place.row.left;
            // What comes after the "=" goes down first, and only then both go to the left.
            let down = if index == 0 { along } else { over };
            let origin = point(
                between(left, side_left + place.left, along),
                between(own_top(&place), side.top + place.top, down),
            );
            Moving {
                place,
                origin,
                em,
                made_for,
            }
        });
        let rows = rows.collect::<Vec<_>>();
        let first = rows.first();
        let ends = |row: &Moving| {
            row.origin + point(row.em * row.place.row.width, row.em * row.place.row.height)
        };
        let first_height = first.map_or(first_row, |row| row.em * row.place.row.height);
        let top = first.map_or(side.top, |row| row.origin.y);
        Pose {
            left: first.map_or(side_left, |row| row.origin.x),
            right: rows.iter().map(|row| ends(row).x).fold(px(0.), Pixels::max),
            bottom: rows.iter().map(|row| ends(row).y).fold(top, Pixels::max),
            top,
            middle: top + first_height / 2.,
            first_row: first_height,
            side,
            rows,
        }
    }

    fn text_line(&self, note: &NotePage, width: Pixels, window: &Window, cx: &App) -> AnyElement {
        let column = self.in_width(width);
        let ink = self.ink(self.colors.text);
        let piece = note.line.piece();
        let drawn = piece.map(|piece| piece.render(column, ink, window, cx));
        div().w(width).children(drawn).into_any_element()
    }

    /// The note goes out where it is. The line itself is drawn once more over that.
    fn cover(&self, line: &OnPage) -> Vec<Div> {
        let paper = self.colors.paper;
        let gone = part(self.shares.aside, 0., 0.3);
        let height = self.measures.page.height;
        let band = |top: Pixels, bottom: Pixels, color: Hsla| {
            div()
                .absolute()
                .left_0()
                .w_full()
                .top(top)
                .h((bottom - top).max(px(0.)))
                .bg(color)
        };
        if line.is_formula {
            let around = line.bounds.dilate(px(1.));
            let patch = div()
                .absolute()
                .left(around.left())
                .top(around.top())
                .w(around.size.width)
                .h(around.size.height)
                .bg(line.paper);
            return vec![patch, band(px(0.), height, paper.opacity(gone))];
        }
        // A text is set anew. It goes out only then.
        let (top, bottom) = (line.bounds.top(), line.bounds.bottom());
        let of_line = part(self.shares.aside, 0.33, 0.39);
        vec![
            band(px(0.), top, paper.opacity(gone)),
            band(top, bottom, paper.opacity(of_line)),
            band(bottom, height, paper.opacity(gone)),
        ]
    }

    fn line(&self, note: &NotePage, pose: &Pose, window: &Window, cx: &App) -> AnyElement {
        if pose.rows.is_empty() {
            return div()
                .absolute()
                .left(pose.left)
                .top(pose.top)
                .opacity(part(self.shares.aside, 0.4, 0.48))
                .child(self.text_line(note, pose.side.width, window, cx))
                .into_any_element();
        }
        // Its parts have their colours as long as their twins in the book are there.
        let hue = self.shares.book;
        div()
            .absolute()
            .inset_0()
            .children(pose.rows.iter().map(|row| {
                self.row(&row.place.row, row.em, row.made_for, hue)
                    .left(row.origin.x)
                    .top(row.origin.y)
            }))
            .into_any_element()
    }

    fn mark(&self, pose: &Pose) -> Div {
        let height = MARK.height.min(pose.first_row);
        let Shares {
            question, aside, ..
        } = self.shares;
        div()
            .debug_selector(|| "within-reach-mark".into())
            .absolute()
            .left((pose.left - TO_MARK).max(px(4.)))
            .top(pose.middle - height / 2.)
            .w(MARK.width)
            .h(height)
            .rounded(px(1.))
            .bg(self.colors.accent)
            .opacity((question * 3.).max(aside * 6.).min(1.))
    }

    /// The narrow copy of the note, without the line, and without what the page itself does not
    /// show: `hidden`, in bytes of the note.
    fn shelf(
        &self,
        note: &NotePage,
        hidden: &[Range<usize>],
        pose: &Pose,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let measures = self.measures;
        let side = pose.side;
        let column = self.in_width(measures.note_width);
        let is_shown = |piece: &&Piece| !is_hidden(hidden, &piece.range);
        let above = note.above.iter().filter(is_shown).collect::<Vec<_>>();
        let below = note.below.iter().filter(is_shown).collect::<Vec<_>>();
        let (gap, band, under) = self.band(
            &note.around,
            &below,
            side.height,
            !pose.rows.is_empty(),
            window,
            cx,
        );
        div()
            .absolute()
            .left_0()
            .top_0()
            .w(measures.split)
            .h_full()
            .overflow_hidden()
            .opacity(part(self.shares.aside, 0.42, 0.87))
            .child(
                div()
                    .absolute()
                    .left(measures.note_left())
                    .bottom(measures.page.height - side.top)
                    .child(Self::excerpts(&above, gap, column, window, cx)),
            )
            .children(band.map(|band| {
                band.absolute()
                    .left(measures.note_left())
                    .top(side.top)
                    .w(measures.note_width)
            }))
            .child(
                div()
                    .absolute()
                    .left(measures.note_left())
                    .top(side.top + under)
                    .child(Self::excerpts(&below, px(0.), column, window, cx)),
            )
            .children(self.fades(self.colors.paper, [true; 2]))
    }

    // --- The page beside it, or under it ---

    fn area(&self, pose: &Pose) -> Area {
        let measures = self.measures;
        let first_row = pose.side.first_row;
        if measures.is_narrow {
            let split = self.under_line(pose);
            Area {
                size: size(
                    measures.page.width,
                    (measures.page.height - split).max(px(0.)),
                ),
                left: measures.page_left(),
                line: UNDER_LINE,
                line_height: first_row,
            }
        } else {
            Area {
                size: size(measures.page.width - measures.split, measures.page.height),
                left: measures.page_left() - measures.split,
                line: pose.side.top,
                line_height: first_row,
            }
        }
    }

    fn under_line(&self, pose: &Pose) -> Pixels {
        (pose.side.top + pose.side.height + UNDER_LINE).round()
    }

    /// Where a page is on its way. The line goes ahead of it.
    fn page_bounds(&self, share: f32, pose: &Pose) -> Bounds<Pixels> {
        let area = self.area(pose);
        let page = self.measures.page;
        let is_there = self.shares.aside >= 1.;
        let away = 1. - soft(share);
        let origin = if self.measures.is_narrow {
            let split = self.under_line(pose);
            let top = split + (page.height - split + px(2.)) * away;
            let least = pose.bottom + TO_PAGE_UNDER;
            point(px(0.), if is_there { top } else { top.max(least) })
        } else {
            let split = self.measures.split;
            let left = split + (page.width - split + px(2.)) * away;
            let least = pose.right + TO_PAGE;
            point(if is_there { left } else { left.max(least) }, px(0.))
        };
        Bounds::new(origin, area.size)
    }

    // --- Words ---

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
}

fn height_of(mut element: AnyElement, width: Pixels, window: &mut Window, cx: &mut App) -> Pixels {
    let available = size(width.into(), AvailableSpace::MinContent);
    element.layout_as_root(available, window, cx).height
}

fn width_of(mut element: AnyElement, window: &mut Window, cx: &mut App) -> Pixels {
    let available = size(AvailableSpace::MaxContent, AvailableSpace::MinContent);
    element.layout_as_root(available, window, cx).width
}
