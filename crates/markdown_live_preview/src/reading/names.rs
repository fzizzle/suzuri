//! The names of a note's chapters beside its page, and where their marks are among the leaves of
//! the edge. Set once and drawn as they are in every frame, which costs next to nothing.

use std::{
    hash::{Hash as _, Hasher as _},
    ops::{Deref, Range},
    rc::Rc,
    sync::Arc,
};

use editor::{
    Editor,
    display_map::{DisplaySnapshot, RowsId},
};
use gpui::{
    App, Bounds, Context, Font, Hsla, Pixels, ShapedLine, SharedString, Size, TextAlign, TextRun,
    TransformationMatrix, Window, point, px, size,
};
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot, ToPoint as _};
use theme::ActiveTheme as _;
use util::ResultExt as _;

use super::{
    page::Look,
    screens::{chapter_level, y_of},
};
use crate::{
    BlockRenderKind, LivePreviewAddon, MarkerSet, MathCache, MathEntry,
    callout_title::Marks,
    level_text,
    question_strip::{Piece, Word, words},
};

/// From the right of the page to the names, past the marks of the chapters.
const FROM_RIGHT: Pixels = px(62.);
const FROM_TEXT: Pixels = px(18.);
const MOST_ROOM: Pixels = px(236.);
/// With less room than this beside the text only the chapter at hand is named, below the text.
const LEAST_ROOM: Pixels = px(110.);
const LEAVES_FROM: Pixels = px(24.);
const LEAF_GAP: f32 = 3.6;
/// As shares of the text's size.
const NAME_SIZE: f32 = 0.917;
const NAME_LINE: f32 = 1.02;
/// Between two names. The lines of one stand close, so that each is read by itself.
const APART: Pixels = px(13.);
const FROM_END: Pixels = px(6.);

#[derive(Clone)]
pub(super) struct Names(Rc<Layout>);

impl Deref for Names {
    type Target = Layout;

    fn deref(&self) -> &Layout {
        &self.0
    }
}

pub(super) struct Layout {
    set_by: SetBy,
    rows: RowsId,
    markers: Arc<MarkerSet>,
    /// How high the whole note is, in lines.
    end: f64,
    /// From the first leaf to the last.
    pub(super) leaves: Range<Pixels>,
    pub(super) leaf_gap: Pixels,
    pub(super) chapters: Vec<Chapter>,
    /// There is no room for names beside the text.
    pub(super) is_narrow: bool,
    /// The window is too low for all of them.
    pub(super) are_too_many: bool,
    pub(super) room: Pixels,
    pub(super) right: Pixels,
}

/// What the look of the names depends on.
#[derive(Clone, PartialEq)]
struct SetBy {
    height: Pixels,
    room: Pixels,
    is_narrow: bool,
    font: Font,
    font_size: Pixels,
    colors: [Hsla; 2],
}

pub(super) struct Chapter {
    pub(super) at: Anchor,
    /// Down the page, in lines.
    pub(super) y: f64,
    /// Where its mark is, from the top of the window.
    pub(super) mark: Pixels,
    top: Pixels,
    title: String,
    pub(super) name: Option<Rc<Name>>,
}

impl Names {
    /// The names as they are now, which are `known` as long as nothing has changed.
    pub(super) fn refresh(
        known: Option<Self>,
        editor: &Editor,
        map: &DisplaySnapshot,
        page: Size<Pixels>,
        beside_text: Pixels,
        end: f64,
        window: &Window,
        cx: &mut Context<Editor>,
    ) -> Option<Self> {
        let markers = editor.addon::<LivePreviewAddon>()?.markers.clone()?;
        let look = Look::Reading;
        let colors = cx.theme().colors();
        let room = (beside_text - FROM_RIGHT - FROM_TEXT).min(MOST_ROOM);
        let is_narrow = room < LEAST_ROOM;
        let set_by = SetBy {
            height: page.height,
            room: if is_narrow {
                (page.width - px(64.)).max(px(0.))
            } else {
                room
            },
            is_narrow,
            font: look.font(cx),
            font_size: look.text_size(cx) * NAME_SIZE,
            colors: [colors.text_muted, colors.text_accent],
        };
        let rows = map.rows_id();
        if let Some(known) = &known
            && known.set_by == set_by
            && known.rows == rows
            && Arc::ptr_eq(&known.markers, &markers)
            && known
                .chapters
                .iter()
                .all(|chapter| chapter.name.as_ref().is_some_and(|name| name.is_finished))
        {
            return Some(known.clone());
        }

        // Only the places may have changed. The names are the costly part.
        let known = known.filter(|known| known.set_by == set_by);
        let snapshot = map.buffer_snapshot();
        let scale = window.scale_factor();
        let leaf_gap = px((LEAF_GAP * scale).round().max(1.) / scale);
        let most = (page.height - LEAVES_FROM * 2.).max(px(0.));
        let leaves = LEAVES_FROM..LEAVES_FROM + leaf_gap * (most / leaf_gap).floor();
        let mut chapters = chapter_lines(&markers, snapshot)
            .map(|(at, title)| {
                let name = known
                    .iter()
                    .flat_map(|known| &known.chapters)
                    .find(|chapter| chapter.title == title)
                    .and_then(|chapter| chapter.name.clone())
                    .filter(|name| name.is_finished)
                    .or_else(|| Name::new(&title, &set_by, window, cx).map(Rc::new));
                let y = y_of(at, map);
                Chapter {
                    at,
                    y,
                    mark: place(y, end, &leaves),
                    top: px(0.),
                    title,
                    name,
                }
            })
            .collect::<Vec<_>>();
        let are_too_many = !spread(&mut chapters, page.height);
        Some(Self(Rc::new(Layout {
            set_by,
            rows,
            markers,
            end,
            leaves,
            leaf_gap,
            chapters,
            is_narrow,
            are_too_many,
            room,
            right: FROM_RIGHT,
        })))
    }
}

/// Where something at `y` in the note is among the leaves.
fn place(y: f64, end: f64, leaves: &Range<Pixels>) -> Pixels {
    let share = (y / end.max(1.)).clamp(0., 1.) as f32;
    leaves.start + (leaves.end - leaves.start) * share
}

impl Layout {
    pub(super) fn place(&self, y: f64) -> Pixels {
        place(y, self.end, &self.leaves)
    }

    /// The lower stroke never lies on the mark of a chapter. It passes that in one glide.
    pub(super) fn beside_marks(&self, at: Pixels) -> Pixels {
        let moved = self.chapters.iter().map(|chapter| {
            let distance = f32::from(at - chapter.mark);
            (distance / 1.5).clamp(-1., 1.) * 3. * (-distance.abs() / 5.).exp()
        });
        at + px(moved.sum())
    }

    pub(super) fn mark_at(&self, at: Pixels, reach: Pixels) -> Option<usize> {
        let distance = |chapter: &Chapter| (chapter.mark - at).abs();
        let (index, nearest) = self
            .chapters
            .iter()
            .enumerate()
            .min_by_key(|(_, chapter)| distance(chapter))?;
        (distance(nearest) < reach).then_some(index)
    }

    /// Where the name of a chapter is on `page`.
    pub(super) fn bounds_of(
        &self,
        chapter: &Chapter,
        page: Bounds<Pixels>,
    ) -> Option<Bounds<Pixels>> {
        let size = chapter.name.as_ref()?.size;
        let left = page.right() - self.right - size.width;
        Some(Bounds::new(point(left, page.top() + chapter.top), size))
    }
}

/// The chapters of a note, each with where its heading starts and its Markdown.
fn chapter_lines(
    markers: &MarkerSet,
    snapshot: &MultiBufferSnapshot,
) -> impl Iterator<Item = (Anchor, String)> {
    let chapter = chapter_level(markers);
    markers.blocks.iter().filter_map(move |block| {
        let BlockRenderKind::Heading { level } = block.kind else {
            return None;
        };
        if Some(level) != chapter {
            return None;
        }
        let start = block.range.start.to_point(snapshot);
        let row = MultiBufferRow(start.row);
        let end = text::Point::new(start.row, snapshot.line_len(row));
        let line = snapshot.text_for_range(start..end).collect::<String>();
        let title = line.trim().trim_start_matches('#').trim_end_matches('#');
        Some((block.range.start, title.trim().to_string()))
    })
}

/// Puts each name with its middle at its mark, and apart from the others. Returns whether there is
/// room for all of them.
fn spread(chapters: &mut [Chapter], height: Pixels) -> bool {
    let height_of = |chapter: &Chapter| {
        chapter
            .name
            .as_ref()
            .map_or(px(0.), |name| name.size.height)
    };
    let inside = |chapter: &mut Chapter| {
        let lowest = height - FROM_END - height_of(chapter);
        chapter.top = chapter.top.min(lowest).max(FROM_END);
    };
    let mut needed = FROM_END * 2. - APART;
    for chapter in chapters.iter_mut() {
        needed += height_of(chapter) + APART;
        chapter.top = chapter.mark - height_of(chapter) / 2.;
        inside(chapter);
    }
    if needed > height {
        return false;
    }
    for _ in 0..300 {
        let mut is_clear = true;
        for index in 1..chapters.len() {
            let above = &chapters[index - 1];
            let over = above.top + height_of(above) + APART - chapters[index].top;
            if over > px(0.1) {
                is_clear = false;
                chapters[index - 1].top -= over / 2.;
                chapters[index].top += over / 2.;
            }
            inside(&mut chapters[index - 1]);
            inside(&mut chapters[index]);
        }
        if is_clear {
            break;
        }
    }
    true
}

pub(super) struct Name {
    lines: Vec<NameLine>,
    pub(super) size: Size<Pixels>,
    /// None of its formulas is still to come.
    is_finished: bool,
}

struct NameLine {
    baseline: Pixels,
    width: Pixels,
    /// Each with where it starts.
    pieces: Vec<(Pixels, NamePiece)>,
}

#[derive(Clone)]
enum NamePiece {
    /// In the colour of all names, and in that of the one at hand.
    Text([ShapedLine; 2]),
    Formula {
        svg: Arc<[u8]>,
        path: SharedString,
        size: Size<Pixels>,
        above_baseline: Pixels,
    },
}

impl NamePiece {
    fn width(&self) -> Pixels {
        match self {
            Self::Text([line, _]) => line.width(),
            Self::Formula { size, .. } => size.width,
        }
    }
}

impl Name {
    fn new(title: &str, set_by: &SetBy, window: &Window, cx: &App) -> Option<Self> {
        let words = words(title);
        if words.is_empty() {
            return None;
        }
        let mut is_finished = true;
        let words = words
            .iter()
            .map(|word| {
                let pieces = name_pieces(word, set_by, &mut is_finished, window, cx);
                let width = pieces
                    .iter()
                    .fold(px(0.), |width, piece| width + piece.width());
                (pieces, width)
            })
            .collect::<Vec<_>>();
        let space = shaped(" ", &set_by.font, set_by, window)[0].width();
        let widths = words.iter().map(|(_, width)| *width).collect::<Vec<_>>();

        let font_id = window.text_system().resolve_font(&set_by.font);
        let ascent = window.text_system().ascent(font_id, set_by.font_size);
        let descent = window
            .text_system()
            .descent(font_id, set_by.font_size)
            .abs();
        let line_height = set_by.font_size * NAME_LINE;
        let text_above = (line_height - ascent - descent) / 2. + ascent;
        let mut top = px(0.);
        let mut lines = Vec::new();
        let mut words = words.into_iter();
        for count in balanced(&widths, space, set_by.room) {
            let mut pieces = Vec::new();
            let mut x = px(0.);
            let mut above = text_above;
            let mut below = line_height - text_above;
            for (index, (word, _)) in words.by_ref().take(count).enumerate() {
                if index > 0 {
                    x += space;
                }
                for piece in word {
                    if let NamePiece::Formula {
                        size,
                        above_baseline,
                        ..
                    } = &piece
                    {
                        above = above.max(*above_baseline);
                        below = below.max(size.height - *above_baseline);
                    }
                    let width = piece.width();
                    pieces.push((x, piece));
                    x += width;
                }
            }
            lines.push(NameLine {
                baseline: top + above,
                width: x,
                pieces,
            });
            top += above + below;
        }
        let width = lines
            .iter()
            .fold(px(0.), |width, line| width.max(line.width));
        Some(Self {
            lines,
            size: size(width, top),
            is_finished,
        })
    }

    pub(super) fn paint(
        &self,
        origin: gpui::Point<Pixels>,
        is_current: bool,
        color: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        for line in &self.lines {
            let left = origin.x + self.size.width - line.width;
            let baseline = origin.y + line.baseline;
            for (x, piece) in &line.pieces {
                match piece {
                    NamePiece::Text(lines) => {
                        let text = &lines[usize::from(is_current)];
                        // As high as its letters, so that nothing is added above them.
                        let height = text.ascent + text.descent;
                        text.paint(
                            point(left + *x, baseline - text.ascent),
                            height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        )
                        .log_err();
                    }
                    NamePiece::Formula {
                        svg,
                        path,
                        size,
                        above_baseline,
                    } => {
                        let origin = point(left + *x, baseline - *above_baseline);
                        window
                            .paint_svg(
                                Bounds::new(origin, *size),
                                path.clone(),
                                Some(svg),
                                TransformationMatrix::default(),
                                color,
                                cx,
                            )
                            .log_err();
                    }
                }
            }
        }
    }
}

fn shaped(text: &str, font: &Font, set_by: &SetBy, window: &Window) -> [ShapedLine; 2] {
    set_by.colors.map(|color| {
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window.text_system().shape_line(
            SharedString::from(text.to_string()),
            set_by.font_size,
            &[run],
            None,
        )
    })
}

fn name_pieces(
    word: &Word,
    set_by: &SetBy,
    is_finished: &mut bool,
    window: &Window,
    cx: &App,
) -> Vec<NamePiece> {
    let look = Look::Reading;
    word.iter()
        .map(|piece| match piece {
            Piece::Text { text, style } => {
                let marks = Marks {
                    bold: style.bold,
                    italic: style.italic,
                    code: style.code,
                    marked: false,
                    struck: false,
                };
                let font = level_text::font_with(&set_by.font, marks, look, cx);
                NamePiece::Text(shaped(text, &font, set_by, window))
            }
            Piece::Math(key) => {
                let entry = cx
                    .try_global::<MathCache>()
                    .and_then(|cache| cache.entries.get(key));
                let Some(MathEntry::Ready {
                    svg,
                    baseline_fraction,
                    width_em,
                    height_em,
                    ..
                }) = entry
                else {
                    // One that cannot be typeset stays LaTeX, as in the note.
                    *is_finished &= matches!(entry, Some(MathEntry::Failed { .. }));
                    return NamePiece::Text(shaped(&key.source, &set_by.font, set_by, window));
                };
                let em = set_by.font_size * look.formula_scale(cx);
                let mut hasher = collections::FxHasher::default();
                svg.hash(&mut hasher);
                NamePiece::Formula {
                    svg: svg.clone(),
                    path: SharedString::from(format!("chapter-name-{}", hasher.finish())),
                    size: size(em * *width_em, em * *height_em),
                    above_baseline: em * *height_em * (1. - baseline_fraction),
                }
            }
        })
        .collect()
}

/// How many words go on each line: as few lines as fit in `room`, all about as wide.
fn balanced(widths: &[Pixels], space: Pixels, room: Pixels) -> Vec<usize> {
    let lines_within = |room: Pixels| {
        let mut lines: Vec<usize> = Vec::new();
        let mut x = px(0.);
        for width in widths {
            match lines.last_mut() {
                Some(count) if x + space + *width <= room => {
                    *count += 1;
                    x += space + *width;
                }
                _ => {
                    lines.push(1);
                    x = *width;
                }
            }
        }
        lines
    };
    let fewest = lines_within(room);
    let mut narrowest = widths.iter().fold(px(0.), |most, width| most.max(*width));
    let mut widest = room.max(narrowest);
    while widest - narrowest > px(1.) {
        let middle = (narrowest + widest) / 2.;
        if lines_within(middle).len() <= fewest.len() {
            widest = middle;
        } else {
            narrowest = middle;
        }
    }
    lines_within(widest)
}
