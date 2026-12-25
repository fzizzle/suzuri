//! Draws what came into a note from somewhere else: a thin stroke beside it, and in the margin the
//! words that say since when. The stroke goes when the reader is past it.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, Local};
use collections::HashMap;
use editor::{Editor, TextOverlayContext};
use gpui::{
    App, Bounds, Entity, FontStyle, Hsla, IntoElement as _, Pixels, ShapedLine, SharedString,
    Styled as _, TextAlign, TextRun, Window, canvas, fill, point, px, size,
};
use markdown_live_preview::{
    LayerElements, LayerOwner, PageLayer, Thing, ThingKind, bounds_of, has_page_layer,
    is_partly_off_page, reading::is_reading, text_font, text_on_page,
};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use text::ToOffset as _;
use theme::ActiveTheme as _;
use util::ResultExt as _;

use super::{
    ago::ago,
    arrivals::{Arrivals, Fresh, Mark},
};

/// Times in milliseconds, from when it came.
const TEXT: Range<f32> = 0.0..300.;
const STROKE: Range<f32> = 120.0..620.;
const WORDS: Duration = Duration::from_millis(300);
/// How long the words take to come and to go.
const WORDS_COME: f32 = 260.;
const WORDS_GO: f32 = 200.;
/// From when it was read.
const STROKE_GOES: f32 = 350.;
/// What was in sight for a shorter time was not read.
const IN_SIGHT: Duration = Duration::from_millis(500);

/// From the text to the stroke, and to the words.
const TO_STROKE: Pixels = px(19.5);
/// Where there is next to no margin.
const NEAREST: Pixels = px(7.);
pub(super) const TO_WORDS: Pixels = px(34.);
/// From the words to the edge of the page.
pub(super) const TO_EDGE: Pixels = px(12.);
pub(super) const WIDTH: Pixels = px(1.);
const FIRST_LENGTH: f32 = 0.16;
/// Of the text of the note.
pub(super) const WORDS_SCALE: f32 = 0.79;
const WORDS_LINE_HEIGHT: f32 = 1.45;

/// What was drawn last.
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct DrawnStrokes {
    pub strokes: Vec<Bounds<Pixels>>,
    /// And how much of them is there.
    pub words: Option<(String, f32)>,
    pub words_top: Option<Pixels>,
    pub covers: usize,
}

#[cfg(test)]
thread_local! {
    pub(super) static DRAWN: RefCell<DrawnStrokes> = RefCell::default();
}

pub(super) struct Strokes {
    arrivals: Entity<Arrivals>,
    marks: RefCell<HashMap<usize, Sight>>,
    words: Cell<Option<Words>>,
    was_reading: Cell<bool>,
}

/// How a paragraph stands to the line that is written or read.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    /// It is still to come.
    Below,
    At,
    Above,
}

#[derive(Clone, Copy, Default)]
struct Sight {
    since: Option<Instant>,
    /// It has been in sight long enough.
    is_seen: bool,
    side: Option<Side>,
}

/// The words beside one of the strokes.
#[derive(Clone, Copy)]
struct Words {
    of: usize,
    came: Instant,
    goes: Option<Instant>,
}

/// A mark where it is on the page.
struct Drawn {
    mark: Mark,
    range: Range<usize>,
    /// What of it is in sight.
    bounds: Option<Bounds<Pixels>>,
}

/// Words in the margin.
pub(super) struct Label {
    pub lines: Vec<ShapedLine>,
    pub line_height: Pixels,
    pub right: Pixels,
    pub top: Pixels,
}

fn progress(since: Instant, now: Instant, time: Range<f32>) -> f32 {
    let elapsed = now.saturating_duration_since(since).as_secs_f32() * 1000.;
    ((elapsed - time.start) / (time.end - time.start)).clamp(0., 1.)
}

fn cubic_out(progress: f32) -> f32 {
    1. - (1. - progress).powi(3)
}

/// What of it is in sight.
pub(super) fn bounds_on_page(
    range: Range<usize>,
    editor: &Entity<Editor>,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let note = editor.read(cx).buffer().read(cx).snapshot(cx);
    if range.is_empty() || range.end > note.len().0 {
        return None;
    }
    let thing = Thing {
        range: note.anchor_after(MultiBufferOffset(range.start))
            ..note.anchor_before(MultiBufferOffset(range.end)),
        kind: ThingKind::Other,
    };
    bounds_of(editor, &thing, cx)
}

/// In the margin, beside the text.
pub(super) fn stroke_x(page: &TextOverlayContext) -> Pixels {
    page.text_bounds.left() + page.margin - (page.margin * 0.6).clamp(NEAREST, TO_STROKE)
}

/// A stroke is a little shorter than what it stands beside.
pub(super) fn inset(bounds: &Bounds<Pixels>) -> Pixels {
    px(4.).min(bounds.size.height / 4.)
}

impl Strokes {
    pub(super) fn new(arrivals: Entity<Arrivals>) -> Self {
        Self {
            arrivals,
            marks: RefCell::default(),
            words: Cell::new(None),
            was_reading: Cell::new(false),
        }
    }

    fn drawn(
        &self,
        editor: &Entity<Editor>,
        cx: &App,
    ) -> (Vec<Drawn>, Vec<(Fresh, Bounds<Pixels>)>) {
        let arrivals = self.arrivals.read(cx);
        let Some(text) = arrivals.text(cx) else {
            return Default::default();
        };
        let place = |range: &Range<text::Anchor>| {
            let range = range.start.to_offset(&text)..range.end.to_offset(&text);
            (range.clone(), bounds_on_page(range, editor, cx))
        };
        let marks = arrivals.marks().iter().map(|mark| {
            let (range, bounds) = place(&mark.range);
            Drawn {
                mark: mark.clone(),
                range,
                bounds,
            }
        });
        let fresh = arrivals.fresh().iter();
        let fresh = fresh.filter_map(|fresh| Some((fresh.clone(), place(&fresh.range).1?)));
        (marks.collect(), fresh.collect())
    }

    /// Looks which of them the reader is past now.
    fn follow(&self, drawn: &[Drawn], line: Line, now: Instant) -> Vec<usize> {
        let is_reading = matches!(line, Line::Read { .. });
        if self.was_reading.replace(is_reading) != is_reading {
            self.marks.borrow_mut().clear();
        }
        let mut marks = self.marks.borrow_mut();
        marks.retain(|id, _| drawn.iter().any(|drawn| drawn.mark.id == *id));
        let mut read = Vec::new();
        for drawn in drawn.iter().filter(|drawn| drawn.mark.read.is_none()) {
            let sight = marks.entry(drawn.mark.id).or_default();
            // What was read is asked before anything is noted down of this frame.
            if let Some(since) = sight.since {
                sight.is_seen |= now.saturating_duration_since(since) >= IN_SIGHT;
            }
            let side = line.side(drawn);
            let is_past = match line {
                // On a page that is only read, whatever goes off it at the top was read.
                Line::Read { first, .. } => {
                    sight.is_seen
                        && side == Some(Side::Above)
                        && (matches!(sight.side, Some(Side::Below | Side::At))
                            || drawn.range.end <= first && drawn.bounds.is_none())
                }
                // A click further down is not yet reading what is above it.
                Line::Written(_) => sight.side == Some(Side::At) && side != Some(Side::At),
            };
            if is_past {
                read.push(drawn.mark.id);
            }
            if side.is_some() {
                sight.side = side;
            }
            sight.since = drawn.bounds.and(sight.since.or(Some(now)));
        }
        read
    }

    /// Beside which of them words stand, and how much of them is there. There are never two.
    fn words_beside(
        &self,
        nearest: Option<usize>,
        is_drawn: impl Fn(usize) -> bool,
        now: Instant,
        reduces_motion: bool,
    ) -> Option<(usize, f32)> {
        let come = |of: usize| Words {
            of,
            came: now,
            goes: None,
        };
        if reduces_motion {
            self.words.set(nearest.map(come));
            return nearest.map(|of| (of, 1.));
        }
        let mut words = self.words.get().filter(|words| is_drawn(words.of));
        if let Some(words) = &mut words
            && nearest != Some(words.of)
        {
            words.goes.get_or_insert(now);
        }
        words = words.filter(|words| {
            let goes = words.goes;
            goes.is_none_or(|goes| progress(goes, now, 0.0..WORDS_GO) < 1.)
        });
        let words = words.or_else(|| nearest.map(come));
        self.words.set(words);
        words.map(|words| {
            let came = progress(words.came, now, 0.0..WORDS_COME);
            let gone = words.goes.map(|goes| progress(goes, now, 0.0..WORDS_GO));
            (words.of, came * (1. - gone.unwrap_or_default()))
        })
    }

    fn are_words_moving(&self, now: Instant) -> bool {
        self.words.get().is_some_and(|words| {
            words.goes.is_some() || progress(words.came, now, 0.0..WORDS_COME) < 1.
        })
    }
}

/// The line that is written or read.
#[derive(Clone, Copy)]
pub(super) enum Line {
    /// The cursor, in the note.
    Written(usize),
    Read {
        middle: Pixels,
        /// Where the page begins in the note.
        first: usize,
    },
}

impl Line {
    pub(super) fn of(editor: &Entity<Editor>, page: &TextOverlayContext, cx: &App) -> Option<Self> {
        let editor = editor.read(cx);
        if !is_reading(editor) {
            let note = editor.buffer().read(cx).snapshot(cx);
            let head = editor.selections.newest_anchor().head();
            return Some(Self::Written(head.to_offset(&note).0));
        }
        let drawn = editor.drawn_text()?;
        let map = drawn.snapshot();
        let first = editor::DisplayPoint::new(drawn.visible_rows().start, 0);
        let first = map.clip_point(first, editor::Bias::Left);
        Some(Self::Read {
            middle: page.text_bounds.center().y,
            first: first.to_offset(map, editor::Bias::Left).0,
        })
    }

    /// `None` when it cannot be told.
    fn side(self, drawn: &Drawn) -> Option<Side> {
        let (start, end) = (drawn.range.start, drawn.range.end);
        Some(match (self, drawn.bounds) {
            (Self::Written(at), _) if at < start => Side::Below,
            (Self::Written(at), _) if at > end => Side::Above,
            (Self::Written(_), _) => Side::At,
            (Self::Read { middle, .. }, Some(bounds)) if middle < bounds.top() => Side::Below,
            (Self::Read { middle, .. }, Some(bounds)) if middle > bounds.bottom() => Side::Above,
            (Self::Read { .. }, Some(_)) => Side::At,
            (Self::Read { first, .. }, None) if end <= first => Side::Above,
            (Self::Read { .. }, None) => return None,
        })
    }

    pub(super) fn y(self, page: &TextOverlayContext) -> Pixels {
        let bounds = page.text_bounds;
        match self {
            Self::Written(_) => page
                .cursor_y
                .filter(|y| (bounds.top()..bounds.bottom()).contains(y))
                .unwrap_or(bounds.center().y),
            Self::Read { middle, .. } => middle,
        }
    }
}

pub(super) fn distance(bounds: &Bounds<Pixels>, y: Pixels) -> Pixels {
    (bounds.top() - y).max(y - bounds.bottom()).max(px(0.))
}

/// On one line, or on two of about the same length, or not at all.
pub(super) fn shape_words(
    text: &str,
    room: Pixels,
    editor: &Entity<Editor>,
    color: Hsla,
    window: &Window,
    cx: &App,
) -> Option<(Vec<ShapedLine>, Pixels)> {
    let (mut font, note_size) = text_font(editor, cx);
    font.style = FontStyle::Italic;
    let font_size = (note_size * WORDS_SCALE).max(px(12.));
    let shape = |text: &str| {
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = SharedString::from(text.to_string());
        window
            .text_system()
            .shape_line(text, font_size, &[run], None)
    };
    let widest = |lines: &[ShapedLine]| {
        let widths = lines.iter().map(|line| line.width());
        widths.fold(px(0.), Pixels::max)
    };
    let mut lines = vec![shape(text)];
    if widest(&lines) > room {
        let in_two = text.match_indices(' ').map(|(space, _)| {
            let (one, other) = text.split_at(space);
            vec![shape(one), shape(other.trim_start())]
        });
        lines = in_two.min_by_key(|lines| widest(lines))?;
    }
    (widest(&lines) <= room).then_some((lines, (font_size * WORDS_LINE_HEIGHT).round()))
}

/// The words begin at the height of the first line beside them.
fn top_beside(
    drawn: &Drawn,
    bounds: &Bounds<Pixels>,
    line: &ShapedLine,
    line_height: Pixels,
    editor: &Entity<Editor>,
    cx: &App,
) -> Pixels {
    let note = editor.read(cx).buffer().read(cx).snapshot(cx);
    let range: Range<Anchor> = note.anchor_after(MultiBufferOffset(drawn.range.start))
        ..note.anchor_before(MultiBufferOffset(drawn.range.end));
    let baseline = (line_height - line.ascent - line.descent) / 2. + line.ascent;
    let first = text_on_page(editor, &range, cx).into_iter().next();
    let first = first.filter(|first| first.words.bounds.top() < bounds.top() + line_height * 1.5);
    first.map_or(bounds.top(), |first| first.words.baseline - baseline)
}

impl PageLayer for Strokes {
    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        // A stroke beside a part that is kept from the reader would say something about it.
        if is_partly_off_page(editor.read(cx)) {
            self.marks.borrow_mut().clear();
            self.words.set(None);
            return LayerElements::default();
        }
        let now = cx.background_executor().now();
        let reduces_motion = cx.reduce_motion();
        let (mut drawn, fresh) = self.drawn(editor, cx);
        let Some(line) = Line::of(editor, page, cx) else {
            return LayerElements::default();
        };
        let read = self.follow(&drawn, line, now);
        if !read.is_empty() {
            for drawn in drawn
                .iter_mut()
                .filter(|drawn| read.contains(&drawn.mark.id))
            {
                drawn.mark.read = Some(now);
            }
            self.arrivals.update(cx, |arrivals, cx| {
                for id in read {
                    arrivals.has_read(id, cx);
                }
            });
        }

        let is_gone = move |read: Option<Instant>, is_in_sight: bool| {
            read.is_some_and(|read| {
                reduces_motion || !is_in_sight || progress(read, now, 0.0..STROKE_GOES) >= 1.
            })
        };
        let gone = drawn
            .iter()
            .filter(|drawn| is_gone(drawn.mark.read, drawn.bounds.is_some()))
            .map(|drawn| drawn.mark.id)
            .collect::<Vec<_>>();
        let is_fresh = move |fresh: &Fresh| progress(fresh.came, now, TEXT) < 1.;
        let is_over = self
            .arrivals
            .read(cx)
            .fresh()
            .iter()
            .any(|fresh| !is_fresh(fresh));
        if !gone.is_empty() || is_over {
            drawn.retain(|drawn| !gone.contains(&drawn.mark.id));
            let arrivals = self.arrivals.clone();
            cx.defer(move |cx| {
                arrivals.update(cx, |arrivals, _| {
                    arrivals.tidy(|mark| gone.contains(&mark.id), is_fresh)
                });
                if arrivals.read(cx).marks().is_empty() && arrivals.read(cx).fresh().is_empty() {
                    Arrivals::show(&arrivals, cx);
                }
            });
        }
        drawn.retain(|drawn| !drawn.mark.is_quiet && drawn.bounds.is_some());

        let colors = cx.theme().colors();
        let (ink, ground) = (colors.editor_foreground, colors.editor_background);
        let muted = colors.text_muted;
        let text_left = page.text_bounds.left() + page.margin;
        let room = page.margin - TO_WORDS - TO_EDGE;
        let line_y = line.y(page);
        let mut is_moving = false;

        let nearest = drawn
            .iter()
            .filter(|drawn| {
                let has_come = drawn.mark.came.is_none_or(|came| {
                    reduces_motion || now.saturating_duration_since(came) >= WORDS
                });
                is_moving |= !has_come;
                has_come && drawn.mark.read.is_none() && drawn.mark.written.is_some()
            })
            .filter_map(|drawn| Some((drawn.mark.id, distance(&drawn.bounds?, line_y))))
            .min_by_key(|(_, distance)| *distance)
            .map(|(id, _)| id)
            // The line of the voice stands there.
            .filter(|_| !has_page_layer(editor.read(cx), LayerOwner::Voice));
        let is_drawn = |id: usize| drawn.iter().any(|drawn| drawn.mark.id == id);
        let words = self.words_beside(nearest, is_drawn, now, reduces_motion);
        is_moving |= !reduces_motion && self.are_words_moving(now);
        let label = words.and_then(|(id, strength)| {
            let drawn = drawn.iter().find(|drawn| drawn.mark.id == id)?;
            let bounds = drawn.bounds?;
            let written = DateTime::<Local>::from(drawn.mark.written?);
            let ago = ago(written, DateTime::<Local>::from(SystemTime::now()));
            let words = format!("from elsewhere, {ago}");
            let color = muted.opacity(strength);
            let (lines, line_height) = shape_words(&words, room, editor, color, window, cx)?;
            let top = top_beside(drawn, &bounds, lines.first()?, line_height, editor, cx);
            Some(Label {
                lines,
                line_height,
                right: text_left - TO_WORDS,
                top,
            })
        });

        let x = stroke_x(page);
        let strokes = drawn
            .iter()
            .filter_map(|drawn| {
                let bounds = drawn.bounds?;
                let inset = inset(&bounds);
                let (top, bottom) = (bounds.top() + inset, bounds.bottom() - inset);
                let height = bottom - top;
                let (from, to) = match (drawn.mark.read, drawn.mark.came) {
                    _ if reduces_motion => (0., 1.),
                    (Some(read), _) => {
                        is_moving = true;
                        (cubic_out(progress(read, now, 0.0..STROKE_GOES)), 1.)
                    }
                    (None, Some(came)) => {
                        let grown = progress(came, now, STROKE);
                        is_moving |= grown < 1.;
                        let length = FIRST_LENGTH + (1. - FIRST_LENGTH) * cubic_out(grown);
                        (0., if grown > 0. { length } else { 0. })
                    }
                    (None, None) => (0., 1.),
                };
                let stroke = Bounds::from_corners(
                    point(x, top + height * from),
                    point(x + WIDTH, top + height * to),
                );
                (stroke.size.height > px(0.)).then_some(stroke)
            })
            .collect::<Vec<_>>();

        let text_width = page.text_bounds.right() - text_left;
        let covers = fresh
            .into_iter()
            .filter(|_| !reduces_motion)
            .filter_map(|(fresh, bounds)| {
                let there = progress(fresh.came, now, TEXT);
                is_moving |= there < 1.;
                let left = px(4.).min(page.margin);
                let cover = Bounds::new(
                    point(text_left - left, bounds.top()),
                    size(text_width + left, bounds.size.height),
                );
                (there < 1.).then(|| (cover, ground.opacity(1. - there)))
            })
            .collect::<Vec<_>>();
        if is_moving {
            window.request_animation_frame();
        }

        #[cfg(test)]
        DRAWN.set(DrawnStrokes {
            strokes: strokes.clone(),
            words: label.as_ref().zip(words).map(|(label, (_, strength))| {
                let words = label.lines.iter().map(|line| line.text.trim_end());
                (words.collect::<Vec<_>>().join(" "), strength)
            }),
            words_top: label.as_ref().map(|label| label.top),
            covers: covers.len(),
        });
        if strokes.is_empty() && covers.is_empty() {
            return LayerElements::default();
        }
        let drawing = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                for (cover, color) in covers {
                    window.paint_quad(fill(cover, color));
                }
                for stroke in strokes {
                    window.paint_quad(fill(stroke, ink));
                }
                let Some(label) = label else {
                    return;
                };
                let mut top = label.top;
                for line in label.lines {
                    let origin = point(label.right - line.width(), top);
                    line.paint(origin, label.line_height, TextAlign::Left, None, window, cx)
                        .log_err();
                    top += label.line_height;
                }
            },
        );
        LayerElements {
            over_page: Some(drawing.size_full().into_any_element()),
            foot: None,
        }
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        false
    }
}
