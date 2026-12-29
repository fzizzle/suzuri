//! The question a note is working on, kept at the top of the text once it has
//! scrolled away, or a question asked again, at the foot. The strip is drawn
//! over the page, so nothing moves when it comes or goes.

use std::{
    borrow::Cow,
    ops::{Range, RangeInclusive},
    rc::Rc,
};

use crate::{
    LivePreviewAddon, ask_again,
    blocks::apply_decorations,
    callout_block::unfold_callouts_around,
    callout_text::parse_callout_header,
    callout_title::Marks,
    comments,
    embeds::{heading_title, without_properties},
    folds::footnote_name,
    formulas::{
        InlineMathLayout, MathCache, MathEntry, MathKey, at_editor_font_size, update_math_requests,
    },
    level_text,
    links::replace_wikilinks,
    markers::BlockRenderKind,
    note_style::MarkdownLivePreviewSettings,
    on_a_click, page,
    page_layer::{self, TextColumn, text_column},
    reading::{self, page::Look},
    recompute,
    tables::cell_math_ranges,
};
use asked::{PartPath, Statement, fold, is_asking, is_only_tasks, is_part_name};
use collections::HashMap;
use editor::{
    Bias, DisplayPoint, Editor, SelectionEffects, TextOverlayContext,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint as _},
    scroll::Autoscroll,
};
use gpui::{
    App, ClickEvent, Context, Entity, Focusable as _, Font, Hsla, SharedString, Subscription,
    Window, actions, linear_color_stop, linear_gradient, px,
};
use math_render::MathStyle;
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use settings::Settings as _;
use text::Point;
use ui::prelude::*;
use util::ResultExt as _;

mod asked;

pub use asked::{asks, part_name};

actions!(
    markdown,
    [
        /// Keeps the question being worked on at the top of the current note, or stops keeping it there.
        TogglePinnedQuestion
    ]
);

/// What is asked takes two rows at most. A third is only for the height of a
/// formula in one of them.
const STRIP_ROWS: f32 = 3.;
const STRIP_BORDER: Pixels = px(1.);
/// From the top of the page, in rows. A heading that begins no further down than this is where the
/// reader is: a jump to it leaves so much above it, for a strip that has not been drawn yet.
const ROWS_TO_NEXT: f64 = 4.;

/// More than the rows of a wide window hold.
const MAX_WORDS: usize = 240;

/// The scroll position is snapped to whole pixels, so a row that is just out
/// of view can still count as very slightly visible.
const ROW_TOLERANCE: f64 = 0.05;

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// Where the question stands in the note.
    pub source: Range<usize>,
    /// What it asks, as Markdown, without what is given for it.
    pub text: String,
    /// Where the work on it ends.
    pub scope_end: usize,
}

#[derive(Clone)]
pub(crate) enum Strip {
    PinnedQuestion(Question),
    /// A question the reader once asked about a line of the note. It shows
    /// wherever the page is scrolled to and wherever the cursor is, since a
    /// note opens with both at its top.
    AskedAgain {
        question: SharedString,
        line: Anchor,
        /// What the line said, without the space around it.
        line_text: SharedString,
    },
}

impl Strip {
    fn text(&self) -> Cow<'_, str> {
        match self {
            Self::PinnedQuestion(question) => Cow::Borrowed(&question.text),
            Self::AskedAgain { question, .. } => Cow::Owned(format!("You asked: {question}")),
        }
    }
}

/// The strip's part of [`LivePreviewAddon`].
#[derive(Default)]
pub(crate) struct QuestionStrip {
    /// Set by `TogglePinnedQuestion`; falls back to the setting.
    pinned_override: Option<bool>,
    /// In the order they are worked on. A question whose parts are worked on
    /// under headings of their own is here once for each.
    pub(crate) questions: Vec<Question>,
    /// Length of the note when the byte offsets above were last updated.
    note_len: usize,
    /// Where work can start after a question in a run of separate boxes.
    after_boxes: HashMap<usize, usize>,
    /// Shown in place of a pinned question.
    pub(crate) asked_again: Option<Strip>,
    /// What to draw for each text the strip can show.
    words: HashMap<String, Rc<Vec<Word>>>,
    /// The text of the pinned question that was drawn last.
    pub(crate) drawn: Option<String>,
    /// How much of the top of the page is under a pinned question now.
    covered: Pixels,
    /// How many words the strip had room for when it was drawn last.
    pub(crate) fitting: usize,
}

impl QuestionStrip {
    /// All changes since the last pass are inside one paragraph outside the questions.
    /// Move the later byte offsets by just the change since the preceding letter.
    pub(crate) fn follow_words(&mut self, start: usize, note_len: usize) {
        if self.questions.is_empty() || note_len == self.note_len {
            return;
        }
        let change = note_len as isize - self.note_len as isize;
        self.note_len = note_len;
        let moved = |offset: usize| {
            if offset > start {
                offset.saturating_add_signed(change)
            } else {
                offset
            }
        };
        for question in &mut self.questions {
            question.source = moved(question.source.start)..moved(question.source.end);
            question.scope_end = moved(question.scope_end);
        }
        if !self.after_boxes.is_empty() {
            self.after_boxes = self
                .after_boxes
                .drain()
                .map(|(question, work)| (moved(question), moved(work)))
                .collect();
        }
    }

    /// How much of the top of the page is under a pinned question.
    pub(crate) fn covered(&self) -> Pixels {
        self.covered
    }

    fn is_pinned(&self, cx: &App) -> bool {
        self.pinned_override
            .unwrap_or_else(|| MarkdownLivePreviewSettings::get_global(cx).pinned_question)
    }

    /// The formulas of what the strip shows, and not of every question it has
    /// yet to show, which would typeset and keep a large part of the note.
    pub(crate) fn math_keys(&self) -> impl Iterator<Item = &MathKey> {
        let words_of = |text: &str| self.words.get(text);
        let asked = self.asked_again.as_ref().map(Strip::text);
        [self.drawn.as_deref(), asked.as_deref()]
            .map(|text| text.and_then(words_of))
            .into_iter()
            .flatten()
            .flat_map(|words| words.iter())
            .flatten()
            .filter_map(|piece| match piece {
                Piece::Math(key) => Some(key),
                Piece::Text { .. } => None,
            })
    }
}

pub(crate) fn attach(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.set_text_overlay(
        Some(Rc::new({
            let weak_editor = weak_editor.clone();
            move |context, window, cx| {
                let editor = weak_editor.upgrade()?;
                page::finish_frame(&editor, cx);
                let mut covered = px(0.);
                let strip = render(&editor, context, &mut covered, window, cx);
                editor.update(cx, |editor, _| {
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.question_strip.covered = covered;
                    }
                });
                page_layer::draw(&editor, strip, context, window, cx)
            }
        })),
        cx,
    );
    editor.register_action::<TogglePinnedQuestion>(move |_, _window, cx| {
        weak_editor
            .update(cx, |editor, cx| {
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                    let pinned = addon.question_strip.is_pinned(cx);
                    addon.question_strip.pinned_override = Some(!pinned);
                }
                recompute(editor, cx);
            })
            .log_err();
    })
}

/// Finds the note's questions again, so that drawing a frame only looks one up.
/// Call it after the markers are computed and before the decorations are
/// applied, which is when formulas are asked for.
pub(crate) fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let strip = &addon.question_strip;
    let mut after_boxes = HashMap::default();
    let mut note_len = 0;
    let questions = if addon.markers.is_some() && addon.callout.is_none() && strip.is_pinned(cx) {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let hidden = addon
            .markers
            .as_ref()
            .map(|markers| markers.hidden_offsets(&snapshot))
            .unwrap_or_default();
        let source = snapshot.text();
        note_len = source.len();
        let text = comments::blank_ranges(&source, &hidden);
        let mut questions = questions(&text);
        for question in &questions {
            if !after_boxes.contains_key(&question.source.start)
                && let Some(start) = after_sibling_boxes(&text, question)
            {
                after_boxes.insert(question.source.start, start);
            }
        }
        // A gap in place of a comment could split a word or undo its emphasis.
        for question in &mut questions {
            question
                .text
                .retain(|character| character != comments::BLANKED);
        }
        questions
    } else {
        Vec::new()
    };
    let words = questions
        .iter()
        .map(|question| Cow::Borrowed(question.text.as_str()))
        .chain(strip.asked_again.iter().map(Strip::text))
        .map(|text| (text.to_string(), Rc::new(words(&text))))
        .collect();
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.question_strip.questions = questions;
        addon.question_strip.note_len = note_len;
        addon.question_strip.after_boxes = after_boxes;
        addon.question_strip.words = words;
    }
}

/// Boxes following a question box are not in it. The question can
/// still be the statement for work after them, even when folded.
fn after_sibling_boxes(text: &str, question: &Question) -> Option<usize> {
    let source = text.get(question.source.clone())?;
    if unquoted(source.lines().next()?, 2).0 != 1 {
        return None;
    }
    let rest = text
        .get(question.source.end..question.scope_end)?
        .trim_start();
    parse_callout_header(rest.lines().next()?)?;
    let mut start = question.scope_end - rest.len();
    for line in rest.split_inclusive('\n') {
        if !line.trim().is_empty() && !line.trim_start().starts_with('>') {
            break;
        }
        start += line.len();
    }
    Some(start)
}

/// Shows a question about a line in the strip, or puts it away with `None`.
pub(crate) fn show_asked_again(
    editor: &mut Editor,
    asked: Option<Strip>,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.question_strip.asked_again = asked;
    refresh(editor, cx);
    apply_decorations(editor, cx);
    cx.notify();
}

/// The strip, by the edge of the text it stands at.
pub(crate) enum DrawnStrip {
    Top(AnyElement),
    Foot(AnyElement),
}

fn render(
    editor: &Entity<Editor>,
    context: &TextOverlayContext,
    covered: &mut Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Option<DrawnStrip> {
    let strip = editor.update(cx, |editor, cx| {
        strip_at(editor, context.top_row, Some(context), cx)
    })?;
    let words = editor
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .question_strip
        .words
        .get(strip.text().as_ref())
        .filter(|words| !words.is_empty())?
        .clone();
    let on_click = {
        let editor = editor.downgrade();
        let strip = Rc::new(strip.clone());
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            editor
                .update(cx, |editor, cx| go_to(editor, &strip, window, cx))
                .log_err();
        }
    };
    let border = match &strip {
        Strip::PinnedQuestion(_) => Edge::Bottom,
        Strip::AskedAgain { .. } => Edge::Top,
    };
    let column = text_column(context, editor, window, cx);
    let words = words_that_fit(editor, &words, cx, |words, cx| {
        let height = draw(
            words,
            column,
            Edge::Bottom,
            |_, _, _| {},
            context,
            window,
            cx,
        )
        .layout_as_root(context.text_bounds.size.into(), window, cx)
        .height;
        // Three rows are never lower than this, and two are only higher when
        // both have a tall formula.
        strip_height(context) - height > px(0.5)
    });
    let mut element = draw(
        &words,
        column,
        border,
        on_click.clone(),
        context,
        window,
        cx,
    );
    let question = match &strip {
        // A note opens at its top with the cursor there, so at the foot this
        // one is clear of both.
        Strip::AskedAgain { .. } => {
            return Some(DrawnStrip::Foot(element));
        }
        Strip::PinnedQuestion(question) => question,
    };
    typeset_formulas(editor, &question.text, cx);

    let height = element
        .layout_as_root(context.text_bounds.size.into(), window, cx)
        .height;
    // The row right below the strip is clear of it, give or take rounding.
    let covers_cursor = context
        .cursor_y
        .filter(|_| !column.look.is_reading())
        .is_some_and(|cursor_y| height - STRIP_BORDER - cursor_y > px(0.5));
    if covers_cursor {
        return None;
    }
    *covered = height;
    if let Some((line, strength)) = line_under(editor, context, height, cx) {
        let paper = Hsla {
            a: 1.,
            ..cx.theme().colors().editor_background
        };
        let fade = linear_gradient(
            180.,
            linear_color_stop(paper.opacity(strength), 0.),
            linear_color_stop(paper.opacity(0.), 1.),
        );
        // The one above is laid out already.
        let strip = draw(&words, column, border, on_click, context, window, cx);
        element = div()
            .relative()
            .w_full()
            .child(strip)
            .child(
                div()
                    .debug_selector(|| "mdlp-question-strip-fade".into())
                    .absolute()
                    .top(height)
                    .left_0()
                    .w_full()
                    .h(line)
                    .bg(fade),
            )
            .into_any_element();
    }
    Some(DrawnStrip::Top(element))
}

/// How much is left of a line of the page that has gone in part under a strip of this height, and
/// how strongly it fades there, or it would look cut in half. The fade comes little by little, so
/// that nothing flashes while the page is moved.
fn line_under(
    editor: &Entity<Editor>,
    context: &TextOverlayContext,
    height: Pixels,
    cx: &App,
) -> Option<(Pixels, f32)> {
    let edge = context.text_bounds.top() + height;
    let page = page::Page::of(editor.entity_id(), editor.read(cx), cx)?;
    let line = page.line_at(edge)?;
    // The border of the strip is there anyway.
    let gone = edge - line.start - STRIP_BORDER;
    let left = line.end - edge;
    if gone < px(0.5) || left < px(0.5) {
        return None;
    }
    let comes_in = context.line_height * 0.3;
    Some((left.min(context.line_height), (gone / comes_in).min(1.)))
}

/// Whether a note keeps its questions at the top.
pub(crate) fn is_pinned(editor: &Editor, cx: &App) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.question_strip.is_pinned(cx))
}

/// How much of the top of the page was under a pinned question when it was drawn last.
pub(crate) fn covered(editor: &Editor) -> Pixels {
    editor
        .addon::<LivePreviewAddon>()
        .map_or(px(0.), |addon| addon.question_strip.covered)
}

/// How much of a page of which `top_row` is the first row is under a pinned question, or how much
/// could be if that question has not been drawn yet. One that is asked again stands at the foot,
/// which `page_layer::covered_foot` measures.
pub(crate) fn covered_at(
    editor: &Editor,
    top_row: f64,
    line_height: Pixels,
    cx: &mut Context<Editor>,
) -> Pixels {
    let Some(strip @ Strip::PinnedQuestion(_)) = strip_at(editor, top_row, None, cx) else {
        return px(0.);
    };
    let drawn = editor
        .addon::<LivePreviewAddon>()
        .map(|addon| &addon.question_strip)
        .filter(|drawn| drawn.covered > px(0.) && drawn.drawn.as_deref() == Some(&*strip.text()));
    drawn.map_or(line_height * STRIP_ROWS + STRIP_BORDER, |drawn| {
        drawn.covered
    })
}

/// Asks for the formulas of a question the strip has started to show. They are
/// drawn as LaTeX until they come.
fn typeset_formulas(editor: &Entity<Editor>, question: &str, cx: &mut App) {
    let is_drawn = editor
        .read(cx)
        .addon::<LivePreviewAddon>()
        .is_none_or(|addon| addon.question_strip.drawn.as_deref() == Some(question));
    if is_drawn {
        return;
    }
    let editor = editor.downgrade();
    let question = question.to_string();
    cx.defer(move |cx| {
        editor
            .update(cx, |editor, cx| {
                let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
                    return;
                };
                addon.question_strip.drawn = Some(question);
                // The next pass drops those of the question before it.
                let mut math_keys = addon.math_keys.clone();
                math_keys.extend(addon.question_strip.math_keys().cloned());
                update_math_requests(editor, math_keys, cx);
            })
            .log_err();
    });
}

/// The words the strip has room for, with an ellipsis when that is not all of
/// them.
fn words_that_fit<'a>(
    editor: &Entity<Editor>,
    words: &'a [Word],
    cx: &mut App,
    mut fits: impl FnMut(&[Word], &mut App) -> bool,
) -> Cow<'a, [Word]> {
    let mut has_room = |count: usize, cx: &mut App| fits(&cut_after(words, count), cx);
    let last = editor
        .read(cx)
        .addon::<LivePreviewAddon>()
        .map_or(0, |addon| addon.question_strip.fitting);
    let mut fitting = last.clamp(1, words.len());
    // From one frame to the next it is nearly always the same number.
    let is_unchanged =
        has_room(fitting, cx) && (fitting == words.len() || !has_room(fitting + 1, cx));
    if !is_unchanged {
        fitting = words.len();
    }
    if !is_unchanged && !has_room(fitting, cx) {
        // At least one word shows, however tall it is.
        let mut too_many = fitting;
        fitting = 1;
        while fitting + 1 < too_many {
            let middle = (fitting + too_many) / 2;
            if has_room(middle, cx) {
                fitting = middle;
            } else {
                too_many = middle;
            }
        }
    }
    if fitting != last {
        editor.update(cx, |editor, _| {
            if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                addon.question_strip.fitting = fitting;
            }
        });
    }
    cut_after(words, fitting)
}

/// The first `count` words, and an ellipsis for the others.
pub(crate) fn cut_after(words: &[Word], count: usize) -> Cow<'_, [Word]> {
    if count >= words.len() {
        return Cow::Borrowed(words);
    }
    let written = |word: &Word| -> String {
        word.iter()
            .map(|piece| match piece {
                Piece::Text { text, .. } => text.as_ref(),
                Piece::Math(_) => "$",
            })
            .collect()
    };
    let mut words = words.get(..count).unwrap_or_default().to_vec();
    // The name of a part says nothing without the part.
    while words.len() > 1
        && words
            .last()
            .is_some_and(|word| is_part_name(&written(word)))
    {
        words.pop();
    }
    let ellipsis = Piece::Text {
        text: "…".into(),
        style: PieceStyle::default(),
    };
    match words.last_mut() {
        Some(word) if !written(word).ends_with(['.', '?', '!']) => word.push(ellipsis),
        _ => words.push(vec![ellipsis]),
    }
    Cow::Owned(words)
}

/// The most the strip can take up.
fn strip_height(context: &TextOverlayContext) -> Pixels {
    context.line_height * STRIP_ROWS + STRIP_BORDER
}

/// What the strip shows while `top_row` is the first visible row.
fn strip_at(
    editor: &Editor,
    top_row: f64,
    context: Option<&TextOverlayContext>,
    cx: &mut Context<Editor>,
) -> Option<Strip> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    // The top row does not tell what is being read while a layer shows only a part of the note.
    if addon.covers.off_page().next().is_some() {
        return None;
    }
    let strip = &addon.question_strip;
    if strip.asked_again.is_some() && addon.markers.is_some() {
        return strip.asked_again.clone();
    }
    if strip.questions.is_empty() {
        return None;
    }

    let snapshot = editor.display_snapshot(cx);
    let buffer = snapshot.buffer_snapshot();
    // A turned page already knows its first line. The margin above
    // it can still map to the end of the previous section.
    let y = snapshot.visual_y_for_row(top_row);
    let page = context.and_then(|context| {
        reading::turned_page(
            editor,
            &snapshot,
            y,
            f64::from(context.text_bounds.size.height / context.line_height),
        )
    });
    let first = page.as_ref().map_or(y, |(_, page)| page.start);
    let mut top = if let Some((line, _)) = &page {
        line.to_point(buffer)
    } else {
        let row = DisplayRow((top_row + ROW_TOLERANCE) as u32).min(snapshot.max_point().row());
        snapshot.display_point_to_point(DisplayPoint::new(row, 0), Bias::Left)
    };
    let addon = editor.addon::<LivePreviewAddon>()?;
    let strip = &addon.question_strip;
    // The display map gives only the first line of a box. The drawn
    // body tells which of its questions has gone past the top.
    if let Some(context) = context
        && let Some(block) = addon.applied_blocks.iter().find(|block| {
            !block.collapsed
                && matches!(
                    block.kind,
                    BlockRenderKind::Callout { .. } | BlockRenderKind::Quote
                )
                && block.range.start.to_point(buffer).row == top.row
        })
        && let Some(point) = page::end_of_line(
            cx.entity_id(),
            editor,
            block,
            context.text_bounds.top() + context.line_height * (first - y) as f32,
            true,
            cx,
        )
    {
        top = point;
    }
    let offset = top.to_offset(buffer).0;
    let has_gone = |question: &&Question| {
        top.row > clipped(question.source.end, buffer).to_point(buffer).row
            && strip
                .after_boxes
                .get(&question.source.start)
                .is_none_or(|start| offset >= *start)
    };
    let question = question_at(&strip.questions, offset).filter(has_gone)?;
    let next = if let Some((line, page)) = page {
        after_short_tail(
            &snapshot,
            line.to_display_point(&snapshot).row(),
            page,
            question.scope_end,
        )
    } else {
        let near = written_under_strip(&snapshot, top_row).max(near_the_top(
            &snapshot,
            top_row,
            y + ROWS_TO_NEXT,
        ));
        // A drawing or a formula that has gone in part belongs to what
        // has been read, whoever moved the page: a jump, a name at the
        // edge or the wheel.
        if let Some(context) = context
            && let Some(row) = after_cut_block(&snapshot, top_row)
        {
            let height = f64::from(context.text_bounds.size.height / context.line_height);
            near.max(after_short_tail(
                &snapshot,
                row,
                y..y + height,
                question.scope_end,
            ))
        } else {
            near
        }
    };
    let question = match next
        // Below the last line the map points at the end of the buffer,
        // outside every question. There is no new work there.
        .filter(|next| *next > offset && *next < buffer.len().0)
    {
        Some(offset) => {
            let next = question_at(&strip.questions, offset).filter(has_gone)?;
            // A check or summary can belong to the exercise as a whole.
            // While the result of one part stands first, keep that part.
            if next.source == question.source
                && next.text != question.text
                && question_at(&strip.questions, next.source.start)
                    .is_some_and(|whole| whole.text == next.text)
            {
                question
            } else {
                next
            }
        }
        None => question,
    };
    Some(Strip::PinnedQuestion(question.clone()))
}

fn after_cut_block(snapshot: &DisplaySnapshot, top_row: f64) -> Option<DisplayRow> {
    let top = DisplayRow(top_row as u32);
    let (start, block) = snapshot
        .blocks_in_range(top..DisplayRow(top.0 + 1))
        .find(|(start, block)| f64::from(start.0) < top_row && start.0 + block.height() > top.0)?;
    Some(DisplayRow(start.0 + block.height()))
}

/// Keep even a short section that starts here, unless nothing is written
/// between its heading and the next. Only pass over its last one or two
/// lines when the next heading is in the top third.
pub(super) fn after_short_tail(
    snapshot: &DisplaySnapshot,
    start: DisplayRow,
    page: Range<f64>,
    next: usize,
) -> Option<usize> {
    let buffer = snapshot.buffer_snapshot();
    let heading = clipped(next, buffer);
    if buffer.chars_at(heading).next() != Some('#') {
        return None;
    }
    let end = heading.to_point(buffer).to_display_point(snapshot).row();
    let y = snapshot.visual_y_for_row(f64::from(end.0)) + f64::from(snapshot.row_space(end).above);
    if start > end || y > page.start + (page.end - page.start) / 3. + ROW_TOLERANCE {
        return None;
    }
    if start < end {
        let first = snapshot.display_point_to_point(DisplayPoint::new(start, 0), Bias::Left);
        if buffer.chars_at(first).next() == Some('#') {
            let is_empty = (first.row + 1..heading.to_point(buffer).row).all(|row| {
                buffer.is_line_blank(MultiBufferRow(row))
                    || buffer.chars_at(Point::new(row, 0)).next() == Some('#')
            });
            return is_empty.then_some(next);
        }
    }
    let mut written = (start.0..end.0).filter(|&row| {
        let point =
            snapshot.display_point_to_point(DisplayPoint::new(DisplayRow(row), 0), Bias::Left);
        !buffer.is_line_blank(MultiBufferRow(point.row))
    });
    written.nth(2).is_none().then_some(next)
}

/// Where the first line with something on it starts, from the row under a strip of one row down.
/// `top_row` is the first visible row.
fn written_under_strip(snapshot: &DisplaySnapshot, top_row: f64) -> Option<usize> {
    let under = snapshot.visual_y_for_row(top_row) + 1. + ROW_TOLERANCE;
    let row = DisplayRow(snapshot.row_for_visual_y(under) as u32).min(snapshot.max_point().row());
    let from = snapshot.display_point_to_point(DisplayPoint::new(row, 0), Bias::Left);
    let buffer = snapshot.buffer_snapshot();
    (from.row..=buffer.max_point().row)
        .find(|row| !buffer.is_line_blank(MultiBufferRow(*row)))
        .map(|row| buffer.point_to_offset(Point::new(row, 0)).0)
}

/// Where the last line starts that begins in the first rows of the page, of which `top_row` is the
/// first. What is above it there is at most the end of something.
fn near_the_top(snapshot: &DisplaySnapshot, top_row: f64, through: f64) -> Option<usize> {
    let lowest = through + ROW_TOLERANCE;
    let row = (snapshot.row_for_visual_y(lowest) as u32).min(snapshot.max_point().row().0);
    let row = (top_row as u32..=row).rev().map(DisplayRow).find(|&row| {
        // The space above a heading is a part of its row.
        snapshot.visual_y_for_row(f64::from(row.0)) + f64::from(snapshot.row_space(row).above)
            <= lowest
    })?;
    let line = snapshot.display_point_to_point(DisplayPoint::new(row, 0), Bias::Left);
    let buffer = snapshot.buffer_snapshot();
    Some(buffer.point_to_offset(Point::new(line.row, 0)).0)
}

/// An offset from the last pass over the note, which an edit may have made
/// invalid for the moment until the next one.
fn clipped(offset: usize, buffer: &MultiBufferSnapshot) -> MultiBufferOffset {
    buffer.clip_offset(MultiBufferOffset(offset).min(buffer.len()), Bias::Left)
}

pub(crate) fn go_to(
    editor: &mut Editor,
    strip: &Strip,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let buffer = editor.buffer().read(cx).snapshot(cx);
    let (offset, autoscroll) = match strip {
        Strip::PinnedQuestion(question) => {
            (clipped(question.source.start, &buffer), Autoscroll::top())
        }
        Strip::AskedAgain { line, .. } => (line.to_offset(&buffer), Autoscroll::center()),
    };
    window.focus(&editor.focus_handle(cx), cx);
    if matches!(strip, Strip::PinnedQuestion(_))
        && reading::jump_to(editor, offset, true, false, window, cx)
    {
        return;
    }
    let is_folded = editor
        .display_snapshot(cx)
        .folds_in_range(offset..offset)
        .next()
        .is_some();
    if is_folded {
        editor.unfold_ranges(&[offset..offset], true, false, cx);
    }
    editor.change_selections(
        SelectionEffects::scroll(autoscroll),
        window,
        cx,
        |selections| selections.select_ranges([offset..offset]),
    );
    if is_folded {
        // Unfolding takes away the widgets in its way.
        apply_decorations(editor, cx);
    }
    // Without a sheet the cursor opens the callout it is in.
    let is_asked_again = matches!(strip, Strip::AskedAgain { .. });
    let is_covered = is_asked_again
        || editor
            .addon::<LivePreviewAddon>()
            .is_some_and(|addon| addon.sheet.is_some());
    if is_covered {
        let row = offset.to_point(&buffer).row;
        // The answer may be in the same callout, where no sheet can cover it.
        unfold_callouts_around(editor, row, is_asked_again, window, cx);
    }
    if let Strip::AskedAgain { line, .. } = strip {
        ask_again::cover_answer(editor, *line, window, cx);
    }
}

// --- Drawing ---

/// The side of the strip that the page is on.
#[derive(Clone, Copy)]
enum Edge {
    Top,
    Bottom,
}

fn draw(
    words: &[Word],
    column: TextColumn,
    border: Edge,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    context: &TextOverlayContext,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let look = column.look;
    let font = look.font(cx);
    let font_size = window.text_style().font_size.to_pixels(window.rem_size());
    let font_id = window.text_system().resolve_font(&font);
    let space = window.text_system().layout_width(font_id, font_size, ' ');
    let colors = cx.theme().colors();
    let color = colors.text_muted;

    div()
        .id("mdlp-question-strip")
        .debug_selector(|| "mdlp-question-strip".into())
        .w(context.text_bounds.size.width)
        .max_h(strip_height(context))
        .overflow_hidden()
        .pl(column.left)
        // A see-through theme must not let the page show through the strip.
        .bg(Hsla {
            a: 1.,
            ..colors.editor_background
        })
        .map(|this| match border {
            Edge::Top => this.border_t(STRIP_BORDER),
            Edge::Bottom => this.border_b(STRIP_BORDER),
        })
        .border_color(colors.border_variant)
        .font(font.clone())
        .line_height(context.line_height)
        .text_color(color)
        .cursor_pointer()
        .block_mouse_except_scroll()
        .on_click(on_a_click(on_click))
        .child(
            draw_words(
                words,
                look,
                &font,
                font_size,
                color,
                space,
                Pixels::MAX,
                window,
                cx,
            )
            .w(column.width),
        )
        .into_any_element()
}

/// Lets words follow each other over as many rows as they need. The element around them has
/// `font` at `font_size`.
pub(crate) fn draw_words(
    words: &[Word],
    look: Look,
    font: &Font,
    font_size: Pixels,
    color: Hsla,
    word_gap: Pixels,
    widest: Pixels,
    window: &Window,
    cx: &App,
) -> gpui::Div {
    // With a real width, a word too wide for it breaks as Markdown breaks it; each piece is given
    // that width, so that a piece of text breaks inside itself.
    let breaks = widest < Pixels::MAX;
    h_flex()
        .flex_wrap()
        .gap_x(word_gap)
        .children(words.iter().map(|word| {
            if breaks {
                h_flex()
                    .flex_none()
                    .max_w(widest)
                    .flex_wrap()
                    .children(word.iter().map(|piece| {
                        div().max_w(widest).min_w_0().child(draw_piece(
                            piece, look, font, font_size, color, widest, window, cx,
                        ))
                    }))
            } else {
                h_flex()
                    .flex_none()
                    .whitespace_nowrap()
                    .children(word.iter().map(|piece| {
                        draw_piece(piece, look, font, font_size, color, widest, window, cx)
                    }))
            }
        }))
}

pub(crate) fn draw_piece(
    piece: &Piece,
    look: Look,
    font: &Font,
    font_size: Pixels,
    color: Hsla,
    widest: Pixels,
    window: &Window,
    cx: &App,
) -> AnyElement {
    match piece {
        Piece::Text { text, style } if style.raised => {
            let accent = cx.theme().colors().text_accent;
            div()
                .relative()
                .top(font_size * -0.3)
                .font(font.clone())
                .text_size(font_size * 0.75)
                .text_color(accent.opacity(color.a))
                .child(text.clone())
                .into_any_element()
        }
        Piece::Text { text, style } => {
            let marks = Marks {
                bold: style.bold,
                italic: style.italic,
                code: style.code,
                marked: false,
                struck: false,
            };
            let font = level_text::font_with(font, marks, look, cx);
            level_text::on_baseline(
                div()
                    .font(font.clone())
                    .child(text.clone())
                    .into_any_element(),
                text,
                &[font],
                font_size,
                look,
                window,
                cx,
            )
        }
        Piece::Math(key) => {
            let key = key.clone();
            at_editor_font_size(move |font_size, cx| {
                match cx
                    .try_global::<MathCache>()
                    .and_then(|cache| cache.entries.get(&key))
                {
                    Some(MathEntry::Ready {
                        ink,
                        baseline_fraction,
                        width_em,
                        height_em,
                        ..
                    }) => {
                        let natural = InlineMathLayout::new(
                            *baseline_fraction,
                            *width_em,
                            *height_em,
                            font_size,
                            look,
                            cx,
                        );
                        // A formula wider than the widest it may be is drawn at the size that fits,
                        // as a formula on its own line is; its baseline follows from its height.
                        let layout = if natural.width > widest {
                            let fit = (widest / natural.width).clamp(0.0, 1.0);
                            InlineMathLayout::new(
                                *baseline_fraction,
                                *width_em * fit,
                                *height_em * fit,
                                font_size,
                                look,
                                cx,
                            )
                        } else {
                            natural
                        };
                        div()
                            .debug_selector(|| "mdlp-inline-formula".into())
                            .pt(layout.pad_top)
                            .pb(layout.pad_bottom)
                            .child(ink.element(color, cx).h(layout.height).w(layout.width))
                            .into_any_element()
                    }
                    _ => div()
                        .child(SharedString::from(format!("${}$", key.source)))
                        .into_any_element(),
                }
            })
            .into_any_element()
        }
    }
}

// --- Finding questions ---

struct Heading<'a> {
    start: usize,
    end: usize,
    level: usize,
    title: &'a str,
}

struct QuestionCallout {
    source: Range<usize>,
    text: String,
}

struct Outline<'a> {
    headings: Vec<Heading<'a>>,
    callouts: Vec<QuestionCallout>,
    nested: Vec<Question>,
}

fn outline(text: &str) -> Outline<'_> {
    let mut outline = Outline {
        headings: Vec::new(),
        callouts: Vec::new(),
        nested: Vec::new(),
    };
    let body = without_properties(text);
    let note_end = text.len();
    let mut offset = text.len() - body.len();
    // With how deep in quotes it is.
    let mut fence: Option<(usize, &str)> = None;
    let mut inside: Vec<(usize, usize)> = Vec::new();
    let mut lines = body.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let start = offset;
        offset += line.len();
        let line = line.trim_end();
        if let Some((fence_depth, open)) = fence {
            let (depth, code) = unquoted(line, fence_depth);
            // A code block ends with the quote it is in, closed or not.
            if depth == fence_depth {
                if fence_marker(code).is_some_and(|close| {
                    close.starts_with(open) && close.len() == code.trim_start().len()
                }) {
                    fence = None;
                }
                continue;
            }
            fence = None;
        }

        let (depth, content) = unquoted(line, usize::MAX);
        // A question inside a box lasts only to the end of its parent.
        while let Some(&(parent, index)) = inside.last()
            && depth < parent
        {
            outline.nested[index].scope_end = start;
            inside.pop();
        }
        if let Some(open) = fence_marker(content) {
            fence = Some((depth, open));
            continue;
        }
        // Behind a comment, a `#` or a `[!question]` is only text.
        if content.starts_with("    ") || content.starts_with(['\t', comments::BLANKED]) {
            continue;
        }

        let mut end = start + line.len();
        if depth == 0 {
            if let Some((level, title)) = heading(line) {
                outline.headings.push(Heading {
                    start,
                    end,
                    level,
                    title,
                });
            }
            continue;
        }
        if let Some(title) = question_callout_title(content) {
            let mut text = title.to_string();
            while let Some(line) = lines.next_if(|line| unquoted(line, depth).0 == depth) {
                let content = line.trim_end();
                end = offset + content.len();
                offset += line.len();
                text.push('\n');
                // With a comment at its end, which tells such a line from a blank one.
                text.push_str(unquoted(line.trim_end_matches(['\n', '\r']), depth).1);
            }
            let text = text.trim().to_string();
            if depth == 1 {
                outline.callouts.push(QuestionCallout {
                    source: start..end,
                    text,
                });
            } else {
                if let Some(&(parent, index)) = inside.last()
                    && parent == depth - 1
                {
                    outline.nested[index].scope_end = start;
                    inside.pop();
                }
                inside.push((depth - 1, outline.nested.len()));
                outline.nested.push(Question {
                    source: start..end,
                    text: Statement::with_title(&text).asked().unwrap_or(text),
                    scope_end: note_end,
                });
            }
        }
    }
    outline
}

/// Takes up to `depth` quote marks off the start of a line, and tells how many
/// there were.
pub fn unquoted(line: &str, depth: usize) -> (usize, &str) {
    let mut rest = line;
    for taken in 0..depth {
        let marked = rest.trim_start_matches(' ');
        // Four spaces make it code.
        let is_code = rest.len() - marked.len() >= 4;
        match marked.strip_prefix('>') {
            Some(quoted) if !is_code => {
                rest = quoted.strip_prefix([' ', '\t']).unwrap_or(quoted);
            }
            _ => return (taken, rest),
        }
    }
    (depth, rest)
}

/// The run of backticks or tildes that opens or closes a code block.
pub fn fence_marker(line: &str) -> Option<&str> {
    let line = line.trim_start();
    ['`', '~'].into_iter().find_map(|mark| {
        let (marker, info) = line.split_at(line.len() - line.trim_start_matches(mark).len());
        (marker.len() >= 3 && !(mark == '`' && info.contains('`'))).then_some(marker)
    })
}

/// Unlike [`heading_title`], tells a heading from a `#tag`.
pub fn heading(line: &str) -> Option<(usize, &str)> {
    let (level, title) = heading_title(line)?;
    let is_heading = line
        .get(level..)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    is_heading.then(|| (level, title.trim_end_matches('#').trim_end()))
}

/// The title on a `[!question]` line, its quote marks already taken off.
fn question_callout_title(line: &str) -> Option<&str> {
    let (kind, title) = line.trim_start().strip_prefix("[!")?.split_once(']')?;
    kind.trim()
        .eq_ignore_ascii_case("question")
        .then(|| title.strip_prefix(['+', '-']).unwrap_or(title).trim())
}

/// Whether a heading stands above the text of a question.
pub fn is_question_heading(title: &str) -> bool {
    let title = fold(title);
    is_problem_heading(&title)
        || ["question", "exercise", "exercice"]
            .iter()
            .any(|word| names_question(&title, word))
}

/// `Problem`, `Problem 2`, `Problem statement` or `Énoncé`, with or without a
/// number before it.
fn is_problem_heading(folded_title: &str) -> bool {
    let is_number = |word: &&str| word.chars().all(|character| character.is_ascii_digit());
    let words: Vec<&str> = folded_title
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .skip_while(|word| is_number(word) || *word == "the")
        .collect();
    let is_problem = matches!(words.first(), Some(&("problem" | "probleme")))
        && words.get(1).is_none_or(is_number);
    is_problem
        || words.contains(&"enonce")
        || words
            .windows(2)
            .any(|pair| pair == ["problem", "statement"])
}

/// Whether `word` names something to answer, as in `Exercise 3` and `The
/// question`, and not in `Question finder`.
fn names_question(folded_title: &str, word: &str) -> bool {
    folded_title.match_indices(word).any(|(start, _)| {
        let is_word = |text: &str, character: Option<char>| {
            text.is_empty() || !character.is_some_and(char::is_alphanumeric)
        };
        let before = folded_title.get(..start).unwrap_or_default();
        let after = folded_title.get(start + word.len()..).unwrap_or_default();
        let next: &str = after
            .trim_start_matches([' ', '*', '_'])
            .split(|character: char| !character.is_alphanumeric())
            .next()
            .unwrap_or_default();
        let is_name_or_link = next.len() <= 1
            || next.contains(|character: char| character.is_ascii_digit())
            || next.chars().all(|character| "ivx".contains(character))
            || matches!(
                next,
                "of" | "on"
                    | "about"
                    | "to"
                    | "for"
                    | "from"
                    | "in"
                    | "with"
                    | "is"
                    | "are"
                    | "and"
                    | "de"
                    | "du"
                    | "des"
                    | "sur"
                    | "pour"
                    | "et"
            );
        is_word(before, before.chars().next_back())
            && is_word(after, after.chars().next())
            && is_name_or_link
    })
}

/// `Solution`, `4. Solution` or `Model answer`.
pub fn names_solution(title: &str) -> bool {
    fold(title)
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| {
            matches!(
                word,
                "solution"
                    | "solutions"
                    | "answer"
                    | "answers"
                    | "reponse"
                    | "reponses"
                    | "corrige"
                    | "corriges"
                    | "correction"
            )
        })
}

/// Whether a callout holds an answer, as its kind or its title says.
pub fn holds_answer(kind: &str, title: &str) -> bool {
    is_of_kind(kind, &["solution", "answer", "success", "check", "done"]) || names_solution(title)
}

/// The same for a hint.
pub(crate) fn holds_hint(kind: &str, title: &str) -> bool {
    let title = fold(title);
    let mut words = title.split(|character: char| !character.is_alphanumeric());
    is_of_kind(kind, &["hint"]) || words.any(|word| matches!(word, "hint" | "hints"))
}

/// Whether the title of a callout asks for what is in it. In the box of an exercise that is what
/// was given.
pub(crate) fn title_asks(kind: &str, title: &str) -> bool {
    !is_of_kind(kind, &["question"]) && title.trim_end_matches(['*', '_', ' ']).ends_with('?')
}

/// The kind can have more behind it, as in `hint|wide`.
fn is_of_kind(written: &str, kinds: &[&str]) -> bool {
    let kind = written.split('|').next().unwrap_or_default().trim();
    kinds.iter().any(|name| kind.eq_ignore_ascii_case(name))
}

/// The `3` of `Exercise 3 (a)`.
fn exercise_number(folded_title: &str) -> Option<&str> {
    let (_, after) = folded_title
        .split_once("exercise")
        .or_else(|| folded_title.split_once("exercice"))?;
    after
        .trim_start()
        .split(|character: char| !character.is_alphanumeric() && character != '.')
        .next()
        .map(|number| number.trim_end_matches('.'))
}

/// A place in the note that can hold a question, and what its text asks.
struct Candidate {
    source: Range<usize>,
    /// What to show for the whole of it. Without it the note has moved on to
    /// something that asks nothing, which still ends the question before it.
    asked: Option<String>,
    statement: Statement,
    /// The deepest heading level that ends the work on it. A question is often
    /// followed by headings of its own level that hold the work on it.
    last_level: usize,
    /// The level of the heading around it when that one has a number or a
    /// letter. Others of this level are then sections of the note, and not the
    /// parts of the question.
    section_level: usize,
}

/// A question that headings such as `Question 1a` below it can be the work on.
struct Problem {
    kind: ProblemKind,
    /// The number of the exercise it is.
    number: Option<String>,
    /// Where the work on it goes on.
    work: Range<usize>,
    /// The level of its heading, or of the heading above a callout.
    level: usize,
    statement: Statement,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProblemKind {
    /// Under a heading such as `Problem statement`. All the questions below are its own.
    Stated,
    Exercise,
    Callout,
}

/// What a heading and the text under it ask. The whole question can be in the heading itself.
fn asked_under(title: &str, statement: &Statement) -> Option<String> {
    statement.asked().or_else(|| {
        let (name, asked) = title.split_once([':', '—', '–', '·'])?;
        (is_question_heading(name) && is_asking(asked)).then(|| title.to_string())
    })
}

fn candidates(text: &str, headings: &[Heading], callouts: Vec<QuestionCallout>) -> Vec<Candidate> {
    let section_level = |heading: &Heading| {
        part_name(heading.title)
            .map(|_| heading.level)
            .unwrap_or_default()
    };
    let end_of = |start: usize, level: usize| {
        headings
            .iter()
            .find(|heading| heading.start >= start && heading.level <= level)
            .map_or(text.len(), |heading| heading.start)
    };
    let mut problems = Vec::new();
    let mut found = Vec::new();
    for callout in callouts {
        let heading = headings
            .iter()
            .take_while(|heading| heading.start < callout.source.start)
            .last();
        let statement = Statement::with_title(&callout.text);
        let level = heading.map_or(0, |heading| heading.level);
        let last_level = level.saturating_sub(1);
        problems.push(Problem {
            kind: ProblemKind::Callout,
            number: None,
            work: callout.source.end..end_of(callout.source.end, last_level),
            level,
            statement: statement.clone(),
        });
        found.push(Candidate {
            source: callout.source,
            // It is said to be a question, whatever its text is like.
            asked: statement.asked().or(Some(callout.text)),
            statement,
            last_level,
            section_level: heading.map(section_level).unwrap_or_default(),
        });
    }
    let callout_starts: Vec<usize> = found
        .iter()
        .map(|candidate| candidate.source.start)
        .collect();
    let body_of = |index: usize| {
        let end = headings
            .get(index + 1)
            .map_or(text.len(), |next| next.start);
        headings
            .get(index)
            .and_then(|heading| text.get(heading.end..end))
            .unwrap_or_default()
            .trim_end()
    };

    for (index, heading) in headings.iter().enumerate() {
        if !is_question_heading(heading.title) {
            continue;
        }
        let title = fold(heading.title);
        let is_problem = is_problem_heading(&title);
        let following = headings.get(index + 1..).unwrap_or_default();
        let section = heading.start..end_of(heading.end, heading.level);
        let gives_way = callout_starts.iter().any(|start| section.contains(start))
            || (!is_problem
                && following.iter().any(|next| {
                    section.contains(&next.start) && is_problem_heading(&fold(next.title))
                }));
        if gives_way {
            continue;
        }

        let body = body_of(index);
        let mut statement = Statement::new(body);
        // A list of tasks is a plan, unless what comes after it answers it.
        let answers = |next: &Heading| {
            // Beside a heading with a number or a letter of its own stand sections of the note.
            let names_part = next.level > section_level(heading)
                && part_name(next.title)
                    .is_some_and(|name| statement.part_at([&name].into_iter()).is_some());
            names_part || names_solution(next.title)
        };
        // `Question 1`, `Exercise 3 (a)` and `Solution of exercise 3` can be work on `Exercise 3`.
        let is_next_question = |next_index: usize, next: &Heading| {
            if !is_question_heading(next.title) {
                return false;
            }
            let next_title = fold(next.title);
            let number = exercise_number(&next_title).filter(|number| !number.is_empty());
            let is_same_exercise = number.is_some() && number == exercise_number(&title);
            let answers = (number.is_none() || is_same_exercise) && answers(next);
            let is_inside = next.level > heading.level
                && (is_same_exercise || names_question(&next_title, "question"));
            !answers
                && !(is_inside
                    && asked_under(next.title, &Statement::new(body_of(next_index))).is_none())
        };
        let is_plan = is_only_tasks(body)
            && !(index + 1..)
                .zip(following)
                .take_while(|(next_index, next)| {
                    next.level >= heading.level
                        && !is_next_question(*next_index, next)
                        && !callout_starts
                            .iter()
                            .any(|start| (heading.end..next.start).contains(start))
                })
                .any(|(_, next)| answers(next));
        if is_plan {
            statement = Statement::new("");
        }
        let asked = asked_under(heading.title, &statement);
        let is_work = problems
            .iter()
            .filter(|problem| problem.work.contains(&heading.start))
            .max_by_key(|problem| problem.work.start)
            .is_some_and(|problem| {
                let names_part = part_name(heading.title)
                    .is_some_and(|name| problem.statement.part_at([&name].into_iter()).is_some());
                let is_inside = heading.level > problem.level;
                names_part
                    || (is_inside
                        && match problem.kind {
                            ProblemKind::Stated => true,
                            ProblemKind::Exercise => {
                                asked.is_none()
                                    && (names_question(&title, "question")
                                        || exercise_number(&title) == problem.number.as_deref())
                            }
                            ProblemKind::Callout => false,
                        })
            });
        if is_work {
            continue;
        }
        // The questions before it are done.
        problems
            .retain(|problem| problem.level < heading.level || problem.work.start > heading.start);
        let kind = if is_plan && asked.is_none() {
            None
        } else if is_problem {
            Some(ProblemKind::Stated)
        } else {
            // `Question 2` is no part of a `Question 1` that has a list.
            (!names_question(&title, "question") && asked.is_some())
                .then_some(ProblemKind::Exercise)
        };
        problems.extend(kind.map(|kind| Problem {
            kind,
            number: exercise_number(&title).map(str::to_string),
            work: heading.end..end_of(heading.end, heading.level - 1),
            level: heading.level,
            statement: statement.clone(),
        }));
        found.push(Candidate {
            source: heading.start..heading.end + body.len(),
            asked,
            statement,
            last_level: heading.level - 1,
            section_level: section_level(heading),
        });
    }
    found.sort_by_key(|candidate| candidate.source.start);
    found
}

/// Where another part of the note begins after an exercise with a title of the highest level, which
/// no heading above it ends. Its solution and named parts can use that same level.
fn end_of_top_exercise(text: &str, candidate: &Candidate, headings: &[Heading]) -> Option<usize> {
    if candidate.last_level > 0 {
        return None;
    }
    let names_part = |heading: &Heading| {
        part_name(heading.title)
            .is_some_and(|name| candidate.statement.part_at([&name].into_iter()).is_some())
    };
    let is_under_title = headings
        .iter()
        .any(|heading| heading.level == 1 && heading.start <= candidate.source.start);
    if !is_under_title {
        return None;
    }
    let after = headings
        .iter()
        .skip_while(|heading| heading.start < candidate.source.end);
    let mut part_level = None;
    for (index, heading) in after.enumerate() {
        let part = names_part(heading);
        // The first heading can introduce the work. Later ones must still belong to it.
        if heading.level == 1
            && !(index == 0 && text[candidate.source.end..heading.start].trim().is_empty())
            && !names_solution(heading.title)
            && !matches!(
                fold(heading.title).as_str(),
                "check" | "summary" | "verification" | "bilan"
            )
            && !(part && part_level.is_none_or(|level| level == 1))
        {
            return Some(heading.start);
        }
        if part {
            part_level.get_or_insert(heading.level);
        }
    }
    None
}

/// The note's questions, in order. One is here once for each of its parts that
/// a heading below it names, and these follow each other.
pub fn questions(text: &str) -> Vec<Question> {
    let Outline {
        headings,
        callouts,
        nested,
    } = outline(text);
    let candidates = candidates(text, &headings, callouts);
    let mut questions = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let next_question = candidates
            .get(index + 1)
            .map_or(text.len(), |next| next.source.start);
        let next_question = end_of_top_exercise(text, candidate, &headings)
            .map_or(next_question, |end| end.min(next_question));
        let work: Vec<&Heading> = headings
            .iter()
            .skip_while(|heading| heading.start < candidate.source.end)
            .take_while(|heading| {
                heading.level > candidate.last_level && heading.start < next_question
            })
            .collect();
        let scope_end = headings
            .iter()
            .find(|heading| {
                heading.start >= candidate.source.end && heading.level <= candidate.last_level
            })
            .map_or(next_question, |heading| heading.start.min(next_question));
        let Some(asked) = candidate.asked.as_ref().filter(|asked| !asked.is_empty()) else {
            continue;
        };
        let mut current = Question {
            source: candidate.source.clone(),
            text: asked.clone(),
            scope_end,
        };
        // The names of the headings around this place, outermost first.
        let mut names: Vec<(usize, PartPath)> = Vec::new();
        for heading in work {
            names.retain(|(level, _)| *level < heading.level);
            if heading.level > candidate.section_level {
                names.extend(part_name(heading.title).map(|name| (heading.level, name)));
            }
            // A check or a summary after a part names none. That part was worked on last, and all
            // of them at once say nothing.
            if names.is_empty() && !is_question_heading(heading.title) {
                continue;
            }
            let text = candidate
                .statement
                .part_at(names.iter().map(|(_, name)| name))
                .and_then(|part| candidate.statement.asked_in(&part))
                .unwrap_or_else(|| asked.clone());
            if text != current.text {
                let next = Question {
                    text,
                    ..current.clone()
                };
                current.scope_end = heading.start;
                questions.push(std::mem::replace(&mut current, next));
            }
        }
        questions.push(current);
    }
    if !nested.is_empty() {
        questions.extend(nested);
        questions.sort_by_key(|question| question.source.start);
    }
    questions
}

/// The question being worked on at `offset`.
pub(crate) fn question_at(questions: &[Question], offset: usize) -> Option<&Question> {
    questions
        .iter()
        .take_while(|question| question.source.start <= offset)
        .filter(|question| offset < question.scope_end)
        // The first part still being worked on. A question in a
        // box takes precedence over the exercise around the box.
        .min_by_key(|question| (question.scope_end, std::cmp::Reverse(question.source.start)))
}

// --- Text to draw ---

#[derive(Clone, Copy, Default)]
pub(crate) struct PieceStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    /// The mark of a footnote.
    pub raised: bool,
}

#[derive(Clone)]
pub(crate) enum Piece {
    Text {
        text: SharedString,
        style: PieceStyle,
    },
    Math(MathKey),
}

/// Pieces with no space between them, which must stay on one row.
pub(crate) type Word = Vec<Piece>;

/// Stand for formulas while the rest of the text is parsed.
const FORMULA_MARKS: RangeInclusive<char> = '\u{e000}'..='\u{f8ff}';

/// A question as words that flow one after the other. The strip has room for
/// two rows, so paragraphs, lists and displayed formulas all run on.
pub(crate) fn words(markdown: &str) -> Vec<Word> {
    first_words(markdown, MAX_WORDS, Options::empty())
}

/// All of them, and the marks of footnotes as the page has them.
pub(crate) fn all_words(markdown: &str) -> Vec<Word> {
    // These do not ask for the text of the footnote to be there too.
    first_words(markdown, usize::MAX, Options::ENABLE_OLD_FOOTNOTES)
}

fn first_words(markdown: &str, most: usize, options: Options) -> Vec<Word> {
    let text = on_one_line(markdown, most);
    let mut formulas = Vec::new();
    let mut prose = String::new();
    let mut copied = 0;
    for ((construct, source), mark) in cell_math_ranges(&text).into_iter().zip(FORMULA_MARKS) {
        prose.push_str(text.get(copied..construct.start).unwrap_or_default());
        prose.push(mark);
        formulas.push(MathKey {
            source: text
                .get(source)
                .unwrap_or_default()
                .trim()
                .to_string()
                .into(),
            style: MathStyle::Inline,
        });
        copied = construct.end;
    }
    prose.push_str(text.get(copied..).unwrap_or_default());
    // Unless they are asked for, to be drawn as marks.
    let prose = if options.contains(Options::ENABLE_OLD_FOOTNOTES) {
        prose
    } else {
        without_footnote_marks(&prose)
    };
    let prose = replace_wikilinks(&prose, |_, display| display.to_string());
    // Delimiters bind tightly, as in the note itself.
    let prose = without_marks(&prose, "==", |inner| {
        (!inner.is_empty() && inner.trim() == inner).then_some(inner)
    });

    let mut writer = WordWriter {
        formulas,
        words: Vec::new(),
        in_word: false,
    };
    let mut bold = 0;
    let mut italic = 0;
    let mut image = 0;
    for event in Parser::new_ext(&prose, options | Options::ENABLE_STRIKETHROUGH) {
        let style = PieceStyle {
            bold: bold > 0,
            italic: italic > 0,
            code: false,
            raised: false,
        };
        let raised = PieceStyle {
            raised: true,
            ..style
        };
        match event {
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic -= 1,
            Event::Start(Tag::Image { .. }) => image += 1,
            Event::End(TagEnd::Image) => image -= 1,
            Event::Text(_) | Event::Code(_) if image > 0 => {}
            Event::Text(text) => writer.write(&text, style),
            Event::Code(text) => writer.write(
                &text,
                PieceStyle {
                    code: true,
                    ..style
                },
            ),
            Event::FootnoteReference(label) => writer.write(&footnote_name(&label), raised),
            Event::Start(Tag::FootnoteDefinition(label)) => {
                writer.write(&footnote_name(&label), raised);
                writer.in_word = false;
            }
            // A line that starts with a number is parsed as a list.
            Event::Start(Tag::List(Some(number))) => writer.write(&format!("{number}. "), style),
            Event::InlineHtml(_) => writer.in_word = false,
            _ => {}
        }
    }
    let mut words = writer.words;
    words.truncate(most);
    words
}

#[derive(Default)]
pub(crate) struct WordWriter {
    formulas: Vec<MathKey>,
    pub words: Vec<Word>,
    in_word: bool,
}

impl WordWriter {
    pub(crate) fn write(&mut self, text: &str, style: PieceStyle) {
        let mut run = String::new();
        for character in text.chars() {
            let formula = (character as usize)
                .checked_sub(*FORMULA_MARKS.start() as usize)
                .and_then(|index| self.formulas.get(index))
                .cloned();
            if formula.is_none() && !character.is_whitespace() {
                run.push(character);
                continue;
            }
            self.push_run(&mut run, style);
            match formula {
                Some(key) => self.push(Piece::Math(key)),
                None => self.in_word = false,
            }
        }
        self.push_run(&mut run, style);
    }

    fn push_run(&mut self, run: &mut String, style: PieceStyle) {
        if !run.is_empty() {
            self.push(Piece::Text {
                text: std::mem::take(run).into(),
                style,
            });
        }
    }

    pub(crate) fn push(&mut self, piece: Piece) {
        match self.words.last_mut().filter(|_| self.in_word) {
            Some(word) => word.push(piece),
            None => self.words.push(vec![piece]),
        }
        self.in_word = true;
    }
}

/// Joins the lines of a question, leaving out what has no place in a line of
/// text: figures, tables, and callouts inside it, which can hold the answer.
fn on_one_line(markdown: &str, most: usize) -> String {
    let mut joined = String::new();
    let mut word_count = 0;
    let mut lines = markdown.lines().peekable();
    while let Some(line) = lines.next() {
        if parse_callout_header(line).is_some() {
            while lines
                .next_if(|line| line.trim_start().starts_with('>'))
                .is_some()
            {}
            continue;
        }
        let quote_depth = unquoted(line, usize::MAX).0;
        let line = line.trim_start_matches(['>', ' ', '\t']).trim_end();
        let is_figure = line.starts_with("![") && line.ends_with([')', ']']);
        let is_table_row = line.len() > 1 && line.starts_with('|') && line.ends_with('|');
        if is_figure || is_table_row {
            continue;
        }
        let line = heading(line).map_or(line, |(_, title)| title);
        let line = ["- ", "* ", "+ "]
            .into_iter()
            .find_map(|bullet| line.strip_prefix(bullet))
            .unwrap_or(line);
        let formula_end = open_formula_end(line, quote_depth, lines.clone());
        // A formula displayed on lines of its own is drawn like any other.
        let (open, line) = match line.strip_prefix(r"\[") {
            Some(rest) => (r"\(", rest),
            None => ("", line),
        };
        let (line, close) = match line.strip_suffix(r"\]") {
            Some(rest) => (rest, r"\)"),
            None => (line, ""),
        };
        joined.extend([open, line, close, " "]);
        if let Some(formula_end) = formula_end {
            // A sign or a bar that starts a row of a formula is part of it.
            for row in lines.by_ref() {
                let row = unquoted(row, quote_depth).1.trim();
                let is_last = ends_formula(row, formula_end);
                match row.strip_suffix(r"\]") {
                    Some(row) if is_last && formula_end == r"\]" => {
                        joined.extend([row, r"\) "]);
                    }
                    _ => joined.extend([row, " "]),
                }
                if is_last {
                    break;
                }
            }
        }
        // Text under the note's last heading can be the rest of the note.
        word_count += line.split_whitespace().count();
        if word_count > most.saturating_mul(2) {
            break;
        }
    }
    joined.replace(|character| FORMULA_MARKS.contains(&character), "")
}

/// The mark that ends the displayed formula which `line` leaves open, when one
/// of the lines `after` it has that mark. A blank line ends a formula too.
fn open_formula_end<'a>(
    line: &str,
    quote_depth: usize,
    after: impl Iterator<Item = &'a str>,
) -> Option<&'static str> {
    let end = if line.starts_with(r"\[") && !line.ends_with(r"\]") {
        r"\]"
    } else if ends_formula(line, "$$") {
        "$$"
    } else {
        return None;
    };
    after
        .map(|row| unquoted(row, quote_depth).1.trim())
        .take_while(|row| !row.is_empty())
        .any(|row| ends_formula(row, end))
        .then_some(end)
}

/// Whether `row` has the mark that ends a displayed formula, with no other
/// formula opened after it.
fn ends_formula(row: &str, end: &str) -> bool {
    match end {
        "$$" => row.matches("$$").count() % 2 == 1,
        _ => row.ends_with(end),
    }
}

/// Without the marks of footnotes, as `[^1]`. Their notes are not part of a few words shown
/// elsewhere, and the mark is never shown as it is written. Code keeps what it has.
fn without_footnote_marks(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    // How many backticks the code that is read began with.
    let mut code = 0;
    while let Some(sign) = rest.chars().next() {
        let mut taken = sign.len_utf8();
        if sign == '`' {
            taken = rest.len() - rest.trim_start_matches('`').len();
            if code == 0 {
                code = taken;
            } else if code == taken {
                code = 0;
            }
        } else if code == 0 && sign == '\\' {
            taken += rest[taken..].chars().next().map_or(0, char::len_utf8);
        } else if code == 0
            && let Some((label, after)) = rest
                .strip_prefix("[^")
                .and_then(|after| after.split_once(']'))
            && !label.is_empty()
            && !label.contains(|sign: char| sign.is_whitespace() || sign == '[')
        {
            rest = after;
            continue;
        }
        let (now, later) = rest.split_at(taken);
        kept.push_str(now);
        rest = later;
    }
    kept
}

/// Replaces each marked span of `text`, marks included, with what `inner`
/// gives for its inside. A span it gives nothing for stays as it is.
fn without_marks(text: &str, mark: &str, inner: impl Fn(&str) -> Option<&str>) -> String {
    let mut replaced = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(mark) {
        replaced.push_str(before);
        match after
            .split_once(mark)
            .and_then(|(span, after)| Some((inner(span)?, after)))
        {
            Some((kept, after)) => {
                replaced.push_str(kept);
                rest = after;
            }
            None => {
                replaced.push_str(mark);
                rest = after;
            }
        }
    }
    replaced.push_str(rest);
    replaced
}
